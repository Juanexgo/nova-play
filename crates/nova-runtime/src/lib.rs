use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeInstallation {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub path: String,
    pub version: Option<String>,
    pub arch_support: Vec<String>,
    pub graphics_backends: Vec<String>,
    pub detected_at: String,
    pub source: String,
    pub confidence: String,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeDiscoveryReport {
    pub scanned_at: String,
    pub runtimes: Vec<RuntimeInstallation>,
    pub checked: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeCapabilityProbe {
    pub runtime_path: String,
    pub backend: String,
    pub available: bool,
    pub source: String,
    pub notes: Vec<String>,
}

/// Backends gráficos conocidos que NOVA puede evaluar (sin instalarlos).
const KNOWN_BACKENDS: &[&str] = &["wined3d", "dxvk", "d3dmetal", "dxmt", "wined3d-metal"];

fn cmd_version(cmd: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).output().ok()?;
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
    // Some tools print version to stderr / non-zero exit.
    let text = if !stdout.is_empty() { stdout } else { stderr };
    if text.is_empty() { return None; }
    Some(text.lines().next().unwrap_or(&text).to_string())
}

fn wine_version_from_path(path: &Path) -> Option<String> {
    // Try --version first.
    if let Some(v) = cmd_version(path, &["--version"]) {
        return Some(v);
    }
    // Try wine64/wine with version output via wineboot-style.
    None
}

fn push_if_exists(
    out: &mut Vec<RuntimeInstallation>,
    checked: &mut Vec<String>,
    path: &str,
    kind: &str,
    name: &str,
    source: &str,
    version_args: &[&str],
    arch: Vec<&str>,
    backends: Vec<&str>,
    notes: Vec<&str>,
) {
    checked.push(path.to_string());
    let p = PathBuf::from(path);
    if !p.exists() {
        return;
    }
    let version = cmd_version(&p, version_args);
    out.push(RuntimeInstallation {
        id: Uuid::new_v4().to_string(),
        kind: kind.to_string(),
        name: name.to_string(),
        path: path.to_string(),
        version,
        arch_support: arch.into_iter().map(|s| s.to_string()).collect(),
        graphics_backends: backends.into_iter().map(|s| s.to_string()).collect(),
        detected_at: Utc::now().to_rfc3339(),
        source: source.to_string(),
        confidence: "high".to_string(),
        notes: notes.into_iter().map(|s| s.to_string()).collect(),
    });
}

fn which(bin: &str) -> Option<String> {
    let out = Command::new("/usr/bin/which").arg(bin).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// Probes whether a given backend is plausibly available for a runtime.
/// This is a static, best-effort check: no launch test, no download.
fn probe_backend(runtime_path: &Path, backend: &str) -> RuntimeCapabilityProbe {
    let mut notes = Vec::new();
    let available = match backend {
        "wined3d" => {
            // WineD3D is built into Wine; assume available if the wine binary exists.
            notes.push("Built into Wine; assumed available.".into());
            runtime_path.exists()
        }
        "dxvk" => {
            // DXVK is typically shipped alongside Wine/CrossOver as dxvk DLLs.
            let has_dxvk_dll = runtime_path
                .parent()
                .and_then(|p| p.to_str())
                .map(|parent| {
                    PathBuf::from(parent).join("dxvk").join("x32").join("d3d11.dll").exists()
                        || PathBuf::from(parent).join("dxvk").join("x64").join("d3d11.dll").exists()
                })
                .unwrap_or(false);
            if has_dxvk_dll {
                notes.push("DXVK DLLs detected next to runtime.".into());
            } else {
                notes.push("DXVK DLLs not detected at default location.".into());
            }
            runtime_path.exists() && has_dxvk_dll
        }
        "d3dmetal" => {
            // D3DMetal is part of Apple Game Porting Toolkit / CrossOver.
            notes.push("D3DMetal availability depends on runtime build; best-effort.".into());
            runtime_path.exists()
        }
        "dxmt" => {
            notes.push("DXMT (DirectX-to-Metal translation layer) not verified.".into());
            false
        }
        "wined3d-metal" => {
            notes.push("WineD3D-Metal is a community fork; not verified by NOVA.".into());
            false
        }
        _ => {
            notes.push("Unknown backend; not evaluated.".into());
            false
        }
    };
    RuntimeCapabilityProbe {
        runtime_path: runtime_path.to_string_lossy().to_string(),
        backend: backend.to_string(),
        available,
        source: "static_probe".to_string(),
        notes,
    }
}

/// Probe backends for all discovered runtimes.
pub fn probe_backends(runtimes: &[RuntimeInstallation]) -> Vec<RuntimeCapabilityProbe> {
    let mut out = Vec::new();
    for rt in runtimes {
        for backend in KNOWN_BACKENDS {
            out.push(probe_backend(Path::new(&rt.path), backend));
        }
    }
    out
}

pub fn discover() -> RuntimeDiscoveryReport {
    let mut runtimes = Vec::new();
    let mut checked = Vec::new();

    // ---- PATH-based wine ----
    for bin in ["wine64", "wine"] {
        checked.push(format!("PATH:{bin}"));
        if let Some(p) = which(bin) {
            let version = wine_version_from_path(Path::new(&p));
            runtimes.push(RuntimeInstallation {
                id: Uuid::new_v4().to_string(),
                kind: "wine".into(),
                name: format!("Wine ({bin})"),
                path: p,
                version,
                arch_support: vec!["x86_64".into()],
                graphics_backends: vec!["wined3d".into()],
                detected_at: Utc::now().to_rfc3339(),
                source: "PATH".into(),
                confidence: "high".into(),
                notes: vec!["Version/capabilities are best-effort; no launch test performed.".into()],
            });
        }
    }

    // ---- Common Homebrew locations ----
    for (path, name) in [
        ("/opt/homebrew/bin/wine64", "Wine (Homebrew arm64)"),
        ("/usr/local/bin/wine64", "Wine (Homebrew x86_64)"),
        ("/opt/homebrew/bin/wine", "Wine (Homebrew arm64)"),
    ] {
        push_if_exists(
            &mut runtimes, &mut checked, path, "wine", name, "homebrew_path", &["--version"],
            vec!["x86_64"], vec!["wined3d"], vec!["Detected by known path."],
        );
    }

    // ---- CrossOver ----
    let crossover_paths = [
        "/Applications/CrossOver.app/Contents/SharedSupport/CrossOver/bin/wine64",
        "/Applications/CrossOver.app/Contents/SharedSupport/CrossOver/bin/wine",
    ];
    for p in crossover_paths {
        push_if_exists(
            &mut runtimes, &mut checked, p, "crossover", "CrossOver (bundled Wine)", "app_bundle",
            &["--version"], vec!["x86_64"], vec!["wined3d", "d3dmetal_maybe"],
            vec!["CrossOver components are proprietary; NOVA only detects presence."],
        );
    }
    // CrossOver app presence (bundle-level hint)
    checked.push("/Applications/CrossOver.app".into());
    if Path::new("/Applications/CrossOver.app").exists()
        && !runtimes.iter().any(|r| r.kind == "crossover")
    {
        runtimes.push(RuntimeInstallation {
            id: Uuid::new_v4().to_string(),
            kind: "crossover".into(),
            name: "CrossOver.app".into(),
            path: "/Applications/CrossOver.app".into(),
            version: None,
            arch_support: vec!["x86_64".into()],
            graphics_backends: vec!["unknown".into()],
            detected_at: Utc::now().to_rfc3339(),
            source: "app_bundle".into(),
            confidence: "medium".into(),
            notes: vec!["App bundle detected; bundled wine binary not found at common path.".into()],
        });
    }

    // ---- Game Porting Toolkit ----
    for p in [
        "/usr/local/bin/gameportingtoolkit",
        "/opt/homebrew/bin/gameportingtoolkit",
        "/Applications/Game Porting Toolkit.app",
    ] {
        checked.push(p.into());
        if Path::new(p).exists() {
            runtimes.push(RuntimeInstallation {
                id: Uuid::new_v4().to_string(),
                kind: "gptk".into(),
                name: "Apple Game Porting Toolkit".into(),
                path: p.into(),
                version: None,
                arch_support: vec!["x86_64".into()],
                graphics_backends: vec!["d3dmetal".into()],
                detected_at: Utc::now().to_rfc3339(),
                source: "known_path".into(),
                confidence: "medium".into(),
                notes: vec!["GPTK detected by path; capabilities require manual verification.".into()],
            });
        }
    }

    // ---- Whisky ----
    checked.push("/Applications/Whisky.app".into());
    if Path::new("/Applications/Whisky.app").exists() {
        runtimes.push(RuntimeInstallation {
            id: Uuid::new_v4().to_string(),
            kind: "whisky".into(),
            name: "Whisky.app".into(),
            path: "/Applications/Whisky.app".into(),
            version: None,
            arch_support: vec!["x86_64".into()],
            graphics_backends: vec!["d3dmetal_maybe".into()],
            detected_at: Utc::now().to_rfc3339(),
            source: "app_bundle".into(),
            confidence: "medium".into(),
            notes: vec!["Whisky app detected; NOVA does not control Whisky.".into()],
        });
    }

    // ---- Dedupe by path ----
    let mut seen = HashSet::new();
    runtimes.retain(|r| seen.insert(r.path.clone()));

    RuntimeDiscoveryReport {
        scanned_at: Utc::now().to_rfc3339(),
        runtimes,
        checked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_returns_report() {
        let r = discover();
        assert!(!r.scanned_at.is_empty());
        assert!(r.checked.iter().any(|c| c.contains("wine")));
    }

    #[test]
    fn probe_backend_wined3d_available() {
        let p = std::env::temp_dir().join("fake_wine.exe");
        std::fs::write(&p, b"fake").unwrap();
        let probe = probe_backend(&p, "wined3d");
        assert!(probe.available);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn probe_backend_dxmt_unavailable() {
        let p = std::env::temp_dir().join("fake_wine2.exe");
        std::fs::write(&p, b"fake").unwrap();
        let probe = probe_backend(&p, "dxmt");
        assert!(!probe.available);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn probe_backends_returns_all_combinations() {
        let p = std::env::temp_dir().join("fake_wine3.exe");
        std::fs::write(&p, b"fake").unwrap();
        let rt = RuntimeInstallation {
            id: "x".into(), kind: "wine".into(), name: "test".into(), path: p.to_string_lossy().to_string(),
            version: None, arch_support: vec!["x86_64".into()], graphics_backends: vec!["wined3d".into()],
            detected_at: "now".into(), source: "test".into(), confidence: "high".into(), notes: vec![],
        };
        let probes = probe_backends(&[rt]);
        assert_eq!(probes.len(), KNOWN_BACKENDS.len());
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn dedupe_by_path() {
        let mut rt1 = RuntimeInstallation {
            id: "a".into(), kind: "wine".into(), name: "wine".into(), path: "/same/path".into(),
            version: None, arch_support: vec![], graphics_backends: vec![],
            detected_at: "".into(), source: "".into(), confidence: "".into(), notes: vec![],
        };
        let mut rt2 = RuntimeInstallation {
            id: "b".into(), kind: "wine".into(), name: "wine2".into(), path: "/same/path".into(),
            version: None, arch_support: vec![], graphics_backends: vec![],
            detected_at: "".into(), source: "".into(), confidence: "".into(), notes: vec![],
        };
        let mut v = vec![rt1.clone(), rt2.clone()];
        let mut seen = HashSet::new();
        v.retain(|r| seen.insert(r.path.clone()));
        assert_eq!(v.len(), 1);
        drop(rt1);
        drop(rt2);
    }
}
