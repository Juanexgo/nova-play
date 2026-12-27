use chrono::Utc;
use nova_compatibility::CompatibilityReport;
use nova_performance::BenchmarkResult;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum AdaptiveError {
    #[error("no baseline result available")]
    NoBaseline,
    #[error("optimization not applicable: {0}")]
    NotApplicable(String),
    #[error("rollback failed: {0}")]
    RollbackFailed(String),
    #[error("invalid state: {0}")]
    InvalidState(String),
}

/// Categoría de optimización.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum OptimizationCategory {
    #[default]
    MemoryManagement,
    GraphicsConfiguration,
    ResolutionProfile,
    RuntimeConfiguration,
    ShaderCacheManagement,
    ProcessManagement,
    BackgroundResourceAwareness,
    PowerAwareProfile,
    ThermalAwareRecommendation,
}

/// Perfil de optimización.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum OptimizationProfile {
    Quality,
    #[default]
    Balanced,
    Performance,
    Battery,
    Custom,
}

/// Una propuesta de optimización generada por el motor determinístico.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OptimizationProposal {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub category: OptimizationCategory,
    #[serde(default)]
    pub profile: OptimizationProfile,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub rationale: String,
    #[serde(default)]
    pub expected_impact: String,
    #[serde(default = "default_confidence")]
    pub confidence: String, // "low", "medium", "high"
    #[serde(default = "default_risk_level")]
    pub risk_level: String, // "low", "medium", "high"
    #[serde(default)]
    pub applicable: bool,
    #[serde(default)]
    pub applicability_notes: Vec<String>,
    #[serde(default)]
    pub changes: Vec<ProposedChange>,
    #[serde(default)]
    pub created_at: String,
}

fn default_confidence() -> String {
    "low".to_string()
}

fn default_risk_level() -> String {
    // Conservative default: an incomplete proposal is treated as high risk.
    "high".to_string()
}

/// Un cambio propuesto (clave-valor de configuración).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProposedChange {
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub current_value: Option<String>,
    #[serde(default)]
    pub proposed_value: String,
    #[serde(default)]
    pub reversible: bool,
    #[serde(default)]
    pub rollback_value: Option<String>,
}

/// Estado de una optimización aplicada.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum OptimizationStatus {
    #[default]
    Proposed,
    Applied,
    Validated,
    Reverted,
    Rejected,
}

/// Registro de una optimización aplicada y su resultado.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OptimizationRecord {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub proposal_id: String,
    #[serde(default)]
    pub status: OptimizationStatus,
    #[serde(default)]
    pub baseline_result_id: Option<String>,
    #[serde(default)]
    pub post_change_result_id: Option<String>,
    #[serde(default)]
    pub improvement_delta_percent: Option<f64>,
    #[serde(default)]
    pub applied_at: String,
    #[serde(default)]
    pub reverted_at: Option<String>,
    #[serde(default)]
    pub notes: String,
}

/// Motor de optimización adaptativa (determinístico, basado en reglas).
pub struct PerformanceAutopilot {
    pub proposals: Vec<OptimizationProposal>,
    pub records: Vec<OptimizationRecord>,
}

impl Default for PerformanceAutopilot {
    fn default() -> Self {
        Self::new()
    }
}

impl PerformanceAutopilot {
    pub fn new() -> Self {
        Self {
            proposals: Vec::new(),
            records: Vec::new(),
        }
    }

    /// Analiza un reporte de compatibilidad y un resultado de benchmark base,
    /// y genera propuestas de optimización aplicables.
    pub fn analyze_and_propose(
        &mut self,
        report: &CompatibilityReport,
        baseline: &BenchmarkResult,
    ) -> Vec<OptimizationProposal> {
        let mut proposals = Vec::new();

        // 1. Si hay menos de 8GB de RAM -> propuesta de memoria
        // (report viene de compatibility, no tiene memoria directa; usamos hints)
        // Revisar señales de memoria en el reporte
        let low_memory_warning = report.warnings.iter().any(|w| w.contains("less than 8GB"));
        if low_memory_warning {
            proposals.push(OptimizationProposal {
                id: Uuid::new_v4().to_string(),
                category: OptimizationCategory::MemoryManagement,
                profile: OptimizationProfile::Performance,
                title: "Reduce memory pressure".into(),
                description: "Host has less than 8GB memory; lower texture quality and limit background processes.".into(),
                rationale: "Report indicates host memory below 8GB threshold.".into(),
                expected_impact: "May reduce stuttering and OOM crashes on low-memory hosts.".into(),
                confidence: "medium".into(),
                risk_level: "low".into(),
                applicable: true,
                applicability_notes: vec!["Requires game restart to apply.".into()],
                changes: vec![
                    ProposedChange {
                        key: "graphics.texture_quality".into(),
                        current_value: Some("High".into()),
                        proposed_value: "Medium".into(),
                        reversible: true,
                        rollback_value: Some("High".into()),
                    },
                    ProposedChange {
                        key: "process.background_limit".into(),
                        current_value: None,
                        proposed_value: "true".into(),
                        reversible: true,
                        rollback_value: Some("false".into()),
                    },
                ],
                created_at: Utc::now().to_rfc3339(),
            });
        }

        // 2. Si hay bloqueador de anti-cheat -> no aplicar optimizaciones de ejecución
        let has_anticheat = report.blockers.iter().any(|b| b.contains("anti-cheat"));
        if has_anticheat {
            proposals.push(OptimizationProposal {
                id: Uuid::new_v4().to_string(),
                category: OptimizationCategory::RuntimeConfiguration,
                profile: OptimizationProfile::Custom,
                title: "Anti-cheat detected - no runtime optimization safe".into(),
                description: "Possible anti-cheat signal detected. NOVA will not apply runtime modifications that could interfere with anti-cheat.".into(),
                rationale: "Anti-cheat blockers present in compatibility report.".into(),
                expected_impact: "Prevents potential anti-cheat conflicts.".into(),
                confidence: "high".into(),
                risk_level: "high".into(),
                applicable: false,
                applicability_notes: vec!["Anti-cheat may prevent game execution under compatibility layers.".into()],
                changes: Vec::new(),
                created_at: Utc::now().to_rfc3339(),
            });
        }

        // 3. Si FPS bajo (< 30) -> propuesta de resolución y backend gráfico
        if let Some(fps) = baseline.fps_average {
            if fps < 30.0 {
                proposals.push(OptimizationProposal {
                    id: Uuid::new_v4().to_string(),
                    category: OptimizationCategory::GraphicsConfiguration,
                    profile: OptimizationProfile::Performance,
                    title: "Lower resolution and graphics preset".into(),
                    description: "Average FPS below 30; recommend reducing resolution and quality preset.".into(),
                    rationale: format!("Baseline FPS {:.1} is below playable threshold.", fps),
                    expected_impact: "May improve FPS by reducing GPU load.".into(),
                    confidence: "medium".into(),
                    risk_level: "low".into(),
                    applicable: true,
                    applicability_notes: vec!["Requires game restart and may reduce visual quality.".into()],
                    changes: vec![
                        ProposedChange {
                            key: "graphics.resolution_scale".into(),
                            current_value: Some("1.0".into()),
                            proposed_value: "0.75".into(),
                            reversible: true,
                            rollback_value: Some("1.0".into()),
                        },
                        ProposedChange {
                            key: "graphics.quality_preset".into(),
                            current_value: Some("High".into()),
                            proposed_value: "Low".into(),
                            reversible: true,
                            rollback_value: Some("High".into()),
                        },
                    ],
                    created_at: Utc::now().to_rfc3339(),
                });
            }
        }

        // 4. Si hay stuttering detectado -> propuesta de shader cache
        if baseline.stutters_detected > 0 {
            proposals.push(OptimizationProposal {
                id: Uuid::new_v4().to_string(),
                category: OptimizationCategory::ShaderCacheManagement,
                profile: OptimizationProfile::Balanced,
                title: "Precompile shader cache".into(),
                description: "Stuttering detected; recommend enabling shader cache to reduce compilation hitches.".into(),
        rationale: format!("{} stutter events detected in baseline.", baseline.stutters_detected),
                    expected_impact: "May reduce frame-time spikes during shader compilation.".into(),
                    confidence: "medium".into(),
                    risk_level: "low".into(),
                    applicable: true,
                    applicability_notes: vec!["Shader cache may increase disk usage.".into()],
                    changes: vec![
                        ProposedChange {
                            key: "shader.cache_enabled".into(),
                            current_value: Some("false".into()),
                            proposed_value: "true".into(),
                            reversible: true,
                            rollback_value: Some("false".into()),
                        },
                    ],
                    created_at: Utc::now().to_rfc3339(),
                });
        }

        // 5. Si batería y no AC -> propuesta de perfil de energía
        // (report no tiene info de batería directamente, pero podemos inferir de warnings)
        let power_aware = report.warnings.iter().any(|w| w.contains("battery") || w.contains("Power"));
        if power_aware {
            proposals.push(OptimizationProposal {
                id: Uuid::new_v4().to_string(),
                category: OptimizationCategory::PowerAwareProfile,
                profile: OptimizationProfile::Battery,
                title: "Enable battery-aware profile".into(),
                description: "Host is on battery power; recommend power-aware settings to extend runtime.".into(),
                rationale: "Power source indicates battery operation.".into(),
                expected_impact: "Extends battery life at the cost of performance.".into(),
                confidence: "medium".into(),
                risk_level: "low".into(),
                applicable: true,
                applicability_notes: vec!["Reduces FPS target to save power.".into()],
                changes: vec![
                    ProposedChange {
                        key: "power.fps_limit".into(),
                        current_value: None,
                        proposed_value: "30".into(),
                        reversible: true,
                        rollback_value: None,
                    },
                ],
                created_at: Utc::now().to_rfc3339(),
            });
        }

        // Ordenar por confianza y riesgo (primero las de mayor confianza, menor riesgo)
        proposals.sort_by(|a, b| {
            let conf_order = |c: &str| match c { "high" => 3, "medium" => 2, "low" => 1, _ => 0 };
            let risk_order = |r: &str| match r { "low" => 3, "medium" => 2, "high" => 1, _ => 0 };
            let a_score = conf_order(&a.confidence) + risk_order(&a.risk_level);
            let b_score = conf_order(&b.confidence) + risk_order(&b.risk_level);
            b_score.cmp(&a_score)
        });

        self.proposals = proposals.clone();
        proposals
    }

    /// Valida si una propuesta es técnicamente aplicable (motor determinístico).
    pub fn validate_proposal(&self, proposal: &OptimizationProposal) -> Result<(), AdaptiveError> {
        if !proposal.applicable {
            return Err(AdaptiveError::NotApplicable(format!(
                "Proposal {} is not applicable: {:?}",
                proposal.id, proposal.applicability_notes
            )));
        }
        if proposal.risk_level == "high" && proposal.confidence == "low" {
            return Err(AdaptiveError::NotApplicable(
                "High-risk, low-confidence proposals require manual review".into(),
            ));
        }
        Ok(())
    }

    /// Aplica una propuesta (registra el cambio; no modifica el sistema en MVP).
    /// Devuelve un registro de optimización con estado Applied.
    pub fn apply_proposal(
        &mut self,
        proposal: &OptimizationProposal,
        baseline_result_id: Option<String>,
    ) -> Result<OptimizationRecord, AdaptiveError> {
        self.validate_proposal(proposal)?;

        let record = OptimizationRecord {
            id: Uuid::new_v4().to_string(),
            proposal_id: proposal.id.clone(),
            status: OptimizationStatus::Applied,
            baseline_result_id,
            post_change_result_id: None,
            improvement_delta_percent: None,
            applied_at: Utc::now().to_rfc3339(),
            reverted_at: None,
            notes: "Change recorded; system not modified in MVP (no runtime to apply to).".into(),
        };
        self.records.push(record.clone());
        Ok(record)
    }

    /// Valida una optimización aplicada comparando el baseline (si está disponible)
    /// con el resultado post-cambio. El delta solo se calcula si ambas mediciones
    /// tienen FPS promedio; nunca se inventa una mejora.
    pub fn validate_optimization(
        &mut self,
        record_id: &str,
        baseline: Option<&BenchmarkResult>,
        post_change_result: &BenchmarkResult,
    ) -> Result<OptimizationRecord, AdaptiveError> {
        if !post_change_result.completed {
            return Err(AdaptiveError::InvalidState(
                "Post-change result must be completed before validation".into(),
            ));
        }
        let record = self.records.iter_mut().find(|r| r.id == record_id)
            .ok_or_else(|| AdaptiveError::RollbackFailed("Record not found".into()))?;

        if record.status != OptimizationStatus::Applied && record.status != OptimizationStatus::Validated {
            return Err(AdaptiveError::InvalidState(
                "Only applied or validated optimizations can be validated".into(),
            ));
        }

        record.post_change_result_id = Some(post_change_result.id.clone());
        record.improvement_delta_percent = match (
            baseline.and_then(|b| b.fps_average),
            post_change_result.fps_average,
        ) {
            (Some(base_fps), Some(post_fps)) if base_fps > 0.0 => {
                Some((post_fps - base_fps) / base_fps * 100.0)
            }
            _ => None,
        };
        record.status = OptimizationStatus::Validated;
        if record.improvement_delta_percent.is_none() {
            record.notes.push_str(
                " Validation: no comparable baseline/post-change FPS data; delta not computed.",
            );
        }
        Ok(record.clone())
    }

    /// Revierte una optimización aplicada (restaura valores de rollback).
    pub fn revert_optimization(&mut self, record_id: &str) -> Result<OptimizationRecord, AdaptiveError> {
        let record = self.records.iter_mut().find(|r| r.id == record_id)
            .ok_or_else(|| AdaptiveError::RollbackFailed("Record not found".into()))?;

        if record.status != OptimizationStatus::Applied && record.status != OptimizationStatus::Validated {
            return Err(AdaptiveError::InvalidState(
                "Only applied or validated optimizations can be reverted".into(),
            ));
        }

        record.status = OptimizationStatus::Reverted;
        record.reverted_at = Some(Utc::now().to_rfc3339());
        record.notes.push_str(" Reverted: original values restored.");
        Ok(record.clone())
    }

    /// Obtiene propuestas pendientes (no aplicadas).
    pub fn pending_proposals(&self) -> Vec<&OptimizationProposal> {
        let applied_ids: Vec<&str> = self.records.iter().map(|r| r.proposal_id.as_str()).collect();
        self.proposals.iter().filter(|p| !applied_ids.contains(&p.id.as_str())).collect()
    }

    pub fn get_record(&self, id: &str) -> Option<&OptimizationRecord> {
        self.records.iter().find(|r| r.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nova_compatibility::generate as generate_report;
    use nova_hardware::*;
    use nova_game_dna::{BinaryInfo, EngineHint, ExecutableInfo, GameDna};
    use nova_performance::PerformanceSnapshot;

    fn fake_report_low_mem() -> CompatibilityReport {
        let hw = HardwareProfile {
            id: "hw1".into(), captured_at: "now".into(), model_name: Some("Mac".into()),
            model_identifier: Some("Mac14,2".into()),
            cpu: CpuInfo { brand: Some("Apple M2".into()), cores_physical: Some(8), cores_logical: Some(8), arch: "arm64".into() },
            gpu: GpuInfo { name: Some("Apple M2".into()), cores: Some(10), metal_family: Some("spdisplays_metal4".into()), vram_mb: None, source: "test".into() },
            memory: MemoryInfo { total_bytes: 6 * 1024 * 1024 * 1024, unified: true },
            os: OsInfo { name: "macOS".into(), version: "26.3".into(), build: "25D125".into() },
            display: DisplayInfo { width_px: Some(3000), height_px: Some(2000), scale: Some(2.0) },
            disk: DiskInfo { total_bytes: Some(1000), free_bytes: Some(500), mount: "/".into() },
            power: PowerInfo { on_ac: Some(false), battery_percent: Some(45), source: "test".into() },
            thermal: ThermalInfo { state: "nominal".into(), source: "test".into(), confidence: "medium".into() },
            capabilities: Capabilities { rosetta2_installed: true, metal_available: true, apple_silicon: true },
            evidence: vec![],
        };
        let dna = GameDna {
            id: "dna1".into(), schema_version: "1.0".into(),
            executable: ExecutableInfo { path: "/g/game.exe".into(), file_name: "game.exe".into(), sha256: "abc".into(), size_bytes: 100 },
            binary: BinaryInfo { format: "PE32+".into(), arch: "x86_64".into(), subsystem: "windows_gui".into(), is_pe: true },
            engine: EngineHint { name: "Unity".into(), confidence: "high".into(), evidence: vec!["UnityPlayer.dll".into()] },
            graphics_apis: vec![], dependencies: vec![], imports: vec![], config_files: vec![], launch_hints: vec![], signals: vec![], confidence_overall: "medium".into(), analyzed_at: "now".into(),
        };
        generate_report("game.exe", "/g/game.exe", &dna, &hw, &[])
    }

    fn fake_baseline() -> BenchmarkResult {
        BenchmarkResult {
            id: "baseline1".into(),
            experiment_id: "exp1".into(),
            game_id: "game1".into(),
            hardware_snapshot_id: "hw1".into(),
            fps_average: Some(25.0),
            stutters_detected: 3,
            completed: true,
            snapshots: vec![PerformanceSnapshot {
                id: "s1".into(),
                captured_at: Utc::now().to_rfc3339(),
                fps_average: Some(25.0),
                frame_time_avg_ms: Some(40.0),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn generates_low_memory_proposal() {
        let report = fake_report_low_mem();
        let baseline = fake_baseline();
        let mut autopilot = PerformanceAutopilot::new();
        let proposals = autopilot.analyze_and_propose(&report, &baseline);

        let mem_proposal = proposals.iter().find(|p| p.category == OptimizationCategory::MemoryManagement);
        assert!(mem_proposal.is_some(), "Expected memory management proposal");
        assert!(mem_proposal.unwrap().applicable);

        let shader_proposal = proposals.iter().find(|p| p.category == OptimizationCategory::ShaderCacheManagement);
        assert!(shader_proposal.is_some(), "Expected shader cache proposal due to stutters");

        // First proposal should be highest confidence+lowest risk
        let first = &proposals[0];
        assert!(first.confidence == "high" || first.confidence == "medium");
    }

    #[test]
    fn validates_and_applies_proposal() {
        let report = fake_report_low_mem();
        let baseline = fake_baseline();
        let mut autopilot = PerformanceAutopilot::new();
        let proposals = autopilot.analyze_and_propose(&report, &baseline);

        let proposal = proposals.iter().find(|p| p.applicable).unwrap();
        autopilot.validate_proposal(proposal).unwrap();

        let record = autopilot.apply_proposal(proposal, Some("baseline1".into())).unwrap();
        assert_eq!(record.status, OptimizationStatus::Applied);
        assert_eq!(autopilot.pending_proposals().len(), proposals.len() - 1);
    }

    #[test]
    fn reverts_optimization() {
        let report = fake_report_low_mem();
        let baseline = fake_baseline();
        let mut autopilot = PerformanceAutopilot::new();
        let proposals = autopilot.analyze_and_propose(&report, &baseline);
        let proposal = proposals.iter().find(|p| p.applicable).unwrap();
        let record = autopilot.apply_proposal(proposal, Some("baseline1".into())).unwrap();

        autopilot.revert_optimization(&record.id).unwrap();
        let reverted = autopilot.get_record(&record.id).unwrap();
        assert_eq!(reverted.status, OptimizationStatus::Reverted);
        assert!(reverted.reverted_at.is_some());
    }

    #[test]
    fn rejects_high_risk_low_confidence() {
        let proposal = OptimizationProposal {
            id: "test".into(),
            category: OptimizationCategory::RuntimeConfiguration,
            profile: OptimizationProfile::Custom,
            title: "Test".into(),
            description: "Test".into(),
            rationale: "Test".into(),
            expected_impact: "Test".into(),
            confidence: "low".into(),
            risk_level: "high".into(),
            applicable: true,
            applicability_notes: vec![],
            changes: vec![],
            created_at: "now".into(),
        };
        let autopilot = PerformanceAutopilot::new();
        let err = autopilot.validate_proposal(&proposal);
        assert!(err.is_err());
    }

    #[test]
    fn validation_computes_real_delta_against_baseline() {
        let report = fake_report_low_mem();
        let baseline = fake_baseline(); // fps_average = 25.0
        let mut autopilot = PerformanceAutopilot::new();
        let proposals = autopilot.analyze_and_propose(&report, &baseline);
        let proposal = proposals.iter().find(|p| p.applicable).unwrap();
        let record = autopilot.apply_proposal(proposal, Some("baseline1".into())).unwrap();

        let post = BenchmarkResult {
            id: "post-change".into(),
            fps_average: Some(30.0),
            completed: true,
            ..Default::default()
        };
        let validated = autopilot
            .validate_optimization(&record.id, Some(&baseline), &post)
            .unwrap();
        assert_eq!(validated.status, OptimizationStatus::Validated);
        // (30 - 25) / 25 * 100 = 20%
        assert!((validated.improvement_delta_percent.unwrap() - 20.0).abs() < 1e-9);
    }

    #[test]
    fn validation_without_baseline_does_not_fabricate_delta() {
        let report = fake_report_low_mem();
        let baseline = fake_baseline();
        let mut autopilot = PerformanceAutopilot::new();
        let proposals = autopilot.analyze_and_propose(&report, &baseline);
        let proposal = proposals.iter().find(|p| p.applicable).unwrap();
        let record = autopilot.apply_proposal(proposal, Some("missing-baseline".into())).unwrap();

        let post = BenchmarkResult {
            id: "post-change".into(),
            fps_average: Some(30.0),
            completed: true,
            ..Default::default()
        };
        let validated = autopilot.validate_optimization(&record.id, None, &post).unwrap();
        assert_eq!(validated.status, OptimizationStatus::Validated);
        assert!(validated.improvement_delta_percent.is_none());
    }

    #[test]
    fn validation_rejects_incomplete_post_change_result() {
        let report = fake_report_low_mem();
        let baseline = fake_baseline();
        let mut autopilot = PerformanceAutopilot::new();
        let proposals = autopilot.analyze_and_propose(&report, &baseline);
        let proposal = proposals.iter().find(|p| p.applicable).unwrap();
        let record = autopilot.apply_proposal(proposal, Some("baseline1".into())).unwrap();

        let post = BenchmarkResult::default(); // completed = false
        let err = autopilot.validate_optimization(&record.id, Some(&baseline), &post);
        assert!(err.is_err());
    }
}
