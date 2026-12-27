use super::*;

// ----- AutoLab helpers -----

pub(super) fn load_experiment(db: &Connection, id: &str) -> Result<Experiment, HandlerError> {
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

pub(super) fn experiment_with_children(db: &Connection, id: &str) -> Result<Value, HandlerError> {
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

pub(super) fn save_experiment_state(db: &Connection, exp: &Experiment) -> Result<(), HandlerError> {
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

pub(super) fn handle_autolab_create_experiment(db: &mut Connection, params_val: &Value) -> HandlerResult {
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

pub(super) fn handle_autolab_add_configuration(db: &mut Connection, params_val: &Value) -> HandlerResult {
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

pub(super) fn handle_autolab_start_experiment(db: &mut Connection, params_val: &Value) -> HandlerResult {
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

pub(super) fn handle_autolab_add_result(db: &mut Connection, params_val: &Value) -> HandlerResult {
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

pub(super) fn handle_autolab_complete_experiment(db: &mut Connection, params_val: &Value) -> HandlerResult {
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

pub(super) fn handle_autolab_list_experiments(db: &Connection) -> HandlerResult {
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

pub(super) fn handle_autolab_get_experiment(db: &Connection, params_val: &Value) -> HandlerResult {
    let id = params_val
        .get("id")
        .and_then(|v| v.as_str())
        .ok_or_else(|| invalid_params("Missing 'id'"))?;
    experiment_with_children(db, id)
}

pub(super) fn handle_autolab_compare_ab(db: &mut Connection, params_val: &Value) -> HandlerResult {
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
