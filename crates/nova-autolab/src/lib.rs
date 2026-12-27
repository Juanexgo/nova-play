use chrono::Utc;
use nova_performance::BenchmarkResult;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;

/// Estado de un experimento.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum ExperimentStatus {
    #[default]
    Draft,
    Running,
    Completed,
    Failed,
    Cancelled,
}

/// Tipo de experimento.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum ExperimentType {
    /// Comparación A/B entre dos configuraciones.
    ABTest,
    /// Ejecución única de benchmark.
    #[default]
    SingleRun,
    /// Prueba de estabilidad (multiple runs).
    StabilityTest,
}

/// Un experimento reproducible de rendimiento/compatibilidad.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Experiment {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub experiment_type: ExperimentType,
    #[serde(default)]
    pub game_id: String,
    #[serde(default)]
    pub hardware_snapshot_id: String,
    #[serde(default)]
    pub status: ExperimentStatus,
    #[serde(default)]
    pub configurations: Vec<ExperimentConfiguration>,
    #[serde(default)]
    pub results: Vec<String>, // IDs de BenchmarkResult
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    pub completed_at: Option<String>,
    #[serde(default)]
    pub notes: String,
}

impl Default for Experiment {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: String::new(),
            description: String::new(),
            experiment_type: ExperimentType::SingleRun,
            game_id: String::new(),
            hardware_snapshot_id: String::new(),
            status: ExperimentStatus::Draft,
            configurations: Vec::new(),
            results: Vec::new(),
            created_at: Utc::now().to_rfc3339(),
            updated_at: Utc::now().to_rfc3339(),
            completed_at: None,
            notes: String::new(),
        }
    }
}

/// Una configuración dentro de un experimento.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExperimentConfiguration {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub runtime_id: Option<String>,
    #[serde(default)]
    pub graphics_backend: Option<String>,
    #[serde(default)]
    pub environment_variables: HashMap<String, String>,
    #[serde(default)]
    pub launch_arguments: Vec<String>,
    #[serde(default)]
    pub resolution_width: Option<u32>,
    #[serde(default)]
    pub resolution_height: Option<u32>,
    #[serde(default)]
    pub quality_preset: Option<String>,
    #[serde(default)]
    pub notes: String,
}

impl Default for ExperimentConfiguration {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            name: String::new(),
            runtime_id: None,
            graphics_backend: None,
            environment_variables: HashMap::new(),
            launch_arguments: Vec::new(),
            resolution_width: None,
            resolution_height: None,
            quality_preset: None,
            notes: String::new(),
        }
    }
}

/// Comparación entre dos resultados de benchmark (A/B).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ABComparison {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub experiment_id: String,
    #[serde(default)]
    pub config_a_id: String,
    #[serde(default)]
    pub config_b_id: String,
    #[serde(default)]
    pub result_a_id: String,
    #[serde(default)]
    pub result_b_id: String,
    #[serde(default)]
    pub fps_delta_percent: Option<f64>,
    #[serde(default)]
    pub frame_time_delta_percent: Option<f64>,
    #[serde(default)]
    pub memory_delta_percent: Option<f64>,
    #[serde(default)]
    pub winner: Option<String>, // "A", "B", o "tie"
    #[serde(default)]
    pub confidence: String,
    #[serde(default)]
    pub created_at: String,
}

impl Default for ABComparison {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            experiment_id: String::new(),
            config_a_id: String::new(),
            config_b_id: String::new(),
            result_a_id: String::new(),
            result_b_id: String::new(),
            fps_delta_percent: None,
            frame_time_delta_percent: None,
            memory_delta_percent: None,
            winner: None,
            confidence: "low".to_string(),
            created_at: Utc::now().to_rfc3339(),
        }
    }
}

/// Motor de experimentos: gestiona creación, ejecución y comparación.
/// Nota: no ejecuta benchmarks por sí solo; provee la infraestructura para
/// registrar, ejecutar (cuando haya un runtime disponible) y comparar resultados.
pub struct ExperimentEngine {
    pub experiments: HashMap<String, Experiment>,
    pub comparisons: HashMap<String, ABComparison>,
}

impl Default for ExperimentEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl ExperimentEngine {
    pub fn new() -> Self {
        Self {
            experiments: HashMap::new(),
            comparisons: HashMap::new(),
        }
    }

    pub fn create_experiment(&mut self, mut exp: Experiment) -> String {
        exp.id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        exp.created_at = now.clone();
        exp.updated_at = now;
        let id = exp.id.clone();
        self.experiments.insert(id.clone(), exp);
        id
    }

    pub fn add_configuration(&mut self, experiment_id: &str, mut config: ExperimentConfiguration) -> Option<String> {
        let exp = self.experiments.get_mut(experiment_id)?;
        if config.id.is_empty() {
            config.id = Uuid::new_v4().to_string();
        }
        let id = config.id.clone();
        exp.configurations.push(config);
        exp.updated_at = Utc::now().to_rfc3339();
        Some(id)
    }

    pub fn start_experiment(&mut self, experiment_id: &str) -> Result<(), String> {
        let exp = self.experiments.get_mut(experiment_id)
            .ok_or_else(|| format!("Experiment {} not found", experiment_id))?;
        if exp.status != ExperimentStatus::Draft {
            return Err(format!("Experiment {} is not in Draft state", experiment_id));
        }
        if exp.configurations.is_empty() {
            return Err("Cannot start experiment with no configurations".into());
        }
        exp.status = ExperimentStatus::Running;
        exp.updated_at = Utc::now().to_rfc3339();
        Ok(())
    }

    pub fn add_result(&mut self, experiment_id: &str, mut result: BenchmarkResult) -> Result<String, String> {
        let exp = self.experiments.get_mut(experiment_id)
            .ok_or_else(|| format!("Experiment {} not found", experiment_id))?;
        if exp.status != ExperimentStatus::Running {
            return Err(format!("Experiment {} is not running", experiment_id));
        }
        if result.id.is_empty() {
            result.id = Uuid::new_v4().to_string();
        }
        let id = result.id.clone();
        exp.results.push(id.clone());
        exp.updated_at = Utc::now().to_rfc3339();
        Ok(id)
    }

    pub fn complete_experiment(&mut self, experiment_id: &str) -> Result<(), String> {
        let exp = self.experiments.get_mut(experiment_id)
            .ok_or_else(|| format!("Experiment {} not found", experiment_id))?;
        exp.status = ExperimentStatus::Completed;
        exp.completed_at = Some(Utc::now().to_rfc3339());
        exp.updated_at = Utc::now().to_rfc3339();
        Ok(())
    }

    /// Genera una comparación A/B entre dos configuraciones de un experimento.
    /// Requiere que ambos resultados existan y estén completados.
    pub fn compare_ab(
        &mut self,
        experiment_id: &str,
        config_a_id: &str,
        config_b_id: &str,
        result_a: &BenchmarkResult,
        result_b: &BenchmarkResult,
    ) -> Result<ABComparison, String> {
        let exp = self.experiments.get(experiment_id)
            .ok_or_else(|| format!("Experiment {} not found", experiment_id))?;

        if !result_a.completed || !result_b.completed {
            return Err("Both results must be completed for comparison".into());
        }

        let has_config = |id: &str| exp.configurations.iter().any(|c| c.id == id);
        if !has_config(config_a_id) {
            return Err(format!("Configuration {} not found in experiment {}", config_a_id, experiment_id));
        }
        if !has_config(config_b_id) {
            return Err(format!("Configuration {} not found in experiment {}", config_b_id, experiment_id));
        }

        let mut comp = ABComparison::default();
        comp.experiment_id = experiment_id.to_string();
        comp.config_a_id = config_a_id.to_string();
        comp.config_b_id = config_b_id.to_string();
        comp.result_a_id = result_a.id.clone();
        comp.result_b_id = result_b.id.clone();

        // FPS delta
        if let (Some(fps_a), Some(fps_b)) = (result_a.fps_average, result_b.fps_average) {
            if fps_a > 0.0 {
                comp.fps_delta_percent = Some((fps_b - fps_a) / fps_a * 100.0);
            }
        }

        // Frame time delta
        if let (Some(ft_a), Some(ft_b)) = (result_a.frame_time_avg_ms, result_b.frame_time_avg_ms) {
            if ft_a > 0.0 {
                comp.frame_time_delta_percent = Some((ft_b - ft_a) / ft_a * 100.0);
            }
        }

        // Memory delta
        if let (Some(mem_a), Some(mem_b)) = (result_a.max_memory_bytes, result_b.max_memory_bytes) {
            if mem_a > 0 {
                comp.memory_delta_percent = Some((mem_b as f64 - mem_a as f64) / mem_a as f64 * 100.0);
            }
        }

        // Determinar ganador (mayor FPS es mejor; si hay empate de FPS, menor frame time)
        comp.winner = match (result_a.fps_average, result_b.fps_average) {
            (Some(a), Some(b)) => {
                if (a - b).abs() < 0.5 {
                    Some("tie".to_string())
                } else if a > b {
                    Some("A".to_string())
                } else {
                    Some("B".to_string())
                }
            }
            _ => Some("tie".to_string()),
        };

        // Confianza basada en si hay datos completos
        comp.confidence = if result_a.completed && result_b.completed && result_a.snapshots.len() >= 10 && result_b.snapshots.len() >= 10 {
            "medium".to_string()
        } else {
            "low".to_string()
        };

        comp.created_at = Utc::now().to_rfc3339();
        let comp_id = comp.id.clone();
        let comp_return = comp.clone();
        self.comparisons.insert(comp_id, comp);
        Ok(comp_return)
    }

    pub fn get_experiment(&self, id: &str) -> Option<&Experiment> {
        self.experiments.get(id)
    }

    pub fn list_experiments(&self) -> Vec<&Experiment> {
        self.experiments.values().collect()
    }

    pub fn get_comparison(&self, id: &str) -> Option<&ABComparison> {
        self.comparisons.get(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_performance::PerformanceSnapshot;

    #[test]
    fn create_and_start_experiment() {
        let mut engine = ExperimentEngine::new();
        let mut exp = Experiment::default();
        exp.name = "Test DX11 vs DXVK".into();
        exp.game_id = "game1".into();
        exp.hardware_snapshot_id = "hw1".into();

        let id = engine.create_experiment(exp);
        assert_eq!(engine.get_experiment(&id).unwrap().status, ExperimentStatus::Draft);

        engine.add_configuration(&id, ExperimentConfiguration {
            name: "Wine + DXVK".into(),
            graphics_backend: Some("dxvk".into()),
            quality_preset: Some("Balanced".into()),
            ..Default::default()
        }).unwrap();

        engine.add_configuration(&id, ExperimentConfiguration {
            name: "Wine + D3DMetal".into(),
            graphics_backend: Some("d3dmetal".into()),
            quality_preset: Some("Balanced".into()),
            ..Default::default()
        }).unwrap();

        engine.start_experiment(&id).unwrap();
        assert_eq!(engine.get_experiment(&id).unwrap().status, ExperimentStatus::Running);
        assert_eq!(engine.get_experiment(&id).unwrap().configurations.len(), 2);
    }

    #[test]
    fn add_result_and_complete() {
        let mut engine = ExperimentEngine::new();
        let id = engine.create_experiment(Experiment::default());
        engine.add_configuration(&id, ExperimentConfiguration::default()).unwrap();
        engine.start_experiment(&id).unwrap();

        let mut result = BenchmarkResult::default();
        result.experiment_id = id.clone();
        result.game_id = "game1".into();
        result.hardware_snapshot_id = "hw1".into();
        result.snapshots.push(PerformanceSnapshot {
            id: "s1".into(),
            captured_at: Utc::now().to_rfc3339(),
            fps_average: Some(60.0),
            frame_time_avg_ms: Some(16.0),
            ..Default::default()
        });
        result.aggregate_from_snapshots();

        engine.add_result(&id, result).unwrap();
        engine.complete_experiment(&id).unwrap();
        assert_eq!(engine.get_experiment(&id).unwrap().status, ExperimentStatus::Completed);
    }

    #[test]
    fn ab_comparison() {
        let mut engine = ExperimentEngine::new();
        let id = engine.create_experiment(Experiment::default());
        engine.add_configuration(&id, ExperimentConfiguration { id: "cfg-a".into(), name: "A".into(), ..Default::default() }).unwrap();
        engine.add_configuration(&id, ExperimentConfiguration { id: "cfg-b".into(), name: "B".into(), ..Default::default() }).unwrap();

        let mut result_a = BenchmarkResult::default();
        result_a.id = "result-a".into();
        result_a.fps_average = Some(60.0);
        result_a.frame_time_avg_ms = Some(16.0);
        result_a.max_memory_bytes = Some(1024 * 1024 * 2000);
        result_a.completed = true;
        result_a.snapshots.push(PerformanceSnapshot::default());

        let mut result_b = BenchmarkResult::default();
        result_b.id = "result-b".into();
        result_b.fps_average = Some(75.0);
        result_b.frame_time_avg_ms = Some(13.0);
        result_b.max_memory_bytes = Some(1024 * 1024 * 1800);
        result_b.completed = true;
        result_b.snapshots.push(PerformanceSnapshot::default());

        let comp = engine.compare_ab(&id, "cfg-a", "cfg-b", &result_a, &result_b).unwrap();
        assert_eq!(comp.winner.as_deref(), Some("B"));
        assert!(comp.fps_delta_percent.is_some());
        assert!(comp.fps_delta_percent.unwrap() > 0.0); // B es más rápido que A
        assert!(comp.frame_time_delta_percent.is_some());
        assert!(comp.frame_time_delta_percent.unwrap() < 0.0); // B tiene menos frame time
    }

    #[test]
    fn rejects_comparison_with_incomplete_results() {
        let mut engine = ExperimentEngine::new();
        let id = engine.create_experiment(Experiment::default());
        engine.add_configuration(&id, ExperimentConfiguration { id: "cfg-a".into(), name: "A".into(), ..Default::default() }).unwrap();
        engine.add_configuration(&id, ExperimentConfiguration { id: "cfg-b".into(), name: "B".into(), ..Default::default() }).unwrap();

        let result_a = BenchmarkResult::default(); // incompleto
        let result_b = BenchmarkResult::default(); // incompleto

        let err = engine.compare_ab(&id, "cfg-a", "cfg-b", &result_a, &result_b);
        assert!(err.is_err());
    }

    #[test]
    fn rejects_comparison_with_unknown_configuration() {
        let mut engine = ExperimentEngine::new();
        let id = engine.create_experiment(Experiment::default());

        let mut result_a = BenchmarkResult::default();
        result_a.completed = true;
        let mut result_b = BenchmarkResult::default();
        result_b.completed = true;

        let err = engine.compare_ab(&id, "cfg-a", "cfg-b", &result_a, &result_b);
        assert!(err.is_err());
    }
}
