use chrono::Utc;
use serde::{Deserialize, Serialize};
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

fn cmd_version(cmd: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).output().ok()?;
    if !out.status.success() {
        // some tools print version to stderr
        let s = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if !s.is_empty() { return Some(s.lines().next().unwrap_or(&s).to_string()); }
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() { return None; }
    Some(s.lines().next().unwrap_or(&s).to_string())
}

fn push_if_exists(out: &mut Vec<RuntimeInstallation>, checked: &mut Vec<String>, path: &str, kind: &str, name: &str, source: &str, version_args: &[&str], arch: Vec<&str>, backends: Vec<&str>, notes: Vec<&str>) {
    checked.push(path.to_string());
    let p = PathBuf::from(path);
    if !p.exists() { return; }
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
    if !out.status.success() { return None; }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

pub fn discover() -> RuntimeDiscoveryReport {
    let mut runtimes = Vec::new();
    let mut checked = Vec::new();

    // PATH-based wine
    for bin in ["wine64", "wine"] {
        checked.push(format!("PATH:{bin}"));
        if let Some(p) = which(bin) {
            let version = cmd_version(Path::new(&p), &["--version"]);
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

    // Common Homebrew locations
    for (path, name) in [
        ("/opt/homebrew/bin/wine64", "Wine (Homebrew arm64)"),
        ("/usr/local/bin/wine64", "Wine (Homebrew x86_64)"),
        ("/opt/homebrew/bin/wine", "Wine (Homebrew arm64)"),
    ] {
        push_if_exists(&mut runtimes, &mut checked, path, "wine", name, "homebrew_path", &["--version"], vec!["x86_64"], vec!["wined3d"], vec!["Detected by known path."]);
    }

    // CrossOver
    let crossover_paths = [
        "/Applications/CrossOver.app/Contents/SharedSupport/CrossOver/bin/wine64",
        "/Applications/CrossOver.app/Contents/SharedSupport/CrossOver/bin/wine",
    ];
    for p in crossover_paths {
        push_if_exists(&mut runtimes, &mut checked, p, "crossover", "CrossOver (bundled Wine)", "app_bundle", &["--version"], vec!["x86_64"], vec!["wined3d", "d3dmetal_maybe"], vec!["CrossOver components are proprietary; NOVA only detects presence.".into()]);
    }
    // CrossOver app presence
    checked.push("/Applications/CrossOver.app".into());
    if Path::new("/Applications/CrossOver.app").exists() && !runtimes.iter().any(|r| r.kind == "crossover") {
        runtimes.push(RuntimeInstallation {
            id: Uuid::new_v4().to_string(), kind: "crossover".into(), name: "CrossOver.app".into(),
            path: "/Applications/CrossOver.app".into(), version: None, arch_support: vec!["x86_64".into()],
            graphics_backends: vec!["unknown".into()], detected_at: Utc::now().to_rfc3339(), source: "app_bundle".into(), confidence: "medium".into(),
            notes: vec!["App bundle detected; bundled wine binary not found at common path.".into()],
        });
    }

    // Game Porting Toolkit (common locations)
    for p in [
        "/usr/local/bin/gameportingtoolkit",
        "/opt/homebrew/bin/gameportingtoolkit",
        "/Applications/Game Porting Toolkit.app",
    ] {
        checked.push(p.into());
        if Path::new(p).exists() {
            runtimes.push(RuntimeInstallation {
                id: Uuid::new_v4().to_string(), kind: "gptk".into(), name: "Apple Game Porting Toolkit".into(),
                path: p.into(), version: None, arch_support: vec!["x86_64".into()], graphics_backends: vec!["d3dmetal".into()],
                detected_at: Utc::now().to_rfc3339(), source: "known_path".into(), confidence: "medium".into(),
                notes: vec!["GPTK detected by path; capabilities require manual verification.".into()],
            });
        }
    }

    // Whisky
    checked.push("/Applications/Whisky.app".into());
    if Path::new("/Applications/Whisky.app").exists() {
        runtimes.push(RuntimeInstallation {
            id: Uuid::new_v4().to_string(), kind: "whisky".into(), name: "Whisky.app".into(),
            path: "/Applications/Whisky.app".into(), version: None, arch_support: vec!["x86_64".into()],
            graphics_backends: vec!["d3dmetal_maybe".into()], detected_at: Utc::now().to_rfc3339(), source: "app_bundle".into(), confidence: "medium".into(),
            notes: vec!["Whisky app detected; NOVA does not control Whisky.".into()],
        });
    }

    // dedupe by path
    let mut seen = std::collections::HashSet::new();
    runtimes.retain(|r| seen.insert(r.path.clone()));

    RuntimeDiscoveryReport { scanned_at: Utc::now().to_rfc3339(), runtimes, checked }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_returns_report() {
        let r = discover();
        assert!(!r.scanned_at.is_empty());
        // checked should contain known probes
        assert!(r.checked.iter().any(|c| c.contains("wine")));
    }
}
