use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SecurityError {
    #[error("path is empty")]
    EmptyPath,
    #[error("path does not exist: {0}")]
    NotFound(String),
    #[error("path is not a directory: {0}")]
    NotDirectory(String),
    #[error("path is not a file: {0}")]
    NotFile(String),
    #[error("path is not allowed: {0}")]
    NotAllowed(String),
}

/// Canonicalize and validate a user-selected scan root.
/// The root must exist and be a directory. We return the canonical path so
/// downstream code never operates on ambiguous relative paths.
pub fn validate_scan_root(path: &str) -> Result<PathBuf, SecurityError> {
    if path.trim().is_empty() {
        return Err(SecurityError::EmptyPath);
    }
    let p = PathBuf::from(path);
    let canonical = p.canonicalize().map_err(|_| SecurityError::NotFound(path.to_string()))?;
    if !canonical.is_dir() {
        return Err(SecurityError::NotDirectory(canonical.display().to_string()));
    }
    Ok(canonical)
}

/// Ensure a discovered file path is inside the approved root.
pub fn ensure_within_root(root: &Path, candidate: &Path) -> Result<PathBuf, SecurityError> {
    let canonical = candidate
        .canonicalize()
        .map_err(|_| SecurityError::NotFound(candidate.display().to_string()))?;
    if !canonical.starts_with(root) {
        return Err(SecurityError::NotAllowed(canonical.display().to_string()));
    }
    if !canonical.is_file() {
        return Err(SecurityError::NotFile(canonical.display().to_string()));
    }
    Ok(canonical)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn rejects_empty() {
        assert!(validate_scan_root("").is_err());
    }

    #[test]
    fn accepts_existing_dir() {
        let dir = std::env::temp_dir();
        let ok = validate_scan_root(dir.to_str().unwrap()).unwrap();
        assert!(ok.is_dir());
    }

    #[test]
    fn ensures_file_within_root() {
        let root = std::env::temp_dir().join("nova_sec_test");
        let _ = fs::create_dir_all(&root);
        let file = root.join("a.txt");
        fs::write(&file, "hi").unwrap();
        let root_c = root.canonicalize().unwrap();
        let ok = ensure_within_root(&root_c, &file).unwrap();
        assert_eq!(ok, file.canonicalize().unwrap());
        let _ = fs::remove_file(&file);
        let _ = fs::remove_dir_all(&root);
    }
}
