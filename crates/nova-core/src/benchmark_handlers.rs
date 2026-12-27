use super::*;

// ----- Real frame-time log analysis (M10 groundwork) -----

pub(super) fn handle_benchmark_analyze_frame_log(db: &mut Connection, params_val: &Value) -> HandlerResult {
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
