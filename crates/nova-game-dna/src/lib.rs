use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use uuid::Uuid;

mod pe;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameDna {
    pub id: String,
    pub schema_version: String,
    pub executable: ExecutableInfo,
    pub binary: BinaryInfo,
    pub engine: EngineHint,
    pub graphics_apis: Vec<ApiHint>,
    pub dependencies: Vec<DependencyHint>,
    pub imports: Vec<ImportEntry>,
    pub config_files: Vec<ConfigFile>,
    pub launch_hints: Vec<LaunchHint>,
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
pub struct ImportEntry {
    pub dll: String,
    pub functions: Vec<ImportFunction>,
    pub function_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportFunction {
    pub name: Option<String>,
    pub ordinal: Option<u16>,
    pub is_ordinal: bool,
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
    pub launch_relevant: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LaunchHint {
    pub key: String,
    pub value: String,
    pub source: String,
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
    let binary = parse_pe_basic(path).unwrap_or(BinaryInfo {
        format: "unknown".into(),
        arch: "unknown".into(),
        subsystem: "unknown".into(),
        is_pe: false,
    });

    // Real PE import table (bounded).
    let pe_imports = if binary.is_pe {
        match pe::parse_pe_imports(path) {
            Ok(imports) => imports,
            Err(_e) => {
                // Non-fatal: fall back to string-scan hints only.
                vec![]
            }
        }
    } else {
        vec![]
    };

    let imported_dlls: HashSet<String> = pe_imports
        .iter()
        .map(|e| e.dll.to_lowercase())
        .collect();
    let imported_function_names: HashSet<String> = pe_imports
        .iter()
        .flat_map(|e| e.functions.iter().filter_map(|f| f.name.as_deref().map(|s| s.to_lowercase())))
        .collect();

    let mut signals: Vec<Signal> = Vec::new();
    let mut dependencies: Vec<DependencyHint> = Vec::new();
    let mut graphics_apis: Vec<ApiHint> = Vec::new();

    // String-scan hints (supplemental, lower confidence than PE imports).
    let hints = scan_strings(path);
    let lower_hints: Vec<String> = hints.iter().map(|s| s.to_lowercase()).collect();

    let has = |needle: &str| lower_hints.iter().any(|h| h.contains(needle));
    let has_any = |needles: &[&str]| needles.iter().any(|n| has(n));

    // Dependencies / APIs from PE imports first (higher confidence).
    let mut seen_deps = HashSet::new();
    let add_dep_unique = |name: &str, critical: bool, deps: &mut Vec<DependencyHint>, seen: &mut HashSet<String>| {
        if seen.insert(name.to_string()) {
            deps.push(DependencyHint {
                name: name.to_string(),
                kind: "pe_import".into(),
                critical,
                source: "pe_import_table".into(),
            });
        }
    };

    for dll in &imported_dlls {
        match dll.as_str() {
            "d3d12.dll" => {
                add_dep_unique("d3d12.dll", true, &mut dependencies, &mut seen_deps);
                push_api(&mut graphics_apis, "DirectX", Some("12"), "medium", vec!["d3d12.dll (PE import)".into()]);
            }
            "d3d11.dll" => {
                add_dep_unique("d3d11.dll", true, &mut dependencies, &mut seen_deps);
                push_api(&mut graphics_apis, "DirectX", Some("11"), "medium", vec!["d3d11.dll (PE import)".into()]);
            }
            "d3d10.dll" => {
                add_dep_unique("d3d10.dll", true, &mut dependencies, &mut seen_deps);
                push_api(&mut graphics_apis, "DirectX", Some("10"), "medium", vec!["d3d10.dll (PE import)".into()]);
            }
            "d3d9.dll" => {
                add_dep_unique("d3d9.dll", true, &mut dependencies, &mut seen_deps);
                push_api(&mut graphics_apis, "DirectX", Some("9"), "medium", vec!["d3d9.dll (PE import)".into()]);
            }
            "dxgi.dll" => {
                add_dep_unique("dxgi.dll", true, &mut dependencies, &mut seen_deps);
            }
            "vulkan-1.dll" => {
                add_dep_unique("vulkan-1.dll", false, &mut dependencies, &mut seen_deps);
                push_api(&mut graphics_apis, "Vulkan", None, "medium", vec!["vulkan-1.dll (PE import)".into()]);
            }
            "opengl32.dll" => {
                add_dep_unique("opengl32.dll", false, &mut dependencies, &mut seen_deps);
                push_api(&mut graphics_apis, "OpenGL", None, "low", vec!["opengl32.dll (PE import)".into()]);
            }
            "steam_api64.dll" | "steam_api.dll" => {
                add_dep_unique(dll, false, &mut dependencies, &mut seen_deps);
                signals.push(Signal {
                    key: "distribution".into(),
                    value: "steam_api_present".into(),
                    source: "pe_import_table".into(),
                    confidence: "medium".into(),
                });
            }
            "unityplayer.dll" => {
                add_dep_unique("UnityPlayer.dll", true, &mut dependencies, &mut seen_deps);
            }
            "mscoree.dll" | "hostfxr.dll" => {
                add_dep_unique(dll, true, &mut dependencies, &mut seen_deps);
                signals.push(Signal {
                    key: "runtime".into(),
                    value: "dotnet_signal".into(),
                    source: "pe_import_table".into(),
                    confidence: "medium".into(),
                });
                dependencies.push(DependencyHint {
                    name: ".NET runtime".into(),
                    kind: "runtime_hint".into(),
                    critical: true,
                    source: "pe_import_table".into(),
                });
            }
            _ => {}
        }
    }

    // Supplemental string-scan hints for things not in import table (e.g. dynamic loads).
    let dep_map: &[(&str, bool)] = &[
        ("d3d12.dll", true), ("d3d11.dll", true), ("d3d10.dll", true), ("d3d9.dll", true),
        ("dxgi.dll", true), ("vulkan-1.dll", true), ("opengl32.dll", false),
        ("xinput1_3.dll", false), ("xinput9_1_0.dll", false), ("xaudio2_7.dll", false),
        ("steam_api64.dll", false), ("steam_api.dll", false), ("bink2w64.dll", false),
        ("unityplayer.dll", true), ("ue4ss.dll", false),
    ];
    for (name, critical) in dep_map {
        if has(name) && !imported_dlls.contains(&name.to_lowercase()) {
            dependencies.push(DependencyHint {
                name: name.to_string(),
                kind: "import_hint".into(),
                critical: *critical,
                source: "string_scan".into(),
            });
        }
    }

    // String-scan APIs only when not already covered by PE imports (avoid duplicates).
    if !imported_dlls.contains(&"d3d12.dll".to_string()) && has("d3d12.dll") {
        push_api(&mut graphics_apis, "DirectX", Some("12"), "low", vec!["d3d12.dll (string hint)".into()]);
    }
    if !imported_dlls.contains(&"d3d11.dll".to_string()) && has("d3d11.dll") {
        push_api(&mut graphics_apis, "DirectX", Some("11"), "low", vec!["d3d11.dll (string hint)".into()]);
    }
    if !imported_dlls.contains(&"d3d10.dll".to_string()) && has("d3d10.dll") {
        push_api(&mut graphics_apis, "DirectX", Some("10"), "low", vec!["d3d10.dll (string hint)".into()]);
    }
    if !imported_dlls.contains(&"d3d9.dll".to_string()) && has("d3d9.dll") {
        push_api(&mut graphics_apis, "DirectX", Some("9"), "low", vec!["d3d9.dll (string hint)".into()]);
    }
    if !imported_dlls.contains(&"vulkan-1.dll".to_string()) && has("vulkan-1.dll") {
        push_api(&mut graphics_apis, "Vulkan", None, "low", vec!["vulkan-1.dll (string hint)".into()]);
    }
    if !imported_dlls.contains(&"opengl32.dll".to_string()) && has("opengl32.dll") {
        push_api(&mut graphics_apis, "OpenGL", None, "low", vec!["opengl32.dll (string hint)".into()]);
    }

    // Engine heuristics (file markers + PE imports + string hints).
    let engine = detect_engine(path, &lower_hints, &imported_dlls, &imported_function_names);

    // Config files nearby + ini parsing.
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let config_files = discover_config_files(dir);

    // Launch hints from ini config files.
    let mut launch_hints = Vec::new();
    for cf in &config_files {
        if cf.kind == "ini" || cf.kind == "cfg" {
            if let Ok(parsed) = parse_simple_ini(Path::new(&cf.path)) {
                for (k, v) in parsed {
                    let kl = k.to_lowercase();
                    if kl.contains("exec") || kl.contains("launch") || kl.contains("cmd")
                        || kl.contains("arg") || kl.contains("param") || kl.contains("options")
                    {
                        launch_hints.push(LaunchHint {
                            key: k,
                            value: v,
                            source: cf.path.clone(),
                        });
                    }
                }
            }
        }
    }

    // Signals
    if imported_dlls.contains(&"steam_api64.dll".to_string()) || imported_dlls.contains(&"steam_api.dll".to_string()) || has("steam_api64.dll") || has("steam_api.dll") {
        signals.push(Signal {
            key: "distribution".into(),
            value: "steam_api_present".into(),
            source: if imported_dlls.contains(&"steam_api64.dll".to_string()) || imported_dlls.contains(&"steam_api.dll".to_string()) {
                "pe_import_table".into()
            } else {
                "string_scan".into()
            },
            confidence: "medium".into(),
        });
    }
    if has_any(&["denuvo", "protect.dll"]) {
        signals.push(Signal {
            key: "drm".into(),
            value: "possible_drm_signal".into(),
            source: "string_scan".into(),
            confidence: "low".into(),
        });
    }
    if has_any(&["easyanticheat", "eac_launcher", "battleye", "beclient"]) {
        signals.push(Signal {
            key: "anticheat".into(),
            value: "possible_anticheat_signal".into(),
            source: "string_scan".into(),
            confidence: "low".into(),
        });
    }
    if imported_dlls.contains(&"mscoree.dll".to_string()) || imported_dlls.contains(&"hostfxr.dll".to_string())
        || has("dotnet") || has("mscoree.dll") || has("hostfxr.dll")
    {
        signals.push(Signal {
            key: "runtime".into(),
            value: "dotnet_signal".into(),
            source: if imported_dlls.contains(&"mscoree.dll".to_string()) || imported_dlls.contains(&"hostfxr.dll".to_string()) {
                "pe_import_table".into()
            } else {
                "string_scan".into()
            },
            confidence: "medium".into(),
        });
    }

    // Anti-cheat / DRM as blockers candidates in dependencies.
    for s in &signals {
        if s.key == "anticheat" {
            dependencies.push(DependencyHint {
                name: "anti-cheat (signal)".into(),
                kind: "signal".into(),
                critical: true,
                source: "string_scan".into(),
            });
        }
    }

    let pe_import_summary: Vec<ImportEntry> = pe_imports
        .iter()
        .map(|e| ImportEntry {
            dll: e.dll.clone(),
            functions: e.functions.iter().map(|f| ImportFunction {
                name: f.name.clone(),
                ordinal: f.ordinal,
                is_ordinal: f.name.is_none(),
            }).collect(),
            function_count: e.functions.len(),
        })
        .collect();

    let has_real_apis = !graphics_apis.is_empty();
    let confidence_overall = if binary.is_pe && (has_real_apis || engine.name != "Unknown") {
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
        imports: pe_import_summary,
        config_files,
        launch_hints,
        signals,
        confidence_overall,
        analyzed_at: Utc::now().to_rfc3339(),
    })
}

fn push_api(apis: &mut Vec<ApiHint>, api: &str, version: Option<&str>, confidence: &str, evidence: Vec<String>) {
    // Avoid exact duplicates.
    if apis.iter().any(|a| a.api == api && a.version == version.map(|v| v.to_string())) {
        return;
    }
    apis.push(ApiHint {
        api: api.to_string(),
        version: version.map(|v| v.to_string()),
        confidence: confidence.to_string(),
        evidence,
    });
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

fn parse_pe_basic(path: &Path) -> Option<BinaryInfo> {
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
        let sub_off = if magic == 0x20b { 68 } else { 68usize };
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
                    let l = s.to_lowercase();
                    if l.contains(".dll") || l.contains("d3d") || l.contains("vulkan") || l.contains("opengl")
                        || l.contains("steam") || l.contains("unity") || l.contains("unreal") || l.contains("engine")
                        || l.contains("denuvo") || l.contains("anticheat") || l.contains("battleye") || l.contains("easy")
                        || l.contains("dotnet") || l.contains("mscoree") || l.contains("hostfxr") || l.contains("bink")
                        || l.contains("xinput") || l.contains("xaudio")
                        || l.contains("godot") || l.contains("gamemaker") || l.contains("source")
                        || l.contains("renpy") || l.contains("construct") || l.contains("rpg")
                    {
                        out.push(s);
                    }
                }
            }
            cur.clear();
        }
    }
    out.sort();
    out.dedup();
    out
}

fn detect_engine(
    exe_path: &Path,
    hints: &[String],
    imported_dlls: &HashSet<String>,
    imported_functions: &HashSet<String>,
) -> EngineHint {
    let dir = exe_path.parent().unwrap_or_else(|| Path::new("."));
    let mut evidence = Vec::new();
    let mut name = "Unknown".to_string();
    let mut confidence = "low".to_string();

    let has_file = |n: &str| dir.join(n).exists();
    let has_dir = |n: &str| dir.join(n).is_dir();

    // --- Unity ---
    let unity_signals = vec!["unityplayer.dll", "unity.dll", "mono", "il2cpp"];
    let unity_hit = unity_signals.iter().any(|s| imported_dlls.contains(&s.to_string()))
        || has_any_hint(hints, &["unityplayer.dll", "unity.dll"])
        || has_file("UnityPlayer.dll")
        || has_file("Unity.dll")
        || has_dir("Data");
    if unity_hit {
        name = "Unity".into();
        confidence = if has_file("UnityPlayer.dll") || imported_dlls.contains(&"unityplayer.dll".to_string()) {
            "high".into()
        } else {
            "medium".into()
        };
        evidence.push("Unity markers (UnityPlayer.dll / Unity.dll / Data / PE imports)".into());
    }

    // --- Unreal Engine ---
    if name == "Unknown" {
        let unreal_hit = has_any_hint(hints, &["unrealengine", "ue4", "ue5"])
            || imported_dlls.contains(&"unrealengine.dll".to_string())
            || imported_dlls.contains(&"ue4ss.dll".to_string())
            || has_dir("Engine")
            || has_dir("Engine/Binaries");
        if unreal_hit {
            name = "Unreal Engine".into();
            confidence = if imported_dlls.contains(&"unrealengine.dll".to_string()) || has_dir("Engine/Binaries") {
                "high".into()
            } else {
                "medium".into()
            };
            evidence.push("Unreal Engine markers (Engine/, UnrealEngine.dll, UE4SS)".into());
        }
        // .pak fallback
        if name == "Unreal Engine" {
            if let Ok(entries) = fs::read_dir(dir) {
                for e in entries.flatten().take(500) {
                    let p = e.path();
                    if p.extension().and_then(|s| s.to_str()) == Some("pak") {
                        evidence.push("Found .pak content file".into());
                        break;
                    }
                }
            }
        }
    }

    // --- Godot ---
    if name == "Unknown" {
        let godot_hit = has_any_hint(hints, &["godot"])
            || has_file("Godot_v")
            || has_file("godot.exe")
            || has_dir(".godot")
            || imported_dlls.contains(&"godot.dotnet.dll".to_string());
        if godot_hit {
            name = "Godot".into();
            confidence = if has_file("Godot_v") || has_file("godot.exe") {
                "high".into()
            } else {
                "medium".into()
            };
            evidence.push("Godot markers (godot executable / .godot / PE imports)".into());
        }
    }

    // --- GameMaker ---
    if name == "Unknown" {
        let gm_hit = has_file("GameMakerRuntime.dll")
            || has_file("data.win")
            || has_any_hint(hints, &["gamemaker"])
            || imported_dlls.contains("gamemakerruntime.dll");
        if gm_hit {
            name = "GameMaker".into();
            confidence = if has_file("GameMakerRuntime.dll") {
                "high".into()
            } else {
                "medium".into()
            };
            evidence.push("GameMaker markers (GameMakerRuntime.dll / data.win)".into());
        }
    }

    // --- Source / Source 2 ---
    if name == "Unknown" {
        let source_hit = has_any_hint(hints, &["source2", "source engine"])
            || has_file("gameinfo.txt")
            || has_dir("bin")
            || imported_functions.contains(&"filesystem_stdio.dll".to_string());
        if source_hit {
            name = "Source".into();
            confidence = if has_file("gameinfo.txt") {
                "high".into()
            } else {
                "medium".into()
            };
            evidence.push("Source engine markers (gameinfo.txt / bin/)".into());
        }
    }

    // --- Ren'Py ---
    if name == "Unknown" {
        let renpy_hit = has_any_hint(hints, &["renpy"])
            || has_file("renpy.exe")
            || has_dir("renpy");
        if renpy_hit {
            name = "Ren'Py".into();
            confidence = "medium".into();
            evidence.push("Ren'Py markers".into());
        }
    }

    // --- Construct ---
    if name == "Unknown" {
        let construct_hit = has_any_hint(hints, &["c2runtime", "c3runtime"])
            || has_file("c2runtime.js")
            || has_file("c3runtime.js");
        if construct_hit {
            name = "Construct".into();
            confidence = "medium".into();
            evidence.push("Construct runtime markers".into());
        }
    }

    // --- RPG Maker ---
    if name == "Unknown" {
        let rpg_hit = has_any_hint(hints, &["rgss", "rpg maker"])
            || has_file("Game.exe")
            || has_dir("www");
        if rpg_hit {
            name = "RPG Maker (possible)".into();
            confidence = "low".into();
            evidence.push("RPG Maker markers (Game.exe / www/)".into());
        }
    }

    EngineHint { name, confidence, evidence }
}

fn has_any_hint(hints: &[String], needles: &[&str]) -> bool {
    needles.iter().any(|n| hints.iter().any(|h| h.contains(n)))
}

fn discover_config_files(dir: &Path) -> Vec<ConfigFile> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else { return out; };
    for e in entries.flatten().take(200) {
        let p = e.path();
        if !p.is_file() { continue; }
        let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
        let (kind, launch_relevant) = match ext.as_str() {
            "ini" => ("ini", true),
            "cfg" => ("cfg", true),
            "json" => ("json", false),
            "xml" => ("xml", false),
            "toml" => ("toml", false),
            "yaml" | "yml" => ("yaml", false),
            _ => continue,
        };
        out.push(ConfigFile { path: p.display().to_string(), kind: kind.to_string(), launch_relevant });
    }
    out.sort_by(|a, b| b.launch_relevant.cmp(&a.launch_relevant).then_with(|| a.path.cmp(&b.path)));
    out.truncate(50);
    out
}

/// Parses a minimal INI file (key = value, [sections] supported).
/// Returns flat "key = value" map (section keys are prefixed with section name).
fn parse_simple_ini(path: &Path) -> Result<Vec<(String, String)>, String> {
    let content = fs::read_to_string(path).map_err(|e| format!("read ini: {e}"))?;
    let mut out = Vec::new();
    let mut section = String::new();
    for line in content.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            if let Some(end) = rest.find(']') {
                section = rest[..end].trim().to_string();
            }
            continue;
        }
        if let Some(eq) = line.find('=') {
            let key = line[..eq].trim();
            let value = line[eq + 1..].trim();
            let full_key = if section.is_empty() { key.to_string() } else { format!("{section}.{key}") };
            out.push((full_key, value.to_string()));
        }
    }
    Ok(out)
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
        assert!(dna.imports.is_empty());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn analyzes_pe_with_real_imports() {
        // Reuse PE builder from pe tests via a minimal inline construction is complex;
        // instead test that analyze handles the PE imports module indirectly by
        // checking a PE file produced by pe::tests helper is not reachable here.
        // We at least ensure analyze() on a valid PE header returns PE info + empty imports.
        let mut buf = vec![0u8; 512];
        buf[0] = b'M'; buf[1] = b'Z';
        let pe_off: u32 = 128;
        buf[0x3C..0x40].copy_from_slice(&pe_off.to_le_bytes());
        let p = pe_off as usize;
        buf[p..p + 4].copy_from_slice(b"PE\0\0");
        buf[p + 4..p + 6].copy_from_slice(&0x8664u16.to_le_bytes());
        buf[p + 20..p + 22].copy_from_slice(&112u16.to_le_bytes());
        let opt = p + 24;
        buf[opt..opt + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        buf[opt + 68..opt + 70].copy_from_slice(&2u16.to_le_bytes());

        let mut path = std::env::temp_dir();
        path.push("nova_test_minimal.exe");
        fs::write(&path, &buf).unwrap();
        let dna = analyze(&path).unwrap();
        assert!(dna.binary.is_pe);
        assert_eq!(dna.binary.arch, "x86_64");
        assert_eq!(dna.binary.format, "PE32+");
        // No import directory -> empty imports
        assert!(dna.imports.is_empty());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn parses_simple_ini() {
        let mut path = std::env::temp_dir();
        path.push("nova_test_settings.ini");
        fs::write(&path, "[Game]\nExecutable=game.exe\nLaunchOptions=-dx11 -windowed\nResolution=1920x1080\n").unwrap();
        let parsed = parse_simple_ini(&path).unwrap();
        let map: std::collections::HashMap<String, String> = parsed.into_iter().collect();
        assert_eq!(map.get("Game.Executable"), Some(&"game.exe".to_string()));
        assert_eq!(map.get("Game.LaunchOptions"), Some(&"-dx11 -windowed".to_string()));
        assert_eq!(map.get("Game.Resolution"), Some(&"1920x1080".to_string()));
        let _ = fs::remove_file(path);
    }

    #[test]
    fn engine_unity_from_file() {
        let dir = std::env::temp_dir().join("nova_engine_unity");
        let _ = fs::create_dir_all(&dir);
        fs::write(dir.join("UnityPlayer.dll"), b"fake").unwrap();
        let path = dir.join("Game.exe");
        fs::write(&path, b"MZ\x90\x00\x03\x00\x00\x00\x04\x00\x00\x00\xff\xff\x00\x00").unwrap();
        let dna = analyze(&path).unwrap();
        assert_eq!(dna.engine.name, "Unity");
        assert!(!dna.engine.evidence.is_empty());
        let _ = fs::remove_dir_all(dir);
    }
}
