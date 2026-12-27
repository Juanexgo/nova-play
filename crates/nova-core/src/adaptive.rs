use super::*;

// ----- Adaptive / Performance Autopilot handlers (DB-backed) -----

pub(super) fn handle_adaptive_analyze_and_propose(db: &mut Connection, params_val: &Value) -> HandlerResult {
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

pub(super) fn handle_adaptive_apply_proposal(db: &mut Connection, params_val: &Value) -> HandlerResult {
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

pub(super) fn load_optimization_record(db: &Connection, id: &str) -> Result<OptimizationRecord, HandlerError> {
    let payload: String = db
        .prepare("SELECT payload_json FROM optimization_records WHERE id = ?1 LIMIT 1")
        .map_err(db_error)?
        .query_row(params![id], |r| r.get(0))
        .map_err(|_| ("NOT_FOUND".into(), "Optimization record not found".into(), None))?;
    serde_json::from_str(&payload)
        .map_err(|e| db_error(format!("corrupt optimization record json: {e}")))
}

pub(super) fn load_benchmark_result(db: &Connection, id: &str) -> Result<Option<BenchmarkResult>, HandlerError> {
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

pub(super) fn handle_adaptive_validate_optimization(db: &mut Connection, params_val: &Value) -> HandlerResult {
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

pub(super) fn handle_adaptive_revert_optimization(db: &mut Connection, params_val: &Value) -> HandlerResult {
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

pub(super) fn handle_adaptive_get_records(db: &Connection) -> HandlerResult {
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

pub(super) fn handle_adaptive_pending_proposals(db: &Connection) -> HandlerResult {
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
