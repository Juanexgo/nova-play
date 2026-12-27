use chrono::Utc;
use nova_adaptive::{
    AdaptiveError, OptimizationProposal, OptimizationRecord, PerformanceAutopilot,
};
use nova_ai::{
    list_local_models, EvidenceItem, ExplanationRequest, LocalLlmConfig, ProviderError,
    ProviderRegistry, LOCAL_PROVIDER_ID,
};
use nova_autolab::{
    Experiment, ExperimentConfiguration, ExperimentEngine, ExperimentStatus,
};
use nova_benchmark::{analyze_frame_log, BenchmarkError};
use nova_compatibility::{generate as generate_report, CompatibilityReport, Recommendation};
use nova_failure_intelligence::{
    classify as classify_failure, rule_catalog as failure_rule_catalog, FailureInput,
};
use nova_game_intelligence::scan_folder;
use nova_hardware::collect as collect_hardware;
use nova_ipc::{parse_request, Response, PROTOCOL_VERSION};
use nova_network::{
    build_passport, canonical_json_bytes, evaluate_profile_trust, parse_passport, sha256_hex,
    validate_profile, validate_public_key_hex, CommunityProfile, NetworkError, PassportDiagnostic,
    PassportDraft, PassportGame, PassportHost, PassportRecommendation, ProfileTrust,
    TrustedKeyRecord, MAX_LIST_ITEMS, MAX_SHORT_CHARS, MAX_TEXT_CHARS,
};
use nova_performance::BenchmarkResult;
use nova_runtime::{
    discover as discover_runtimes, new_registry, probe_backends, request_stop, shutdown_all,
    spawn_launch, validate_executable, validate_extra_args, LaunchRegistry, LaunchResult,
    LaunchSpec, MAX_LAUNCH_TIMEOUT_SECS,
};
use nova_shader_intelligence::{
    catalog as shader_issue_catalog, diagnose as diagnose_shader_issues, ShaderDiagnosisInput,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use uuid::Uuid;

type HandlerError = (String, String, Option<Value>);
type HandlerResult = Result<Value, HandlerError>;

struct AppState {
    db: Connection,
    db_path: PathBuf,
    launches: LaunchRegistry,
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
    let _ = db.busy_timeout(Duration::from_secs(3));
    if let Err(e) = init_db(&db) {
        eprintln!("nova-core: failed to init db: {e}");
        std::process::exit(1);
    }
    // Lanzamentos que quedaron en "running" dun proceso anterior que morreu
    // sen pechar: márcanse honestamente como fallidos.
    let _ = db.execute(
        "UPDATE launches SET status='failed', ended_at=?1, error=COALESCE(error, 'nova-core stopped before this launch finished') WHERE status='running'",
        params![Utc::now().to_rfc3339()],
    );

    log::info!("nova-core started, db={}", db_path.display());
    let mut state = AppState {
        db,
        db_path,
        launches: new_registry(),
    };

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
    // Ao pechar o core, sinala todos os lanzamentos activos (SIGTERM ao
    // grupo) para non deixar procesos orfos.
    let active = shutdown_all(&state.launches);
    if active > 0 {
        log::info!("nova-core closing: requested stop for {active} active launch(es)");
        std::thread::sleep(Duration::from_millis(500));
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
         CREATE TABLE IF NOT EXISTS passports (id TEXT PRIMARY KEY, created_at TEXT NOT NULL, cached_at TEXT NOT NULL, origin TEXT NOT NULL, game_fingerprint TEXT NOT NULL, game_name TEXT NOT NULL, report_id TEXT, digest TEXT NOT NULL, payload_json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS community_profiles (id TEXT PRIMARY KEY, imported_at TEXT NOT NULL, game_fingerprint TEXT NOT NULL, game_name TEXT NOT NULL, outcome TEXT NOT NULL, execution_tested INTEGER NOT NULL, signature_status TEXT NOT NULL, trust_level TEXT NOT NULL, key_id TEXT, profile_hash TEXT NOT NULL, trust_json TEXT NOT NULL, payload_json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS trusted_keys (key_id TEXT PRIMARY KEY, public_key_hex TEXT NOT NULL, label TEXT, added_at TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS launches (id TEXT PRIMARY KEY, game_id TEXT NOT NULL, game_name TEXT NOT NULL, game_path TEXT NOT NULL, runtime_executable TEXT NOT NULL, runtime_kind TEXT, prefix_dir TEXT NOT NULL, extra_args_json TEXT NOT NULL, status TEXT NOT NULL, pid INTEGER, started_at TEXT NOT NULL, ended_at TEXT, duration_ms INTEGER, exit_code INTEGER, signal INTEGER, stdout_tail TEXT, stderr_tail TEXT, peak_rss_bytes INTEGER, peak_cpu_percent REAL, avg_cpu_percent REAL, samples INTEGER, error TEXT);
         INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES (2, datetime('now'));
         INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES (3, datetime('now'));
         INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES (4, datetime('now'));
         INSERT OR IGNORE INTO schema_migrations(version, applied_at) VALUES (5, datetime('now'));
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

fn get_setting(db: &Connection, key: &str) -> Option<String> {
    db.query_row(
        "SELECT value FROM settings WHERE key=?1",
        params![key],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
}

fn set_setting(db: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO settings(key, value, updated_at) VALUES (?1,?2,?3) ON CONFLICT(key) DO UPDATE SET value=excluded.value, updated_at=excluded.updated_at",
        params![key, value, Utc::now().to_rfc3339()],
    )?;
    Ok(())
}

fn delete_setting(db: &Connection, key: &str) -> rusqlite::Result<()> {
    db.execute("DELETE FROM settings WHERE key=?1", params![key])?;
    Ok(())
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
        "intelligence.providers" => handle_intelligence_providers(&state.db),
        "intelligence.llm_status" => handle_intelligence_llm_status(&state.db),
        "intelligence.set_llm_model" => {
            handle_intelligence_set_llm_model(&mut state.db, &req.params)
        }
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
        // Compatibility Network (Phase 7)
        "network.export_passport" => handle_network_export_passport(&mut state.db, &req.params),
        "network.import_passport" => handle_network_import_passport(&mut state.db, &req.params),
        "network.list_passports" => handle_network_list_passports(&state.db),
        "network.delete_passport" => handle_network_delete_passport(&mut state.db, &req.params),
        "network.import_profile" => handle_network_import_profile(&mut state.db, &req.params),
        "network.list_profiles" => handle_network_list_profiles(&state.db, &req.params),
        "network.delete_profile" => handle_network_delete_profile(&mut state.db, &req.params),
        "network.trusted_keys" => handle_network_trusted_keys(&state.db),
        "network.add_trusted_key" => handle_network_add_trusted_key(&mut state.db, &req.params),
        "network.remove_trusted_key" => {
            handle_network_remove_trusted_key(&mut state.db, &req.params)
        }
        // Tested launch + monitoring (M9) and frame-log analysis (M10)
        "launch.start" => handle_launch_start(
            &mut state.db,
            &state.db_path,
            &state.launches,
            &req.params,
        ),
        "launch.stop" => handle_launch_stop(&state.db, &state.launches, &req.params),
        "launch.status" => handle_launch_status(&state.db, &req.params),
        "launch.list" => handle_launch_list(&state.db, &req.params),
        "benchmark.analyze_frame_log" => {
            handle_benchmark_analyze_frame_log(&mut state.db, &req.params)
        }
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

const LLM_MODEL_SETTING: &str = "llm.model";

fn stored_llm_model(db: &Connection) -> Option<String> {
    get_setting(db, LLM_MODEL_SETTING)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn env_llm_model() -> Option<String> {
    std::env::var("NOVA_LLM_MODEL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Rexistro de provedores para esta base de datos: `local-evidence` sempre, e
/// `local-llm` co modelo de `NOVA_LLM_MODEL` ou, se non está definido, co
/// modelo de Ollama escollido na UI e gardado en `settings`.
fn provider_registry(db: &Connection) -> ProviderRegistry {
    let stored = stored_llm_model(db);
    ProviderRegistry::with_defaults_and_model(stored.as_deref())
}

fn handle_intelligence_providers(db: &Connection) -> HandlerResult {
    let registry = provider_registry(db);
    let providers: Vec<Value> = registry
        .list()
        .into_iter()
        .map(|p| serde_json::to_value(p).unwrap_or(json!({})))
        .collect();
    Ok(json!({ "providers": providers }))
}

fn llm_status_payload(db: &Connection) -> Value {
    let env_model = env_llm_model();
    let stored_model = stored_llm_model(db);
    let effective_model = env_model.clone().or_else(|| stored_model.clone());
    let source = if env_model.is_some() {
        "env"
    } else if stored_model.is_some() {
        "stored"
    } else {
        "none"
    };
    // Sonda de só lectura ao servidor local (Ollama /api/tags ou /models).
    let probe = LocalLlmConfig::probe_config(stored_model.as_deref());
    let (server_reachable, models, probe_error) = match list_local_models(&probe) {
        Ok(models) => (
            true,
            serde_json::to_value(models).unwrap_or_else(|_| json!([])),
            None,
        ),
        Err(e) => (false, json!([]), Some(e)),
    };
    let api = match probe.api {
        nova_ai::LocalLlmApi::Ollama => "ollama",
        nova_ai::LocalLlmApi::OpenAiCompatible => "openai",
    };
    let mut notes = vec![
        "Local LLM is optional: only a server listening on 127.0.0.1 / localhost / ::1 is ever contacted; no cloud endpoint is supported.".to_string(),
        "NOVA never downloads models or starts Ollama; start it yourself (e.g. 'ollama serve') and install a model (e.g. 'ollama pull qwen3:4b-instruct-2507-q4_K_M').".to_string(),
    ];
    if env_model.is_some() {
        let mut note = "NOVA_LLM_MODEL is set in the environment and has priority over the model selected in the app.".to_string();
        if let Some(stored) = &stored_model {
            if Some(stored) != env_model.as_ref() {
                note.push_str(&format!(
                    " The saved selection '{stored}' is kept but not used while the environment variable is set."
                ));
            }
        }
        notes.push(note);
    }
    if effective_model.is_none() {
        notes.push(
            "No local model is configured yet: pick an installed model from the list (or set NOVA_LLM_MODEL)."
                .to_string(),
        );
    }
    let recommended_model = models
        .as_array()
        .and_then(|arr| {
            arr.iter().find_map(|m| {
                let name = m.get("name").and_then(|v| v.as_str())?;
                let n = name.to_ascii_lowercase();
                let good = (n.contains("qwen") && n.contains("instruct")) || n.contains("instruct");
                let bad = n.contains("llama3.2") && !n.contains("instruct");
                if good && !bad { Some(name.to_string()) } else { None }
            }).or_else(|| {
                // Fall back to first non-empty model name.
                arr.iter().find_map(|m| m.get("name").and_then(|v| v.as_str()).map(|s| s.to_string()))
            })
        });
    json!({
        "env_model": env_model,
        "stored_model": stored_model,
        "effective_model": effective_model,
        "recommended_model": recommended_model,
        "source": source,
        "api": api,
        "base_url": probe.base_url,
        "timeout_secs": probe.timeout_secs,
        "server_reachable": server_reachable,
        "models": models,
        "probe_error": probe_error,
        "provider_available": effective_model.is_some(),
        "notes": notes,
    })
}

fn handle_intelligence_llm_status(db: &Connection) -> HandlerResult {
    Ok(llm_status_payload(db))
}

fn handle_intelligence_set_llm_model(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let model_value = params_val
        .get("model")
        .ok_or_else(|| invalid_params("Missing 'model' (a model name string or null to clear)"))?;
    let new_model: Option<String> = match model_value {
        Value::Null => None,
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                None
            } else {
                if t.chars().count() > 200 {
                    return Err(invalid_params(
                        "model name must be at most 200 characters",
                    ));
                }
                if t.chars().any(|c| c.is_whitespace() || c.is_control()) {
                    return Err(invalid_params(
                        "model name must not contain whitespace or control characters",
                    ));
                }
                Some(t.to_string())
            }
        }
        _ => return Err(invalid_params("'model' must be a string or null")),
    };
    match &new_model {
        Some(model) => set_setting(db, LLM_MODEL_SETTING, model).map_err(db_error)?,
        None => delete_setting(db, LLM_MODEL_SETTING).map_err(db_error)?,
    }
    audit(
        db,
        "intelligence.set_llm_model",
        Some(LLM_MODEL_SETTING),
        json!({ "model": new_model, "cleared": new_model.is_none() }),
    );
    Ok(llm_status_payload(db))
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

    let registry = provider_registry(db);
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

// ----- Compatibility Network helpers + handlers (Phase 7) -----

fn network_error(e: NetworkError) -> HandlerError {
    match e {
        NetworkError::InvalidFormat(msg) => ("INVALID_FORMAT".into(), msg, None),
        NetworkError::IntegrityMismatch { expected, actual } => (
            "INTEGRITY_MISMATCH".into(),
            "Passport integrity digest does not match its content; the file was modified or corrupted".into(),
            Some(json!({ "expected_digest": expected, "computed_digest": actual })),
        ),
        NetworkError::InvalidSignature(msg) => ("INVALID_SIGNATURE".into(), msg, None),
        NetworkError::InvalidKey(msg) => ("INVALID_KEY".into(), msg, None),
        NetworkError::InvalidInput(msg) => ("INVALID_PARAMS".into(), msg, None),
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

fn clean_opt_text(v: Option<&str>, max: usize) -> Option<String> {
    v.map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| truncate_chars(s, max))
}

fn clean_text_list(items: &[String], max_items: usize) -> Vec<String> {
    items
        .iter()
        .filter_map(|s| clean_opt_text(Some(s.as_str()), MAX_TEXT_CHARS))
        .take(max_items)
        .collect()
}

fn is_fingerprint_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn str_field<'a>(v: &'a Value, pointer: &str) -> Option<&'a str> {
    v.pointer(pointer)
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn load_game_row_by_id(db: &Connection, game_id: &str) -> Option<(String, String, u64, Value)> {
    let mut stmt = db
        .prepare("SELECT fingerprint_sha256, display_name, size_bytes, payload_json FROM games WHERE id = ?1 LIMIT 1")
        .ok()?;
    stmt.query_row(params![game_id], |r| {
        Ok((
            r.get::<_, Option<String>>(0)?.unwrap_or_default(),
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?.max(0) as u64,
            r.get::<_, String>(3)?,
        ))
    })
    .ok()
    .map(|(fp, name, size, payload)| {
        (fp, name, size, serde_json::from_str(&payload).unwrap_or(Value::Null))
    })
}

fn load_game_row_by_dna_id(
    db: &Connection,
    dna_id: &str,
) -> Option<(String, String, String, u64, Value)> {
    let mut stmt = db
        .prepare("SELECT g.id, g.fingerprint_sha256, g.display_name, g.size_bytes, g.payload_json FROM game_dna d JOIN games g ON g.id = d.game_id WHERE d.id = ?1 LIMIT 1")
        .ok()?;
    stmt.query_row(params![dna_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?.max(0) as u64,
            r.get::<_, String>(4)?,
        ))
    })
    .ok()
    .map(|(id, fp, name, size, payload)| {
        (
            id,
            fp,
            name,
            size,
            serde_json::from_str(&payload).unwrap_or(Value::Null),
        )
    })
}

fn load_game_row_by_path(
    db: &Connection,
    path: &str,
) -> Option<(String, String, String, u64, Value)> {
    let mut stmt = db
        .prepare("SELECT id, fingerprint_sha256, display_name, size_bytes, payload_json FROM games WHERE path = ?1 ORDER BY last_seen_at DESC LIMIT 1")
        .ok()?;
    stmt.query_row(params![path], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?.max(0) as u64,
            r.get::<_, String>(4)?,
        ))
    })
    .ok()
    .map(|(id, fp, name, size, payload)| {
        (
            id,
            fp,
            name,
            size,
            serde_json::from_str(&payload).unwrap_or(Value::Null),
        )
    })
}

fn load_dna_payload_by_id(db: &Connection, dna_id: &str) -> Option<Value> {
    if dna_id.trim().is_empty() {
        return None;
    }
    let mut stmt = db
        .prepare("SELECT payload_json FROM game_dna WHERE id = ?1 LIMIT 1")
        .ok()?;
    let payload: String = stmt.query_row(params![dna_id], |r| r.get(0)).ok()?;
    serde_json::from_str(&payload).ok()
}

fn load_dna_payload_for_game(db: &Connection, game_id: &str) -> Option<Value> {
    let mut stmt = db
        .prepare("SELECT payload_json FROM game_dna WHERE game_id = ?1 ORDER BY analyzed_at DESC LIMIT 1")
        .ok()?;
    let payload: String = stmt.query_row(params![game_id], |r| r.get(0)).ok()?;
    serde_json::from_str(&payload).ok()
}

fn load_hardware_value(db: &Connection, snapshot_id: &str) -> Option<Value> {
    if !snapshot_id.trim().is_empty() {
        if let Ok(mut stmt) =
            db.prepare("SELECT payload_json FROM hardware_snapshots WHERE id = ?1 LIMIT 1")
        {
            if let Ok(payload) = stmt.query_row(params![snapshot_id], |r| r.get::<_, String>(0)) {
                if let Ok(v) = serde_json::from_str(&payload) {
                    return Some(v);
                }
            }
        }
    }
    let mut stmt = db
        .prepare("SELECT payload_json FROM hardware_snapshots ORDER BY captured_at DESC LIMIT 1")
        .ok()?;
    let payload: String = stmt.query_row([], |r| r.get(0)).ok()?;
    serde_json::from_str(&payload).ok()
}

fn passport_recommendation(r: Option<&Recommendation>) -> Option<PassportRecommendation> {
    r.map(|r| PassportRecommendation {
        value: truncate_chars(r.value.trim(), MAX_SHORT_CHARS),
        reason: truncate_chars(r.reason.trim(), MAX_TEXT_CHARS),
        confidence: truncate_chars(r.confidence.trim(), 60),
    })
}

fn handle_network_export_passport(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let report_id = opt_clean_str(params_val, "report_id")
        .ok_or_else(|| invalid_params("Missing 'report_id'"))?;
    let include_host = params_val
        .get("include_host")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let report_value = load_report_value(db, &report_id)?;
    let report: CompatibilityReport = serde_json::from_value(report_value)
        .map_err(|e| ("INVALID_STATE".into(), format!("report cannot be exported: {e}"), None))?;
    let report_game_id: Option<String> = db
        .query_row(
            "SELECT game_id FROM reports WHERE id = ?1",
            params![report_id],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()
        .map_err(db_error)?
        .flatten();
    let stored_report_id = if report.id.trim().is_empty() {
        report_id.clone()
    } else {
        report.id.clone()
    };

    // Resolve linked game + DNA (best effort; the fingerprint is mandatory).
    let mut game = None;
    if let Some(ref gid) = report_game_id {
        if let Some(row) = load_game_row_by_id(db, gid) {
            game = Some((gid.clone(), row.0, row.1, row.2, row.3));
        }
    }
    if game.is_none() && !report.game_dna_id.trim().is_empty() {
        game = load_game_row_by_dna_id(db, &report.game_dna_id);
    }
    if game.is_none() && !report.game_path.trim().is_empty() {
        game = load_game_row_by_path(db, &report.game_path);
    }

    let mut dna = load_dna_payload_by_id(db, &report.game_dna_id);
    if dna.is_none() {
        if let Some(ref g) = game {
            dna = load_dna_payload_for_game(db, &g.0);
            if dna.is_none() {
                dna = g.4.get("dna").filter(|v| v.is_object()).cloned();
            }
        }
    }

    let fingerprint = game
        .as_ref()
        .map(|g| g.1.trim().to_string())
        .filter(|f| is_fingerprint_hex(f))
        .or_else(|| {
            dna.as_ref()
                .and_then(|d| str_field(d, "/executable/sha256"))
                .map(|s| s.to_string())
                .filter(|f| is_fingerprint_hex(f))
        })
        .map(|f| f.to_ascii_lowercase())
        .ok_or_else(|| {
            (
                "INVALID_STATE".into(),
                "Cannot export a passport: this report has no linked game fingerprint (and no DNA executable hash). Scan the game folder and generate the diagnostic from the library so the report is linked to the game.".into(),
                None,
            )
        })?;

    let game_name = game
        .as_ref()
        .and_then(|g| clean_opt_text(Some(g.2.as_str()), MAX_SHORT_CHARS))
        .or_else(|| {
            dna.as_ref()
                .and_then(|d| clean_opt_text(str_field(d, "/executable/file_name"), MAX_SHORT_CHARS))
        })
        .or_else(|| clean_opt_text(Some(report.game_name.as_str()), MAX_SHORT_CHARS))
        .unwrap_or_default();
    if game_name.is_empty() {
        return Err((
            "INVALID_STATE".into(),
            "Cannot export a passport: the game name is missing".into(),
            None,
        ));
    }
    let size_bytes = game
        .as_ref()
        .map(|g| g.3)
        .filter(|n| *n > 0)
        .or_else(|| {
            dna.as_ref()
                .and_then(|d| d.pointer("/executable/size_bytes"))
                .and_then(|v| v.as_u64())
        });
    let graphics_apis: Vec<String> = dna
        .as_ref()
        .and_then(|d| d.get("graphics_apis"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let api = item.get("api").and_then(|v| v.as_str())?.trim();
                    if api.is_empty() {
                        return None;
                    }
                    let version = item
                        .get("version")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .unwrap_or("");
                    let label = if version.is_empty() {
                        api.to_string()
                    } else {
                        format!("{api} {version}")
                    };
                    Some(truncate_chars(&label, MAX_SHORT_CHARS))
                })
                .take(50)
                .collect()
        })
        .unwrap_or_default();

    let host = if include_host {
        match load_hardware_value(db, &report.hardware_snapshot_id) {
            Some(h) => PassportHost {
                model_name: clean_opt_text(
                    str_field(&h, "/model_name").or_else(|| str_field(&h, "/model_identifier")),
                    MAX_SHORT_CHARS,
                ),
                cpu_arch: clean_opt_text(str_field(&h, "/cpu/arch"), MAX_SHORT_CHARS),
                gpu_name: clean_opt_text(str_field(&h, "/gpu/name"), MAX_SHORT_CHARS),
                macos_version: clean_opt_text(str_field(&h, "/os/version"), MAX_SHORT_CHARS),
                memory_gb: h
                    .pointer("/memory/total_bytes")
                    .and_then(|v| v.as_u64())
                    .map(|bytes| bytes / (1024 * 1024 * 1024)),
            },
            None => PassportHost::default(),
        }
    } else {
        PassportHost::default()
    };

    let draft = PassportDraft {
        game: PassportGame {
            name: game_name,
            fingerprint_sha256: fingerprint,
            size_bytes,
            arch: clean_opt_text(
                dna.as_ref().and_then(|d| str_field(d, "/binary/arch")),
                MAX_SHORT_CHARS,
            ),
            engine: clean_opt_text(
                dna.as_ref().and_then(|d| str_field(d, "/engine/name")),
                MAX_SHORT_CHARS,
            ),
            engine_confidence: clean_opt_text(
                dna.as_ref().and_then(|d| str_field(d, "/engine/confidence")),
                60,
            ),
            graphics_apis,
        },
        host,
        diagnostic: PassportDiagnostic {
            source_report_id: clean_opt_text(Some(stored_report_id.as_str()), 100)
                .unwrap_or_default(),
            generated_at: clean_opt_text(Some(report.created_at.as_str()), 60)
                .unwrap_or_else(|| Utc::now().to_rfc3339()),
            status: clean_opt_text(Some(report.status.as_str()), 200)
                .unwrap_or_else(|| "Unknown".to_string()),
            verdict: clean_opt_text(Some(report.verdict.as_str()), MAX_TEXT_CHARS)
                .unwrap_or_default(),
            confidence: clean_opt_text(Some(report.confidence.as_str()), 60)
                .unwrap_or_else(|| "low".to_string()),
            recommended_runtime: passport_recommendation(report.recommended_runtime.as_ref()),
            recommended_graphics_backend: passport_recommendation(
                report.recommended_graphics_backend.as_ref(),
            ),
            recommended_profile: clean_opt_text(Some(report.recommended_profile.as_str()), 200)
                .unwrap_or_default(),
            blockers: clean_text_list(&report.blockers, MAX_LIST_ITEMS),
            warnings: clean_text_list(&report.warnings, MAX_LIST_ITEMS),
            evidence: clean_text_list(&report.evidence, MAX_LIST_ITEMS * 2),
            execution_tested: report.execution_tested,
        },
    };

    let passport = build_passport(draft).map_err(|e| {
        (
            "INVALID_STATE".into(),
            format!("cannot seal passport from stored report: {e}"),
            None,
        )
    })?;
    let digest = passport.integrity.digest.clone();
    let payload = serde_json::to_string(&passport).map_err(|e| db_error(e.to_string()))?;
    let cached_at = Utc::now().to_rfc3339();
    db.execute(
        "INSERT OR REPLACE INTO passports (id, created_at, cached_at, origin, game_fingerprint, game_name, report_id, digest, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![
            passport.id,
            passport.created_at,
            cached_at,
            "export",
            passport.game.fingerprint_sha256,
            passport.game.name,
            stored_report_id,
            digest,
            payload
        ],
    )
    .map_err(db_error)?;
    audit(
        db,
        "network.export_passport",
        Some(&passport.id),
        json!({
            "report_id": stored_report_id,
            "digest": digest,
            "game_fingerprint": passport.game.fingerprint_sha256,
            "include_host": include_host
        }),
    );

    Ok(json!({
        "passport": serde_json::to_value(&passport).map_err(|e| db_error(e.to_string()))?,
        "digest": digest,
        "suggested_filename": format!("nova-play-passport-{}.json", passport.id),
        "origin": "export",
        "notes": [
            "Passport sealed with a canonical SHA-256 digest: this detects accidental or casual edits, it is not a signature.",
            "The diagnostic section reflects the stored compatibility report; it is not an execution test and not a new evaluation of your Mac."
        ]
    }))
}

fn handle_network_import_passport(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let value = params_val
        .get("passport")
        .filter(|v| v.is_object())
        .ok_or_else(|| invalid_params("Missing 'passport' object"))?;
    let (passport, digest) = parse_passport(value).map_err(network_error)?;
    let existing_digest: Option<String> = db
        .query_row(
            "SELECT digest FROM passports WHERE id = ?1",
            params![passport.id],
            |r| r.get(0),
        )
        .optional()
        .map_err(db_error)?;
    let already_cached = existing_digest.as_deref() == Some(digest.as_str());
    let replaced_different_content = matches!(&existing_digest, Some(d) if d != &digest);
    let cached_at = Utc::now().to_rfc3339();
    if !already_cached {
        let payload = serde_json::to_string(&passport).map_err(|e| db_error(e.to_string()))?;
        db.execute(
            "INSERT OR REPLACE INTO passports (id, created_at, cached_at, origin, game_fingerprint, game_name, report_id, digest, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                passport.id,
                passport.created_at,
                cached_at,
                "import",
                passport.game.fingerprint_sha256.to_ascii_lowercase(),
                passport.game.name,
                clean_opt_text(Some(passport.diagnostic.source_report_id.as_str()), 100),
                digest,
                payload
            ],
        )
        .map_err(db_error)?;
    }
    audit(
        db,
        "network.import_passport",
        Some(&passport.id),
        json!({
            "digest": digest,
            "game_fingerprint": passport.game.fingerprint_sha256,
            "already_cached": already_cached,
            "replaced_different_content": replaced_different_content
        }),
    );

    Ok(json!({
        "passport": serde_json::to_value(&passport).map_err(|e| db_error(e.to_string()))?,
        "digest": digest,
        "cached": true,
        "already_cached": already_cached,
        "replaced_different_content": replaced_different_content,
        "verification": {
            "integrity": "verified",
            "algorithm": "sha256",
            "signed": false,
            "notes": [
                "Digest verified: the passport content matches its embedded SHA-256 digest.",
                "Passports are not signed: the digest detects accidental or casual edits but does not prove who created the file.",
                "The diagnostic is the exporter's stored report, not a new evaluation of your Mac; the host section describes the exporter's machine."
            ]
        }
    }))
}

fn handle_network_list_passports(db: &Connection) -> HandlerResult {
    let mut stmt = db
        .prepare("SELECT id, created_at, cached_at, origin, game_fingerprint, game_name, report_id, digest, payload_json FROM passports ORDER BY cached_at DESC, id ASC LIMIT 100")
        .map_err(db_error)?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
            ))
        })
        .map_err(db_error)?;
    let mut out: Vec<Value> = Vec::new();
    for row in rows {
        let (id, created_at, cached_at, origin, game_fingerprint, game_name, report_id, digest, payload) =
            row.map_err(db_error)?;
        let passport: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
        out.push(json!({
            "id": id,
            "created_at": created_at,
            "cached_at": cached_at,
            "origin": origin,
            "game_fingerprint": game_fingerprint,
            "game_name": game_name,
            "report_id": report_id,
            "digest": digest,
            "passport": passport,
        }));
    }
    let count = out.len();
    Ok(json!({ "passports": out, "count": count }))
}

fn handle_network_delete_passport(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let id = opt_clean_str(params_val, "id")
        .ok_or_else(|| invalid_params("Missing 'id'"))?;
    let deleted = db
        .execute("DELETE FROM passports WHERE id = ?1", params![id])
        .map_err(db_error)?;
    if deleted == 0 {
        return Err(("NOT_FOUND".into(), "Passport not found in local cache".into(), None));
    }
    audit(db, "network.delete_passport", Some(&id), json!({}));
    Ok(json!({ "deleted": true, "id": id }))
}

fn load_trusted_keys(db: &Connection) -> Result<Vec<TrustedKeyRecord>, HandlerError> {
    let mut stmt = db
        .prepare("SELECT key_id, public_key_hex, label, added_at FROM trusted_keys ORDER BY added_at ASC, key_id ASC")
        .map_err(db_error)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(TrustedKeyRecord {
                key_id: r.get(0)?,
                public_key_hex: r.get(1)?,
                label: r.get(2)?,
                added_at: r.get(3)?,
            })
        })
        .map_err(db_error)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(db_error)?);
    }
    Ok(out)
}

fn trust_to_json(trust: &ProfileTrust) -> Value {
    serde_json::to_value(trust).unwrap_or_else(|_| json!({}))
}

fn handle_network_import_profile(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let value = params_val
        .get("profile")
        .filter(|v| v.is_object())
        .ok_or_else(|| invalid_params("Missing 'profile' object"))?;
    let profile: CommunityProfile = serde_json::from_value(value.clone())
        .map_err(|e| ("INVALID_FORMAT".into(), format!("malformed profile JSON: {e}"), None))?;
    validate_profile(&profile).map_err(network_error)?;
    let trusted_keys = load_trusted_keys(db)?;
    let mut trust = evaluate_profile_trust(&profile, &trusted_keys).map_err(network_error)?;
    let profile_value = serde_json::to_value(&profile).map_err(|e| db_error(e.to_string()))?;
    let profile_hash = sha256_hex(&canonical_json_bytes(&profile_value));
    let existing: Option<(String, String)> = db
        .query_row(
            "SELECT profile_hash, imported_at FROM community_profiles WHERE id = ?1",
            params![profile.id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(db_error)?;
    let already_cached = existing
        .as_ref()
        .map(|(hash, _)| hash == &profile_hash)
        .unwrap_or(false);
    let replaced_different_content = existing
        .as_ref()
        .map(|(hash, _)| hash != &profile_hash)
        .unwrap_or(false);
    if replaced_different_content {
        trust.notes.push(
            "Replaced a previously cached profile with the same id but different content; re-check the source and the signature."
                .to_string(),
        );
    }
    let imported_at = if already_cached {
        existing.map(|(_, at)| at).unwrap_or_else(|| Utc::now().to_rfc3339())
    } else {
        Utc::now().to_rfc3339()
    };
    let payload = serde_json::to_string(&profile).map_err(|e| db_error(e.to_string()))?;
    let trust_json = serde_json::to_string(&trust).map_err(|e| db_error(e.to_string()))?;
    db.execute(
        "INSERT OR REPLACE INTO community_profiles (id, imported_at, game_fingerprint, game_name, outcome, execution_tested, signature_status, trust_level, key_id, profile_hash, trust_json, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![
            profile.id,
            imported_at,
            profile.game.fingerprint_sha256.to_ascii_lowercase(),
            profile.game.name,
            profile.outcome,
            profile.execution_tested as i64,
            trust.signature_status,
            trust.trust_level,
            trust.key_id,
            profile_hash,
            trust_json,
            payload
        ],
    )
    .map_err(db_error)?;
    audit(
        db,
        "network.import_profile",
        Some(&profile.id),
        json!({
            "trust_level": trust.trust_level,
            "signature_status": trust.signature_status,
            "key_id": trust.key_id,
            "profile_hash": profile_hash,
            "already_cached": already_cached,
            "replaced_different_content": replaced_different_content
        }),
    );

    Ok(json!({
        "profile": profile_value,
        "trust": trust_to_json(&trust),
        "cached": true,
        "already_cached": already_cached,
        "replaced_different_content": replaced_different_content,
        "profile_hash": profile_hash,
    }))
}

struct CachedProfileRow {
    id: String,
    imported_at: String,
    game_fingerprint: String,
    game_name: String,
    outcome: String,
    execution_tested: i64,
    signature_status: String,
    trust_level: String,
    key_id: Option<String>,
    profile_hash: String,
    trust_json: String,
    payload_json: String,
}

fn cached_profile_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<CachedProfileRow> {
    Ok(CachedProfileRow {
        id: row.get(0)?,
        imported_at: row.get(1)?,
        game_fingerprint: row.get(2)?,
        game_name: row.get(3)?,
        outcome: row.get(4)?,
        execution_tested: row.get(5)?,
        signature_status: row.get(6)?,
        trust_level: row.get(7)?,
        key_id: row.get(8)?,
        profile_hash: row.get(9)?,
        trust_json: row.get(10)?,
        payload_json: row.get(11)?,
    })
}

fn cached_profile_to_json(row: CachedProfileRow) -> Value {
    let trust: Value = serde_json::from_str(&row.trust_json).unwrap_or_else(|_| json!({}));
    let profile: Value = serde_json::from_str(&row.payload_json).unwrap_or(Value::Null);
    json!({
        "id": row.id,
        "imported_at": row.imported_at,
        "game_fingerprint": row.game_fingerprint,
        "game_name": row.game_name,
        "outcome": row.outcome,
        "execution_tested": row.execution_tested != 0,
        "signature_status": row.signature_status,
        "trust_level": row.trust_level,
        "key_id": row.key_id,
        "profile_hash": row.profile_hash,
        "trust": trust,
        "profile": profile,
    })
}

fn handle_network_list_profiles(db: &Connection, params_val: &Value) -> HandlerResult {
    const COLUMNS: &str = "id, imported_at, game_fingerprint, game_name, outcome, execution_tested, signature_status, trust_level, key_id, profile_hash, trust_json, payload_json";
    let filter = match opt_clean_str(params_val, "game_fingerprint") {
        Some(fp) => {
            let lc = fp.to_ascii_lowercase();
            if !is_fingerprint_hex(&lc) {
                return Err(invalid_params(
                    "'game_fingerprint' must be 64 hexadecimal characters",
                ));
            }
            Some(lc)
        }
        None => None,
    };
    let mut out: Vec<Value> = Vec::new();
    if let Some(fp) = filter {
        let sql = format!(
            "SELECT {COLUMNS} FROM community_profiles WHERE lower(game_fingerprint) = ?1 ORDER BY imported_at DESC, id ASC LIMIT 200"
        );
        let mut stmt = db.prepare(&sql).map_err(db_error)?;
        let rows = stmt.query_map(params![fp], cached_profile_from_row).map_err(db_error)?;
        for row in rows {
            out.push(cached_profile_to_json(row.map_err(db_error)?));
        }
    } else {
        let sql = format!(
            "SELECT {COLUMNS} FROM community_profiles ORDER BY imported_at DESC, id ASC LIMIT 200"
        );
        let mut stmt = db.prepare(&sql).map_err(db_error)?;
        let rows = stmt.query_map([], cached_profile_from_row).map_err(db_error)?;
        for row in rows {
            out.push(cached_profile_to_json(row.map_err(db_error)?));
        }
    }
    let count = out.len();
    Ok(json!({ "profiles": out, "count": count }))
}

fn handle_network_delete_profile(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let id = opt_clean_str(params_val, "id")
        .ok_or_else(|| invalid_params("Missing 'id'"))?;
    let deleted = db
        .execute("DELETE FROM community_profiles WHERE id = ?1", params![id])
        .map_err(db_error)?;
    if deleted == 0 {
        return Err(("NOT_FOUND".into(), "Community profile not found in local cache".into(), None));
    }
    audit(db, "network.delete_profile", Some(&id), json!({}));
    Ok(json!({ "deleted": true, "id": id }))
}

fn handle_network_trusted_keys(db: &Connection) -> HandlerResult {
    let keys = load_trusted_keys(db)?;
    let count = keys.len();
    Ok(json!({ "keys": keys, "count": count }))
}

/// Re-evalúa a confianza dos perfís cacheada fronte á lista local de claves.
/// Devolve cantos perfís cambiaron de nivel de confianza/clave.
fn recompute_profile_trust(db: &Connection) -> Result<usize, HandlerError> {
    let trusted_keys = load_trusted_keys(db)?;
    let rows: Vec<(String, String, String, Option<String>)> = {
        let mut stmt = db
            .prepare("SELECT id, payload_json, trust_level, key_id FROM community_profiles")
            .map_err(db_error)?;
        let mapped = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(db_error)?;
        let mut v = Vec::new();
        for row in mapped {
            v.push(row.map_err(db_error)?);
        }
        v
    };
    let mut updated = 0usize;
    for (id, payload, old_level, old_key_id) in rows {
        let trust = match serde_json::from_str::<CommunityProfile>(&payload) {
            Ok(profile) => evaluate_profile_trust(&profile, &trusted_keys).unwrap_or_else(|e| {
                ProfileTrust {
                    signature_status: "invalid".to_string(),
                    trust_level: "unverified".to_string(),
                    key_id: None,
                    notes: vec![format!("Cached profile signature is not valid: {e}")],
                }
            }),
            Err(e) => ProfileTrust {
                signature_status: "invalid".to_string(),
                trust_level: "unverified".to_string(),
                key_id: None,
                notes: vec![format!("Cached profile JSON is corrupt: {e}")],
            },
        };
        if trust.trust_level != old_level || trust.key_id != old_key_id {
            let trust_json = serde_json::to_string(&trust).map_err(|e| db_error(e.to_string()))?;
            db.execute(
                "UPDATE community_profiles SET signature_status = ?1, trust_level = ?2, key_id = ?3, trust_json = ?4 WHERE id = ?5",
                params![trust.signature_status, trust.trust_level, trust.key_id, trust_json, id],
            )
            .map_err(db_error)?;
            updated += 1;
        }
    }
    Ok(updated)
}

fn handle_network_add_trusted_key(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let public_key_hex = opt_clean_str(params_val, "public_key_hex")
        .ok_or_else(|| invalid_params("Missing 'public_key_hex'"))?;
    let (_, key_id, normalized) =
        validate_public_key_hex(&public_key_hex).map_err(network_error)?;
    let label = opt_clean_str(params_val, "label").map(|l| truncate_chars(&l, 100));
    let existing: Option<(String, Option<String>, String)> = db
        .query_row(
            "SELECT public_key_hex, label, added_at FROM trusted_keys WHERE key_id = ?1",
            params![key_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(db_error)?;
    let already_present = existing
        .as_ref()
        .map(|(pk, _, _)| pk.eq_ignore_ascii_case(&normalized))
        .unwrap_or(false);
    let (final_label, added_at) = match existing {
        Some((pk, old_label, old_at)) if pk.eq_ignore_ascii_case(&normalized) => {
            (label.or(old_label), old_at)
        }
        _ => (label, Utc::now().to_rfc3339()),
    };
    db.execute(
        "INSERT OR REPLACE INTO trusted_keys (key_id, public_key_hex, label, added_at) VALUES (?1,?2,?3,?4)",
        params![key_id, normalized, final_label, added_at],
    )
    .map_err(db_error)?;
    let profiles_updated = recompute_profile_trust(db)?;
    let record = TrustedKeyRecord {
        key_id: key_id.clone(),
        public_key_hex: normalized,
        label: final_label,
        added_at,
    };
    audit(
        db,
        "network.add_trusted_key",
        Some(&key_id),
        json!({ "already_present": already_present, "profiles_updated": profiles_updated }),
    );
    Ok(json!({
        "key": record,
        "already_present": already_present,
        "profiles_updated": profiles_updated,
    }))
}

fn handle_network_remove_trusted_key(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let key_id = opt_clean_str(params_val, "key_id")
        .ok_or_else(|| invalid_params("Missing 'key_id'"))?;
    let deleted = db
        .execute("DELETE FROM trusted_keys WHERE key_id = ?1", params![key_id])
        .map_err(db_error)?;
    if deleted == 0 {
        return Err(("NOT_FOUND".into(), "Trusted key not found".into(), None));
    }
    let profiles_updated = recompute_profile_trust(db)?;
    audit(
        db,
        "network.remove_trusted_key",
        Some(&key_id),
        json!({ "profiles_updated": profiles_updated }),
    );
    Ok(json!({
        "removed": true,
        "key_id": key_id,
        "profiles_updated": profiles_updated,
    }))
}

// ----- Tested launch + monitoring (M9) -----

const LAUNCH_COLUMNS: &str = "id, game_id, game_name, game_path, runtime_executable, runtime_kind, prefix_dir, extra_args_json, status, pid, started_at, ended_at, duration_ms, exit_code, signal, stdout_tail, stderr_tail, peak_rss_bytes, peak_cpu_percent, avg_cpu_percent, samples, error";

fn prefix_root(db_path: &Path) -> PathBuf {
    if let Ok(p) = std::env::var("NOVA_PREFIX_ROOT") {
        let t = p.trim();
        if !t.is_empty() {
            return PathBuf::from(t);
        }
    }
    db_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("prefixes")
}

fn launch_row_to_json(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let extra_args_json: String = row.get(7)?;
    let extra_args: Value = serde_json::from_str(&extra_args_json).unwrap_or_else(|_| json!([]));
    Ok(json!({
        "id": row.get::<_, String>(0)?,
        "game_id": row.get::<_, String>(1)?,
        "game_name": row.get::<_, String>(2)?,
        "game_path": row.get::<_, String>(3)?,
        "runtime_executable": row.get::<_, String>(4)?,
        "runtime_kind": row.get::<_, String>(5)?,
        "prefix_dir": row.get::<_, String>(6)?,
        "extra_args": extra_args,
        "status": row.get::<_, String>(8)?,
        "pid": row.get::<_, Option<i64>>(9)?,
        "started_at": row.get::<_, String>(10)?,
        "ended_at": row.get::<_, Option<String>>(11)?,
        "duration_ms": row.get::<_, Option<i64>>(12)?,
        "exit_code": row.get::<_, Option<i64>>(13)?,
        "signal": row.get::<_, Option<i64>>(14)?,
        "stdout_tail": row.get::<_, Option<String>>(15)?,
        "stderr_tail": row.get::<_, Option<String>>(16)?,
        "peak_rss_bytes": row.get::<_, Option<i64>>(17)?,
        "peak_cpu_percent": row.get::<_, Option<f64>>(18)?,
        "avg_cpu_percent": row.get::<_, Option<f64>>(19)?,
        "samples": row.get::<_, Option<i64>>(20)?,
        "error": row.get::<_, Option<String>>(21)?,
    }))
}

fn load_launch(db: &Connection, id: &str) -> Result<Option<Value>, HandlerError> {
    let sql = format!("SELECT {LAUNCH_COLUMNS} FROM launches WHERE id=?1");
    db.query_row(&sql, params![id], launch_row_to_json)
        .optional()
        .map_err(db_error)
}

/// Executa o xogo mediante o binario de runtime escollido polo usuario:
/// prefixo propio (`WINEPREFIX`), argumentos validados, sen shell, e
/// monitorización de proceso/fíos nun fío aparte que rexistra o resultado.
fn handle_launch_start(
    db: &mut Connection,
    db_path: &Path,
    launches: &LaunchRegistry,
    params_val: &Value,
) -> HandlerResult {
    let game_id = opt_clean_str(params_val, "game_id")
        .ok_or_else(|| invalid_params("Missing 'game_id'"))?;
    if game_id.len() > 100
        || !game_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(invalid_params("Invalid 'game_id'"));
    }
    let (game_path_str, game_name): (String, String) = db
        .query_row(
            "SELECT path, display_name FROM games WHERE id=?1",
            params![game_id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(db_error)?
        .ok_or_else(|| {
            (
                "NOT_FOUND".to_string(),
                format!("Game '{game_id}' was not found in the library"),
                None,
            )
        })?;
    let game_path = PathBuf::from(&game_path_str);
    if !game_path.is_file() {
        return Err((
            "INVALID_STATE".to_string(),
            "The game executable no longer exists at its scanned path; rescan the folder".to_string(),
            None,
        ));
    }
    if !game_path_str.to_ascii_lowercase().ends_with(".exe") {
        return Err((
            "INVALID_STATE".to_string(),
            "Only scanned Windows .exe games can be launched".to_string(),
            None,
        ));
    }

    let runtime_executable = opt_clean_str(params_val, "runtime_executable")
        .ok_or_else(|| invalid_params("Missing 'runtime_executable' (path to a user-installed Wine-compatible runtime binary)"))?;
    if runtime_executable.chars().count() > 1024 {
        return Err(invalid_params("'runtime_executable' is too long"));
    }
    if !Path::new(&runtime_executable).is_absolute() {
        return Err(invalid_params(
            "'runtime_executable' must be an absolute path",
        ));
    }
    validate_executable(Path::new(&runtime_executable))
        .map_err(|e| invalid_params(format!("runtime executable is not runnable: {e}")))?;

    let extra_args: Vec<String> = match params_val.get("extra_args") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(arr)) => {
            let mut v = Vec::with_capacity(arr.len());
            for (i, item) in arr.iter().enumerate() {
                let s = item
                    .as_str()
                    .ok_or_else(|| invalid_params(format!("extra_args[{i}] must be a string")))?;
                v.push(s.to_string());
            }
            v
        }
        Some(_) => return Err(invalid_params("'extra_args' must be an array of strings")),
    };
    let extra_args = validate_extra_args(&extra_args).map_err(invalid_params)?;

    let timeout_secs: Option<u64> = match params_val.get("timeout_secs") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let n = v
                .as_u64()
                .ok_or_else(|| invalid_params("'timeout_secs' must be a positive integer"))?;
            if n == 0 || n > MAX_LAUNCH_TIMEOUT_SECS {
                return Err(invalid_params(format!(
                    "'timeout_secs' must be between 1 and {MAX_LAUNCH_TIMEOUT_SECS}"
                )));
            }
            Some(n)
        }
    };
    let runtime_kind = clean_opt_text(
        params_val.get("runtime_kind").and_then(|v| v.as_str()),
        40,
    )
    .unwrap_or_else(|| "unknown".to_string());

    let launch_id = Uuid::new_v4().to_string();
    let started_at = Utc::now().to_rfc3339();
    let prefix_dir = prefix_root(db_path).join(&game_id);
    let extra_args_json = serde_json::to_string(&extra_args).unwrap_or_else(|_| "[]".into());
    db.execute(
        "INSERT INTO launches (id, game_id, game_name, game_path, runtime_executable, runtime_kind, prefix_dir, extra_args_json, status, started_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'running',?9)",
        params![
            launch_id,
            game_id,
            game_name,
            game_path_str,
            runtime_executable,
            runtime_kind,
            prefix_dir.to_string_lossy(),
            extra_args_json,
            started_at
        ],
    )
    .map_err(db_error)?;

    let spec = LaunchSpec {
        launch_id: launch_id.clone(),
        game_path: game_path.clone(),
        runtime_executable: PathBuf::from(&runtime_executable),
        extra_args,
        prefix_dir,
        timeout_secs,
    };
    let db_path_owned = db_path.to_path_buf();
    let id_for_thread = launch_id.clone();
    let spawned = spawn_launch(
        spec,
        launches,
        Box::new(move |result| finalize_launch(&db_path_owned, &id_for_thread, result)),
    );
    match spawned {
        Ok(pid) => {
            db.execute(
                "UPDATE launches SET pid=?1 WHERE id=?2",
                params![pid as i64, launch_id],
            )
            .map_err(db_error)?;
            audit(
                db,
                "launch.start",
                Some(&launch_id),
                json!({
                    "game_id": game_id,
                    "runtime_kind": runtime_kind,
                    "pid": pid,
                    "timeout_secs": timeout_secs,
                }),
            );
            let launch = load_launch(db, &launch_id)?
                .ok_or_else(|| ("DB_ERROR".to_string(), "launch row disappeared".to_string(), None))?;
            Ok(json!({ "launch": launch }))
        }
        Err(e) => {
            let ended_at = Utc::now().to_rfc3339();
            let _ = db.execute(
                "UPDATE launches SET status='failed', ended_at=?1, error=?2 WHERE id=?3",
                params![ended_at, e, launch_id],
            );
            audit(
                db,
                "launch.start",
                Some(&launch_id),
                json!({ "game_id": game_id, "status": "failed", "error": e }),
            );
            Err((
                "LAUNCH_FAILED".to_string(),
                e,
                Some(json!({ "launch_id": launch_id })),
            ))
        }
    }
}

/// Chamado desde o fío monitor cando o proceso remata (ou é cancelado).
fn finalize_launch(db_path: &Path, launch_id: &str, result: LaunchResult) {
    let conn = match Connection::open(db_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("nova-core: launch {launch_id}: cannot open db to record finish: {e}");
            return;
        }
    };
    let _ = conn.busy_timeout(Duration::from_secs(3));
    let now = Utc::now().to_rfc3339();
    if let Err(e) = conn.execute(
        "UPDATE launches SET status=?1, ended_at=?2, duration_ms=?3, exit_code=?4, signal=?5, stdout_tail=?6, stderr_tail=?7, peak_rss_bytes=?8, peak_cpu_percent=?9, avg_cpu_percent=?10, samples=?11, error=?12 WHERE id=?13",
        params![
            result.status,
            now,
            result.duration_ms as i64,
            result.exit_code,
            result.signal,
            result.stdout_tail,
            result.stderr_tail,
            result.peak_rss_bytes.map(|v| v as i64),
            result.peak_cpu_percent,
            result.avg_cpu_percent,
            result.samples as i64,
            result.error,
            launch_id
        ],
    ) {
        eprintln!("nova-core: launch {launch_id}: failed to record finish: {e}");
        return;
    }
    audit(
        &conn,
        "launch.finish",
        Some(launch_id),
        json!({
            "status": result.status,
            "exit_code": result.exit_code,
            "signal": result.signal,
            "duration_ms": result.duration_ms,
            "samples": result.samples,
        }),
    );
}

fn handle_launch_stop(
    db: &Connection,
    launches: &LaunchRegistry,
    params_val: &Value,
) -> HandlerResult {
    let id = opt_clean_str(params_val, "id").ok_or_else(|| invalid_params("Missing 'id'"))?;
    let launch = load_launch(db, &id)?
        .ok_or_else(|| ("NOT_FOUND".to_string(), format!("Launch '{id}' not found"), None))?;
    let status = launch["status"].as_str().unwrap_or("");
    if status != "running" {
        return Err((
            "INVALID_STATE".to_string(),
            format!("Launch '{id}' is not running (status: {status})"),
            None,
        ));
    }
    if !request_stop(launches, &id) {
        return Err((
            "INVALID_STATE".to_string(),
            format!("Launch '{id}' is no longer running"),
            None,
        ));
    }
    audit(db, "launch.stop", Some(&id), json!({ "requested": true }));
    Ok(json!({ "stop_requested": true, "id": id }))
}

fn handle_launch_status(db: &Connection, params_val: &Value) -> HandlerResult {
    let id = opt_clean_str(params_val, "id").ok_or_else(|| invalid_params("Missing 'id'"))?;
    let launch = load_launch(db, &id)?
        .ok_or_else(|| ("NOT_FOUND".to_string(), format!("Launch '{id}' not found"), None))?;
    Ok(json!({ "launch": launch }))
}

fn handle_launch_list(db: &Connection, params_val: &Value) -> HandlerResult {
    let mut launches: Vec<Value> = Vec::new();
    if let Some(game_id) = opt_clean_str(params_val, "game_id") {
        let sql = format!(
            "SELECT {LAUNCH_COLUMNS} FROM launches WHERE game_id=?1 ORDER BY started_at DESC, rowid DESC LIMIT 50"
        );
        let mut stmt = db.prepare(&sql).map_err(db_error)?;
        let rows = stmt
            .query_map(params![game_id], launch_row_to_json)
            .map_err(db_error)?;
        for row in rows {
            launches.push(row.map_err(db_error)?);
        }
    } else {
        let sql = format!(
            "SELECT {LAUNCH_COLUMNS} FROM launches ORDER BY started_at DESC, rowid DESC LIMIT 50"
        );
        let mut stmt = db.prepare(&sql).map_err(db_error)?;
        let rows = stmt
            .query_map([], launch_row_to_json)
            .map_err(db_error)?;
        for row in rows {
            launches.push(row.map_err(db_error)?);
        }
    }
    let count = launches.len();
    Ok(json!({ "launches": launches, "count": count }))
}

// ----- Real frame-time log analysis (M10 groundwork) -----

fn handle_benchmark_analyze_frame_log(db: &mut Connection, params_val: &Value) -> HandlerResult {
    let format_hint = opt_clean_str(params_val, "format");
    let mut source_name = clean_opt_text(
        params_val.get("source_name").and_then(|v| v.as_str()),
        200,
    );
    let content = if let Some(c) = params_val.get("content").and_then(|v| v.as_str()) {
        c.to_string()
    } else if let Some(path) = opt_clean_str(params_val, "path") {
        let p = Path::new(&path);
        if !p.is_absolute() {
            return Err(invalid_params("'path' must be an absolute path"));
        }
        let meta = std::fs::metadata(p).map_err(|e| invalid_params(format!("cannot read frame log path: {e}")))?;
        if !meta.is_file() {
            return Err(invalid_params("'path' must be a file"));
        }
        if meta.len() as usize > nova_benchmark::MAX_FRAME_LOG_BYTES {
            return Err(invalid_params(format!(
                "frame log is too large ({} bytes > {} bytes)",
                meta.len(),
                nova_benchmark::MAX_FRAME_LOG_BYTES
            )));
        }
        if source_name.is_none() {
            source_name = p.file_name().and_then(|n| n.to_str()).map(|s| s.to_string());
        }
        std::fs::read_to_string(p).map_err(|e| invalid_params(format!("cannot read frame log file: {e}")))?
    } else {
        return Err(invalid_params("Missing 'content' or 'path' (frame log text/file)")); 
    };
    if content.len() > nova_benchmark::MAX_FRAME_LOG_BYTES {
        return Err(invalid_params(format!(
            "frame log is too large ({} bytes > {} bytes)",
            content.len(),
            nova_benchmark::MAX_FRAME_LOG_BYTES
        )));
    }
    let analysis = analyze_frame_log(&content, format_hint.as_deref(), source_name.as_deref())
        .map_err(|e| match e {
            BenchmarkError::InvalidInput(m) => invalid_params(m),
            BenchmarkError::InvalidFormat(m) => ("INVALID_FORMAT".to_string(), m, None),
        })?;
    let duration_seconds = analysis.duration_seconds.round().max(1.0) as u64;
    let suggested = json!({
        "duration_seconds": duration_seconds,
        "fps_average": analysis.fps_average,
        "fps_1pct_lows": analysis.fps_1pct_lows,
        "fps_0p1pct_lows": analysis.fps_0p1pct_lows,
        "frame_time_avg_ms": analysis.frame_time_avg_ms,
        "frame_time_p99_ms": analysis.frame_time_p99_ms,
        "stutters_detected": analysis.stutters_detected,
        "completed": true,
        "confidence": "medium",
        "source": format!("frame_log:{}", analysis.format),
        "measurement_methodology": analysis.methodology,
        "configuration": {
            "frame_log_format": analysis.format,
            "frame_count": analysis.frame_count,
            "source_name": source_name,
            "stutter_threshold_ms": analysis.stutter_threshold_ms,
        },
    });
    audit(
        db,
        "benchmark.analyze_frame_log",
        None,
        json!({
            "format": analysis.format,
            "frame_count": analysis.frame_count,
            "fps_average": analysis.fps_average,
            "source_name": source_name,
        }),
    );
    Ok(json!({ "analysis": analysis, "suggested_result": suggested }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn new_state() -> AppState {
        let db = Connection::open_in_memory().unwrap();
        init_db(&db).unwrap();
        AppState {
            db,
            db_path: PathBuf::new(),
            launches: new_registry(),
        }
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
        assert_eq!(providers.len(), 2);
        assert_eq!(providers[0]["id"], "local-evidence");
        assert_eq!(providers[0]["kind"], "local");
        assert_eq!(providers[0]["requires_network"], false);
        assert_eq!(providers[0]["available"], true);
        assert_eq!(providers[1]["id"], "local-llm");
        assert_eq!(providers[1]["kind"], "local");
        assert_eq!(providers[1]["requires_network"], false);
        // Without NOVA_LLM_MODEL the optional local LLM provider stays disabled.
        assert_eq!(providers[1]["available"], false);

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

    // ----- Compatibility Network (Phase 7) tests -----

    fn fingerprint_a() -> String {
        "a".repeat(64)
    }

    fn seed_network_fixture(state: &mut AppState) {
        let fp = fingerprint_a();
        let dna = json!({
            "id": "dna1",
            "schema_version": "1.0",
            "executable": { "path": "/g/Game.exe", "file_name": "Game.exe", "sha256": fp, "size_bytes": 1234 },
            "binary": { "format": "PE32+", "arch": "x86_64", "subsystem": "windows", "is_pe": true },
            "engine": { "name": "Unity", "confidence": "high", "evidence": [] },
            "graphics_apis": [
                { "api": "Direct3D", "version": "11", "confidence": "high", "evidence": [] }
            ],
            "dependencies": [], "imports": [], "config_files": [], "launch_hints": [], "signals": [],
            "confidence_overall": "high",
            "analyzed_at": "2026-12-26T00:00:00Z"
        });
        let game_payload = json!({
            "id": "game1",
            "display_name": "Game.exe",
            "path": "/g/Game.exe",
            "size_bytes": 1234,
            "fingerprint_sha256": fp,
            "source_root": "/g",
            "last_seen_at": "2026-12-26T00:00:00Z",
            "dna": dna
        });
        state
            .db
            .execute(
                "INSERT INTO games (id, fingerprint_sha256, path, display_name, size_bytes, source_root, last_seen_at, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                params!["game1", fp, "/g/Game.exe", "Game.exe", 1234i64, "/g", "2026-12-26T00:00:00Z", game_payload.to_string()],
            )
            .unwrap();
        state
            .db
            .execute(
                "INSERT INTO game_dna (id, game_id, analyzed_at, confidence_overall, payload_json) VALUES (?1,?2,?3,?4,?5)",
                params!["dna1", "game1", "2026-12-26T00:00:00Z", "high", dna.to_string()],
            )
            .unwrap();
        let report = json!({
            "id": "report1",
            "game_name": "Game.exe",
            "game_path": "/g/Game.exe",
            "game_dna_id": "dna1",
            "hardware_snapshot_id": "hw1",
            "status": "Experimental",
            "verdict": "Potentially runnable. Execution was not tested.",
            "confidence": "low",
            "recommended_runtime": null,
            "recommended_graphics_backend": { "value": "DXVK", "reason": "Direct3D 11 detected", "confidence": "low" },
            "recommended_profile": "Balanced",
            "blockers": [],
            "warnings": ["No execution test performed."],
            "evidence": ["Binary: PE32+ x86_64"],
            "execution_tested": false,
            "created_at": "2026-12-26T00:00:00Z"
        });
        state
            .db
            .execute(
                "INSERT INTO reports (id, game_id, game_dna_id, hardware_snapshot_id, status, confidence, created_at, payload_json) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                params!["report1", "game1", "dna1", "hw1", "Experimental", "low", "2026-12-26T00:00:00Z", report.to_string()],
            )
            .unwrap();
        let hw = json!({
            "id": "hw1",
            "model_name": "Mac16,1",
            "model_identifier": "Mac16,1",
            "cpu": { "arch": "arm64" },
            "gpu": { "name": "Apple M4" },
            "os": { "version": "26.3" },
            "memory": { "total_bytes": 17179869184u64 }
        });
        state
            .db
            .execute(
                "INSERT INTO hardware_snapshots (id, captured_at, payload_json) VALUES (?1,?2,?3)",
                params!["hw1", "2026-12-26T00:00:00Z", hw.to_string()],
            )
            .unwrap();
    }

    #[test]
    fn network_passport_export_import_and_tamper_detection() {
        let mut state = new_state();
        seed_network_fixture(&mut state);

        assert_eq!(
            err_code(call(&mut state, "network.export_passport", json!({}))),
            "INVALID_PARAMS"
        );
        assert_eq!(
            err_code(call(
                &mut state,
                "network.export_passport",
                json!({ "report_id": "missing" })
            )),
            "NOT_FOUND"
        );

        // A report with no linked game / DNA cannot produce a passport.
        let orphan = json!({
            "id": "report-orphan",
            "game_name": "Orphan.exe",
            "game_path": "/nowhere/Orphan.exe",
            "status": "Unknown",
            "verdict": "Unknown",
            "confidence": "low",
            "evidence": [],
            "blockers": [],
            "warnings": [],
            "created_at": "2026-12-26T00:00:00Z"
        });
        state
            .db
            .execute(
                "INSERT INTO reports (id, game_id, game_dna_id, hardware_snapshot_id, status, confidence, created_at, payload_json) VALUES (?1,NULL,NULL,NULL,?2,?3,?4,?5)",
                params!["report-orphan", "Unknown", "low", "2026-12-26T00:00:00Z", orphan.to_string()],
            )
            .unwrap();
        let orphan_err = call(
            &mut state,
            "network.export_passport",
            json!({ "report_id": "report-orphan" }),
        );
        assert!(!orphan_err.ok);
        assert_eq!(orphan_err.error.unwrap().code, "INVALID_STATE");

        let exported = ok(call(
            &mut state,
            "network.export_passport",
            json!({ "report_id": "report1" }),
        ));
        let passport = exported["passport"].clone();
        assert_eq!(passport["kind"], "nova.compatibility_passport");
        assert_eq!(passport["schema_version"], "1.0");
        assert_eq!(passport["provenance"]["origin"], "local_export");
        assert_eq!(passport["game"]["fingerprint_sha256"], fingerprint_a());
        assert_eq!(passport["game"]["name"], "Game.exe");
        assert_eq!(passport["game"]["engine"], "Unity");
        assert_eq!(passport["game"]["graphics_apis"][0], "Direct3D 11");
        assert_eq!(passport["host"]["model_name"], "Mac16,1");
        assert_eq!(passport["host"]["memory_gb"], 16);
        assert_eq!(passport["diagnostic"]["source_report_id"], "report1");
        assert_eq!(passport["diagnostic"]["execution_tested"], false);
        assert_eq!(
            passport["diagnostic"]["recommended_graphics_backend"]["value"],
            "DXVK"
        );
        let digest = exported["digest"].as_str().unwrap().to_string();
        assert_eq!(digest.len(), 64);
        assert_eq!(passport["integrity"]["digest"], digest);
        assert_eq!(passport["integrity"]["algorithm"], "sha256");
        assert!(exported["suggested_filename"]
            .as_str()
            .unwrap()
            .ends_with(".json"));

        // Export without host details keeps the section empty.
        let no_host = ok(call(
            &mut state,
            "network.export_passport",
            json!({ "report_id": "report1", "include_host": false }),
        ));
        assert!(no_host["passport"]["host"]["model_name"].is_null());
        assert!(no_host["passport"]["host"]["gpu_name"].is_null());
        assert!(no_host["passport"]["host"]["memory_gb"].is_null());

        let listed = ok(call(&mut state, "network.list_passports", json!({})));
        let entries = listed["passports"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|e| e["origin"] == "export"));
        assert!(entries.iter().all(|e| e["passport"]["id"].is_string()));

        // Tampered content fails the integrity digest and is not cached.
        let mut tampered = passport.clone();
        tampered["diagnostic"]["verdict"] = json!("Runs flawlessly at 120 FPS");
        let tamper_err = call(
            &mut state,
            "network.import_passport",
            json!({ "passport": tampered }),
        );
        assert!(!tamper_err.ok);
        let e = tamper_err.error.unwrap();
        assert_eq!(e.code, "INTEGRITY_MISMATCH");
        assert!(e.details.is_some());
        assert_eq!(
            ok(call(&mut state, "network.list_passports", json!({})))["passports"]
                .as_array()
                .unwrap()
                .len(),
            2
        );

        // Extra unknown field also invalidates the digest.
        let mut extra = passport.clone();
        extra["injected"] = json!(true);
        assert_eq!(
            err_code(call(
                &mut state,
                "network.import_passport",
                json!({ "passport": extra })
            )),
            "INTEGRITY_MISMATCH"
        );
        assert_eq!(
            err_code(call(
                &mut state,
                "network.import_passport",
                json!({ "passport": "not-an-object" })
            )),
            "INVALID_PARAMS"
        );

        // Valid passport imports into a fresh DB, cached idempotently.
        let mut fresh = new_state();
        let imported = ok(call(
            &mut fresh,
            "network.import_passport",
            json!({ "passport": passport }),
        ));
        assert_eq!(imported["digest"], digest);
        assert_eq!(imported["cached"], true);
        assert_eq!(imported["already_cached"], false);
        assert_eq!(imported["verification"]["integrity"], "verified");
        assert_eq!(imported["verification"]["signed"], false);
        assert_eq!(imported["passport"]["id"], passport["id"]);

        let again = ok(call(
            &mut fresh,
            "network.import_passport",
            json!({ "passport": passport }),
        ));
        assert_eq!(again["already_cached"], true);
        assert_eq!(again["replaced_different_content"], false);

        let listed = ok(call(&mut fresh, "network.list_passports", json!({})));
        let entries = listed["passports"].as_array().unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["origin"], "import");
        assert_eq!(entries[0]["game_name"], "Game.exe");
        assert_eq!(entries[0]["game_fingerprint"], fingerprint_a());
        assert_eq!(entries[0]["report_id"], "report1");
        assert_eq!(entries[0]["digest"], digest);
        assert_eq!(
            entries[0]["passport"]["diagnostic"]["verdict"],
            passport["diagnostic"]["verdict"]
        );

        let pid = passport["id"].as_str().unwrap().to_string();
        ok(call(&mut fresh, "network.delete_passport", json!({ "id": pid })));
        assert_eq!(
            err_code(call(&mut fresh, "network.delete_passport", json!({ "id": pid }))),
            "NOT_FOUND"
        );
        assert!(ok(call(&mut fresh, "network.list_passports", json!({})))["passports"]
            .as_array()
            .unwrap()
            .is_empty());
    }

    fn sample_profile_value() -> Value {
        json!({
            "schema_version": "1.0",
            "kind": "nova.community_profile",
            "id": "prof-unsigned",
            "created_at": "2026-12-26T00:00:00Z",
            "game": { "name": "Game.exe", "fingerprint_sha256": fingerprint_a() },
            "author": "tester",
            "outcome": "Works",
            "runtime": "Wine 9.0 (community)",
            "graphics_backend": "dxvk",
            "macos_version": "26.3",
            "hardware": "Apple M2, 16 GB",
            "execution_tested": true,
            "confidence": "medium",
            "notes": "Launched with -dx11",
            "evidence": ["Played for 30 minutes"],
            "signature": null
        })
    }

    fn signed_profile_value() -> (Value, String) {
        let mut value = sample_profile_value();
        value["id"] = json!("prof-1");
        let mut profile: CommunityProfile = serde_json::from_value(value).unwrap();
        nova_network::sign_profile(&mut profile, &"07".repeat(32)).unwrap();
        let public_key = profile.signature.as_ref().unwrap().public_key_hex.clone();
        (serde_json::to_value(&profile).unwrap(), public_key)
    }

    #[test]
    fn network_profiles_signature_trust_and_cache() {
        let mut state = new_state();

        // Unsigned profile: cached but unverified and honest about it.
        let unsigned = sample_profile_value();
        let imported = ok(call(
            &mut state,
            "network.import_profile",
            json!({ "profile": unsigned }),
        ));
        assert_eq!(imported["trust"]["signature_status"], "unsigned");
        assert_eq!(imported["trust"]["trust_level"], "unverified");
        assert!(imported["trust"]["key_id"].is_null());
        assert_eq!(imported["cached"], true);
        assert_eq!(imported["already_cached"], false);

        // Invalid outcome / malformed profile rejected without caching.
        let mut bad = sample_profile_value();
        bad["outcome"] = json!("DefinitelyWorks");
        assert_eq!(
            err_code(call(
                &mut state,
                "network.import_profile",
                json!({ "profile": bad })
            )),
            "INVALID_FORMAT"
        );
        assert_eq!(
            err_code(call(
                &mut state,
                "network.import_profile",
                json!({ "profile": { "id": "missing-fields" } })
            )),
            "INVALID_FORMAT"
        );
        assert_eq!(
            err_code(call(&mut state, "network.import_profile", json!({}))),
            "INVALID_PARAMS"
        );

        // Signed profile with an unknown key: signature valid, trust not granted.
        let (signed, public_key_hex) = signed_profile_value();
        let imported = ok(call(
            &mut state,
            "network.import_profile",
            json!({ "profile": signed }),
        ));
        assert_eq!(imported["trust"]["signature_status"], "valid");
        assert_eq!(imported["trust"]["trust_level"], "signature_verified");
        let key_id = imported["trust"]["key_id"].as_str().unwrap().to_string();
        assert_eq!(key_id.len(), 16);
        assert!(imported["trust"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap_or("").contains("not in your local trusted-key list")));

        // Re-import is idempotent.
        let again = ok(call(
            &mut state,
            "network.import_profile",
            json!({ "profile": signed }),
        ));
        assert_eq!(again["already_cached"], true);
        assert_eq!(again["replaced_different_content"], false);

        // Tampered signed profile (content changed after signing) is rejected.
        let mut tampered = signed.clone();
        tampered["notes"] = json!("Played flawlessly at 120 FPS");
        assert_eq!(
            err_code(call(
                &mut state,
                "network.import_profile",
                json!({ "profile": tampered })
            )),
            "INVALID_SIGNATURE"
        );

        // Trust the key: cached profiles are re-evaluated.
        let added = ok(call(
            &mut state,
            "network.add_trusted_key",
            json!({ "public_key_hex": public_key_hex, "label": "Test key" }),
        ));
        assert_eq!(added["already_present"], false);
        assert_eq!(added["key"]["key_id"], key_id);
        assert_eq!(added["key"]["label"], "Test key");
        assert_eq!(added["profiles_updated"], 1);
        let second_add = ok(call(
            &mut state,
            "network.add_trusted_key",
            json!({ "public_key_hex": public_key_hex }),
        ));
        assert_eq!(second_add["already_present"], true);
        assert_eq!(second_add["key"]["label"], "Test key");
        assert_eq!(second_add["profiles_updated"], 0);
        assert_eq!(
            err_code(call(
                &mut state,
                "network.add_trusted_key",
                json!({ "public_key_hex": "zz" })
            )),
            "INVALID_KEY"
        );

        let keys = ok(call(&mut state, "network.trusted_keys", json!({})));
        assert_eq!(keys["keys"].as_array().unwrap().len(), 1);
        assert_eq!(keys["keys"][0]["key_id"], key_id);

        let listed = ok(call(&mut state, "network.list_profiles", json!({})));
        let profiles = listed["profiles"].as_array().unwrap();
        assert_eq!(profiles.len(), 2);
        let signed_row = profiles
            .iter()
            .find(|p| p["id"] == "prof-1")
            .unwrap();
        assert_eq!(signed_row["trust_level"], "trusted_key");
        assert_eq!(signed_row["signature_status"], "valid");
        assert_eq!(signed_row["key_id"], key_id);
        assert_eq!(signed_row["execution_tested"], true);
        assert_eq!(signed_row["profile"]["outcome"], "Works");
        assert!(signed_row["trust"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap_or("").contains("authenticates the signing key")));

        // Filter by game fingerprint (case-insensitive) and reject malformed filters.
        let filtered = ok(call(
            &mut state,
            "network.list_profiles",
            json!({ "game_fingerprint": "A".repeat(64) }),
        ));
        assert_eq!(filtered["profiles"].as_array().unwrap().len(), 2);
        let none = ok(call(
            &mut state,
            "network.list_profiles",
            json!({ "game_fingerprint": "b".repeat(64) }),
        ));
        assert_eq!(none["profiles"].as_array().unwrap().len(), 0);
        assert_eq!(
            err_code(call(
                &mut state,
                "network.list_profiles",
                json!({ "game_fingerprint": "not-hex" })
            )),
            "INVALID_PARAMS"
        );

        // Removing the trusted key downgrades the profile back to signature_verified.
        let removed = ok(call(
            &mut state,
            "network.remove_trusted_key",
            json!({ "key_id": key_id }),
        ));
        assert_eq!(removed["removed"], true);
        assert_eq!(removed["profiles_updated"], 1);
        assert_eq!(
            err_code(call(
                &mut state,
                "network.remove_trusted_key",
                json!({ "key_id": key_id })
            )),
            "NOT_FOUND"
        );
        let listed = ok(call(&mut state, "network.list_profiles", json!({})));
        let signed_row = listed["profiles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "prof-1")
            .unwrap();
        assert_eq!(signed_row["trust_level"], "signature_verified");

        // A second profile with its own valid signature (key already removed above).
        let mut second_value = sample_profile_value();
        second_value["id"] = json!("prof-2");
        second_value["notes"] = json!("Different profile id");
        let mut second_profile: CommunityProfile = serde_json::from_value(second_value).unwrap();
        nova_network::sign_profile(&mut second_profile, &"07".repeat(32)).unwrap();
        let second = serde_json::to_value(&second_profile).unwrap();
        let imported_second = ok(call(
            &mut state,
            "network.import_profile",
            json!({ "profile": second }),
        ));
        assert_eq!(imported_second["trust"]["trust_level"], "signature_verified");
        assert_eq!(imported_second["already_cached"], false);
        // Unsigned profile with the same id "prof-1" but different content replaces the signed one.
        let mut unsigned_replacement = sample_profile_value();
        unsigned_replacement["id"] = json!("prof-1");
        unsigned_replacement["notes"] = json!("Replacement content");
        let replaced = ok(call(
            &mut state,
            "network.import_profile",
            json!({ "profile": unsigned_replacement }),
        ));
        assert_eq!(replaced["replaced_different_content"], true);
        assert_eq!(replaced["already_cached"], false);
        assert!(replaced["trust"]["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap_or("").contains("same id but different content")));

        // Delete cached profile.
        ok(call(
            &mut state,
            "network.delete_profile",
            json!({ "id": "prof-2" }),
        ));
        assert_eq!(
            err_code(call(
                &mut state,
                "network.delete_profile",
                json!({ "id": "prof-2" })
            )),
            "NOT_FOUND"
        );
        let listed = ok(call(&mut state, "network.list_profiles", json!({})));
        assert_eq!(listed["profiles"].as_array().unwrap().len(), 2);

        // Audit trail recorded for mutations.
        let audit_count: i64 = state
            .db
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE action LIKE 'network.%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(audit_count >= 8, "expected network audit entries, got {audit_count}");
    }

    #[test]
    fn llm_model_setting_is_persisted_and_used_by_registry() {
        if std::env::var("NOVA_LLM_MODEL").is_ok() {
            // The environment overrides the stored choice by design; this test
            // checks stored-model behaviour, so skip if the env is set.
            return;
        }
        let mut state = new_state();
        let initial = ok(call(&mut state, "intelligence.llm_status", json!({})));
        assert_eq!(initial["source"], "none");
        assert!(initial["effective_model"].is_null());
        assert!(initial["stored_model"].is_null());
        assert_eq!(initial["api"], "ollama");
        assert_eq!(initial["base_url"], "http://127.0.0.1:11434");
        assert!(initial["models"].is_array());

        // No model selected yet → local-llm is registered but unavailable.
        let providers = ok(call(&mut state, "intelligence.providers", json!({})));
        let local_llm = providers["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "local-llm")
            .unwrap()
            .clone();
        assert_eq!(local_llm["available"], false);

        // Validation errors.
        assert_eq!(
            err_code(call(&mut state, "intelligence.set_llm_model", json!({}))),
            "INVALID_PARAMS"
        );
        assert_eq!(
            err_code(call(
                &mut state,
                "intelligence.set_llm_model",
                json!({ "model": "bad model with spaces" })
            )),
            "INVALID_PARAMS"
        );
        assert_eq!(
            err_code(call(
                &mut state,
                "intelligence.set_llm_model",
                json!({ "model": 42 })
            )),
            "INVALID_PARAMS"
        );

        // Persist a model (e.g. picked from the Ollama list in the UI).
        let chosen = "qwen3:4b-instruct-2507-q4_K_M";
        let after = ok(call(
            &mut state,
            "intelligence.set_llm_model",
            json!({ "model": chosen }),
        ));
        assert_eq!(after["stored_model"], chosen);
        assert_eq!(after["effective_model"], chosen);
        assert_eq!(after["source"], "stored");
        assert_eq!(after["provider_available"], true);

        // Provider registry now sees local-llm as available with that model.
        let providers = ok(call(&mut state, "intelligence.providers", json!({})));
        let local_llm = providers["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "local-llm")
            .unwrap()
            .clone();
        assert_eq!(local_llm["available"], true);
        assert_eq!(local_llm["model"], chosen);

        // Stored model survives a fresh connection/state on the same DB file.
        // (In-memory DBs are per-connection, so use the persisted setting row.)
        let row: String = state
            .db
            .query_row(
                "SELECT value FROM settings WHERE key='llm.model'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(row, chosen);
        let audit_count: i64 = state
            .db
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE action='intelligence.set_llm_model'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(audit_count, 1);

        // Atomically replace and clear (null / empty string).
        let replaced = ok(call(
            &mut state,
            "intelligence.set_llm_model",
            json!({ "model": "llama3.2:3b" }),
        ));
        assert_eq!(replaced["stored_model"], "llama3.2:3b");
        let cleared = ok(call(
            &mut state,
            "intelligence.set_llm_model",
            json!({ "model": null }),
        ));
        assert!(cleared["stored_model"].is_null());
        assert_eq!(cleared["source"], "none");
        let cleared_again = ok(call(
            &mut state,
            "intelligence.set_llm_model",
            json!({ "model": "  " }),
        ));
        assert!(cleared_again["stored_model"].is_null());
        let providers = ok(call(&mut state, "intelligence.providers", json!({})));
        let local_llm = providers["providers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "local-llm")
            .unwrap();
        assert_eq!(local_llm["available"], false);
    }

    fn file_state() -> (AppState, PathBuf) {
        let dir = std::env::temp_dir().join(format!("nova-core-test-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("nova.db");
        let db = Connection::open(&db_path).unwrap();
        let _ = db.busy_timeout(Duration::from_secs(3));
        init_db(&db).unwrap();
        let state = AppState {
            db,
            db_path: db_path.clone(),
            launches: new_registry(),
        };
        (state, dir)
    }

    fn write_mock_runtime(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let runtime = dir.join("mock-runtime.sh");
        fs::write(&runtime, body).unwrap();
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o755)).unwrap();
        runtime
    }

    fn insert_game(state: &AppState, id: &str, path: &Path) {
        state
            .db
            .execute(
                "INSERT INTO games (id, fingerprint_sha256, path, display_name, size_bytes, source_root, last_seen_at, payload_json) VALUES (?1, NULL, ?2, ?3, 2, ?4, '2026-01-01T00:00:00Z', '{}')",
                params![id, path.to_string_lossy(), "Game.exe", path.parent().unwrap().to_string_lossy()],
            )
            .unwrap();
    }

    #[test]
    fn launch_start_monitors_process_and_records_result() {
        let (mut state, dir) = file_state();
        let game = dir.join("Game.exe");
        fs::write(&game, b"MZ").unwrap();
        insert_game(&state, "game1", &game);
        let runtime = write_mock_runtime(
            &dir,
            "#!/bin/sh\necho \"launched $1 $2\"\necho \"oops\" >&2\nexit 3\n",
        );
        let res = ok(call(
            &mut state,
            "launch.start",
            json!({
                "game_id": "game1",
                "runtime_executable": runtime.to_string_lossy(),
                "runtime_kind": "wine",
                "extra_args": ["-windowed"]
            }),
        ));
        let id = res["launch"]["id"].as_str().unwrap().to_string();
        assert_eq!(res["launch"]["status"], "running");
        assert_eq!(res["launch"]["runtime_kind"], "wine");
        assert!(res["launch"]["pid"].as_u64().unwrap() > 0);
        assert_eq!(
            res["launch"]["prefix_dir"].as_str().unwrap(),
            dir.join("prefixes").join("game1").to_string_lossy()
        );

        // Wait until the monitor thread records the finish.
        let mut final_row = Value::Null;
        for _ in 0..100 {
            let st = ok(call(&mut state, "launch.status", json!({ "id": id })));
            if st["launch"]["status"] != "running" {
                final_row = st["launch"].clone();
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(final_row["status"], "exited", "launch did not finish: {final_row}");
        assert_eq!(final_row["exit_code"], 3);
        assert!(final_row["duration_ms"].as_u64().is_some());
        assert!(final_row["ended_at"].is_string());
        let stdout = final_row["stdout_tail"].as_str().unwrap();
        assert!(stdout.contains("launched") && stdout.contains("-windowed"), "{stdout}");
        assert!(final_row["stderr_tail"].as_str().unwrap().contains("oops"));
        assert!(final_row["samples"].as_u64().is_some());

        // Started + finish are audited; launch is listed for the game.
        let listed = ok(call(&mut state, "launch.list", json!({ "game_id": "game1" })));
        assert_eq!(listed["count"], 1);
        let audits: i64 = state
            .db
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE action IN ('launch.start','launch.finish')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(audits, 2);

        // Stopping a finished launch is rejected.
        assert_eq!(
            err_code(call(&mut state, "launch.stop", json!({ "id": id }))),
            "INVALID_STATE"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn launch_start_validates_inputs_and_stop_cancels() {
        let (mut state, dir) = file_state();
        let game = dir.join("Game.exe");
        fs::write(&game, b"MZ").unwrap();
        insert_game(&state, "game1", &game);
        let not_exec = {
            use std::os::unix::fs::PermissionsExt;
            let p = dir.join("plain.sh");
            fs::write(&p, "#!/bin/sh\n").unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
            p
        };
        // Unknown game.
        assert_eq!(
            err_code(call(
                &mut state,
                "launch.start",
                json!({ "game_id": "nope", "runtime_executable": not_exec.to_string_lossy() })
            )),
            "NOT_FOUND"
        );
        // Relative runtime path.
        assert_eq!(
            err_code(call(
                &mut state,
                "launch.start",
                json!({ "game_id": "game1", "runtime_executable": "wine" })
            )),
            "INVALID_PARAMS"
        );
        // Non-executable runtime.
        assert_eq!(
            err_code(call(
                &mut state,
                "launch.start",
                json!({ "game_id": "game1", "runtime_executable": not_exec.to_string_lossy() })
            )),
            "INVALID_PARAMS"
        );
        let runtime = write_mock_runtime(&dir, "#!/bin/sh\nsleep 30\n");
        // Bad extra args / timeout.
        assert_eq!(
            err_code(call(
                &mut state,
                "launch.start",
                json!({ "game_id": "game1", "runtime_executable": runtime.to_string_lossy(), "extra_args": ["bad\narg"] })
            )),
            "INVALID_PARAMS"
        );
        assert_eq!(
            err_code(call(
                &mut state,
                "launch.start",
                json!({ "game_id": "game1", "runtime_executable": runtime.to_string_lossy(), "timeout_secs": 0 })
            )),
            "INVALID_PARAMS"
        );

        // Start a long-running mock runtime and cancel it.
        let res = ok(call(
            &mut state,
            "launch.start",
            json!({ "game_id": "game1", "runtime_executable": runtime.to_string_lossy() }),
        ));
        let id = res["launch"]["id"].as_str().unwrap().to_string();
        std::thread::sleep(Duration::from_millis(200));
        let stop = ok(call(&mut state, "launch.stop", json!({ "id": id })));
        assert_eq!(stop["stop_requested"], true);
        let mut final_status = String::new();
        for _ in 0..100 {
            let st = ok(call(&mut state, "launch.status", json!({ "id": id })));
            let status = st["launch"]["status"].as_str().unwrap().to_string();
            if status != "running" {
                final_status = status;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(final_status, "cancelled");
        assert_eq!(
            err_code(call(&mut state, "launch.status", json!({ "id": "missing" }))),
            "NOT_FOUND"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn frame_log_analysis_returns_suggested_result_and_audit() {
        let mut state = new_state();
        let mut csv = String::from("frame_time_ms,timestamp_ms\n");
        let mut t = 0.0;
        for i in 0..120 {
            let ft = if i % 40 == 0 { 40.0 } else { 10.0 };
            csv.push_str(&format!("{ft},{t}\n"));
            t += ft;
        }
        let res = ok(call(
            &mut state,
            "benchmark.analyze_frame_log",
            json!({ "content": csv, "source_name": "capture.csv" }),
        ));
        assert_eq!(res["analysis"]["format"], "nova_csv");
        assert_eq!(res["analysis"]["frame_count"], 120);
        assert_eq!(res["analysis"]["stutters_detected"], 3);
        let suggested = &res["suggested_result"];
        assert!(suggested["fps_average"].as_f64().unwrap() > 0.0);
        assert_eq!(suggested["completed"], true);
        assert_eq!(suggested["source"], "frame_log:nova_csv");
        assert!(suggested["measurement_methodology"]
            .as_str()
            .unwrap()
            .contains("NOVA did not capture"));

        // Malformed / unknown format / missing content errors.
        assert_eq!(
            err_code(call(&mut state, "benchmark.analyze_frame_log", json!({}))),
            "INVALID_PARAMS"
        );
        assert_eq!(
            err_code(call(
                &mut state,
                "benchmark.analyze_frame_log",
                json!({ "content": "frame_time_ms\n10\n" })
            )),
            "INVALID_FORMAT"
        );
        assert_eq!(
            err_code(call(
                &mut state,
                "benchmark.analyze_frame_log",
                json!({ "content": "frame_time_ms\n10\n".repeat(80), "format": "nope" })
            )),
            "INVALID_PARAMS"
        );
        let audits: i64 = state
            .db
            .query_row(
                "SELECT COUNT(*) FROM audit_log WHERE action='benchmark.analyze_frame_log'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(audits, 1);
    }
}
