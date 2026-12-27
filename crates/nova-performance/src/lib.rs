use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Una sola medición de frame time (en milisegundos).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameTimeSample {
    pub frame_index: u64,
    pub frame_time_ms: f64,
    pub timestamp_ms: f64,
}

fn default_source() -> String {
    "unspecified".to_string()
}

fn default_confidence() -> String {
    "low".to_string()
}

/// Resultado de una medición de rendimiento en un punto dado.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PerformanceSnapshot {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub captured_at: String,
    #[serde(default)]
    pub fps_average: Option<f64>,
    #[serde(default)]
    pub fps_1pct_lows: Option<f64>,
    #[serde(default)]
    pub fps_0p1pct_lows: Option<f64>,
    #[serde(default)]
    pub frame_time_avg_ms: Option<f64>,
    #[serde(default)]
    pub frame_time_p99_ms: Option<f64>,
    #[serde(default)]
    pub cpu_utilization_percent: Option<f64>,
    #[serde(default)]
    pub memory_used_bytes: Option<u64>,
    #[serde(default)]
    pub gpu_utilization_percent: Option<f64>,
    #[serde(default)]
    pub gpu_memory_used_bytes: Option<u64>,
    #[serde(default)]
    pub thermal_state: Option<String>,
    #[serde(default)]
    pub battery_percent: Option<u32>,
    #[serde(default)]
    pub power_source: Option<String>,
    #[serde(default = "default_source")]
    pub source: String,
    #[serde(default = "default_confidence")]
    pub confidence: String,
}

impl Default for PerformanceSnapshot {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            captured_at: Utc::now().to_rfc3339(),
            fps_average: None,
            fps_1pct_lows: None,
            fps_0p1pct_lows: None,
            frame_time_avg_ms: None,
            frame_time_p99_ms: None,
            cpu_utilization_percent: None,
            memory_used_bytes: None,
            gpu_utilization_percent: None,
            gpu_memory_used_bytes: None,
            thermal_state: None,
            battery_percent: None,
            power_source: None,
            source: "unspecified".to_string(),
            confidence: "low".to_string(),
        }
    }
}

/// Resultado agregado de una sesión de benchmark.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BenchmarkResult {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub experiment_id: String,
    #[serde(default)]
    pub game_id: String,
    #[serde(default)]
    pub hardware_snapshot_id: String,
    #[serde(default)]
    pub runtime_id: Option<String>,
    #[serde(default)]
    pub graphics_backend: Option<String>,
    #[serde(default)]
    pub configuration: serde_json::Value,
    #[serde(default)]
    pub duration_seconds: u64,
    #[serde(default)]
    pub snapshots: Vec<PerformanceSnapshot>,
    #[serde(default)]
    pub fps_average: Option<f64>,
    #[serde(default)]
    pub fps_1pct_lows: Option<f64>,
    #[serde(default)]
    pub fps_0p1pct_lows: Option<f64>,
    #[serde(default)]
    pub frame_time_avg_ms: Option<f64>,
    #[serde(default)]
    pub frame_time_p99_ms: Option<f64>,
    #[serde(default)]
    pub max_memory_bytes: Option<u64>,
    #[serde(default)]
    pub avg_cpu_percent: Option<f64>,
    #[serde(default)]
    pub crashes: u32,
    #[serde(default)]
    pub stutters_detected: u32,
    #[serde(default)]
    pub completed: bool,
    #[serde(default)]
    pub measurement_methodology: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default = "default_source")]
    pub source: String,
    #[serde(default = "default_confidence")]
    pub confidence: String,
}

impl Default for BenchmarkResult {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            experiment_id: String::new(),
            game_id: String::new(),
            hardware_snapshot_id: String::new(),
            runtime_id: None,
            graphics_backend: None,
            configuration: serde_json::json!({}),
            duration_seconds: 0,
            snapshots: Vec::new(),
            fps_average: None,
            fps_1pct_lows: None,
            fps_0p1pct_lows: None,
            frame_time_avg_ms: None,
            frame_time_p99_ms: None,
            max_memory_bytes: None,
            avg_cpu_percent: None,
            crashes: 0,
            stutters_detected: 0,
            completed: false,
            measurement_methodology: "unspecified".to_string(),
            created_at: Utc::now().to_rfc3339(),
            source: "unspecified".to_string(),
            confidence: "low".to_string(),
        }
    }
}

impl BenchmarkResult {
    /// Calcula métricas agregadas a partir de los snapshots capturados.
    pub fn aggregate_from_snapshots(&mut self) {
        if self.snapshots.is_empty() {
            return;
        }

        let fps_values: Vec<f64> = self
            .snapshots
            .iter()
            .filter_map(|s| s.fps_average)
            .collect();
        fn percentile(sorted: &[f64], p: f64) -> f64 {
            let n = sorted.len();
            if n == 0 {
                return 0.0;
            }
            if n == 1 {
                return sorted[0];
            }
            let idx = (n as f64 * p).round() as usize;
            let idx = idx.saturating_sub(1).min(n - 1);
            sorted[idx]
        }

        if !fps_values.is_empty() {
            let sum: f64 = fps_values.iter().sum();
            self.fps_average = Some(sum / fps_values.len() as f64);
            let mut sorted = fps_values.clone();
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
            self.fps_1pct_lows = Some(percentile(&sorted, 0.01));
            self.fps_0p1pct_lows = Some(percentile(&sorted, 0.001));
        }

        let ft_values: Vec<f64> = self
            .snapshots
            .iter()
            .filter_map(|s| s.frame_time_avg_ms)
            .collect();
        if !ft_values.is_empty() {
            let sum: f64 = ft_values.iter().sum();
            self.frame_time_avg_ms = Some(sum / ft_values.len() as f64);
            let mut sorted = ft_values.clone();
            sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
            self.frame_time_p99_ms = Some(percentile(&sorted, 0.99));
        }

        let mem_values: Vec<u64> = self
            .snapshots
            .iter()
            .filter_map(|s| s.memory_used_bytes)
            .collect();
        if !mem_values.is_empty() {
            self.max_memory_bytes = Some(*mem_values.iter().max().unwrap());
        }

        let cpu_values: Vec<f64> = self
            .snapshots
            .iter()
            .filter_map(|s| s.cpu_utilization_percent)
            .collect();
        if !cpu_values.is_empty() {
            let sum: f64 = cpu_values.iter().sum();
            self.avg_cpu_percent = Some(sum / cpu_values.len() as f64);
        }

        self.crashes = self.snapshots.iter().filter(|s| s.source.contains("crash")).count() as u32;
        self.stutters_detected = self
            .snapshots
            .iter()
            .filter(|s| {
                s.frame_time_avg_ms.unwrap_or(0.0) > 50.0 // stutter umbral: >50ms por frame
            })
            .count() as u32;
        self.completed = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregates_snapshots() {
        let mut result = BenchmarkResult::default();
        result.experiment_id = "exp1".into();
        result.game_id = "game1".into();
        result.hardware_snapshot_id = "hw1".into();

        for i in 0..10 {
            result.snapshots.push(PerformanceSnapshot {
                id: format!("snap{i}"),
                captured_at: Utc::now().to_rfc3339(),
                fps_average: Some(60.0 + i as f64),
                frame_time_avg_ms: Some(16.0 + i as f64),
                cpu_utilization_percent: Some(40.0 + i as f64),
                memory_used_bytes: Some(1024 * 1024 * 500 + i * 1024 * 1024),
                ..Default::default()
            });
        }

        result.aggregate_from_snapshots();
        assert!(result.completed);
        assert!(result.fps_average.is_some());
        assert!(result.fps_average.unwrap() > 60.0);
        assert!(result.fps_1pct_lows.is_some());
        assert!(result.frame_time_avg_ms.is_some());
        assert!(result.max_memory_bytes.is_some());
        assert!(result.avg_cpu_percent.is_some());
    }

    #[test]
    fn detects_stutters() {
        let mut result = BenchmarkResult::default();
        result.snapshots.push(PerformanceSnapshot {
            id: "s1".into(),
            captured_at: Utc::now().to_rfc3339(),
            frame_time_avg_ms: Some(100.0), // >50ms = stutter
            ..Default::default()
        });
        result.snapshots.push(PerformanceSnapshot {
            id: "s2".into(),
            captured_at: Utc::now().to_rfc3339(),
            frame_time_avg_ms: Some(16.0),
            ..Default::default()
        });
        result.aggregate_from_snapshots();
        assert_eq!(result.stutters_detected, 1);
    }
}
