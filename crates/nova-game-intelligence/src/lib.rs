use chrono::Utc;
use nova_game_dna::{analyze, GameDna};
use nova_security::validate_scan_root;
use serde::{Deserialize, Serialize};

use uuid::Uuid;
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScannedGame {
    pub id: String,
    pub display_name: String,
    pub path: String,
    pub size_bytes: u64,
    pub fingerprint_sha256: String,
    pub source_root: String,
    pub last_seen_at: String,
    pub dna: Option<GameDna>,
    pub scan_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanResult {
    pub root: String,
    pub scanned_files: usize,
    pub games_found: usize,
    pub games: Vec<ScannedGame>,
    pub warnings: Vec<String>,
}

const MAX_FILES: usize = 5000;
const MAX_DEPTH: usize = 6;
const MAX_GAMES: usize = 200;

pub fn scan_folder(root: &str) -> Result<ScanResult, String> {
    let root_path = validate_scan_root(root).map_err(|e| e.to_string())?;
    let mut games = Vec::new();
    let mut scanned_files: usize = 0;
    let mut warnings: Vec<String> = Vec::new();

    for entry in WalkDir::new(&root_path).max_depth(MAX_DEPTH).follow_links(false).into_iter().filter_map(|e| e.ok()) {
        if !entry.file_type().is_file() { continue; }
        scanned_files += 1;
        if scanned_files > MAX_FILES {
            warnings.push(format!("Scan limit reached ({MAX_FILES} files). Results may be partial."));
            break;
        }
        let path = entry.path();
        let is_exe = path.extension().and_then(|s| s.to_str()).map(|s| s.eq_ignore_ascii_case("exe")).unwrap_or(false);
        if !is_exe { continue; }

        if games.len() >= MAX_GAMES {
            warnings.push(format!("Game limit reached ({MAX_GAMES}). Results may be partial."));
            break;
        }

        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(e) => {
                warnings.push(format!("Could not read metadata for {}: {e}", path.display()));
                continue;
            }
        };

        let dna = match analyze(path) {
            Ok(d) => Some(d),
            Err(e) => {
                warnings.push(format!("DNA analysis failed for {}: {e}", path.display()));
                None
            }
        };

        let fingerprint = dna.as_ref().map(|d| d.executable.sha256.clone()).unwrap_or_default();
        let display_name = path.file_name().and_then(|s| s.to_str()).unwrap_or("unknown.exe").to_string();

        games.push(ScannedGame {
            id: Uuid::new_v4().to_string(),
            display_name,
            path: path.display().to_string(),
            size_bytes: meta.len(),
            fingerprint_sha256: fingerprint,
            source_root: root_path.display().to_string(),
            last_seen_at: Utc::now().to_rfc3339(),
            scan_error: None,
            dna,
        });
    }

    Ok(ScanResult {
        root: root_path.display().to_string(),
        scanned_files,
        games_found: games.len(),
        games,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn scans_empty_dir() {
        let dir = std::env::temp_dir().join("nova_scan_empty");
        let _ = fs::create_dir_all(&dir);
        let res = scan_folder(dir.to_str().unwrap()).unwrap();
        assert_eq!(res.games_found, 0);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn finds_fake_exe() {
        let dir = std::env::temp_dir().join("nova_scan_fake");
        let _ = fs::create_dir_all(&dir);
        fs::write(dir.join("game.exe"), b"MZ-not-real").unwrap();
        fs::write(dir.join("readme.txt"), b"hi").unwrap();
        let res = scan_folder(dir.to_str().unwrap()).unwrap();
        assert_eq!(res.games_found, 1);
        assert_eq!(res.games[0].display_name, "game.exe");
        assert!(res.games[0].dna.is_some());
        let _ = fs::remove_dir_all(dir);
    }
}
