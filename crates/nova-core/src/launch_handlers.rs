use super::*;

// ----- Tested launch + monitoring (M9) -----

const LAUNCH_COLUMNS: &str = "id, game_id, game_name, game_path, runtime_executable, runtime_kind, prefix_dir, extra_args_json, status, pid, started_at, ended_at, duration_ms, exit_code, signal, stdout_tail, stderr_tail, peak_rss_bytes, peak_cpu_percent, avg_cpu_percent, samples, error";

pub(super) fn prefix_root(db_path: &Path) -> PathBuf {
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

pub(super) fn launch_row_to_json(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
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

pub(super) fn load_launch(db: &Connection, id: &str) -> Result<Option<Value>, HandlerError> {
    let sql = format!("SELECT {LAUNCH_COLUMNS} FROM launches WHERE id=?1");
    db.query_row(&sql, params![id], launch_row_to_json)
        .optional()
        .map_err(db_error)
}

/// Executa o xogo mediante o binario de runtime escollido polo usuario:
/// prefixo propio (`WINEPREFIX`), argumentos validados, sen shell, e
/// monitorización de proceso/fíos nun fío aparte que rexistra o resultado.
pub(super) fn handle_launch_start(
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
pub(super) fn finalize_launch(db_path: &Path, launch_id: &str, result: LaunchResult) {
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

pub(super) fn handle_launch_stop(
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

pub(super) fn handle_launch_status(db: &Connection, params_val: &Value) -> HandlerResult {
    let id = opt_clean_str(params_val, "id").ok_or_else(|| invalid_params("Missing 'id'"))?;
    let launch = load_launch(db, &id)?
        .ok_or_else(|| ("NOT_FOUND".to_string(), format!("Launch '{id}' not found"), None))?;
    Ok(json!({ "launch": launch }))
}

pub(super) fn handle_launch_list(db: &Connection, params_val: &Value) -> HandlerResult {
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
