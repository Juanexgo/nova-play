//! Análise de rexistros reais de frame-time (Fase 8 / M10).
//!
//! NOVA non inventa medicións: esta crate só calcula estatísticas a partir de
//! datos de frame-time capturados por ferramentas externas (por exemplo
//! PresentMon nun runtime Windows/Wine, ou un CSV propio `frame_time_ms`).
//! Non captura frames por si mesma; a captura in-process segue sendo traballo
//! futuro. Todo o cálculo é determinista e verificable.

use serde::{Deserialize, Serialize};
use std::fmt;

/// Tamaño máximo do texto do rexistro de frames aceptado por petición.
pub const MAX_FRAME_LOG_BYTES: usize = 16 * 1024 * 1024;
/// Número máximo de filas de frames procesadas.
pub const MAX_FRAME_ROWS: usize = 1_000_000;
/// Mínimo de frames para que as estatísticas sexan representativas (~1 s a 60 FPS).
pub const MIN_FRAMES: usize = 60;
/// Un frame individual por riba de 10 s considérase inválido (probable erro de datos).
pub const MAX_PLAUSIBLE_FRAME_TIME_MS: f64 = 10_000.0;

const STUTTER_MULTIPLIER: f64 = 2.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BenchmarkError {
    InvalidInput(String),
    InvalidFormat(String),
}

impl fmt::Display for BenchmarkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BenchmarkError::InvalidInput(m) => write!(f, "{m}"),
            BenchmarkError::InvalidFormat(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for BenchmarkError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameLogFormat {
    PresentMonCsv,
    NovaCsv,
}

impl FrameLogFormat {
    pub fn as_str(&self) -> &'static str {
        match self {
            FrameLogFormat::PresentMonCsv => "presentmon_csv",
            FrameLogFormat::NovaCsv => "nova_csv",
        }
    }
}

/// Resultado determinista da análise dun rexistro de frame-times.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FrameTimeAnalysis {
    /// `presentmon_csv` ou `nova_csv`.
    pub format: String,
    pub frame_count: u64,
    pub duration_seconds: f64,
    pub fps_average: f64,
    pub fps_1pct_lows: f64,
    pub fps_0p1pct_lows: f64,
    pub frame_time_avg_ms: f64,
    pub frame_time_p99_ms: f64,
    pub frame_time_min_ms: f64,
    pub frame_time_max_ms: f64,
    pub stutters_detected: u32,
    pub stutter_threshold_ms: f64,
    pub timestamp_start_ms: Option<f64>,
    pub timestamp_end_ms: Option<f64>,
    pub methodology: String,
}

fn parse_format_hint(hint: Option<&str>) -> Result<Option<FrameLogFormat>, BenchmarkError> {
    let Some(raw) = hint.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    match raw.to_ascii_lowercase().as_str() {
        "auto" => Ok(None),
        "presentmon" | "presentmon_csv" | "presentmon-csv" => Ok(Some(FrameLogFormat::PresentMonCsv)),
        "nova" | "nova_csv" | "nova-csv" | "frametime_csv" | "frame_time_csv" => {
            Ok(Some(FrameLogFormat::NovaCsv))
        }
        other => Err(BenchmarkError::InvalidInput(format!(
            "unknown frame log format '{other}' (use auto, presentmon or nova)"
        ))),
    }
}

/// Divide unha liña CSV sinxela respectando campos entre comiñas dobres.
pub fn split_csv_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' {
            in_quotes = true;
        } else if c == ',' {
            out.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    out.push(cur.trim().to_string());
    out
}

fn normalize_header(h: &str) -> String {
    h.trim().trim_start_matches('\u{feff}').to_ascii_lowercase()
}

fn find_column(headers: &[String], aliases: &[&str]) -> Option<usize> {
    headers
        .iter()
        .position(|h| aliases.iter().any(|a| h == &normalize_header(a)))
}

struct ParsedFrame {
    frame_time_ms: f64,
    timestamp_ms: Option<f64>,
}

fn parse_positive_float(s: &str, what: &str, line_no: usize) -> Result<f64, BenchmarkError> {
    let v: f64 = s.trim().parse().map_err(|_| {
        BenchmarkError::InvalidFormat(format!(
            "line {line_no}: {what} '{s}' is not a number"
        ))
    })?;
    if !v.is_finite() {
        return Err(BenchmarkError::InvalidFormat(format!(
            "line {line_no}: {what} is not finite"
        )));
    }
    Ok(v)
}

fn parse_frames(
    content: &str,
    format: FrameLogFormat,
) -> Result<(Vec<ParsedFrame>, &'static str), BenchmarkError> {
    let content = content.trim_start_matches('\u{feff}');
    let mut lines = content
        .lines()
        .enumerate()
        .filter(|(_, l)| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with('#')
        });
    let (header_line_no, header_raw) = lines
        .next()
        .ok_or_else(|| BenchmarkError::InvalidFormat("frame log is empty".to_string()))?;
    let headers: Vec<String> = split_csv_line(header_raw)
        .iter()
        .map(|h| normalize_header(h))
        .collect();
    if headers.len() < 2 {
        return Err(BenchmarkError::InvalidFormat(format!(
            "line {}: header must contain at least two comma-separated columns",
            header_line_no + 1
        )));
    }

    // Resolve as columnas segundo o formato elixido/detectado.
    let (ft_idx, ts_idx, ft_column_label, expected) = match format {
        FrameLogFormat::PresentMonCsv => {
            let ts = find_column(&headers, &["TimeInSeconds"]).ok_or_else(|| {
                BenchmarkError::InvalidFormat(
                    "PresentMon CSV header is missing the 'TimeInSeconds' column".to_string(),
                )
            })?;
            let ft = find_column(&headers, &["msBetweenPresents"]).ok_or_else(|| {
                BenchmarkError::InvalidFormat(
                    "PresentMon CSV header is missing the 'msBetweenPresents' column".to_string(),
                )
            })?;
            (ft, Some(ts), "msBetweenPresents", "TimeInSeconds")
        }
        FrameLogFormat::NovaCsv => {
            let ft = find_column(
                &headers,
                &["frame_time_ms", "frametime_ms", "frame_time", "frametime"],
            )
            .ok_or_else(|| {
                BenchmarkError::InvalidFormat(
                    "CSV header must contain a 'frame_time_ms' column".to_string(),
                )
            })?;
            let ts = find_column(&headers, &["timestamp_ms", "time_ms"]);
            (ft, ts, "frame_time_ms", "timestamp_ms")
        }
    };

    let mut frames: Vec<ParsedFrame> = Vec::new();
    for (line_idx, raw_line) in lines {
        let line_no = line_idx + 1;
        if frames.len() >= MAX_FRAME_ROWS {
            return Err(BenchmarkError::InvalidFormat(format!(
                "frame log has more than {MAX_FRAME_ROWS} rows"
            )));
        }
        let fields = split_csv_line(raw_line);
        if fields.len() != headers.len() {
            return Err(BenchmarkError::InvalidFormat(format!(
                "line {line_no}: expected {} columns, found {}",
                headers.len(),
                fields.len()
            )));
        }
        let ft_raw = &fields[ft_idx];
        if ft_raw.is_empty() {
            return Err(BenchmarkError::InvalidFormat(format!(
                "line {line_no}: empty {ft_column_label} value"
            )));
        }
        let ft = parse_positive_float(ft_raw, ft_column_label, line_no)?;
        if ft <= 0.0 || ft > MAX_PLAUSIBLE_FRAME_TIME_MS {
            return Err(BenchmarkError::InvalidFormat(format!(
                "line {line_no}: {ft_column_label} value {ft} ms is outside the plausible range (0, {MAX_PLAUSIBLE_FRAME_TIME_MS}]"
            )));
        }
        let timestamp_ms = match ts_idx {
            Some(i) => {
                let raw = &fields[i];
                if raw.is_empty() {
                    return Err(BenchmarkError::InvalidFormat(format!(
                        "line {line_no}: empty {expected} value"
                    )));
                }
                let v = parse_positive_float(raw, expected, line_no)?;
                if v < 0.0 {
                    return Err(BenchmarkError::InvalidFormat(format!(
                        "line {line_no}: {expected} negative"
                    )));
                }
                Some(match format {
                    FrameLogFormat::PresentMonCsv => v * 1000.0,
                    FrameLogFormat::NovaCsv => v,
                })
            }
            None => None,
        };
        frames.push(ParsedFrame {
            frame_time_ms: ft,
            timestamp_ms,
        });
    }

    if frames.len() < MIN_FRAMES {
        return Err(BenchmarkError::InvalidFormat(format!(
            "frame log has only {} frame(s); at least {MIN_FRAMES} are required for meaningful statistics",
            frames.len()
        )));
    }
    Ok((frames, ft_column_label))
}

fn detect_format(headers_line: &str) -> Result<FrameLogFormat, BenchmarkError> {
    let headers: Vec<String> = split_csv_line(headers_line)
        .iter()
        .map(|h| normalize_header(h))
        .collect();
    if find_column(&headers, &["TimeInSeconds"]).is_some()
        && find_column(&headers, &["msBetweenPresents"]).is_some()
    {
        return Ok(FrameLogFormat::PresentMonCsv);
    }
    if find_column(
        &headers,
        &["frame_time_ms", "frametime_ms", "frame_time", "frametime"],
    )
    .is_some()
    {
        return Ok(FrameLogFormat::NovaCsv);
    }
    Err(BenchmarkError::InvalidFormat(
        "unrecognized frame log header: expected PresentMon columns 'TimeInSeconds' + 'msBetweenPresents' or a CSV with 'frame_time_ms'"
            .to_string(),
    ))
}

/// Analiza un rexistro de frame-times e calcula estatísticas reais.
///
/// - `format_hint`: `None`/`"auto"` detecta o formato pola cabeceira;
///   `"presentmon"`/`"presentmon_csv"` ou `"nova"`/`"nova_csv"` fórzao.
/// - `source_name`: nome orixinal do ficheiro (só para a metodoloxía).
pub fn analyze_frame_log(
    content: &str,
    format_hint: Option<&str>,
    source_name: Option<&str>,
) -> Result<FrameTimeAnalysis, BenchmarkError> {
    if content.trim().is_empty() {
        return Err(BenchmarkError::InvalidFormat("frame log is empty".to_string()));
    }
    if content.len() > MAX_FRAME_LOG_BYTES {
        return Err(BenchmarkError::InvalidInput(format!(
            "frame log is too large ({} bytes > {MAX_FRAME_LOG_BYTES} bytes)",
            content.len()
        )));
    }
    let hint = parse_format_hint(format_hint)?;
    let format = match hint {
        Some(f) => f,
        None => {
            let first = content
                .trim_start_matches('\u{feff}')
                .lines()
                .find(|l| !l.trim().is_empty() && !l.trim().starts_with('#'))
                .ok_or_else(|| BenchmarkError::InvalidFormat("frame log is empty".to_string()))?;
            detect_format(first)?
        }
    };
    let (frames, ft_label) = parse_frames(content, format)?;

    let n = frames.len();
    let mut frame_times: Vec<f64> = frames.iter().map(|f| f.frame_time_ms).collect();
    let sum_ft: f64 = frame_times.iter().sum();
    let mean_ft = sum_ft / n as f64;
    frame_times.sort_by(|a, b| a.partial_cmp(b).unwrap());

    // Percentil nearest-rank: índice = ceil(p * n) - 1.
    let percentile = |sorted: &[f64], p: f64| -> f64 {
        let idx = ((p * sorted.len() as f64).ceil() as isize - 1).clamp(0, sorted.len() as isize - 1);
        sorted[idx as usize]
    };

    // Medias de FPS dos frames máis lentos (1% e 0.1%).
    let lows = |fraction: f64| -> f64 {
        let k = ((sorted_len_ceil(&frame_times, fraction)) as usize).max(1).min(n);
        let slowest = &frame_times[n - k..];
        let slow_sum: f64 = slowest.iter().sum();
        if slow_sum <= 0.0 {
            0.0
        } else {
            k as f64 * 1000.0 / slow_sum
        }
    };
    let fps_1pct_lows = lows(0.01);
    let fps_0p1pct_lows = lows(0.001);

    let median = percentile(&frame_times, 0.5);
    let stutter_threshold_ms = STUTTER_MULTIPLIER * median;
    let stutters = frame_times
        .iter()
        .filter(|ft| **ft > stutter_threshold_ms)
        .count()
        .min(u32::MAX as usize) as u32;

    let timestamp_start_ms = frames.iter().filter_map(|f| f.timestamp_ms).reduce(f64::min);
    let timestamp_end_ms = frames.iter().filter_map(|f| f.timestamp_ms).reduce(f64::max);
    let duration_seconds = sum_ft / 1000.0;

    let source = source_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| format!(" from '{s}'"))
        .unwrap_or_default();
    let methodology = format!(
        "Measured frame intervals parsed{source} (format '{}', column '{}', {} frames). \
fps_average = 1000 / mean(frame_time_ms) (harmonic mean of per-frame FPS); \
fps_1pct_lows / fps_0p1pct_lows = k * 1000 / sum of the k slowest frame intervals, k = ceil(n * 0.01) / ceil(n * 0.001); \
frame_time_p99_ms = nearest-rank 99th percentile; \
stutter = frame_time_ms > 2 * median ({:.3} ms); \
duration_seconds = sum(frame_time_ms) / 1000. \
Frames were captured by the external tool; NOVA did not capture or alter them.",
        format.as_str(),
        ft_label,
        n,
        stutter_threshold_ms
    );

    Ok(FrameTimeAnalysis {
        format: format.as_str().to_string(),
        frame_count: n as u64,
        duration_seconds,
        fps_average: 1000.0 / mean_ft,
        fps_1pct_lows,
        fps_0p1pct_lows,
        frame_time_avg_ms: mean_ft,
        frame_time_p99_ms: percentile(&frame_times, 0.99),
        frame_time_min_ms: frame_times[0],
        frame_time_max_ms: frame_times[n - 1],
        stutters_detected: stutters,
        stutter_threshold_ms,
        timestamp_start_ms,
        timestamp_end_ms,
        methodology,
    })
}

fn sorted_len_ceil(sorted: &[f64], fraction: f64) -> usize {
    // ceil(n * fracción) sen erros de coma flotante en enteros exactos.
    let raw = sorted.len() as f64 * fraction;
    let ceiled = raw.ceil() as usize;
    if (raw - raw.round()).abs() < 1e-9 {
        raw.round() as usize
    } else {
        ceiled
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nova_csv_with_frames(frames: &[f64]) -> String {
        let mut s = String::from("frame_time_ms,timestamp_ms\n");
        let mut t = 0.0;
        for f in frames {
            s.push_str(&format!("{f},{t}\n"));
            t += f;
        }
        s
    }

    #[test]
    fn computes_known_statistics_from_nova_csv() {
        // 99 frames a 10 ms + 1 frame a 100 ms = 100 frames.
        let mut frames = vec![10.0; 99];
        frames.push(100.0);
        let csv = nova_csv_with_frames(&frames);
        let a = analyze_frame_log(&csv, None, Some("run1.csv")).unwrap();
        assert_eq!(a.format, "nova_csv");
        assert_eq!(a.frame_count, 100);
        // suma = 1090 ms
        assert!((a.duration_seconds - 1.09).abs() < 1e-9);
        assert!((a.frame_time_avg_ms - 10.9).abs() < 1e-9);
        assert!((a.fps_average - 1000.0 / 10.9).abs() < 1e-9);
        // k = 1 frame máis lento (100 ms) -> 10 FPS tanto para 1% como 0.1%.
        assert!((a.fps_1pct_lows - 10.0).abs() < 1e-9);
        assert!((a.fps_0p1pct_lows - 10.0).abs() < 1e-9);
        // p99 nearest-rank con n=100: rango ceil(0.99*100)=99 -> 99º valor = 10 ms
        // (o único frame de 100 ms queda fóra do 1% superior).
        assert!((a.frame_time_p99_ms - 10.0).abs() < 1e-9);
        assert!((a.frame_time_min_ms - 10.0).abs() < 1e-9);
        assert!((a.frame_time_max_ms - 100.0).abs() < 1e-9);
        assert!((a.stutter_threshold_ms - 20.0).abs() < 1e-9);
        assert_eq!(a.stutters_detected, 1);
        assert_eq!(a.timestamp_start_ms, Some(0.0));
        // O último timestamp é o inicio do último frame (suma dos 99 primeiros):
        assert!((a.timestamp_end_ms.unwrap() - 990.0).abs() < 1e-9);
        assert!(a.methodology.contains("run1.csv"));
        assert!(a.methodology.contains("NOVA did not capture"));
    }

    #[test]
    fn percentiles_use_more_than_one_slow_frame_when_sample_is_large() {
        // 1000 frames: 995 a 5 ms, 5 a 50 ms (0.5% lentos).
        let mut frames = vec![5.0; 995];
        frames.extend(vec![50.0; 5]);
        let csv = nova_csv_with_frames(&frames);
        let a = analyze_frame_log(&csv, Some("auto"), None).unwrap();
        assert_eq!(a.frame_count, 1000);
        // 1% -> k = 10 frames máis lentos: 5 de 50ms + 5 de 5ms = 275ms -> 36.3636 FPS
        let expect_1pct = 10.0 * 1000.0 / 275.0;
        assert!((a.fps_1pct_lows - expect_1pct).abs() < 1e-9);
        // 0.1% -> k = 1 frame: 50 ms -> 20 FPS
        assert!((a.fps_0p1pct_lows - 20.0).abs() < 1e-9);
        // p99 nearest-rank: ceil(0.99*1000)-1 = 989 -> índice 989 está entre os 5ms (índices 0..994)
        assert!((a.frame_time_p99_ms - 5.0).abs() < 1e-9);
        // mediana 5 ms -> limiar 10 ms -> 5 stutters
        assert_eq!(a.stutters_detected, 5);
    }

    #[test]
    fn parses_presentmon_csv_with_quotes_and_extra_columns() {
        let mut csv = String::from(
            "Application,ProcessID,TimeInSeconds,msBetweenPresents,msInPresentAPI\n",
        );
        for i in 0..120 {
            let t = i as f64 * 0.016;
            csv.push_str(&format!("\"Game, Deluxe.exe\",4242,{t:.6},16.6667,1.2\n"));
        }
        let a = analyze_frame_log(&csv, None, None).unwrap();
        assert_eq!(a.format, "presentmon_csv");
        assert_eq!(a.frame_count, 120);
        assert!((a.fps_average - 60.00012).abs() < 0.01);
        assert_eq!(a.stutters_detected, 0);
        assert!(a.timestamp_start_ms.unwrap().abs() < 1e-9);
        assert!(a.methodology.contains("msBetweenPresents"));
    }

    #[test]
    fn rejects_malformed_or_untrustworthy_logs() {
        // Poucos frames.
        let short = nova_csv_with_frames(&[16.6; 59]);
        assert!(matches!(
            analyze_frame_log(&short, None, None),
            Err(BenchmarkError::InvalidFormat(_))
        ));
        // Frame non positivo.
        let mut frames = vec![16.6; 70];
        frames[10] = 0.0;
        let csv = nova_csv_with_frames(&frames);
        assert!(analyze_frame_log(&csv, None, None).is_err());
        // Frame absurdo.
        let mut frames = vec![16.6; 70];
        frames[10] = 99_999.0;
        let csv = nova_csv_with_frames(&frames);
        assert!(analyze_frame_log(&csv, None, None).is_err());
        // Texto que non é CSV.
        assert!(matches!(
            analyze_frame_log("hello world", None, None),
            Err(BenchmarkError::InvalidFormat(_))
        ));
        // PresentMon sen msBetweenPresents.
        let csv = "TimeInSeconds,Other\n1,2\n";
        assert!(analyze_frame_log(csv, Some("presentmon"), None).is_err());
        // Formato descoñecido.
        assert!(matches!(
            analyze_frame_log("frame_time_ms\n16.6\n", Some("bogus"), None),
            Err(BenchmarkError::InvalidInput(_))
        ));
        // Liña con columnas de máis.
        let csv = "frame_time_ms\n16.6,extra\n".repeat(80);
        assert!(analyze_frame_log(&csv, None, None).is_err());
        // Rexistro baleiro.
        assert!(analyze_frame_log("", None, None).is_err());
    }

    #[test]
    fn split_csv_line_handles_quotes() {
        assert_eq!(
            split_csv_line("a, \"b,c\", \"d\"\"e\", "),
            vec!["a", "b,c", "d\"e", ""]
        );
    }

    #[test]
    fn comments_and_blank_lines_are_ignored_in_nova_csv() {
        let mut csv = String::from("# captured with tool X\nframe_time_ms,timestamp_ms\n\n");
        for i in 0..75 {
            csv.push_str(&format!("20.0,{}\n", i as f64 * 20.0));
        }
        let a = analyze_frame_log(&csv, Some("nova"), None).unwrap();
        assert_eq!(a.frame_count, 75);
        assert!((a.fps_average - 50.0).abs() < 1e-9);
        assert_eq!(a.stutters_detected, 0);
    }
}
