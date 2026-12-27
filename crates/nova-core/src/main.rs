use chrono::Utc;
use nova_adaptive::{
    AdaptiveError, OptimizationProposal, OptimizationRecord, PerformanceAutopilot,
};
use nova_ai::{
    EvidenceItem, ExplanationRequest, ProviderError, ProviderRegistry, LOCAL_PROVIDER_ID,
};
use nova_autolab::{
    Experiment, ExperimentConfiguration, ExperimentEngine, ExperimentStatus,
};
use nova_compatibility::generate as generate_report;
use nova_failure_intelligence::{
    classify as classify_failure, rule_catalog as failure_rule_catalog, FailureInput,
};
use nova_game_intelligence::scan_folder;
use nova_hardware::collect as collect_hardware;
use nova_ipc::{parse_request, Response, PROTOCOL_VERSION};
use nova_performance::BenchmarkResult;
use nova_runtime::{discover as discover_runtimes, probe_backends};
use nova_shader_intelligence::{
    catalog as shader_issue_catalog, diagnose as diagnose_shader_issues, ShaderDiagnosisInput,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use uuid::Uuid;

type HandlerError = (String, String, Option<Value>);
type HandlerResult = Result<Value, HandlerError>;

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
        if trimmed.is_empty() {
            continue;
        }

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
         CREATE TABLE IF NOT EXISTS experiments (id TEXT PRIMARY KEY, name TEXT NOT NULL, description TEXT, status TEXT NOT NULL, game_id TEXT, hardware_snapshot_id TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, completed_at TEXT, payload_json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS experiment_configurations (id TEXT PRIMARY KEY, experiment_id TEXT NOT NULL, name TEXT NOT NULL, runtime_id TEXT, graphics_backend TEXT, environment_variables TEXT, launch_arguments TEXT, resolution_width INTEGER, resolution_height INTEGER, quality_preset TEXT, notes TEXT, payload_json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS benchmark_results (id TEXT PRIMARY KEY, experiment_id TEXT, game_id TEXT, hardware_snapshot_id TEXT, runtime_id TEXT, graphics_backend TEXT, configuration TEXT, duration_seconds INTEGER, fps_average REAL, fps_1pct_lows REAL, fps_0p1pct_lows REAL, frame_time_avg_ms REAL, frame_time_p99_ms REAL, max_memory_bytes INTEGER, avg_cpu_percent REAL, crashes INTEGER, stutters_detected INTEGER, completed INTEGER, methodology TEXT, created_at TEXT, source TEXT, confidence TEXT, payload_json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS ab_comparisons (id TEXT PRIMARY KEY, experiment_id TEXT, config_a_id TEXT, config_b_id TEXT, result_a_id TEXT, result_b_id TEXT, fps_delta_percent REAL, frame_time_delta_percent REAL, memory_delta_percent REAL, winner TEXT, confidence TEXT, created_at TEXT, payload_json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS optimization_records (id TEXT PRIMARY KEY, proposal_id TEXT, status TEXT, baseline_result_id TEXT, post_change_result_id TEXT, improvement_delta_percent REAL, applied_at TEXT, reverted_at TEXT, notes TEXT, payload_json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS optimization_proposals (id TEXT PRIMARY KEY, created_at TEXT NOT NULL, payload_json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS failure_classifications (id TEXT PRIMARY KEY, created_at TEXT NOT NULL, primary_category TEXT NOT NULL, confidence TEXT NOT NULL, game_id TEXT, report_id TEXT, payload_json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS shader_diagnoses (id TEXT PRIMARY KEY, created_at TEXT NOT NULL, engine TEXT, graphics_api TEXT, backend TEXT, match_count INTEGER NOT NULL, payload_json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS explanations (id TEXT PRIMARY KEY, created_at TEXT NOT NULL, provider_id TEXT NOT NULL, subject TEXT, payload_json TEXT NOT NULL);
         INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES (2, datetime('now'));
         INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES (3, datetime('now'));
        ",
    )?;
    Ok(())
}

fn audit(db: &Connection, action: &str, target: Option<&str>, details: Value) {
    let _ = db.execute(
        "INSERT INTO audit_log (id, created_at, actor, action, target, details_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            Uuid::new_v4().to_string(),
            Utc::now().to_rfc3339(),
            "nova-core",
            action,
            target,
            details.to_string()
        ],
    );
}

fn invalid_params(msg: impl Into<String>) -> HandlerError {
    ("INVALID_PARAMS".to_string(), msg.into(), None)
}

fn db_error(e: impl ToString) -> HandlerError {
    ("DB_ERROR".to_string(), e.to_string(), None)
}

fn adaptive_error(e: AdaptiveError) -> HandlerError {
    match e {
        AdaptiveError::NotApplicable(msg) => ("NOT_APPLICABLE".into(), msg, None),
        AdaptiveError::RollbackFailed(msg) => ("ROLLBACK_FAILED".into(), msg, None),
        AdaptiveError::NoBaseline => (
            "NO_BASELINE".into(),
            "No baseline available".into(),
            None,
        ),
        AdaptiveError::InvalidState(msg) => ("INVALID_STATE".into(), msg, None),
    }
}

fn handle_request(state: &mut AppState, req: &nova_ipc::Request) -> Response {
    let id = req.id.clone();
    let result = match req.method.as_str() {
        "core.ping" => Ok(json!({ "pong": true, "version": PROTOCOL_VERSION })),
        "core.getInfo" => Ok(json!({
            "name": "nova-core",
            "version": env!("CARGO_PKG_VERSION"),
            "protocol": PROTOCOL_VERSION,
            "os": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
        })),
        "hardware.getProfile" => handle_hardware(&mut state.db),
        "runtimes.discover" => handle_runtimes(&mut state.db),
        "runtimes.probe_backends" => handle_probe_backends(&mut state.db),
        "games.scanFolder" => handle_scan(&mut state.db, &req.params),
        "diagnostics.generate" => handle_diagnostics(&mut state.db, &req.params),
        "reports.list" => handle_reports_list(&state.db),
        "reports.get" => handle_reports_get(&state.db, &req.params),
        // AutoLab
        "autolab.create_experiment" => handle_autolab_create_experiment(&mut state.db, &req.params),
        "autolab.add_configuration" => {
            handle_autolab_add_configuration(&mut state.db, &req.params)
        }
        "autolab.start_experiment" => handle_autolab_start_experiment(&mut state.db, &req.params),
        "autolab.add_result" => handle_autolab_add_result(&mut state.db, &req.params),
        "autolab.complete_experiment" => {
            handle_autolab_complete_experiment(&mut state.db, &req.params)
        }
        "autolab.list_experiments" => handle_autolab_list_experiments(&state.db),
        "autolab.get_experiment" => handle_autolab_get_experiment(&state.db, &req.params),
        "autolab.compare_ab" => handle_autolab_compare_ab(&mut state.db, &req.params),
        // Performance Autopilot
        "adaptive.analyze_and_propose" => {
            handle_adaptive_analyze_and_propose(&mut state.db, &req.params)
        }
        "adaptive.apply_proposal" => handle_adaptive_apply_proposal(&mut state.db, &req.params),
        "adaptive.validate_optimization" => {
            handle_adaptive_validate_optimization(&mut state.db, &req.params)
        }
        "adaptive.revert_optimization" => {
            handle_adaptive_revert_optimization(&mut state.db, &req.params)
        }
        "adaptive.get_records" => handle_adaptive_get_records(&state.db),
        "adaptive.pending_proposals" => handle_adaptive_pending_proposals(&state.db),
        // Intelligence Layer (Phase 6)
        "intelligence.providers" => handle_intelligence_providers(),
        "intelligence.failure_rules" => handle_intelligence_failure_rules(),
        "intelligence.shader_catalog" => handle_intelligence_shader_catalog(),
        "intelligence.classify_failure" => {
            handle_intelligence_classify_failure(&mut state.db, &req.params)
        }
        "intelligence.list_failures" => handle_intelligence_list_failures(&state.db),
        "intelligence.diagnose_shader" => {
            handle_intelligence_diagnose_shader(&mut state.db, &req.params)
        }
        "intelligence.list_shader_diagnoses" => {
            handle_intelligence_list_shader_diagnoses(&state.db)
        }
        "intelligence.explain" => handle_intelligence_explain(&mut state.db, &req.params),
        "intelligence.list_explanations" => handle_intelligence_list_explanations(&state.db),
        _ => Err((
            "UNKNOWN_METHOD".to_string(),
            format!("Unknown method: {}", req.method),
            None,
        )),
    };

    match result {
        Ok(v) => Response::ok(id, v),
        Err((code, msg, details)) => Response::err(id, code, msg, details),
    }
}

fn handle_hardware(db: &mut Connection) -> HandlerResult {
    let profile = collect_hardware();
    let payload = serde_json::to_string(&profile)
        .map_err(|e| ("SERIALIZE_ERROR".into(), e.to_string(), None))?;
    db.execute(
        "INSERT INTO hardware_snapshots (id, captured_at, payload_json) VALUES (?1, ?2, ?3)",
        params![profile.id, profile.captured_at, payload],
    )
    .map_err(|e| ("DB_ERROR".into(), e.to_string(), None))?;
    audit(
        db,
        "hardware.getProfile",
        None,
        json!({ "snapshot_id": profile.id }),
    );
    serde_json::to_value(profile).map_err(|e| ("SERIALIZE_ERROR".into(), e.to_string(), None))
}

fn handle_runtimes(db: &mut Connection) -> HandlerResult {
    let report = discover_runtimes();
    db.execute("DELETE FROM runtimes", [])
        .map_err(|e| ("DB_ERROR".into(), e.to_string(), None))?;
    for r in &report.runtimes {
        let payload = serde_json::to_string(r).unwrap_or_else(|_| "{}".into());
        let _ = db.execute(
            "INSERT INTO runtimes (id, kind, name, path, version, detected_at, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![r.id, r.kind, r.name, r.path, r.version, r.detected_at, payload],
        );
    }
    audit(
        db,
        "runtimes.discover",
        None,
        json!({ "count": report.runtimes.len() }),
    );
    serde_json::to_value(report).map_err(|e| ("SERIALIZE_ERROR".into(), e.to_string(), None))
}

fn handle_probe_backends(db: &mut Connection) -> HandlerResult {
    let runtimes = latest_runtimes(db).unwrap_or_else(|| discover_runtimes().runtimes);
    let probes = probe_backends(&runtimes);
    let probes_value: Vec<Value> = probes
        .into_iter()
        .map(|p| serde_json::to_value(p).unwrap_or(json!({})))
        .collect();
    audit(
        db,
        "runtimes.probe_backends",
        None,
        json!({ "count": probes_value.len() }),
    );
    Ok(json!({ "probes": probes_value }))
}

fn handle_scan(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let path = params_val
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ("INVALID_PARAMS".into(), "Missing 'path'".into(), None))?;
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
    audit(
        db,
        "games.scanFolder",
        Some(path),
        json!({ "games_found": result.games_found, "scanned_files": result.scanned_files }),
    );
    serde_json::to_value(result).map_err(|e| ("SERIALIZE_ERROR".into(), e.to_string(), None))
}

fn handle_diagnostics(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let (game_name, game_path, dna): (String, String, nova_game_dna::GameDna) =
        if let Some(dna_val) = params_val.get("game_dna") {
            let dna: nova_game_dna::GameDna = serde_json::from_value(dna_val.clone())
                .map_err(|e| ("INVALID_PARAMS".into(), format!("invalid game_dna: {e}"), None))?;
            let name = params_val
                .get("game_name")
                .and_then(|v| v.as_str())
                .unwrap_or(&dna.executable.file_name)
                .to_string();
            let path = params_val
                .get("game_path")
                .and_then(|v| v.as_str())
                .unwrap_or(&dna.executable.path)
                .to_string();
            (name, path, dna)
        } else if let Some(game_id) = params_val.get("game_id").and_then(|v| v.as_str()) {
            let mut stmt = db
                .prepare("SELECT g.display_name, g.path, d.payload_json FROM games g JOIN game_dna d ON d.game_id = g.id WHERE g.id = ?1 ORDER BY d.analyzed_at DESC LIMIT 1")
                .map_err(|e| ("DB_ERROR".into(), e.to_string(), None))?;
            let row = stmt
                .query_row(params![game_id], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })
                .map_err(|_| {
                    (
                        "NOT_FOUND".into(),
                        "Game or DNA not found for game_id".into(),
                        None,
                    )
                })?;
            let dna: nova_game_dna::GameDna = serde_json::from_str(&row.2)
                .map_err(|e| ("DB_ERROR".into(), format!("corrupt dna json: {e}"), None))?;
            (row.0, row.1, dna)
        } else {
            return Err((
                "INVALID_PARAMS".into(),
                "Provide 'game_dna' or 'game_id'".into(),
                None,
            ));
        };

    let hw = latest_hardware(db).unwrap_or_else(|| {
        let p = collect_hardware();
        let payload = serde_json::to_string(&p).unwrap_or_else(|_| "{}".into());
        let _ = db.execute(
            "INSERT INTO hardware_snapshots (id, captured_at, payload_json) VALUES (?1,?2,?3)",
            params![p.id, p.captured_at, payload],
        );
        p
    });

    let runtimes = latest_runtimes(db).unwrap_or_else(|| discover_runtimes().runtimes);

    let report = generate_report(&game_name, &game_path, &dna, &hw, &runtimes);
    let payload = serde_json::to_string(&report).unwrap_or_else(|_| "{}".into());
    db.execute(
        "INSERT INTO reports (id, game_id, game_dna_id, hardware_snapshot_id, status, confidence, created_at, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![report.id, params_val.get("game_id").and_then(|v| v.as_str()), report.game_dna_id, report.hardware_snapshot_id, report.status, report.confidence, report.created_at, payload],
    ).map_err(|e| ("DB_ERROR".into(), e.to_string(), None))?;
    audit(
        db,
        "diagnostics.generate",
        Some(&game_path),
        json!({ "report_id": report.id, "status": report.status }),
    );

    serde_json::to_value(report).map_err(|e| ("SERIALIZE_ERROR".into(), e.to_string(), None))
}

fn latest_hardware(db: &Connection) -> Option<nova_hardware::HardwareProfile> {
    let mut stmt = db
        .prepare("SELECT payload_json FROM hardware_snapshots ORDER BY captured_at DESC LIMIT 1")
        .ok()?;
    let payload: String = stmt.query_row([], |r| r.get(0)).ok()?;
    serde_json::from_str(&payload).ok()
}

fn latest_runtimes(db: &Connection) -> Option<Vec<nova_runtime::RuntimeInstallation>> {
    let mut stmt = db.prepare("SELECT payload_json FROM runtimes").ok()?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0)).ok()?;
    let mut out = Vec::new();
    for row in rows.flatten() {
        if let Ok(rt) = serde_json::from_str(&row) {
            out.push(rt);
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn handle_reports_list(db: &Connection) -> HandlerResult {
    let mut stmt = db
        .prepare("SELECT payload_json FROM reports ORDER BY created_at DESC LIMIT 100")
        .map_err(db_error)?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(db_error)?;
    let mut out = Vec::new();
    for row in rows.flatten() {
        if let Ok(v) = serde_json::from_str::<Value>(&row) {
            out.push(v);
        }
    }
    Ok(json!({ "reports": out }))
}

fn load_report_value(db: &Connection, id: &str) -> Result<Value, HandlerError> {
    let mut stmt = db
        .prepare("SELECT payload_json FROM reports WHERE id = ?1 LIMIT 1")
        .map_err(db_error)?;
    let payload: String = stmt
        .query_row(params![id], |r| r.get(0))
        .map_err(|_| ("NOT_FOUND".into(), "Report not found".into(), None))?;
    serde_json::from_str(&payload).map_err(|e| db_error(format!("corrupt report json: {e}")))
}

fn handle_reports_get(db: &Connection, params_val: &Value) -> HandlerResult {
    let id = params_val
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid_params("Missing 'id'"))?;
    load_report_value(db, id)
}

// ----- AutoLab helpers -----

fn load_experiment(db: &Connection, id: &str) -> Result<Experiment, HandlerError> {
    let mut stmt = db
        .prepare("SELECT payload_json FROM experiments WHERE id = ?1 LIMIT 1")
        .map_err(db_error)?;
    let payload: String = stmt
        .query_row(params![id], |r| r.get(0))
        .map_err(|_| ("NOT_FOUND".into(), "Experiment not found".into(), None))?;
    let mut exp: Experiment = serde_json::from_str(&payload)
        .map_err(|e| db_error(format!("corrupt experiment json: {e}")))?;

    // Hydrate child rows so callers always see current configurations/results.
    let mut stmt = db
        .prepare("SELECT payload_json FROM experiment_configurations WHERE experiment_id = ?1 ORDER BY rowid ASC")
        .map_err(db_error)?;
    let rows = stmt
        .query_map(params![id], |r| r.get::<_, String>(0))
        .map_err(db_error)?;
    let mut configs = Vec::new();
    for row in rows.flatten() {
        if let Ok(c) = serde_json::from_str::<ExperimentConfiguration>(&row) {
            configs.push(c);
        }
    }
    exp.configurations = configs;

    let mut stmt = db
        .prepare("SELECT id FROM benchmark_results WHERE experiment_id = ?1 ORDER BY rowid ASC")
        .map_err(db_error)?;
    let rows = stmt
        .query_map(params![id], |r| r.get::<_, String>(0))
        .map_err(db_error)?;
    exp.results = rows.flatten().collect();

    Ok(exp)
}

fn experiment_with_children(db: &Connection, id: &str) -> Result<Value, HandlerError> {
    let mut exp: Value = serde_json::from_str(&{
        let mut stmt = db
            .prepare("SELECT payload_json FROM experiments WHERE id = ?1 LIMIT 1")
            .map_err(db_error)?;
        let payload: String = stmt
            .query_row(params![id], |r| r.get(0))
            .map_err(|_| ("NOT_FOUND".into(), "Experiment not found".into(), None))?;
        payload
    })
    .map_err(|e| db_error(format!("corrupt experiment json: {e}")))?;

    let mut stmt = db
        .prepare("SELECT payload_json FROM experiment_configurations WHERE experiment_id = ?1 ORDER BY rowid ASC")
        .map_err(db_error)?;
    let rows = stmt
        .query_map(params![id], |r| r.get::<_, String>(0))
        .map_err(db_error)?;
    let mut configs = Vec::new();
    for row in rows.flatten() {
        if let Ok(v) = serde_json::from_str::<Value>(&row) {
            configs.push(v);
        }
    }
    exp["configurations"] = json!(configs);

    let mut stmt = db
        .prepare("SELECT payload_json FROM benchmark_results WHERE experiment_id = ?1 ORDER BY rowid ASC")
        .map_err(db_error)?;
    let rows = stmt
        .query_map(params![id], |r| r.get::<_, String>(0))
        .map_err(db_error)?;
    let mut results = Vec::new();
    for row in rows.flatten() {
        if let Ok(v) = serde_json::from_str::<Value>(&row) {
            results.push(v);
        }
    }
    exp["results"] = json!(results);
    Ok(exp)
}

fn save_experiment_state(db: &Connection, exp: &Experiment) -> Result<(), HandlerError> {
    let payload = serde_json::to_string(exp).map_err(|e| db_error(e.to_string()))?;
    db.execute(
        "UPDATE experiments SET status = ?1, updated_at = ?2, completed_at = ?3, payload_json = ?4 WHERE id = ?5",
        params![
            format!("{:?}", exp.status),
            exp.updated_at,
            exp.completed_at,
            payload,
            exp.id
        ],
    )
    .map_err(db_error)?;
    Ok(())
}

// ----- AutoLab handlers (DB-backed) -----

fn handle_autolab_create_experiment(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let mut exp: Experiment = serde_json::from_value(params_val.clone())
        .map_err(|e| invalid_params(format!("invalid experiment: {e}")))?;
    if exp.name.trim().is_empty() {
        return Err(invalid_params("Experiment 'name' must not be empty"));
    }
    exp.id = Uuid::new_v4().to_string();
    let now = Utc::now().to_rfc3339();
    exp.created_at = now.clone();
    exp.updated_at = now;
    exp.status = ExperimentStatus::Draft;
    exp.completed_at = None;
    // Configurations and results are managed through their own tables.
    exp.configurations.clear();
    exp.results.clear();

    let payload = serde_json::to_string(&exp).map_err(|e| db_error(e.to_string()))?;
    db.execute(
        "INSERT INTO experiments (id, name, description, status, game_id, hardware_snapshot_id, created_at, updated_at, completed_at, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        params![
            exp.id,
            exp.name,
            exp.description,
            format!("{:?}", exp.status),
            exp.game_id,
            exp.hardware_snapshot_id,
            exp.created_at,
            exp.updated_at,
            exp.completed_at,
            payload
        ],
    )
    .map_err(db_error)?;

    audit(
        db,
        "autolab.create_experiment",
        Some(&exp.id),
        json!({ "name": exp.name, "experiment_type": exp.experiment_type }),
    );
    Ok(serde_json::to_value(&exp).unwrap_or(json!({})))
}

fn handle_autolab_add_configuration(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let experiment_id = params_val
        .get("experiment_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid_params("Missing 'experiment_id'"))?;
    let mut exp = load_experiment(db, experiment_id)?;
    if exp.status != ExperimentStatus::Draft {
        return Err((
            "INVALID_STATE".into(),
            format!(
                "Configurations can only be added to Draft experiments (current: {:?})",
                exp.status
            ),
            None,
        ));
    }

    let mut config: ExperimentConfiguration = serde_json::from_value(params_val.clone())
        .map_err(|e| invalid_params(format!("invalid configuration: {e}")))?;
    if config.name.trim().is_empty() {
        return Err(invalid_params("Configuration 'name' must not be empty"));
    }
    if config.id.trim().is_empty() {
        config.id = Uuid::new_v4().to_string();
    }

    let payload = serde_json::to_string(&config).map_err(|e| db_error(e.to_string()))?;
    db.execute(
        "INSERT INTO experiment_configurations (id, experiment_id, name, runtime_id, graphics_backend, environment_variables, launch_arguments, resolution_width, resolution_height, quality_preset, notes, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![
            config.id,
            experiment_id,
            config.name,
            config.runtime_id,
            config.graphics_backend,
            serde_json::to_string(&config.environment_variables).unwrap_or("{}".into()),
            serde_json::to_string(&config.launch_arguments).unwrap_or("[]".into()),
            config.resolution_width,
            config.resolution_height,
            config.quality_preset,
            config.notes,
            payload
        ],
    )
    .map_err(db_error)?;

    exp.updated_at = Utc::now().to_rfc3339();
    save_experiment_state(db, &exp)?;
    audit(
        db,
        "autolab.add_configuration",
        Some(experiment_id),
        json!({ "configuration_id": config.id, "name": config.name }),
    );
    Ok(json!({ "configuration_id": config.id }))
}

fn handle_autolab_start_experiment(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let experiment_id = params_val
        .get("experiment_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid_params("Missing 'experiment_id'"))?;
    let mut exp = load_experiment(db, experiment_id)?;

    if exp.status != ExperimentStatus::Draft {
        return Err((
            "INVALID_STATE".into(),
            format!(
                "Experiment {} is not in Draft state (current: {:?})",
                experiment_id, exp.status
            ),
            None,
        ));
    }

    let config_count: u32 = db
        .prepare("SELECT COUNT(*) FROM experiment_configurations WHERE experiment_id = ?1")
        .map_err(db_error)?
        .query_row(params![experiment_id], |r| r.get(0))
        .map_err(db_error)?;
    if config_count == 0 {
        return Err((
            "INVALID_STATE".into(),
            "Cannot start experiment with no configurations".into(),
            None,
        ));
    }

    exp.status = ExperimentStatus::Running;
    exp.updated_at = Utc::now().to_rfc3339();
    save_experiment_state(db, &exp)?;

    audit(db, "autolab.start_experiment", Some(experiment_id), json!({}));
    Ok(json!({
        "status": "running",
        "experiment_id": exp.id,
        "experiment_status": exp.status,
        "configurations": config_count,
    }))
}

fn handle_autolab_add_result(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let experiment_id = params_val
        .get("experiment_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid_params("Missing 'experiment_id'"))?;
    let mut exp = load_experiment(db, experiment_id)?;
    if exp.status != ExperimentStatus::Running {
        return Err((
            "INVALID_STATE".into(),
            format!(
                "Experiment {} is not running (current: {:?})",
                experiment_id, exp.status
            ),
            None,
        ));
    }

    let mut result: BenchmarkResult = serde_json::from_value(params_val.clone())
        .map_err(|e| invalid_params(format!("invalid result: {e}")))?;
    if result.id.trim().is_empty() {
        result.id = Uuid::new_v4().to_string();
    }
    result.experiment_id = experiment_id.to_string();
    if result.game_id.trim().is_empty() {
        result.game_id = exp.game_id.clone();
    }
    if result.hardware_snapshot_id.trim().is_empty() {
        result.hardware_snapshot_id = exp.hardware_snapshot_id.clone();
    }
    if result.created_at.trim().is_empty() {
        result.created_at = Utc::now().to_rfc3339();
    }
    result.aggregate_from_snapshots();
    if result.fps_average.is_none() && result.frame_time_avg_ms.is_none() {
        return Err(invalid_params(
            "Benchmark result has no measured data: provide snapshots with fps_average/frame_time_avg_ms or explicit metrics",
        ));
    }

    let payload = serde_json::to_string(&result).map_err(|e| db_error(e.to_string()))?;
    db.execute(
        "INSERT INTO benchmark_results (id, experiment_id, game_id, hardware_snapshot_id, runtime_id, graphics_backend, configuration, duration_seconds, fps_average, fps_1pct_lows, fps_0p1pct_lows, frame_time_avg_ms, frame_time_p99_ms, max_memory_bytes, avg_cpu_percent, crashes, stutters_detected, completed, methodology, created_at, source, confidence, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23)",
        params![
            result.id,
            result.experiment_id,
            result.game_id,
            result.hardware_snapshot_id,
            result.runtime_id,
            result.graphics_backend,
            serde_json::to_string(&result.configuration).unwrap_or("{}".into()),
            result.duration_seconds,
            result.fps_average,
            result.fps_1pct_lows,
            result.fps_0p1pct_lows,
            result.frame_time_avg_ms,
            result.frame_time_p99_ms,
            result.max_memory_bytes,
            result.avg_cpu_percent,
            result.crashes,
            result.stutters_detected,
            if result.completed { 1 } else { 0 },
            result.measurement_methodology,
            result.created_at,
            result.source,
            result.confidence,
            payload
        ],
    )
    .map_err(db_error)?;

    exp.updated_at = Utc::now().to_rfc3339();
    save_experiment_state(db, &exp)?;
    audit(
        db,
        "autolab.add_result",
        Some(experiment_id),
        json!({
            "result_id": result.id,
            "graphics_backend": result.graphics_backend,
            "fps_average": result.fps_average,
            "completed": result.completed
        }),
    );
    Ok(json!({
        "result_id": result.id,
        "fps_average": result.fps_average,
        "completed": result.completed
    }))
}

fn handle_autolab_complete_experiment(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let experiment_id = params_val
        .get("experiment_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid_params("Missing 'experiment_id'"))?;
    let mut exp = load_experiment(db, experiment_id)?;

    if exp.status != ExperimentStatus::Running {
        return Err((
            "INVALID_STATE".into(),
            format!(
                "Only running experiments can be completed (current: {:?})",
                exp.status
            ),
            None,
        ));
    }

    let result_count: u32 = db
        .prepare("SELECT COUNT(*) FROM benchmark_results WHERE experiment_id = ?1")
        .map_err(db_error)?
        .query_row(params![experiment_id], |r| r.get(0))
        .map_err(db_error)?;
    if result_count == 0 {
        return Err((
            "INVALID_STATE".into(),
            "Cannot complete experiment without benchmark results".into(),
            None,
        ));
    }

    let now = Utc::now().to_rfc3339();
    exp.status = ExperimentStatus::Completed;
    exp.completed_at = Some(now.clone());
    exp.updated_at = now;
    save_experiment_state(db, &exp)?;

    audit(
        db,
        "autolab.complete_experiment",
        Some(experiment_id),
        json!({ "results": result_count }),
    );
    Ok(json!({
        "status": "completed",
        "experiment_id": exp.id,
        "experiment_status": exp.status,
        "results": result_count,
    }))
}

fn handle_autolab_list_experiments(db: &Connection) -> HandlerResult {
    let mut stmt = db
        .prepare("SELECT id FROM experiments ORDER BY created_at DESC LIMIT 100")
        .map_err(db_error)?;
    let ids: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(db_error)?
        .flatten()
        .collect();
    let mut out = Vec::new();
    for id in ids {
        if let Ok(exp) = experiment_with_children(db, &id) {
            out.push(exp);
        }
    }
    Ok(json!({ "experiments": out }))
}

fn handle_autolab_get_experiment(db: &Connection, params_val: &Value) -> HandlerResult {
    let id = params_val
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid_params("Missing 'id'"))?;
    experiment_with_children(db, id)
}

fn handle_autolab_compare_ab(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let experiment_id = params_val
        .get("experiment_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid_params("Missing 'experiment_id'"))?;
    let config_a_id = params_val
        .get("config_a_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid_params("Missing 'config_a_id'"))?;
    let config_b_id = params_val
        .get("config_b_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid_params("Missing 'config_b_id'"))?;
    let result_a: BenchmarkResult =
        serde_json::from_value(params_val.get("result_a").cloned().unwrap_or(Value::Null))
            .map_err(|e| invalid_params(format!("invalid result_a: {e}")))?;
    let result_b: BenchmarkResult =
        serde_json::from_value(params_val.get("result_b").cloned().unwrap_or(Value::Null))
            .map_err(|e| invalid_params(format!("invalid result_b: {e}")))?;

    // Reuse the library engine's comparison logic with the persisted experiment.
    let exp = load_experiment(db, experiment_id)?;
    let mut engine = ExperimentEngine::new();
    engine.experiments.insert(exp.id.clone(), exp);
    let comp = engine
        .compare_ab(experiment_id, config_a_id, config_b_id, &result_a, &result_b)
        .map_err(|msg| {
            if msg.contains("not found") {
                ("NOT_FOUND".to_string(), msg, None)
            } else {
                ("INVALID_STATE".to_string(), msg, None)
            }
        })?;

    let payload = serde_json::to_string(&comp).map_err(|e| db_error(e.to_string()))?;
    db.execute(
        "INSERT INTO ab_comparisons (id, experiment_id, config_a_id, config_b_id, result_a_id, result_b_id, fps_delta_percent, frame_time_delta_percent, memory_delta_percent, winner, confidence, created_at, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
        params![
            comp.id,
            comp.experiment_id,
            comp.config_a_id,
            comp.config_b_id,
            comp.result_a_id,
            comp.result_b_id,
            comp.fps_delta_percent,
            comp.frame_time_delta_percent,
            comp.memory_delta_percent,
            comp.winner,
            comp.confidence,
            comp.created_at,
            payload
        ],
    )
    .map_err(db_error)?;

    audit(
        db,
        "autolab.compare_ab",
        Some(experiment_id),
        json!({ "comparison_id": comp.id, "winner": comp.winner }),
    );
    Ok(serde_json::to_value(&comp).unwrap_or(json!({})))
}

// ----- Adaptive / Performance Autopilot handlers (DB-backed) -----

fn handle_adaptive_analyze_and_propose(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let report: nova_compatibility::CompatibilityReport =
        serde_json::from_value(params_val.get("report").cloned().unwrap_or(Value::Null))
            .map_err(|e| invalid_params(format!("invalid report: {e}")))?;
    let baseline: BenchmarkResult =
        serde_json::from_value(params_val.get("baseline").cloned().unwrap_or(Value::Null))
            .map_err(|e| invalid_params(format!("invalid baseline: {e}")))?;

    let mut autopilot = PerformanceAutopilot::new();
    let proposals = autopilot.analyze_and_propose(&report, &baseline);

    // Persist only the latest analysis batch as pending proposals. Applying a
    // proposal creates a durable optimization_record that excludes it from pending.
    let tx = db.transaction().map_err(db_error)?;
    tx.execute("DELETE FROM optimization_proposals", [])
        .map_err(db_error)?;
    let now = Utc::now().to_rfc3339();
    for p in &proposals {
        let payload = serde_json::to_string(p).map_err(|e| db_error(e.to_string()))?;
        tx.execute(
            "INSERT INTO optimization_proposals (id, created_at, payload_json) VALUES (?1, ?2, ?3)",
            params![p.id, now, payload],
        )
        .map_err(db_error)?;
    }
    tx.commit().map_err(db_error)?;

    audit(
        db,
        "adaptive.analyze_and_propose",
        report.id.as_str().into(),
        json!({ "proposals": proposals.len(), "baseline_id": baseline.id }),
    );
    let proposals_value: Vec<Value> = proposals
        .iter()
        .map(|p| serde_json::to_value(p).unwrap_or(json!({})))
        .collect();
    Ok(json!({ "proposals": proposals_value, "count": proposals_value.len() }))
}

fn handle_adaptive_apply_proposal(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let mut proposal: OptimizationProposal =
        serde_json::from_value(params_val.get("proposal").cloned().unwrap_or(Value::Null))
            .map_err(|e| invalid_params(format!("invalid proposal: {e}")))?;
    if proposal.id.trim().is_empty() {
        proposal.id = Uuid::new_v4().to_string();
    }
    let baseline_id = params_val
        .get("baseline_result_id")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let already_applied: u32 = db
        .prepare("SELECT COUNT(*) FROM optimization_records WHERE proposal_id = ?1 AND status IN ('Applied', 'Validated')")
        .map_err(db_error)?
        .query_row(params![proposal.id], |r| r.get(0))
        .map_err(db_error)?;
    if already_applied > 0 {
        return Err((
            "INVALID_STATE".into(),
            format!("Proposal {} is already applied", proposal.id),
            None,
        ));
    }

    let mut autopilot = PerformanceAutopilot::new();
    let record = autopilot
        .apply_proposal(&proposal, baseline_id)
        .map_err(adaptive_error)?;

    let payload = serde_json::to_string(&record).map_err(|e| db_error(e.to_string()))?;
    db.execute(
        "INSERT INTO optimization_records (id, proposal_id, status, baseline_result_id, post_change_result_id, improvement_delta_percent, applied_at, reverted_at, notes, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        params![
            record.id,
            record.proposal_id,
            format!("{:?}", record.status),
            record.baseline_result_id,
            record.post_change_result_id,
            record.improvement_delta_percent,
            record.applied_at,
            record.reverted_at,
            record.notes,
            payload
        ],
    )
    .map_err(db_error)?;

    audit(
        db,
        "adaptive.apply_proposal",
        Some(&record.id),
        json!({ "proposal_id": record.proposal_id, "category": proposal.category, "risk_level": proposal.risk_level }),
    );
    Ok(serde_json::to_value(&record).unwrap_or(json!({})))
}

fn load_optimization_record(db: &Connection, id: &str) -> Result<OptimizationRecord, HandlerError> {
    let payload: String = db
        .prepare("SELECT payload_json FROM optimization_records WHERE id = ?1 LIMIT 1")
        .map_err(db_error)?
        .query_row(params![id], |r| r.get(0))
        .map_err(|_| ("NOT_FOUND".into(), "Optimization record not found".into(), None))?;
    serde_json::from_str(&payload)
        .map_err(|e| db_error(format!("corrupt optimization record json: {e}")))
}

fn load_benchmark_result(db: &Connection, id: &str) -> Result<Option<BenchmarkResult>, HandlerError> {
    let payload: Option<String> = db
        .prepare("SELECT payload_json FROM benchmark_results WHERE id = ?1 LIMIT 1")
        .map_err(db_error)?
        .query_row(params![id], |r| r.get(0))
        .optional()
        .map_err(db_error)?;
    match payload {
        Some(p) => serde_json::from_str(&p)
            .map(Some)
            .map_err(|e| db_error(format!("corrupt benchmark result json: {e}"))),
        None => Ok(None),
    }
}

fn handle_adaptive_validate_optimization(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let record_id = params_val
        .get("record_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid_params("Missing 'record_id'"))?;
    let result: BenchmarkResult =
        serde_json::from_value(params_val.get("result").cloned().unwrap_or(Value::Null))
            .map_err(|e| invalid_params(format!("invalid result: {e}")))?;

    let record = load_optimization_record(db, record_id)?;
    let baseline = match record.baseline_result_id.as_deref() {
        Some(baseline_id) => load_benchmark_result(db, baseline_id)?,
        None => None,
    };

    let mut autopilot = PerformanceAutopilot::new();
    autopilot.records.push(record);
    let validated = autopilot
        .validate_optimization(record_id, baseline.as_ref(), &result)
        .map_err(adaptive_error)?;

    let payload = serde_json::to_string(&validated).map_err(|e| db_error(e.to_string()))?;
    db.execute(
        "UPDATE optimization_records SET status = ?1, post_change_result_id = ?2, improvement_delta_percent = ?3, payload_json = ?4 WHERE id = ?5",
        params![
            format!("{:?}", validated.status),
            validated.post_change_result_id,
            validated.improvement_delta_percent,
            payload,
            record_id
        ],
    )
    .map_err(db_error)?;

    audit(
        db,
        "adaptive.validate_optimization",
        Some(record_id),
        json!({
            "baseline_available": baseline.is_some(),
            "improvement_delta_percent": validated.improvement_delta_percent,
            "post_change_result_id": validated.post_change_result_id
        }),
    );
    Ok(json!({
        "status": "validated",
        "record": validated,
        "baseline_available": baseline.is_some(),
        "improvement_delta_percent": validated.improvement_delta_percent,
    }))
}

fn handle_adaptive_revert_optimization(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let record_id = params_val
        .get("record_id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid_params("Missing 'record_id'"))?;

    let record = load_optimization_record(db, record_id)?;
    let mut autopilot = PerformanceAutopilot::new();
    autopilot.records.push(record);
    let reverted = autopilot
        .revert_optimization(record_id)
        .map_err(adaptive_error)?;

    let payload = serde_json::to_string(&reverted).map_err(|e| db_error(e.to_string()))?;
    db.execute(
        "UPDATE optimization_records SET status = ?1, reverted_at = ?2, notes = ?3, payload_json = ?4 WHERE id = ?5",
        params![
            format!("{:?}", reverted.status),
            reverted.reverted_at,
            reverted.notes,
            payload,
            record_id
        ],
    )
    .map_err(db_error)?;

    audit(
        db,
        "adaptive.revert_optimization",
        Some(record_id),
        json!({ "reverted_at": reverted.reverted_at }),
    );
    Ok(json!({ "status": "reverted", "record": reverted }))
}

fn handle_adaptive_get_records(db: &Connection) -> HandlerResult {
    let mut stmt = db
        .prepare("SELECT payload_json FROM optimization_records ORDER BY applied_at DESC")
        .map_err(db_error)?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(db_error)?;
    let mut out = Vec::new();
    for row in rows.flatten() {
        if let Ok(v) = serde_json::from_str::<Value>(&row) {
            out.push(v);
        }
    }
    Ok(json!({ "records": out }))
}

fn handle_adaptive_pending_proposals(db: &Connection) -> HandlerResult {
    // Pending = proposals from the latest analysis that have no optimization record.
    let mut stmt = db
        .prepare(
            "SELECT payload_json FROM optimization_proposals p \
             WHERE NOT EXISTS (SELECT 1 FROM optimization_records r WHERE r.proposal_id = p.id) \
             ORDER BY p.rowid ASC",
        )
        .map_err(db_error)?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(db_error)?;
    let mut out = Vec::new();
    for row in rows.flatten() {
        if let Ok(v) = serde_json::from_str::<Value>(&row) {
            out.push(v);
        }
    }
    Ok(json!({ "proposals": out }))
}

// ----- Intelligence Layer helpers (Phase 6) -----

fn provider_error(e: ProviderError) -> HandlerError {
    match e {
        ProviderError::NoEvidence => ("INVALID_PARAMS".into(), e.to_string(), None),
        ProviderError::InvalidRequest(_) => ("INVALID_PARAMS".into(), e.to_string(), None),
        ProviderError::UnknownProvider(_) => ("UNKNOWN_PROVIDER".into(), e.to_string(), None),
        ProviderError::ProviderUnavailable(_) => {
            ("PROVIDER_UNAVAILABLE".into(), e.to_string(), None)
        }
        ProviderError::PolicyViolation(_) => ("POLICY_VIOLATION".into(), e.to_string(), None),
    }
}

fn payload_list(db: &Connection, sql: &str) -> Result<Vec<Value>, HandlerError> {
    let mut stmt = db.prepare(sql).map_err(db_error)?;
    let rows = stmt
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(db_error)?;
    let mut out = Vec::new();
    for row in rows.flatten() {
        if let Ok(v) = serde_json::from_str::<Value>(&row) {
            out.push(v);
        }
    }
    Ok(out)
}

fn opt_clean_str(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn parse_exit_code(params_val: &Value) -> Result<Option<i64>, HandlerError> {
    match params_val.get("exit_code") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_i64()
            .map(Some)
            .ok_or_else(|| invalid_params("'exit_code' must be an integer")),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                Ok(None)
            } else {
                t.parse::<i64>()
                    .map(Some)
                    .map_err(|_| invalid_params("'exit_code' must be an integer"))
            }
        }
        _ => Err(invalid_params("'exit_code' must be an integer")),
    }
}

/// Recoge síntomas de `symptoms` (array de strings o string con líneas) y, si
/// se pasa un reporte, de sus `blockers` y `warnings`.
fn symptoms_from_params(params_val: &Value, report: Option<&Value>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    match params_val.get("symptoms") {
        Some(Value::String(s)) => {
            out.extend(
                s.lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty()),
            );
        }
        Some(Value::Array(arr)) => {
            for v in arr {
                if let Some(s) = v.as_str() {
                    let t = s.trim();
                    if !t.is_empty() {
                        out.push(t.to_string());
                    }
                }
            }
        }
        _ => {}
    }
    if let Some(report) = report {
        for key in ["blockers", "warnings"] {
            if let Some(arr) = report.get(key).and_then(|v| v.as_array()) {
                for v in arr {
                    if let Some(s) = v.as_str() {
                        let t = s.trim();
                        if !t.is_empty() {
                            out.push(t.to_string());
                        }
                    }
                }
            }
        }
    }
    out.truncate(200);
    out
}

/// Carga el payload JSON de una tabla interna por id. `table` sólo se invoca
/// con literales del código (nunca con entrada de usuario).
fn load_stored_payload(
    db: &Connection,
    table: &str,
    id: &str,
    not_found: &str,
) -> Result<Value, HandlerError> {
    let sql = format!("SELECT payload_json FROM {table} WHERE id = ?1 LIMIT 1");
    let mut stmt = db.prepare(&sql).map_err(db_error)?;
    let payload: String = stmt
        .query_row(params![id], |r| r.get(0))
        .map_err(|_| ("NOT_FOUND".into(), not_found.to_string(), None))?;
    serde_json::from_str(&payload).map_err(|e| db_error(format!("corrupt {table} json: {e}")))
}

fn push_evidence(
    out: &mut Vec<EvidenceItem>,
    id: &str,
    source: &str,
    kind: &str,
    text: String,
    confidence: Option<&str>,
) {
    if text.trim().is_empty() {
        return;
    }
    out.push(EvidenceItem {
        id: id.to_string(),
        source: source.to_string(),
        kind: kind.to_string(),
        text,
        confidence: confidence
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
    });
}

fn append_report_evidence(report: &Value, out: &mut Vec<EvidenceItem>) {
    let conf = report
        .get("confidence")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty());
    let game = report
        .get("game_name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Unknown game");
    let status = report
        .get("status")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Unknown");
    let verdict = report
        .get("verdict")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    let mut text = format!("{game}: status '{status}'");
    if !verdict.is_empty() {
        text.push_str(&format!(" — {verdict}"));
    }
    push_evidence(
        out,
        "report-verdict",
        "compatibility_report",
        "fact",
        text,
        conf,
    );

    if let Some(rec) = report
        .get("recommended_runtime")
        .and_then(|v| v.as_object())
    {
        if let Some(value) = rec.get("value").and_then(|v| v.as_str()) {
            let reason = rec.get("reason").and_then(|v| v.as_str()).unwrap_or("");
            let rec_conf = rec
                .get("confidence")
                .and_then(|v| v.as_str())
                .or(conf);
            push_evidence(
                out,
                "report-runtime",
                "compatibility_report",
                "fact",
                format!("Recommended runtime: {value}. {reason}"),
                rec_conf,
            );
        }
    }
    if let Some(rec) = report
        .get("recommended_graphics_backend")
        .and_then(|v| v.as_object())
    {
        if let Some(value) = rec.get("value").and_then(|v| v.as_str()) {
            let reason = rec.get("reason").and_then(|v| v.as_str()).unwrap_or("");
            let rec_conf = rec
                .get("confidence")
                .and_then(|v| v.as_str())
                .or(conf);
            push_evidence(
                out,
                "report-backend",
                "compatibility_report",
                "fact",
                format!("Recommended graphics backend: {value}. {reason}"),
                rec_conf,
            );
        }
    }
    if let Some(profile) = report
        .get("recommended_profile")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        push_evidence(
            out,
            "report-profile",
            "compatibility_report",
            "fact",
            format!("Recommended profile: {}", profile.trim()),
            conf,
        );
    }

    for (key, kind, prefix, limit) in [
        ("blockers", "blocker", "report-blocker", 10usize),
        ("warnings", "warning", "report-warning", 10usize),
    ] {
        if let Some(arr) = report.get(key).and_then(|v| v.as_array()) {
            let mut n = 0usize;
            for v in arr {
                if let Some(s) = v.as_str() {
                    let t = s.trim();
                    if t.is_empty() {
                        continue;
                    }
                    n += 1;
                    if n > limit {
                        break;
                    }
                    push_evidence(
                        out,
                        &format!("{prefix}-{n}"),
                        "compatibility_report",
                        kind,
                        t.to_string(),
                        conf,
                    );
                }
            }
        }
    }
    if let Some(arr) = report.get("evidence").and_then(|v| v.as_array()) {
        let mut n = 0usize;
        for v in arr {
            if let Some(s) = v.as_str() {
                let t = s.trim();
                if t.is_empty() {
                    continue;
                }
                n += 1;
                if n > 8 {
                    break;
                }
                push_evidence(
                    out,
                    &format!("report-fact-{n}"),
                    "compatibility_report",
                    "fact",
                    t.to_string(),
                    conf,
                );
            }
        }
    }
}

fn append_failure_evidence(analysis: &Value, out: &mut Vec<EvidenceItem>) {
    let cat = analysis
        .get("primary_category")
        .and_then(|v| v.as_str())
        .unwrap_or("Unknown");
    let conf = analysis
        .get("confidence")
        .and_then(|v| v.as_str())
        .unwrap_or("low");
    push_evidence(
        out,
        "failure-primary",
        "failure_classification",
        "classification",
        format!("Failure classification: primary category '{cat}' (confidence: {conf})."),
        Some(conf),
    );
    if let Some(matches) = analysis.get("classifications").and_then(|v| v.as_array()) {
        let mut n = 0usize;
        for m in matches {
            let mcat = m.get("category").and_then(|v| v.as_str()).unwrap_or(cat);
            if mcat == cat {
                continue;
            }
            let rule = m.get("rule_id").and_then(|v| v.as_str()).unwrap_or("rule");
            let reason = m.get("reason").and_then(|v| v.as_str()).unwrap_or("");
            let mconf = m
                .get("confidence")
                .and_then(|v| v.as_str())
                .unwrap_or("low");
            n += 1;
            if n > 6 {
                break;
            }
            push_evidence(
                out,
                &format!("failure-match-{n}"),
                "failure_classification",
                "classification",
                format!("Rule '{rule}' matched category '{mcat}': {reason}"),
                Some(mconf),
            );
        }
    }
}

fn append_shader_evidence(diagnosis: &Value, out: &mut Vec<EvidenceItem>) {
    let matches = diagnosis
        .get("matches")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if matches.is_empty() {
        push_evidence(
            out,
            "shader-none",
            "shader_catalog",
            "shader",
            "Shader catalog diagnosis: no catalog issue matched the supplied symptoms.".to_string(),
            Some("low"),
        );
    } else {
        for (i, m) in matches.iter().take(5).enumerate() {
            let title = m
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("Shader catalog issue");
            let conf = m
                .get("confidence")
                .and_then(|v| v.as_str())
                .unwrap_or("low");
            let symptom_count = m
                .get("matched_symptoms")
                .and_then(|v| v.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            let ctx: Vec<String> = m
                .get("context_matched")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let ctx_text = if ctx.is_empty() {
                "none".to_string()
            } else {
                ctx.join(", ")
            };
            push_evidence(
                out,
                &format!("shader-match-{}", i + 1),
                "shader_catalog",
                "shader",
                format!(
                    "{title} (confidence: {conf}; matched symptoms: {symptom_count}; context: {ctx_text})."
                ),
                Some(conf),
            );
        }
    }
    if let Some(cands) = diagnosis
        .get("context_candidates")
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty())
    {
        let ids: Vec<&str> = cands.iter().filter_map(|v| v.as_str()).collect();
        push_evidence(
            out,
            "shader-context-candidates",
            "shader_catalog",
            "fact",
            format!(
                "Catalog entries relevant to the selected context without symptom evidence: {}.",
                ids.join(", ")
            ),
            Some("low"),
        );
    }
}

fn append_benchmark_evidence(result: &BenchmarkResult, out: &mut Vec<EvidenceItem>) {
    let mut parts: Vec<String> = Vec::new();
    if let Some(be) = result
        .graphics_backend
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("backend {be}"));
    }
    if let Some(v) = result.fps_average {
        parts.push(format!("average FPS {:.2}", v));
    }
    if let Some(v) = result.fps_1pct_lows {
        parts.push(format!("1% lows {:.2} FPS", v));
    }
    if let Some(v) = result.frame_time_avg_ms {
        parts.push(format!("average frame time {:.2} ms", v));
    }
    if let Some(v) = result.frame_time_p99_ms {
        parts.push(format!("P99 frame time {:.2} ms", v));
    }
    if let Some(v) = result.max_memory_bytes {
        if v > 0 {
            parts.push(format!(
                "max memory {:.2} GiB",
                v as f64 / (1024.0 * 1024.0 * 1024.0)
            ));
        }
    }
    if let Some(v) = result.avg_cpu_percent {
        parts.push(format!("avg CPU {:.1}%", v));
    }
    if result.stutters_detected > 0 {
        parts.push(format!("stutters detected {}", result.stutters_detected));
    }
    let source = if result.source.trim().is_empty() {
        "unspecified"
    } else {
        result.source.trim()
    };
    let conf = if result.confidence.trim().is_empty() {
        "low"
    } else {
        result.confidence.trim()
    };
    let text = if parts.is_empty() {
        format!(
            "Benchmark result {} is stored (source: {source}; confidence: {conf}) but contains no measured metrics.",
            result.id
        )
    } else {
        format!(
            "Benchmark result {} (source: {source}; confidence: {conf}; completed: {}): {}.",
            result.id,
            result.completed,
            parts.join(", ")
        )
    };
    push_evidence(
        out,
        &format!("benchmark-{}", result.id),
        "benchmark_result",
        "measurement",
        text,
        Some(conf),
    );
}

// ----- Intelligence Layer handlers (Phase 6) -----

fn handle_intelligence_providers() -> HandlerResult {
    let registry = ProviderRegistry::with_defaults();
    let providers: Vec<Value> = registry
        .list()
        .into_iter()
        .map(|p| serde_json::to_value(p).unwrap_or(json!({})))
        .collect();
    Ok(json!({ "providers": providers }))
}

fn handle_intelligence_failure_rules() -> HandlerResult {
    Ok(json!({
        "rules": serde_json::to_value(failure_rule_catalog()).unwrap_or(json!([]))
    }))
}

fn handle_intelligence_shader_catalog() -> HandlerResult {
    Ok(json!({
        "issues": serde_json::to_value(shader_issue_catalog()).unwrap_or(json!([]))
    }))
}

fn handle_intelligence_classify_failure(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let report_value: Option<Value> = if let Some(r) = params_val.get("report").filter(|v| v.is_object())
    {
        Some(r.clone())
    } else if let Some(id) = opt_clean_str(params_val, "report_id") {
        Some(load_report_value(db, &id)?)
    } else {
        None
    };

    let symptoms = symptoms_from_params(params_val, report_value.as_ref());
    let exit_code = parse_exit_code(params_val)?;
    if symptoms.is_empty() && exit_code.is_none() && report_value.is_none() {
        return Err(invalid_params(
            "Provide 'symptoms', 'exit_code', 'report' or 'report_id'",
        ));
    }

    let input = FailureInput {
        symptoms,
        exit_code,
        engine: opt_clean_str(params_val, "engine"),
        graphics_api: opt_clean_str(params_val, "graphics_api"),
        backend: opt_clean_str(params_val, "backend"),
        runtime: opt_clean_str(params_val, "runtime"),
    };
    let analysis = classify_failure(&input);

    let game_id = opt_clean_str(params_val, "game_id")
        .or_else(|| report_value.as_ref().and_then(|r| opt_clean_str(r, "game_id")));
    let report_id = opt_clean_str(params_val, "report_id")
        .or_else(|| report_value.as_ref().and_then(|r| opt_clean_str(r, "id")));

    let payload = serde_json::to_string(&analysis).map_err(|e| db_error(e.to_string()))?;
    db.execute(
        "INSERT OR REPLACE INTO failure_classifications (id, created_at, primary_category, confidence, game_id, report_id, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![
            analysis.id.clone(),
            analysis.analyzed_at.clone(),
            analysis.primary_category.as_str(),
            analysis.confidence.clone(),
            game_id.clone(),
            report_id.clone(),
            payload
        ],
    )
    .map_err(db_error)?;

    audit(
        db,
        "intelligence.classify_failure",
        Some(&analysis.id),
        json!({
            "primary_category": analysis.primary_category.as_str(),
            "confidence": analysis.confidence,
            "matches": analysis.classifications.len(),
            "report_id": report_id,
            "game_id": game_id,
        }),
    );

    serde_json::to_value(&analysis).map_err(|e| ("SERIALIZE_ERROR".into(), e.to_string(), None))
}

fn handle_intelligence_list_failures(db: &Connection) -> HandlerResult {
    let rows = payload_list(
        db,
        "SELECT payload_json FROM failure_classifications ORDER BY created_at DESC LIMIT 50",
    )?;
    Ok(json!({ "classifications": rows }))
}

fn handle_intelligence_diagnose_shader(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let input = ShaderDiagnosisInput {
        engine: opt_clean_str(params_val, "engine"),
        graphics_api: opt_clean_str(params_val, "graphics_api"),
        backend: opt_clean_str(params_val, "backend"),
        runtime: opt_clean_str(params_val, "runtime"),
        symptoms: symptoms_from_params(params_val, None),
    };
    if input.symptoms.is_empty()
        && input.engine.is_none()
        && input.graphics_api.is_none()
        && input.backend.is_none()
        && input.runtime.is_none()
    {
        return Err(invalid_params(
            "Provide shader 'symptoms' and/or 'engine', 'graphics_api', 'backend' or 'runtime'",
        ));
    }
    let diagnosis = diagnose_shader_issues(&input);

    let payload = serde_json::to_string(&diagnosis).map_err(|e| db_error(e.to_string()))?;
    db.execute(
        "INSERT OR REPLACE INTO shader_diagnoses (id, created_at, engine, graphics_api, backend, match_count, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![
            diagnosis.id.clone(),
            diagnosis.diagnosed_at.clone(),
            diagnosis.engine.clone(),
            diagnosis.graphics_api.clone(),
            diagnosis.backend.clone(),
            diagnosis.matches.len() as i64,
            payload
        ],
    )
    .map_err(db_error)?;

    audit(
        db,
        "intelligence.diagnose_shader",
        Some(&diagnosis.id),
        json!({
            "matches": diagnosis.matches.len(),
            "context_candidates": diagnosis.context_candidates.len(),
            "engine": diagnosis.engine,
            "graphics_api": diagnosis.graphics_api,
            "backend": diagnosis.backend,
        }),
    );

    serde_json::to_value(&diagnosis).map_err(|e| ("SERIALIZE_ERROR".into(), e.to_string(), None))
}

fn handle_intelligence_list_shader_diagnoses(db: &Connection) -> HandlerResult {
    let rows = payload_list(
        db,
        "SELECT payload_json FROM shader_diagnoses ORDER BY created_at DESC LIMIT 50",
    )?;
    Ok(json!({ "diagnoses": rows }))
}

fn handle_intelligence_explain(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let provider_id =
        opt_clean_str(params_val, "provider_id").unwrap_or_else(|| LOCAL_PROVIDER_ID.to_string());
    let mut evidence: Vec<EvidenceItem> = Vec::new();
    let mut subject: Option<String> = opt_clean_str(params_val, "subject");

    // 1. Compatibility report (inline or saved).
    let report_value: Option<Value> =
        if let Some(r) = params_val.get("report").filter(|v| v.is_object()) {
            Some(r.clone())
        } else if let Some(id) = opt_clean_str(params_val, "report_id") {
            Some(load_report_value(db, &id)?)
        } else {
            None
        };
    if let Some(ref report) = report_value {
        if subject.is_none() {
            if let Some(name) = report
                .get("game_name")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                subject = Some(format!("{} — compatibility explanation", name.trim()));
            }
        }
        append_report_evidence(report, &mut evidence);
    }

    // 2. Failure classification (saved or inline analysis).
    let failure_value: Option<Value> = if let Some(id) = opt_clean_str(params_val, "failure_id") {
        Some(load_stored_payload(
            db,
            "failure_classifications",
            &id,
            "Failure classification not found",
        )?)
    } else if let Some(a) = params_val.get("failure_analysis").filter(|v| v.is_object()) {
        Some(a.clone())
    } else {
        None
    };
    if let Some(ref analysis) = failure_value {
        append_failure_evidence(analysis, &mut evidence);
    }

    // 3. Shader diagnosis (saved only).
    let shader_value: Option<Value> =
        if let Some(id) = opt_clean_str(params_val, "shader_diagnosis_id") {
            Some(load_stored_payload(
                db,
                "shader_diagnoses",
                &id,
                "Shader diagnosis not found",
            )?)
        } else {
            None
        };
    if let Some(ref diagnosis) = shader_value {
        append_shader_evidence(diagnosis, &mut evidence);
    }

    // 4. Stored benchmark result (measured data only).
    if let Some(id) = opt_clean_str(params_val, "benchmark_result_id") {
        let result = load_benchmark_result(db, &id)?.ok_or_else(|| {
            (
                "NOT_FOUND".into(),
                "Benchmark result not found".into(),
                None,
            )
        })?;
        append_benchmark_evidence(&result, &mut evidence);
    }

    // 5. Caller-supplied evidence items.
    if let Some(arr) = params_val.get("extra_evidence").and_then(|v| v.as_array()) {
        for (i, v) in arr.iter().enumerate() {
            let item: EvidenceItem = serde_json::from_value(v.clone())
                .map_err(|e| invalid_params(format!("invalid extra_evidence[{i}]: {e}")))?;
            evidence.push(item);
        }
    }

    if evidence.is_empty() {
        return Err(invalid_params(
            "No evidence available: provide 'report'/'report_id', 'failure_id'/'failure_analysis', 'shader_diagnosis_id', 'benchmark_result_id' or 'extra_evidence'",
        ));
    }

    let constraints: Vec<String> = params_val
        .get("constraints")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let request = ExplanationRequest {
        subject: subject.unwrap_or_else(|| "NOVA PLAY evidence summary".to_string()),
        evidence,
        constraints,
    };

    let registry = ProviderRegistry::with_defaults();
    let explanation = registry
        .explain(&provider_id, &request)
        .map_err(provider_error)?;

    let payload = serde_json::to_string(&explanation).map_err(|e| db_error(e.to_string()))?;
    db.execute(
        "INSERT OR REPLACE INTO explanations (id, created_at, provider_id, subject, payload_json) VALUES (?1,?2,?3,?4,?5)",
        params![
            explanation.id.clone(),
            explanation.generated_at.clone(),
            explanation.provider_id.clone(),
            explanation.subject.clone(),
            payload
        ],
    )
    .map_err(db_error)?;

    audit(
        db,
        "intelligence.explain",
        Some(&explanation.id),
        json!({
            "provider_id": explanation.provider_id,
            "provider_kind": explanation.provider_kind,
            "uses_network": explanation.uses_network,
            "evidence_count": request.evidence.len(),
            "claim_count": explanation.claims.len(),
            "report_id": report_value.as_ref().and_then(|r| r.get("id")).and_then(|v| v.as_str()),
            "failure_id": failure_value.as_ref().and_then(|r| r.get("id")).and_then(|v| v.as_str()),
            "shader_diagnosis_id": shader_value.as_ref().and_then(|r| r.get("id")).and_then(|v| v.as_str()),
        }),
    );

    serde_json::to_value(&explanation).map_err(|e| ("SERIALIZE_ERROR".into(), e.to_string(), None))
}

fn handle_intelligence_list_explanations(db: &Connection) -> HandlerResult {
    let rows = payload_list(
        db,
        "SELECT payload_json FROM explanations ORDER BY created_at DESC LIMIT 50",
    )?;
    Ok(json!({ "explanations": rows }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn new_state() -> AppState {
        let db = Connection::open_in_memory().unwrap();
        init_db(&db).unwrap();
        AppState { db }
    }

    fn call(state: &mut AppState, method: &str, params: Value) -> Response {
        let line = json!({
            "id": "t",
            "version": PROTOCOL_VERSION,
            "method": method,
            "params": params
        })
        .to_string();
        let req = parse_request(&line).unwrap();
        handle_request(state, &req)
    }

    fn ok(res: Response) -> Value {
        assert!(res.ok, "expected ok, got error: {:?}", res.error);
        res.result.unwrap()
    }

    fn err_code(res: Response) -> String {
        assert!(!res.ok, "expected error, got result: {:?}", res.result);
        res.error.unwrap().code
    }

    fn baseline_payload(experiment_id: &str) -> Value {
        json!({
            "id": "baseline1",
            "experiment_id": experiment_id,
            "game_id": "game1",
            "hardware_snapshot_id": "hw1",
            "fps_average": 25.0,
            "stutters_detected": 3,
            "completed": true,
            "snapshots": [
                { "id": "s1", "fps_average": 25.0, "frame_time_avg_ms": 60.0 },
                { "id": "s2", "fps_average": 25.0, "frame_time_avg_ms": 60.0 }
            ]
        })
    }

    fn sample_report() -> Value {
        json!({
            "id": "report1",
            "game_name": "Game.exe",
            "game_path": "/g/Game.exe",
            "warnings": [
                "Host has less than 8GB memory; expect severe limitations for modern games.",
                "Host is on battery power; expect reduced performance."
            ],
            "blockers": [],
            "evidence": ["Binary: PE32+ x86_64"]
        })
    }

    #[test]
    fn autolab_experiment_lifecycle_persists_across_requests() {
        let mut state = new_state();

        let exp = ok(call(
            &mut state,
            "autolab.create_experiment",
            json!({
                "name": "DXVK vs D3DMetal",
                "experiment_type": "ABTest",
                "game_id": "game1",
                "hardware_snapshot_id": "hw1"
            }),
        ));
        let exp_id = exp["id"].as_str().unwrap().to_string();
        assert_eq!(exp["status"], "Draft");

        let cfg_a = ok(call(
            &mut state,
            "autolab.add_configuration",
            json!({ "experiment_id": exp_id, "name": "Wine + DXVK", "graphics_backend": "dxvk" }),
        ));
        let cfg_a_id = cfg_a["configuration_id"].as_str().unwrap().to_string();
        let cfg_b = ok(call(
            &mut state,
            "autolab.add_configuration",
            json!({ "experiment_id": exp_id, "name": "Wine + D3DMetal", "graphics_backend": "d3dmetal" }),
        ));
        let cfg_b_id = cfg_b["configuration_id"].as_str().unwrap().to_string();
        assert_ne!(cfg_a_id, cfg_b_id);

        let started = ok(call(
            &mut state,
            "autolab.start_experiment",
            json!({ "experiment_id": exp_id }),
        ));
        assert_eq!(started["status"], "running");

        let result_a = ok(call(
            &mut state,
            "autolab.add_result",
            json!({
                "experiment_id": exp_id,
                "game_id": "game1",
                "hardware_snapshot_id": "hw1",
                "graphics_backend": "dxvk",
                "snapshots": [
                    { "id": "a1", "fps_average": 45.0, "frame_time_avg_ms": 22.0 },
                    { "id": "a2", "fps_average": 48.0, "frame_time_avg_ms": 20.0 }
                ]
            }),
        ));
        assert!((result_a["fps_average"].as_f64().unwrap() - 46.5).abs() < 1e-9);
        ok(call(
            &mut state,
            "autolab.add_result",
            json!({
                "experiment_id": exp_id,
                "graphics_backend": "d3dmetal",
                "snapshots": [
                    { "id": "b1", "fps_average": 52.0, "frame_time_avg_ms": 19.0 },
                    { "id": "b2", "fps_average": 55.0, "frame_time_avg_ms": 18.0 }
                ]
            }),
        ));

        let completed = ok(call(
            &mut state,
            "autolab.complete_experiment",
            json!({ "experiment_id": exp_id }),
        ));
        assert_eq!(completed["status"], "completed");

        let fetched = ok(call(
            &mut state,
            "autolab.get_experiment",
            json!({ "id": exp_id }),
        ));
        assert_eq!(fetched["status"], "Completed");
        assert!(fetched["completed_at"].is_string());
        assert_eq!(fetched["configurations"].as_array().unwrap().len(), 2);
        assert_eq!(fetched["results"].as_array().unwrap().len(), 2);

        let listed = ok(call(&mut state, "autolab.list_experiments", json!({})));
        assert_eq!(listed["experiments"].as_array().unwrap().len(), 1);

        // Compare using the persisted results (no hand-written metrics).
        let results = fetched["results"].as_array().unwrap();
        let comp = ok(call(
            &mut state,
            "autolab.compare_ab",
            json!({
                "experiment_id": exp_id,
                "config_a_id": cfg_a_id,
                "config_b_id": cfg_b_id,
                "result_a": results[0],
                "result_b": results[1]
            }),
        ));
        assert_eq!(comp["winner"], "B");
        let fps_delta = comp["fps_delta_percent"].as_f64().unwrap();
        assert!(fps_delta > 0.0);
        assert!(comp["frame_time_delta_percent"].as_f64().unwrap() < 0.0);

        let count: u32 = state
            .db
            .query_row("SELECT COUNT(*) FROM ab_comparisons", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
        let audits: u32 = state
            .db
            .query_row("SELECT COUNT(*) FROM audit_log WHERE action LIKE 'autolab.%'", [], |r| r.get(0))
            .unwrap();
        assert!(audits >= 8);
    }

    #[test]
    fn autolab_enforces_state_machine() {
        let mut state = new_state();
        let exp = ok(call(
            &mut state,
            "autolab.create_experiment",
            json!({ "name": "Guards", "game_id": "g", "hardware_snapshot_id": "h" }),
        ));
        let exp_id = exp["id"].as_str().unwrap().to_string();

        // Cannot start without configurations.
        assert_eq!(
            err_code(call(&mut state, "autolab.start_experiment", json!({ "experiment_id": exp_id }))),
            "INVALID_STATE"
        );
        // Cannot add results while Draft.
        assert_eq!(
            err_code(call(&mut state, "autolab.add_result", json!({ "experiment_id": exp_id }))),
            "INVALID_STATE"
        );
        // Cannot complete while Draft.
        assert_eq!(
            err_code(call(&mut state, "autolab.complete_experiment", json!({ "experiment_id": exp_id }))),
            "INVALID_STATE"
        );

        ok(call(
            &mut state,
            "autolab.add_configuration",
            json!({ "experiment_id": exp_id, "name": "Cfg" }),
        ));
        ok(call(&mut state, "autolab.start_experiment", json!({ "experiment_id": exp_id })));

        // Cannot complete without results, and empty/unmeasured results are rejected.
        assert_eq!(
            err_code(call(&mut state, "autolab.complete_experiment", json!({ "experiment_id": exp_id }))),
            "INVALID_STATE"
        );
        assert_eq!(
            err_code(call(&mut state, "autolab.add_result", json!({ "experiment_id": exp_id }))),
            "INVALID_PARAMS"
        );

        // Cannot add configurations once running.
        assert_eq!(
            err_code(call(
                &mut state,
                "autolab.add_configuration",
                json!({ "experiment_id": exp_id, "name": "Late" })
            )),
            "INVALID_STATE"
        );
        // Unknown experiment / empty name are rejected.
        assert_eq!(
            err_code(call(&mut state, "autolab.get_experiment", json!({ "id": "nope" }))),
            "NOT_FOUND"
        );
        assert_eq!(
            err_code(call(
                &mut state,
                "autolab.create_experiment",
                json!({ "name": "   ", "game_id": "g", "hardware_snapshot_id": "h" })
            )),
            "INVALID_PARAMS"
        );
    }

    #[test]
    fn adaptive_flow_uses_persisted_baseline_for_real_delta() {
        let mut state = new_state();

        // Persist an experiment + baseline benchmark result.
        let exp = ok(call(
            &mut state,
            "autolab.create_experiment",
            json!({ "name": "Adaptive base", "game_id": "game1", "hardware_snapshot_id": "hw1" }),
        ));
        let exp_id = exp["id"].as_str().unwrap().to_string();
        ok(call(
            &mut state,
            "autolab.add_configuration",
            json!({ "experiment_id": exp_id, "name": "Wine + DXVK" }),
        ));
        ok(call(&mut state, "autolab.start_experiment", json!({ "experiment_id": exp_id })));
        ok(call(
            &mut state,
            "autolab.add_result",
            baseline_payload(&exp_id),
        ));

        // Analyze: low memory + battery + low FPS + stutters produce proposals.
        let analyzed = ok(call(
            &mut state,
            "adaptive.analyze_and_propose",
            json!({
                "report": sample_report(),
                "baseline": {
                    "id": "baseline1",
                    "experiment_id": exp_id,
                    "game_id": "game1",
                    "hardware_snapshot_id": "hw1",
                    "fps_average": 25.0,
                    "stutters_detected": 2,
                    "completed": true,
                    "snapshots": baseline_payload(&exp_id)["snapshots"].clone()
                }
            }),
        ));
        let proposals = analyzed["proposals"].as_array().unwrap().clone();
        assert!(proposals.len() >= 3);
        let applicable: Vec<&Value> = proposals
            .iter()
            .filter(|p| p["applicable"].as_bool() == Some(true))
            .collect();
        assert!(!applicable.is_empty());

        let pending = ok(call(&mut state, "adaptive.pending_proposals", json!({})));
        assert_eq!(pending["proposals"].as_array().unwrap().len(), proposals.len());

        // Apply one proposal.
        let chosen = applicable[0].clone();
        let record = ok(call(
            &mut state,
            "adaptive.apply_proposal",
            json!({ "proposal": chosen, "baseline_result_id": "baseline1" }),
        ));
        let record_id = record["id"].as_str().unwrap().to_string();
        assert_eq!(record["status"], "Applied");
        assert!(record["improvement_delta_percent"].is_null());

        // Re-applying the same proposal is rejected.
        assert_eq!(
            err_code(call(
                &mut state,
                "adaptive.apply_proposal",
                json!({ "proposal": chosen, "baseline_result_id": "baseline1" })
            )),
            "INVALID_STATE"
        );

        // Pending excludes the applied proposal.
        let pending = ok(call(&mut state, "adaptive.pending_proposals", json!({})));
        assert_eq!(pending["proposals"].as_array().unwrap().len(), proposals.len() - 1);

        // Validation with incomplete post-change result is rejected.
        assert_eq!(
            err_code(call(
                &mut state,
                "adaptive.validate_optimization",
                json!({ "record_id": record_id, "result": { "id": "post-bad", "fps_average": 40.0 } })
            )),
            "INVALID_STATE"
        );

        // Validation against the persisted baseline computes a real delta: (30-25)/25 = 20%.
        let validated = ok(call(
            &mut state,
            "adaptive.validate_optimization",
            json!({
                "record_id": record_id,
                "result": { "id": "post-good", "fps_average": 30.0, "completed": true }
            }),
        ));
        assert_eq!(validated["status"], "validated");
        assert_eq!(validated["baseline_available"], true);
        let delta = validated["improvement_delta_percent"].as_f64().unwrap();
        assert!((delta - 20.0).abs() < 1e-9, "delta was {delta}");

        let records = ok(call(&mut state, "adaptive.get_records", json!({})));
        let records = records["records"].as_array().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["status"], "Validated");
        assert_eq!(records[0]["post_change_result_id"], "post-good");

        // Revert and verify persistence.
        let reverted = ok(call(
            &mut state,
            "adaptive.revert_optimization",
            json!({ "record_id": record_id }),
        ));
        assert_eq!(reverted["status"], "reverted");
        assert!(reverted["record"]["reverted_at"].is_string());

        // Reverting twice is rejected.
        assert_eq!(
            err_code(call(
                &mut state,
                "adaptive.revert_optimization",
                json!({ "record_id": record_id })
            )),
            "INVALID_STATE"
        );

        let records = ok(call(&mut state, "adaptive.get_records", json!({})));
        assert_eq!(records["records"][0]["status"], "Reverted");
        // Reverting does not make the proposal pending again.
        let pending = ok(call(&mut state, "adaptive.pending_proposals", json!({})));
        assert_eq!(pending["proposals"].as_array().unwrap().len(), proposals.len() - 1);
    }

    #[test]
    fn adaptive_validation_without_stored_baseline_does_not_fabricate_delta() {
        let mut state = new_state();
        let analyzed = ok(call(
            &mut state,
            "adaptive.analyze_and_propose",
            json!({
                "report": sample_report(),
                "baseline": baseline_payload("exp1")
            }),
        ));
        let proposals = analyzed["proposals"].as_array().unwrap().clone();
        let chosen = proposals
            .iter()
            .find(|p| p["applicable"].as_bool() == Some(true))
            .unwrap()
            .clone();
        let record = ok(call(
            &mut state,
            "adaptive.apply_proposal",
            json!({ "proposal": chosen, "baseline_result_id": "missing-baseline" }),
        ));
        let validated = ok(call(
            &mut state,
            "adaptive.validate_optimization",
            json!({
                "record_id": record["id"],
                "result": { "id": "post-good", "fps_average": 30.0, "completed": true }
            }),
        ));
        assert_eq!(validated["baseline_available"], false);
        assert!(validated["improvement_delta_percent"].is_null());
    }

    // ----- Phase 6: Intelligence Layer -----

    fn sample_intelligence_report() -> Value {
        json!({
            "id": "rep-1",
            "game_name": "Game.exe",
            "game_path": "/g/Game.exe",
            "status": "Not Working (predicted)",
            "verdict": "Diagnostic indicates likely blockers. Do not assume playability. Execution was not tested.",
            "confidence": "low",
            "recommended_runtime": null,
            "recommended_graphics_backend": { "value": "DXVK", "reason": "DX11 detected", "confidence": "low" },
            "recommended_profile": "Balanced",
            "blockers": ["Possible anti-cheat signal detected. Anti-cheat often prevents compatibility layers from working. Not bypassed by NOVA."],
            "warnings": ["No compatible runtime detected (Wine/CrossOver/GPTK/Whisky). NOVA cannot launch this game yet."],
            "evidence": ["Binary: PE32+ x86_64", "Engine: Unity (confidence: high)"],
            "execution_tested": false,
            "created_at": "2026-12-26T00:00:00Z"
        })
    }

    fn insert_report(state: &mut AppState, report: &Value) {
        state
            .db
            .execute(
                "INSERT OR REPLACE INTO reports (id, game_id, game_dna_id, hardware_snapshot_id, status, confidence, created_at, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                rusqlite::params![
                    report["id"].as_str().unwrap(),
                    "game1",
                    "dna1",
                    "hw1",
                    report["status"].as_str().unwrap_or("Unknown"),
                    report["confidence"].as_str().unwrap_or("low"),
                    report["created_at"].as_str().unwrap_or("now"),
                    report.to_string()
                ],
            )
            .unwrap();
    }

    #[test]
    fn intelligence_classifies_failure_from_saved_report_and_persists() {
        let mut state = new_state();
        let report = sample_intelligence_report();
        insert_report(&mut state, &report);

        let analysis = ok(call(
            &mut state,
            "intelligence.classify_failure",
            json!({ "report_id": "rep-1" }),
        ));
        assert_eq!(analysis["primary_category"], "MissingRuntime");
        assert_eq!(analysis["confidence"], "high");
        let cats: Vec<&str> = analysis["classifications"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| m["category"].as_str())
            .collect();
        assert!(cats.contains(&"AntiCheatBlocked"));
        assert!(cats.contains(&"MissingRuntime"));
        let anti = analysis["classifications"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["category"] == "AntiCheatBlocked")
            .unwrap();
        assert_eq!(anti["rule_id"], "anticheat-generic");
        assert_eq!(anti["confidence"], "medium");
        assert!(anti["evidence"][0]["excerpt"]
            .as_str()
            .unwrap()
            .contains("anti-cheat"));

        // Explicit symptoms and exit code combine with the stored report.
        let combined = ok(call(
            &mut state,
            "intelligence.classify_failure",
            json!({
                "report_id": "rep-1",
                "symptoms": ["Failed to compile shader: ps_5_0"],
                "exit_code": 139
            }),
        ));
        let cats: Vec<&str> = combined["classifications"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| m["category"].as_str())
            .collect();
        assert!(cats.contains(&"ShaderCompilation"));
        assert!(cats.contains(&"CrashAtLaunch"));

        let listed = ok(call(&mut state, "intelligence.list_failures", json!({})));
        assert_eq!(listed["classifications"].as_array().unwrap().len(), 2);
        let count: u32 = state
            .db
            .query_row("SELECT COUNT(*) FROM failure_classifications", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 2);
        let audits: u32 = state
            .db
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE action = 'intelligence.classify_failure'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(audits, 2);

        // Guards: no input, unknown report, invalid exit code.
        assert_eq!(
            err_code(call(&mut state, "intelligence.classify_failure", json!({}))),
            "INVALID_PARAMS"
        );
        assert_eq!(
            err_code(call(
                &mut state,
                "intelligence.classify_failure",
                json!({ "report_id": "nope" })
            )),
            "NOT_FOUND"
        );
        assert_eq!(
            err_code(call(
                &mut state,
                "intelligence.classify_failure",
                json!({ "symptoms": ["x"], "exit_code": "abc" })
            )),
            "INVALID_PARAMS"
        );
    }

    #[test]
    fn intelligence_diagnoses_shader_issues_and_persists() {
        let mut state = new_state();
        let catalog = ok(call(&mut state, "intelligence.shader_catalog", json!({})));
        assert!(catalog["issues"].as_array().unwrap().len() >= 6);

        let diagnosis = ok(call(
            &mut state,
            "intelligence.diagnose_shader",
            json!({
                "engine": "Unity",
                "graphics_api": "DirectX 11",
                "backend": "dxvk",
                "symptoms": ["Failed to compile shader: ps_5_0"]
            }),
        ));
        let matches = diagnosis["matches"].as_array().unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["issue_id"], "shader-compile-dx11");
        assert_eq!(matches[0]["confidence"], "medium");
        assert!(matches[0]["matched_symptoms"][0]["excerpt"]
            .as_str()
            .unwrap()
            .contains("ps_5_0"));
        assert!(!matches[0]["candidate_mitigations"]
            .as_array()
            .unwrap()
            .is_empty());

        let no_match = ok(call(
            &mut state,
            "intelligence.diagnose_shader",
            json!({ "symptoms": ["network timeout"] }),
        ));
        assert!(no_match["matches"].as_array().unwrap().is_empty());

        let listed = ok(call(&mut state, "intelligence.list_shader_diagnoses", json!({})));
        assert_eq!(listed["diagnoses"].as_array().unwrap().len(), 2);
        let audits: u32 = state
            .db
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE action = 'intelligence.diagnose_shader'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(audits, 2);
        assert_eq!(
            err_code(call(&mut state, "intelligence.diagnose_shader", json!({}))),
            "INVALID_PARAMS"
        );
    }

    #[test]
    fn intelligence_explanation_cites_evidence_and_is_persisted() {
        let mut state = new_state();
        let providers = ok(call(&mut state, "intelligence.providers", json!({})));
        let providers = providers["providers"].as_array().unwrap();
        assert_eq!(providers.len(), 1);
        assert_eq!(providers[0]["id"], "local-evidence");
        assert_eq!(providers[0]["kind"], "local");
        assert_eq!(providers[0]["requires_network"], false);

        let rules = ok(call(&mut state, "intelligence.failure_rules", json!({})));
        assert!(rules["rules"].as_array().unwrap().len() >= 10);

        let report = sample_intelligence_report();
        let analysis = ok(call(
            &mut state,
            "intelligence.classify_failure",
            json!({ "report": report }),
        ));
        let failure_id = analysis["id"].as_str().unwrap().to_string();

        let diagnosis = ok(call(
            &mut state,
            "intelligence.diagnose_shader",
            json!({
                "engine": "Unity",
                "graphics_api": "dx11",
                "backend": "dxvk",
                "symptoms": ["Failed to compile shader"]
            }),
        ));
        let shader_id = diagnosis["id"].as_str().unwrap().to_string();

        // Store a measured baseline result in AutoLab so the explanation can cite it.
        let exp = ok(call(
            &mut state,
            "autolab.create_experiment",
            json!({ "name": "Intel base", "game_id": "game1", "hardware_snapshot_id": "hw1" }),
        ));
        let exp_id = exp["id"].as_str().unwrap().to_string();
        ok(call(
            &mut state,
            "autolab.add_configuration",
            json!({ "experiment_id": exp_id, "name": "Wine + DXVK" }),
        ));
        ok(call(
            &mut state,
            "autolab.start_experiment",
            json!({ "experiment_id": exp_id }),
        ));
        let benchmark = ok(call(
            &mut state,
            "autolab.add_result",
            json!({
                "experiment_id": exp_id,
                "graphics_backend": "dxvk",
                "fps_average": 46.5,
                "frame_time_avg_ms": 21.5,
                "completed": true,
                "source": "unit-test",
                "confidence": "low"
            }),
        ));
        let benchmark_id = benchmark["result_id"].as_str().unwrap().to_string();

        let explanation = ok(call(
            &mut state,
            "intelligence.explain",
            json!({
                "report": report,
                "failure_id": failure_id,
                "shader_diagnosis_id": shader_id,
                "benchmark_result_id": benchmark_id,
                "constraints": ["static analysis only; no execution test"]
            }),
        ));

        assert_eq!(explanation["provider_id"], "local-evidence");
        assert_eq!(explanation["provider_kind"], "local");
        assert_eq!(explanation["uses_network"], false);
        assert!(explanation["subject"].as_str().unwrap().contains("Game.exe"));
        assert!(explanation["summary"]
            .as_str()
            .unwrap()
            .contains("not an execution test"));

        let supporting = explanation["supporting_evidence"].as_array().unwrap();
        let allowed: std::collections::HashSet<&str> = supporting
            .iter()
            .filter_map(|e| e["id"].as_str())
            .collect();
        let sources: Vec<&str> = supporting
            .iter()
            .filter_map(|e| e["source"].as_str())
            .collect();
        for needed in [
            "compatibility_report",
            "failure_classification",
            "shader_catalog",
            "benchmark_result",
        ] {
            assert!(sources.contains(&needed), "missing evidence source {needed}");
        }

        let claims = explanation["claims"].as_array().unwrap();
        assert!(!claims.is_empty());
        for claim in claims {
            let refs = claim["evidence_refs"].as_array().unwrap();
            assert!(!refs.is_empty(), "claim without evidence refs: {claim}");
            for r in refs {
                assert!(allowed.contains(r.as_str().unwrap()), "unknown ref {r}");
            }
        }
        assert!(claims[0]["text"].as_str().unwrap().starts_with("Blocker:"));
        assert!(claims.iter().any(|c| {
            let t = c["text"].as_str().unwrap_or("");
            t.starts_with("Measured:") && t.contains("46.50") && t.contains("21.50")
        }));
        // The local explainer must not invent performance predictions.
        for claim in claims {
            let t = claim["text"].as_str().unwrap().to_lowercase();
            assert!(
                !t.contains("faster") && !t.contains("improvement") && !t.contains("delta"),
                "unexpected speculative claim: {t}"
            );
        }

        let listed = ok(call(&mut state, "intelligence.list_explanations", json!({})));
        assert_eq!(listed["explanations"].as_array().unwrap().len(), 1);
        let count: u32 = state
            .db
            .query_row("SELECT COUNT(*) FROM explanations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
        let audits: u32 = state
            .db
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE action = 'intelligence.explain'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(audits, 1);

        // Policy / input guards: no evidence, unknown provider, unknown ids,
        // invalid extra evidence.
        assert_eq!(
            err_code(call(&mut state, "intelligence.explain", json!({}))),
            "INVALID_PARAMS"
        );
        assert_eq!(
            err_code(call(
                &mut state,
                "intelligence.explain",
                json!({ "report": report, "provider_id": "remote-gpt" })
            )),
            "UNKNOWN_PROVIDER"
        );
        assert_eq!(
            err_code(call(
                &mut state,
                "intelligence.explain",
                json!({ "report": report, "benchmark_result_id": "missing" })
            )),
            "NOT_FOUND"
        );
        assert_eq!(
            err_code(call(
                &mut state,
                "intelligence.explain",
                json!({
                    "extra_evidence": [
                        { "id": "x", "source": "test", "kind": "fact", "text": "   " }
                    ]
                })
            )),
            "INVALID_PARAMS"
        );
    }
}
