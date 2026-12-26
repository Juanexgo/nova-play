use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameDna {
    pub id: String,
    pub schema_version: String,
    pub executable: ExecutableInfo,
    pub binary: BinaryInfo,
    pub engine: EngineHint,
    pub graphics_apis: Vec<ApiHint>,
    pub dependencies: Vec<DependencyHint>,
    pub config_files: Vec<ConfigFile>,
    pub signals: Vec<Signal>,
    pub confidence_overall: String,
    pub analyzed_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecutableInfo {
    pub path: String,
    pub file_name: String,
    pub sha256: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BinaryInfo {
    pub format: String,
    pub arch: String,
    pub subsystem: String,
    pub is_pe: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineHint {
    pub name: String,
    pub confidence: String,
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiHint {
    pub api: String,
    pub version: Option<String>,
    pub confidence: String,
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DependencyHint {
    pub name: String,
    pub kind: String,
    pub critical: bool,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigFile {
    pub path: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Signal {
    pub key: String,
    pub value: String,
    pub source: String,
    pub confidence: String,
}

const MAX_HASH_BYTES: u64 = 256 * 1024 * 1024; // 256MB cap for hashing in MVP
const MAX_STRING_SCAN_BYTES: usize = 4 * 1024 * 1024; // 4MB for string/import hint scan

pub fn analyze(path: &Path) -> Result<GameDna, String> {
    let meta = fs::metadata(path).map_err(|e| format!("metadata error: {e}"))?;
    if !meta.is_file() {
        return Err("path is not a file".to_string());
    }
    let size_bytes = meta.len();
    let sha256 = hash_file(path, size_bytes)?;
    let binary = parse_pe(path).unwrap_or(BinaryInfo {
        format: "unknown".into(),
        arch: "unknown".into(),
        subsystem: "unknown".into(),
        is_pe: false,
    });

    let mut signals: Vec<Signal> = Vec::new();
    let mut dependencies: Vec<DependencyHint> = Vec::new();
    let mut graphics_apis: Vec<ApiHint> = Vec::new();

    // Bounded content scan for import/string hints
    let hints = scan_strings(path);
    let lower_hints: Vec<String> = hints.iter().map(|s| s.to_lowercase()).collect();

    let has = |needle: &str| lower_hints.iter().any(|h| h.contains(needle));
    let has_any = |needles: &[&str]| needles.iter().any(|n| has(n));

    // Dependencies / APIs from hints
    let dep_map: &[(&str, bool)] = &[
        ("d3d12.dll", true), ("d3d11.dll", true), ("d3d10.dll", true), ("d3d9.dll", true),
        ("dxgi.dll", true), ("vulkan-1.dll", true), ("opengl32.dll", false),
        ("xinput1_3.dll", false), ("xinput9_1_0.dll", false), ("xaudio2_7.dll", false),
        ("steam_api64.dll", false), ("steam_api.dll", false), ("bink2w64.dll", false),
        ("unityplayer.dll", true), ("ue4ss.dll", false),
    ];
    for (name, critical) in dep_map {
        if has(name) {
            dependencies.push(DependencyHint { name: name.to_string(), kind: "import_hint".into(), critical: *critical, source: "string_scan".into() });
        }
    }

    if has("d3d12.dll") { graphics_apis.push(ApiHint { api: "DirectX".into(), version: Some("12".into()), confidence: "medium".into(), evidence: vec!["d3d12.dll".into()] }); }
    if has("d3d11.dll") { graphics_apis.push(ApiHint { api: "DirectX".into(), version: Some("11".into()), confidence: "medium".into(), evidence: vec!["d3d11.dll".into()] }); }
    if has("d3d10.dll") { graphics_apis.push(ApiHint { api: "DirectX".into(), version: Some("10".into()), confidence: "medium".into(), evidence: vec!["d3d10.dll".into()] }); }
    if has("d3d9.dll") { graphics_apis.push(ApiHint { api: "DirectX".into(), version: Some("9".into()), confidence: "medium".into(), evidence: vec!["d3d9.dll".into()] }); }
    if has("vulkan-1.dll") { graphics_apis.push(ApiHint { api: "Vulkan".into(), version: None, confidence: "medium".into(), evidence: vec!["vulkan-1.dll".into()] }); }
    if has("opengl32.dll") { graphics_apis.push(ApiHint { api: "OpenGL".into(), version: None, confidence: "low".into(), evidence: vec!["opengl32.dll".into()] }); }

    // Engine heuristics
    let engine = detect_engine(path, &lower_hints);

    // Config files nearby
    let config_files = discover_config_files(path.parent().unwrap_or_else(|| Path::new(".")));

    // Signals
    if has("steam_api64.dll") || has("steam_api.dll") {
        signals.push(Signal { key: "distribution".into(), value: "steam_api_present".into(), source: "string_scan".into(), confidence: "medium".into() });
    }
    if has_any(&["denuvo", "protect.dll"]) {
        signals.push(Signal { key: "drm".into(), value: "possible_drm_signal".into(), source: "string_scan".into(), confidence: "low".into() });
    }
    if has_any(&["easyanticheat", "eac_launcher", "battleye", "beclient"]) {
        signals.push(Signal { key: "anticheat".into(), value: "possible_anticheat_signal".into(), source: "string_scan".into(), confidence: "low".into() });
    }
    if has("dotnet") || has("mscoree.dll") || has("hostfxr.dll") {
        signals.push(Signal { key: "runtime".into(), value: "dotnet_signal".into(), source: "string_scan".into(), confidence: "medium".into() });
        dependencies.push(DependencyHint { name: ".NET runtime".into(), kind: "runtime_hint".into(), critical: true, source: "string_scan".into() });
    }

    let confidence_overall = if binary.is_pe && (!graphics_apis.is_empty() || engine.name != "Unknown") {
        "medium".to_string()
    } else if binary.is_pe {
        "low".to_string()
    } else {
        "very_low".to_string()
    };

    Ok(GameDna {
        id: Uuid::new_v4().to_string(),
        schema_version: "1.0".into(),
        executable: ExecutableInfo {
            path: path.display().to_string(),
            file_name: path.file_name().and_then(|s| s.to_str()).unwrap_or("unknown").to_string(),
            sha256,
            size_bytes,
        },
        binary,
        engine,
        graphics_apis,
        dependencies,
        config_files,
        signals,
        confidence_overall,
        analyzed_at: Utc::now().to_rfc3339(),
    })
}

fn hash_file(path: &Path, size_bytes: u64) -> Result<String, String> {
    let mut file = File::open(path).map_err(|e| format!("open for hash: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 8192];
    let mut remaining = size_bytes.min(MAX_HASH_BYTES);
    while remaining > 0 {
        let to_read = (buf.len() as u64).min(remaining) as usize;
        let n = file.read(&mut buf[..to_read]).map_err(|e| format!("read for hash: {e}"))?;
        if n == 0 { break; }
        hasher.update(&buf[..n]);
        remaining -= n as u64;
    }
    Ok(hex::encode(hasher.finalize()))
}

fn parse_pe(path: &Path) -> Option<BinaryInfo> {
    let mut f = File::open(path).ok()?;
    let mut mz = [0u8; 64];
    f.read_exact(&mut mz).ok()?;
    if mz[0] != b'M' || mz[1] != b'Z' { return None; }
    let pe_off = u32::from_le_bytes([mz[0x3C], mz[0x3D], mz[0x3E], mz[0x3F]]) as u64;
    f.seek(SeekFrom::Start(pe_off)).ok()?;
    let mut sig = [0u8; 4];
    f.read_exact(&mut sig).ok()?;
    if &sig != b"PE\0\0" {
        return Some(BinaryInfo { format: "MZ (no PE signature)".into(), arch: "unknown".into(), subsystem: "unknown".into(), is_pe: false });
    }
    let mut coff = [0u8; 20];
    f.read_exact(&mut coff).ok()?;
    let machine = u16::from_le_bytes([coff[0], coff[1]]);
    let opt_size = u16::from_le_bytes([coff[16], coff[17]]) as usize;

    let arch = match machine {
        0x8664 => "x86_64",
        0x014c => "x86",
        0xaa64 => "aarch64",
        _ => "unknown",
    }.to_string();

    let mut subsystem = "unknown".to_string();
    let mut format = "PE".to_string();
    if opt_size >= 68 {
        let mut opt = vec![0u8; opt_size.min(128)];
        f.read_exact(&mut opt).ok()?;
        let magic = u16::from_le_bytes([opt[0], opt[1]]);
        format = match magic {
            0x10b => "PE32".into(),
            0x20b => "PE32+".into(),
            _ => "PE".into(),
        };
        // subsystem offset differs by magic
        let sub_off = if magic == 0x20b { 68 } else { 68usize }; // same offset for both for subsystem field
        if opt.len() > sub_off + 1 {
            let sub = u16::from_le_bytes([opt[sub_off], opt[sub_off + 1]]);
            subsystem = match sub {
                2 => "windows_gui".into(),
                3 => "windows_cui".into(),
                _ => format!("subsystem_{sub}"),
            };
        }
    }

    Some(BinaryInfo { format, arch, subsystem, is_pe: true })
}

fn scan_strings(path: &Path) -> Vec<String> {
    let mut f = match File::open(path) { Ok(f) => f, Err(_) => return Vec::new() };
    let mut buf = vec![0u8; MAX_STRING_SCAN_BYTES];
    let n = match f.read(&mut buf) { Ok(n) => n, Err(_) => return Vec::new() };
    buf.truncate(n);

    let mut out = Vec::new();
    let mut cur = Vec::new();
    for b in buf {
        if b.is_ascii_graphic() || b == b' ' {
            cur.push(b);
            if cur.len() > 200 { cur.clear(); }
        } else {
            if cur.len() >= 4 {
                if let Ok(s) = String::from_utf8(cur.clone()) {
                    // keep only relevant-looking tokens to limit noise
                    let l = s.to_lowercase();
                    if l.contains(".dll") || l.contains("d3d") || l.contains("vulkan") || l.contains("opengl")
                        || l.contains("steam") || l.contains("unity") || l.contains("unreal") || l.contains("engine")
                        || l.contains("denuvo") || l.contains("anticheat") || l.contains("battleye") || l.contains("easy")
                        || l.contains("dotnet") || l.contains("mscoree") || l.contains("hostfxr") || l.contains("bink")
                        || l.contains("xinput") || l.contains("xaudio")
                    {
                        out.push(s);
                    }
                }
            }
            cur.clear();
        }
    }
    // dedupe
    out.sort();
    out.dedup();
    out
}

fn detect_engine(exe_path: &Path, hints: &[String]) -> EngineHint {
    let dir = exe_path.parent().unwrap_or_else(|| Path::new("."));
    let mut evidence = Vec::new();
    let mut name = "Unknown".to_string();
    let mut confidence = "low".to_string();

    // File-based signals
    let has_file = |n: &str| dir.join(n).exists();
    let has_dir = |n: &str| dir.join(n).is_dir();

    if has_file("UnityPlayer.dll") || has_dir("Data") && has_any_hint(hints, &["unity"]) {
        name = "Unity".into(); confidence = "high".into(); evidence.push("UnityPlayer.dll/Data folder".into());
    } else if has_file("UnityPlayer.dll") {
        name = "Unity".into(); confidence = "high".into(); evidence.push("UnityPlayer.dll".into());
    } else if has_any_hint(hints, &["unrealengine", "ue4", "ue5"]) || glob_exists(dir, "Engine/Binaries") {
        name = "Unreal Engine".into(); confidence = "medium".into(); evidence.push("Unreal engine markers".into());
    } else if has_file("Godot_v") || has_any_hint(hints, &["godot"]) {
        name = "Godot".into(); confidence = "medium".into(); evidence.push("Godot markers".into());
    } else if has_any_hint(hints, &["source2", "source engine"]) {
        name = "Source".into(); confidence = "medium".into(); evidence.push("Source markers".into());
    } else if has_file("GameMakerRuntime.dll") || has_any_hint(hints, &["gamemaker"]) {
        name = "GameMaker".into(); confidence = "medium".into(); evidence.push("GameMaker markers".into());
    }

    // If still unknown but we see common UE4 layout
    if name == "Unknown" {
        // check for *.pak in parent content dirs
        if let Ok(entries) = fs::read_dir(dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.extension().and_then(|s| s.to_str()) == Some("pak") {
                    name = "Unreal Engine (possible)".into();
                    confidence = "low".into();
                    evidence.push("Found .pak file near executable".into());
                    break;
                }
            }
        }
    }

    EngineHint { name, confidence, evidence }
}

fn has_any_hint(hints: &[String], needles: &[&str]) -> bool {
    needles.iter().any(|n| hints.iter().any(|h| h.contains(n)))
}

fn glob_exists(_dir: &Path, _rel: &str) -> bool {
    // conservative placeholder: avoid expensive deep scans in MVP
    false
}

fn discover_config_files(dir: &Path) -> Vec<ConfigFile> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else { return out; };
    for e in entries.flatten().take(200) {
        let p = e.path();
        if !p.is_file() { continue; }
        let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
        let kind = match ext.as_str() {
            "ini" => Some("ini"),
            "cfg" => Some("cfg"),
            "json" => Some("json"),
            "xml" => Some("xml"),
            "toml" => Some("toml"),
            "yaml" | "yml" => Some("yaml"),
            _ => None,
        };
        if let Some(k) = kind {
            out.push(ConfigFile { path: p.display().to_string(), kind: k.to_string() });
        }
    }
    out.truncate(50);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn analyzes_non_pe_file() {
        let mut path = std::env::temp_dir();
        path.push("nova_test_fake.exe");
        let mut f = fs::File::create(&path).unwrap();
        f.write_all(b"not a pe file").unwrap();
        let dna = analyze(&path).unwrap();
        assert!(!dna.executable.sha256.is_empty());
        assert!(!dna.binary.is_pe);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn analyzes_minimal_pe_header() {
        // Minimal MZ + PE header with x86_64 machine and PE32+ magic
        let mut buf = vec![0u8; 512];
        buf[0] = b'M'; buf[1] = b'Z';
        let pe_off: u32 = 128;
        buf[0x3C..0x40].copy_from_slice(&pe_off.to_le_bytes());
        let p = pe_off as usize;
        buf[p..p+4].copy_from_slice(b"PE\0\0");
        // COFF: machine 0x8664, opt header size 112
        buf[p+4..p+6].copy_from_slice(&0x8664u16.to_le_bytes());
        buf[p+20..p+22].copy_from_slice(&112u16.to_le_bytes());
        // Optional header magic PE32+
        let opt = p + 24;
        buf[opt..opt+2].copy_from_slice(&0x20bu16.to_le_bytes());
        // subsystem at 68 = GUI (2)
        buf[opt+68..opt+70].copy_from_slice(&2u16.to_le_bytes());

        let mut path = std::env::temp_dir();
        path.push("nova_test_minimal.exe");
        fs::write(&path, &buf).unwrap();
        let dna = analyze(&path).unwrap();
        assert!(dna.binary.is_pe);
        assert_eq!(dna.binary.arch, "x86_64");
        assert_eq!(dna.binary.format, "PE32+");
        assert_eq!(dna.binary.subsystem, "windows_gui");
        let _ = fs::remove_file(path);
    }
}
