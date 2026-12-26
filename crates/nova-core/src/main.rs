use chrono::Utc;
use nova_compatibility::generate as generate_report;
use nova_game_intelligence::scan_folder;
use nova_hardware::collect as collect_hardware;
use nova_ipc::{parse_request, Response, PROTOCOL_VERSION};
use nova_runtime::{discover as discover_runtimes, probe_backends};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use uuid::Uuid;

struct AppState {
    db: Connection,
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .target(env_logger::Target::Stderr)
        .init();

    let db_path = default_db_path();
    if let Some(parent) = db_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    let db = match Connection::open(&db_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("nova-core: failed to open db {}: {e}", db_path.display());
            std::process::exit(1);
        }
    };
    if let Err(e) = init_db(&db) {
        eprintln!("nova-core: failed to init db: {e}");
        std::process::exit(1);
    }

    log::info!("nova-core started, db={}", db_path.display());
    let mut state = AppState { db };

    let stdin = io::stdin();
    let mut stdout = io::stdout();
    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                log::error!("stdin read error: {e}");
                break;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() { continue; }

        let req = match parse_request(trimmed) {
            Ok(r) => r,
            Err(err) => {
                let res = Response::err("", err.code, err.message, err.details);
                let _ = writeln!(stdout, "{}", serde_json::to_string(&res).unwrap());
                let _ = stdout.flush();
                continue;
            }
        };

        let res = handle_request(&mut state, &req);
        let _ = writeln!(stdout, "{}", serde_json::to_string(&res).unwrap());
        let _ = stdout.flush();
    }
}

fn default_db_path() -> PathBuf {
    if let Ok(p) = std::env::var("NOVA_DB_PATH") {
        return PathBuf::from(p);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home)
        .join("Library")
        .join("Application Support")
        .join("NovaPlay")
        .join("nova-play.db")
}

fn init_db(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS hardware_snapshots (id TEXT PRIMARY KEY, captured_at TEXT NOT NULL, payload_json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS games (id TEXT PRIMARY KEY, fingerprint_sha256 TEXT, path TEXT NOT NULL, display_name TEXT NOT NULL, size_bytes INTEGER NOT NULL, source_root TEXT NOT NULL, last_seen_at TEXT NOT NULL, payload_json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS game_dna (id TEXT PRIMARY KEY, game_id TEXT NOT NULL, analyzed_at TEXT NOT NULL, confidence_overall TEXT NOT NULL, payload_json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS runtimes (id TEXT PRIMARY KEY, kind TEXT NOT NULL, name TEXT NOT NULL, path TEXT NOT NULL, version TEXT, detected_at TEXT NOT NULL, payload_json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS reports (id TEXT PRIMARY KEY, game_id TEXT, game_dna_id TEXT, hardware_snapshot_id TEXT, status TEXT NOT NULL, confidence TEXT NOT NULL, created_at TEXT NOT NULL, payload_json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS audit_log (id TEXT PRIMARY KEY, created_at TEXT NOT NULL, actor TEXT NOT NULL, action TEXT NOT NULL, target TEXT, details_json TEXT);
         INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES (1, datetime('now'));
        ",
    )?;
    Ok(())
}

fn audit(db: &Connection, action: &str, target: Option<&str>, details: Value) {
    let _ = db.execute(
        "INSERT INTO audit_log (id, created_at, actor, action, target, details_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![Uuid::new_v4().to_string(), Utc::now().to_rfc3339(), "nova-core", action, target, details.to_string()],
    );
}

fn handle_request(state: &mut AppState, req: &nova_ipc::Request) -> Response {
    let id = req.id.clone();
    let result = match req.method.as_str() {
        "core.ping" => Ok(json!({"pong": true, "version": PROTOCOL_VERSION})),
        "core.getInfo" => Ok(json!({
            "name": "nova-core",
            "version": env!("CARGO_PKG_VERSION"),
            "protocol": PROTOCOL_VERSION,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
        })),
        "hardware.getProfile" => handle_hardware(&state.db),
        "runtimes.discover" => handle_runtimes(&state.db),
        "runtimes.probe_backends" => handle_probe_backends(&state.db),
        "games.scanFolder" => handle_scan(&state.db, &req.params),
        "diagnostics.generate" => handle_diagnostics(&state.db, &req.params),
        "reports.list" => handle_reports_list(&state.db),
        "reports.get" => handle_reports_get(&state.db, &req.params),
        _ => Err(("UNKNOWN_METHOD".to_string(), format!("Unknown method: {}", req.method), None)),
    };

    match result {
        Ok(v) => Response::ok(id, v),
        Err((code, msg, details)) => Response::err(id, code, msg, details),
    }
}

fn handle_hardware(db: &Connection) -> Result<Value, (String, String, Option<Value>)> {
    let profile = collect_hardware();
    let payload = serde_json::to_string(&profile).map_err(|e| ("SERIALIZE_ERROR".into(), e.to_string(), None))?;
    db.execute(
        "INSERT INTO hardware_snapshots (id, captured_at, payload_json) VALUES (?1, ?2, ?3)",
        params![profile.id, profile.captured_at, payload],
    ).map_err(|e| ("DB_ERROR".into(), e.to_string(), None))?;
    audit(db, "hardware.getProfile", None, json!({"snapshot_id": profile.id}));
    serde_json::to_value(profile).map_err(|e| ("SERIALIZE_ERROR".into(), e.to_string(), None))
}

fn handle_runtimes(db: &Connection) -> Result<Value, (String, String, Option<Value>)> {
    let report = discover_runtimes();
    // Replace runtime snapshot set (simple MVP approach)
    db.execute("DELETE FROM runtimes", []).map_err(|e| ("DB_ERROR".into(), e.to_string(), None))?;
    for r in &report.runtimes {
        let payload = serde_json::to_string(r).unwrap_or_else(|_| "{}".into());
        let _ = db.execute(
            "INSERT INTO runtimes (id, kind, name, path, version, detected_at, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![r.id, r.kind, r.name, r.path, r.version, r.detected_at, payload],
        );
    }
    audit(db, "runtimes.discover", None, json!({"count": report.runtimes.len()}));
    serde_json::to_value(report).map_err(|e| ("SERIALIZE_ERROR".into(), e.to_string(), None))
}

fn handle_probe_backends(db: &Connection) -> Result<Value, (String, String, Option<Value>)> {
    let runtimes = latest_runtimes(db).unwrap_or_else(|| discover_runtimes().runtimes);
    let probes = probe_backends(&runtimes);
    let probes_value: Vec<Value> = probes.into_iter().map(|p| serde_json::to_value(p).unwrap_or(json!({}))).collect();
    audit(db, "runtimes.probe_backends", None, json!({"count": probes_value.len()}));
    Ok(json!({"probes": probes_value}))
}

fn handle_scan(db: &Connection, params_val: &Value) -> Result<Value, (String, String, Option<Value>)> {
    let path = params_val.get("path").and_then(|v| v.as_str()).ok_or_else(|| ("INVALID_PARAMS".into(), "Missing 'path'".into(), None))?;
    let result = scan_folder(path).map_err(|e| ("SCAN_FAILED".into(), e, None))?;

    for g in &result.games {
        let game_payload = serde_json::to_string(g).unwrap_or_else(|_| "{}".into());
        let _ = db.execute(
            "INSERT OR REPLACE INTO games (id, fingerprint_sha256, path, display_name, size_bytes, source_root, last_seen_at, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![g.id, g.fingerprint_sha256, g.path, g.display_name, g.size_bytes as i64, g.source_root, g.last_seen_at, game_payload],
        );
        if let Some(dna) = &g.dna {
            let dna_payload = serde_json::to_string(dna).unwrap_or_else(|_| "{}".into());
            let _ = db.execute(
                "INSERT OR REPLACE INTO game_dna (id, game_id, analyzed_at, confidence_overall, payload_json) VALUES (?1,?2,?3,?4,?5)",
                params![dna.id, g.id, dna.analyzed_at, dna.confidence_overall, dna_payload],
            );
        }
    }
    audit(db, "games.scanFolder", Some(path), json!({"games_found": result.games_found, "scanned_files": result.scanned_files}));
    serde_json::to_value(result).map_err(|e| ("SERIALIZE_ERROR".into(), e.to_string(), None))
}

fn handle_diagnostics(db: &Connection, params_val: &Value) -> Result<Value, (String, String, Option<Value>)> {
    // Accept either a game_dna payload directly or a game_id to look up the latest DNA.
    let (game_name, game_path, dna): (String, String, nova_game_dna::GameDna) = if let Some(dna_val) = params_val.get("game_dna") {
        let dna: nova_game_dna::GameDna = serde_json::from_value(dna_val.clone()).map_err(|e| ("INVALID_PARAMS".into(), format!("invalid game_dna: {e}"), None))?;
        let name = params_val.get("game_name").and_then(|v| v.as_str()).unwrap_or(&dna.executable.file_name).to_string();
        let path = params_val.get("game_path").and_then(|v| v.as_str()).unwrap_or(&dna.executable.path).to_string();
        (name, path, dna)
    } else if let Some(game_id) = params_val.get("game_id").and_then(|v| v.as_str()) {
        let mut stmt = db.prepare("SELECT g.display_name, g.path, d.payload_json FROM games g JOIN game_dna d ON d.game_id = g.id WHERE g.id = ?1 ORDER BY d.analyzed_at DESC LIMIT 1")
            .map_err(|e| ("DB_ERROR".into(), e.to_string(), None))?;
        let row = stmt.query_row(params![game_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?))
        }).map_err(|_| ("NOT_FOUND".into(), "Game or DNA not found for game_id".into(), None))?;
        let dna: nova_game_dna::GameDna = serde_json::from_str(&row.2).map_err(|e| ("DB_ERROR".into(), format!("corrupt dna json: {e}"), None))?;
        (row.0, row.1, dna)
    } else {
        return Err(("INVALID_PARAMS".into(), "Provide 'game_dna' or 'game_id'".into(), None));
    };

    // Use latest hardware snapshot, or collect fresh.
    let hw = latest_hardware(db).unwrap_or_else(|| {
        let p = collect_hardware();
        let payload = serde_json::to_string(&p).unwrap_or_else(|_| "{}".into());
        let _ = db.execute("INSERT INTO hardware_snapshots (id, captured_at, payload_json) VALUES (?1,?2,?3)", params![p.id, p.captured_at, payload]);
        p
    });

    // Use latest runtime discovery, or run fresh.
    let runtimes = latest_runtimes(db).unwrap_or_else(|| discover_runtimes().runtimes);

    let report = generate_report(&game_name, &game_path, &dna, &hw, &runtimes);
    let payload = serde_json::to_string(&report).unwrap_or_else(|_| "{}".into());
    db.execute(
        "INSERT INTO reports (id, game_id, game_dna_id, hardware_snapshot_id, status, confidence, created_at, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![report.id, params_val.get("game_id").and_then(|v| v.as_str()), report.game_dna_id, report.hardware_snapshot_id, report.status, report.confidence, report.created_at, payload],
    ).map_err(|e| ("DB_ERROR".into(), e.to_string(), None))?;
    audit(db, "diagnostics.generate", Some(&game_path), json!({"report_id": report.id, "status": report.status}));

    serde_json::to_value(report).map_err(|e| ("SERIALIZE_ERROR".into(), e.to_string(), None))
}

fn latest_hardware(db: &Connection) -> Option<nova_hardware::HardwareProfile> {
    let mut stmt = db.prepare("SELECT payload_json FROM hardware_snapshots ORDER BY captured_at DESC LIMIT 1").ok()?;
    let payload: String = stmt.query_row([], |r| r.get(0)).ok()?;
    serde_json::from_str(&payload).ok()
}

fn latest_runtimes(db: &Connection) -> Option<Vec<nova_runtime::RuntimeInstallation>> {
    let mut stmt = db.prepare("SELECT payload_json FROM runtimes").ok()?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0)).ok()?;
    let mut out = Vec::new();
    for row in rows.flatten() {
        if let Ok(rt) = serde_json::from_str(&row) { out.push(rt); }
    }
    if out.is_empty() { None } else { Some(out) }
}

fn handle_reports_list(db: &Connection) -> Result<Value, (String, String, Option<Value>)> {
    let mut stmt = db.prepare("SELECT payload_json FROM reports ORDER BY created_at DESC LIMIT 100")
        .map_err(|e| ("DB_ERROR".into(), e.to_string(), None))?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(|e| ("DB_ERROR".into(), e.to_string(), None))?;
    let mut out = Vec::new();
    for row in rows.flatten() {
        if let Ok(v) = serde_json::from_str::<Value>(&row) { out.push(v); }
    }
    Ok(json!({"reports": out}))
}

fn handle_reports_get(db: &Connection, params_val: &Value) -> Result<Value, (String, String, Option<Value>)> {
    let id = params_val.get("id").and_then(|v| v.as_str()).ok_or_else(|| ("INVALID_PARAMS".into(), "Missing 'id'".into(), None))?;
    let mut stmt = db.prepare("SELECT payload_json FROM reports WHERE id = ?1 LIMIT 1")
        .map_err(|e| ("DB_ERROR".into(), e.to_string(), None))?;
    let payload: String = stmt.query_row(params![id], |r| r.get(0)).map_err(|_| ("NOT_FOUND".into(), "Report not found".into(), None))?;
    let v: Value = serde_json::from_str(&payload).map_err(|e| ("DB_ERROR".into(), format!("corrupt report json: {e}"), None))?;
    Ok(v)
}
