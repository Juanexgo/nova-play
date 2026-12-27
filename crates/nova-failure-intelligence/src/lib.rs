use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

/// Categorías de fallo que NOVA puede clasificar a partir de síntomas observados
/// (texto de error, líneas de log, código de salida). La clasificación es
/// determinista y basada en reglas: no ejecuta nada ni modifica el sistema.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub enum FailureCategory {
    MissingRuntime,
    UnsupportedArchitecture,
    GraphicsApiMismatch,
    ShaderCompilation,
    MissingDependency,
    AntiCheatBlocked,
    DrmIssue,
    MemoryExhaustion,
    GpuDriverTimeout,
    CrashAtLaunch,
    PerformanceDegradation,
    InsufficientStorage,
    Unknown,
}

impl Default for FailureCategory {
    fn default() -> Self {
        FailureCategory::Unknown
    }
}

impl FailureCategory {
    /// Nombre estable y legible de la categoría (usado en columnas y UI).
    pub fn as_str(&self) -> &'static str {
        match self {
            FailureCategory::MissingRuntime => "MissingRuntime",
            FailureCategory::UnsupportedArchitecture => "UnsupportedArchitecture",
            FailureCategory::GraphicsApiMismatch => "GraphicsApiMismatch",
            FailureCategory::ShaderCompilation => "ShaderCompilation",
            FailureCategory::MissingDependency => "MissingDependency",
            FailureCategory::AntiCheatBlocked => "AntiCheatBlocked",
            FailureCategory::DrmIssue => "DrmIssue",
            FailureCategory::MemoryExhaustion => "MemoryExhaustion",
            FailureCategory::GpuDriverTimeout => "GpuDriverTimeout",
            FailureCategory::CrashAtLaunch => "CrashAtLaunch",
            FailureCategory::PerformanceDegradation => "PerformanceDegradation",
            FailureCategory::InsufficientStorage => "InsufficientStorage",
            FailureCategory::Unknown => "Unknown",
        }
    }
}

impl fmt::Display for FailureCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Entrada para la clasificación: síntomas textuales (errores/logs) y contexto opcional.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FailureInput {
    #[serde(default)]
    pub symptoms: Vec<String>,
    #[serde(default)]
    pub exit_code: Option<i64>,
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub graphics_api: Option<String>,
    #[serde(default)]
    pub backend: Option<String>,
    #[serde(default)]
    pub runtime: Option<String>,
}

/// Fragmento concreto de la entrada que activó una regla.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvidenceSnippet {
    /// `symptom[i]` o `exit_code`.
    pub source: String,
    pub excerpt: String,
}

/// Coincidencia de una regla con evidencia trazable.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClassificationMatch {
    pub rule_id: String,
    pub category: FailureCategory,
    pub confidence: String,
    pub reason: String,
    pub evidence: Vec<EvidenceSnippet>,
}

/// Resultado de la clasificación. `primary_category` es la mejor coincidencia
/// (o `Unknown` si ninguna regla coincidió).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailureAnalysis {
    pub id: String,
    pub analyzed_at: String,
    pub classifications: Vec<ClassificationMatch>,
    #[serde(default)]
    pub primary_category: FailureCategory,
    pub confidence: String,
    pub notes: Vec<String>,
}

/// Metadatos públicos de una regla (transparencia: el usuario puede ver qué
/// reglas existen y qué patrones evalúan).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailureRuleInfo {
    pub id: String,
    pub category: FailureCategory,
    pub description: String,
    pub default_confidence: String,
    pub patterns: Vec<String>,
    pub exit_codes: Vec<i64>,
}

struct FailureRule {
    id: &'static str,
    category: FailureCategory,
    confidence: &'static str,
    description: &'static str,
    reason: &'static str,
    patterns: &'static [&'static str],
    exit_codes: &'static [i64],
}

const MAX_SYMPTOMS: usize = 200;
const MAX_SYMPTOM_CHARS: usize = 4000;
const MAX_EXCERPT_CHARS: usize = 200;
const MAX_EVIDENCE_PER_RULE: usize = 5;

/// Catálogo ordenado de más específico a más genérico. Las reglas son
/// insensibles a mayúsculas y buscan subcadenas literales en cada síntoma.
const RULES: &[FailureRule] = &[
    FailureRule {
        id: "anticheat-named",
        category: FailureCategory::AntiCheatBlocked,
        confidence: "high",
        description: "Menciona un anti-cheat conocido (Easy Anti-Cheat, BattlEye, Riot Vanguard).",
        reason: "A known anti-cheat component is referenced. Anti-cheat systems commonly block compatibility layers; NOVA does not bypass them.",
        patterns: &[
            "easy anti-cheat",
            "easyanticheat",
            "battleye",
            "battl-eye",
            "riot vanguard",
            "vgc.exe",
            "eac launcher",
        ],
        exit_codes: &[],
    },
    FailureRule {
        id: "anticheat-generic",
        category: FailureCategory::AntiCheatBlocked,
        confidence: "medium",
        description: "Menciona anti-cheat de forma genérica.",
        reason: "Anti-cheat is mentioned. Compatibility layers are commonly blocked by anti-cheat; NOVA does not bypass it.",
        patterns: &["anti-cheat", "anticheat", "anti cheat"],
        exit_codes: &[],
    },
    FailureRule {
        id: "drm-named",
        category: FailureCategory::DrmIssue,
        confidence: "high",
        description: "Menciona un sistema DRM conocido (Denuvo, SecuROM, SafeDisc, StarForce).",
        reason: "A known DRM system is referenced. DRM can block launch or activation; NOVA does not bypass DRM.",
        patterns: &["denuvo", "securom", "safedisc", "starforce"],
        exit_codes: &[],
    },
    FailureRule {
        id: "drm-generic",
        category: FailureCategory::DrmIssue,
        confidence: "medium",
        description: "Menciona DRM, activación o validación de licencia fallida.",
        reason: "DRM/activation wording detected. DRM can block launch; NOVA does not bypass DRM.",
        patterns: &[
            "drm",
            "activation failed",
            "license validation failed",
            "licence validation failed",
            "license check failed",
        ],
        exit_codes: &[],
    },
    FailureRule {
        id: "arch-incompatible",
        category: FailureCategory::UnsupportedArchitecture,
        confidence: "high",
        description: "El sistema no puede ejecutar el binario por arquitectura/formato (bad CPU type, exec format error).",
        reason: "The host or runtime rejected the executable format/architecture.",
        patterns: &[
            "bad cpu type",
            "exec format error",
            "cannot execute binary file",
            "wrong architecture",
            "unsupported architecture",
        ],
        exit_codes: &[],
    },
    FailureRule {
        id: "arch-arm64-windows",
        category: FailureCategory::UnsupportedArchitecture,
        confidence: "medium",
        description: "Binario Windows ARM64 / AArch64.",
        reason: "Windows ARM64 binaries have very limited runtime support on macOS.",
        patterns: &["arm64 windows", "aarch64 windows", "windows on arm"],
        exit_codes: &[],
    },
    FailureRule {
        id: "arch-x86-legacy",
        category: FailureCategory::UnsupportedArchitecture,
        confidence: "low",
        description: "Binario 32-bit x86 (soporte limitado según el runtime).",
        reason: "32-bit x86 binaries have limited runtime support on modern macOS; this is not automatic proof of failure.",
        patterns: &["32-bit (x86) executable", "32-bit executable", "(x86) executable"],
        exit_codes: &[],
    },
    FailureRule {
        id: "runtime-missing",
        category: FailureCategory::MissingRuntime,
        confidence: "high",
        description: "No se encontró un runtime compatible o el comando wine no existe.",
        reason: "The reported error indicates that no compatible runtime was found or the runtime executable is missing.",
        patterns: &[
            "wine not found",
            "no compatible runtime",
            "runtime not detected",
            "wine64: command not found",
            "command not found: wine",
            "no such file or directory: wine",
            "failed to find wine",
            "no runtime found",
        ],
        exit_codes: &[127],
    },
    FailureRule {
        id: "missing-dll",
        category: FailureCategory::MissingDependency,
        confidence: "high",
        description: "DLL faltante o no cargable (dll not found, module not found).",
        reason: "A required Windows DLL or module could not be found or loaded.",
        patterns: &[
            "dll not found",
            "missing dll",
            "err:module_not_found",
            "module not found",
            "failed to load library",
            "cannot find module",
        ],
        exit_codes: &[],
    },
    FailureRule {
        id: "missing-framework",
        category: FailureCategory::MissingDependency,
        confidence: "medium",
        description: "Menciona runtime/framework de Windows (VC++ redistributable, .NET).",
        reason: "A required Windows framework/runtime component (e.g., VC++ runtime or .NET) may be missing.",
        patterns: &[
            "vcruntime",
            "msvcp",
            ".net framework",
            "dotnet",
            "framework not installed",
            "d3dcompiler",
        ],
        exit_codes: &[],
    },
    FailureRule {
        id: "shader-compile",
        category: FailureCategory::ShaderCompilation,
        confidence: "high",
        description: "Error explícito de compilación de shaders.",
        reason: "The game or translation layer reported a shader compilation error.",
        patterns: &[
            "failed to compile shader",
            "shader compilation failed",
            "shader compilation error",
            "error compiling shader",
            "unable to compile shader",
            "shader compile error",
            "compile shader failed",
        ],
        exit_codes: &[],
    },
    FailureRule {
        id: "gpu-device-timeout",
        category: FailureCategory::GpuDriverTimeout,
        confidence: "high",
        description: "GPU device removed/hung o error de command buffer de Metal.",
        reason: "The graphics device was removed, hung, or a Metal command buffer failed.",
        patterns: &[
            "dxgi_error_device_removed",
            "dxgi_error_device_hung",
            "device removed",
            "device hung",
            "gpu hang",
            "gpu timeout",
            "mtlcommandbuffer",
            "command buffer error",
            "gpu restart",
        ],
        exit_codes: &[],
    },
    FailureRule {
        id: "graphics-api",
        category: FailureCategory::GraphicsApiMismatch,
        confidence: "medium",
        description: "Fallo al inicializar DirectX/D3D o mención de backends de traducción.",
        reason: "The error references Direct3D/DXGI initialization or a graphics translation backend; the active backend may be incompatible with this game.",
        patterns: &[
            "dxgi_error",
            "failed to initialize directx",
            "failed to create d3d",
            "no suitable graphics",
            "device creation failed",
            "swapchain",
            "unable to initialize graphics",
            "d3d11",
            "d3d12",
            "dxvk",
            "vkd3d",
            "wined3d",
        ],
        exit_codes: &[],
    },
    FailureRule {
        id: "memory-oom",
        category: FailureCategory::MemoryExhaustion,
        confidence: "high",
        description: "Error explícito de falta de memoria (out of memory, bad_alloc).",
        reason: "The reported error explicitly indicates memory exhaustion.",
        patterns: &[
            "out of memory",
            "outofmemory",
            "bad_alloc",
            "memory allocation failed",
            "memory exhausted",
            "std::bad_alloc",
        ],
        exit_codes: &[],
    },
    FailureRule {
        id: "memory-pressure",
        category: FailureCategory::MemoryExhaustion,
        confidence: "medium",
        description: "Presión de memoria o fallo de asignación inespecífico.",
        reason: "The reported error suggests memory pressure or an allocation failure.",
        patterns: &[
            "insufficient memory",
            "not enough memory",
            "failed to allocate",
            "page file too small",
            "pagefile",
            "low memory",
        ],
        exit_codes: &[],
    },
    FailureRule {
        id: "storage-full",
        category: FailureCategory::InsufficientStorage,
        confidence: "high",
        description: "Sin espacio en disco.",
        reason: "The reported error indicates the disk is full or has insufficient space.",
        patterns: &[
            "no space left",
            "disk full",
            "not enough disk",
            "insufficient disk",
            "enospc",
        ],
        exit_codes: &[],
    },
    FailureRule {
        id: "crash-signal",
        category: FailureCategory::CrashAtLaunch,
        confidence: "high",
        description: "Código de salida de señal de crash (SIGSEGV, SIGABRT).",
        reason: "The process terminated with a crash signal (segmentation fault / abort).",
        patterns: &[],
        exit_codes: &[139, 134, -11, -6],
    },
    FailureRule {
        id: "crash-generic",
        category: FailureCategory::CrashAtLaunch,
        confidence: "medium",
        description: "Crash, access violation o excepción no controlada.",
        reason: "A crash, access violation, or unhandled exception is reported.",
        patterns: &[
            "access violation",
            "0xc0000005",
            "segmentation fault",
            "segfault",
            "unhandled exception",
            "fatal error",
            "crash",
            "exited with code",
            "assertion failed",
            "stack overflow",
            "abort()",
        ],
        exit_codes: &[],
    },
    FailureRule {
        id: "perf-stutter",
        category: FailureCategory::PerformanceDegradation,
        confidence: "medium",
        description: "Stutter o caídas de FPS reportadas.",
        reason: "Reported symptoms indicate stutter or frame-rate drops.",
        patterns: &[
            "low fps",
            "stutter",
            "frame drops",
            "micro-stutter",
            "microstutter",
            "poor performance",
            "fps drop",
            "fps drops",
        ],
        exit_codes: &[],
    },
    FailureRule {
        id: "perf-weak",
        category: FailureCategory::PerformanceDegradation,
        confidence: "low",
        description: "Menciones débiles de lag o frame time.",
        reason: "The text mentions lag or frame time; this is a weak signal without measured benchmarks.",
        patterns: &["lagging", "frame time"],
        exit_codes: &[],
    },
];

fn confidence_rank(c: &str) -> u8 {
    match c {
        "high" => 3,
        "medium" => 2,
        "low" => 1,
        _ => 0,
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}

fn lower_prefix(s: &str) -> String {
    let limited: String = s.chars().take(MAX_SYMPTOM_CHARS).collect();
    limited.to_lowercase()
}

/// Clasifica una entrada de fallo usando el catálogo de reglas.
///
/// - Sólo se devuelve una coincidencia por categoría (la de mayor confianza).
/// - Si nada coincide, `primary_category` es `Unknown` y `confidence` es `low`.
/// - Las notas siempre aclaran que es una clasificación estática basada en el
///   texto suministrado, no una prueba de ejecución.
pub fn classify(input: &FailureInput) -> FailureAnalysis {
    let symptoms: Vec<String> = input
        .symptoms
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(MAX_SYMPTOMS)
        .collect();
    let lowered: Vec<String> = symptoms.iter().map(|s| lower_prefix(s)).collect();

    // (rule_index, match)
    let mut best_by_category: Vec<(usize, ClassificationMatch)> = Vec::new();

    for (rule_index, rule) in RULES.iter().enumerate() {
        let mut evidence: Vec<EvidenceSnippet> = Vec::new();
        for (i, hay) in lowered.iter().enumerate() {
            if rule.patterns.iter().any(|p| hay.contains(p)) {
                if evidence.len() < MAX_EVIDENCE_PER_RULE {
                    evidence.push(EvidenceSnippet {
                        source: format!("symptom[{i}]"),
                        excerpt: truncate_chars(&symptoms[i], MAX_EXCERPT_CHARS),
                    });
                }
            }
        }
        let exit_code_matched = input
            .exit_code
            .map(|code| rule.exit_codes.contains(&code))
            .unwrap_or(false)
            && input.exit_code != Some(0);
        if exit_code_matched {
            evidence.push(EvidenceSnippet {
                source: "exit_code".into(),
                excerpt: format!("process exit code {}", input.exit_code.unwrap_or_default()),
            });
        }
        if evidence.is_empty() {
            continue;
        }

        let candidate = ClassificationMatch {
            rule_id: rule.id.to_string(),
            category: rule.category,
            confidence: rule.confidence.to_string(),
            reason: rule.reason.to_string(),
            evidence,
        };

        match best_by_category.iter_mut().find(|(_, m)| m.category == rule.category) {
            Some((existing_rule, existing_match)) => {
                let new_rank = confidence_rank(&candidate.confidence);
                let old_rank = confidence_rank(&existing_match.confidence);
                if new_rank > old_rank {
                    *existing_rule = rule_index;
                    *existing_match = candidate;
                }
            }
            None => best_by_category.push((rule_index, candidate)),
        }
    }

    // Orden: confianza descendente; en empate, orden del catálogo.
    best_by_category.sort_by(|a, b| {
        confidence_rank(&b.1.confidence)
            .cmp(&confidence_rank(&a.1.confidence))
            .then(a.0.cmp(&b.0))
    });
    let classifications: Vec<ClassificationMatch> =
        best_by_category.into_iter().map(|(_, m)| m).collect();

    let (primary_category, confidence) = match classifications.first() {
        Some(first) => (first.category, first.confidence.clone()),
        None => (FailureCategory::Unknown, "low".to_string()),
    };

    let mut notes = vec![
        "Rule-based classification from the supplied text and exit code only; this is not an execution test and does not prove a root cause.".to_string(),
    ];
    if classifications.is_empty() {
        notes.push(
            "No deterministic rule matched. Capture runtime logs (stdout/stderr, WINEDEBUG output) and re-run diagnostics; absence of a match does not mean the game works.".to_string(),
        );
    }
    if classifications
        .iter()
        .any(|m| m.category == FailureCategory::AntiCheatBlocked)
    {
        notes.push("Anti-cheat indicators are diagnostic only; NOVA does not bypass anti-cheat systems.".to_string());
    }
    if let Some(code) = input.exit_code {
        if code != 0
            && !classifications
                .iter()
                .any(|m| m.evidence.iter().any(|e| e.source == "exit_code"))
        {
            notes.push(format!(
                "Non-zero exit code {code} is recorded but did not match a rule by itself; include the runtime error output for classification."
            ));
        }
    }

    FailureAnalysis {
        id: Uuid::new_v4().to_string(),
        analyzed_at: Utc::now().to_rfc3339(),
        classifications,
        primary_category,
        confidence,
        notes,
    }
}

/// Catálogo de reglas para transparencia y UI.
pub fn rule_catalog() -> Vec<FailureRuleInfo> {
    RULES
        .iter()
        .map(|r| FailureRuleInfo {
            id: r.id.to_string(),
            category: r.category,
            description: r.description.to_string(),
            default_confidence: r.confidence.to_string(),
            patterns: r.patterns.iter().map(|p| p.to_string()).collect(),
            exit_codes: r.exit_codes.to_vec(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(lines: &[&str], exit_code: Option<i64>) -> FailureInput {
        FailureInput {
            symptoms: lines.iter().map(|s| s.to_string()).collect(),
            exit_code,
            ..Default::default()
        }
    }

    #[test]
    fn classifies_anticheat_with_high_confidence_and_evidence() {
        let analysis = classify(&input(
            &["Game launch failed: Easy Anti-Cheat initialization error"],
            None,
        ));
        assert_eq!(analysis.primary_category, FailureCategory::AntiCheatBlocked);
        assert_eq!(analysis.confidence, "high");
        let m = &analysis.classifications[0];
        assert_eq!(m.rule_id, "anticheat-named");
        assert_eq!(m.evidence.len(), 1);
        assert_eq!(m.evidence[0].source, "symptom[0]");
        assert!(m.evidence[0].excerpt.contains("Easy Anti-Cheat"));
        assert!(analysis.notes.iter().any(|n| n.contains("does not bypass")));
    }

    #[test]
    fn deduplicates_categories_to_best_confidence() {
        // Generic anti-cheat (medium) and named (high) both match: keep high only.
        let analysis = classify(&input(
            &["anti-cheat error", "BattlEye service failed to start"],
            None,
        ));
        let anticheat: Vec<_> = analysis
            .classifications
            .iter()
            .filter(|m| m.category == FailureCategory::AntiCheatBlocked)
            .collect();
        assert_eq!(anticheat.len(), 1);
        assert_eq!(anticheat[0].rule_id, "anticheat-named");
        assert_eq!(analysis.primary_category, FailureCategory::AntiCheatBlocked);
    }

    #[test]
    fn unknown_symptoms_do_not_fabricate_a_category() {
        let analysis = classify(&input(&["something odd happened"], Some(0)));
        assert_eq!(analysis.primary_category, FailureCategory::Unknown);
        assert_eq!(analysis.confidence, "low");
        assert!(analysis.classifications.is_empty());
        assert!(analysis.notes.iter().any(|n| n.contains("No deterministic rule matched")));
    }

    #[test]
    fn empty_input_is_unknown_and_explains_why() {
        let analysis = classify(&FailureInput::default());
        assert_eq!(analysis.primary_category, FailureCategory::Unknown);
        assert!(analysis.classifications.is_empty());
        assert!(!analysis.id.is_empty());
        assert!(!analysis.analyzed_at.is_empty());
    }

    #[test]
    fn exit_code_signal_classifies_crash() {
        let analysis = classify(&input(&[], Some(139)));
        assert_eq!(analysis.primary_category, FailureCategory::CrashAtLaunch);
        assert_eq!(analysis.classifications[0].rule_id, "crash-signal");
        assert_eq!(analysis.classifications[0].evidence[0].source, "exit_code");
    }

    #[test]
    fn exit_code_zero_matches_no_rule() {
        let analysis = classify(&input(&["all good"], Some(0)));
        assert_eq!(analysis.primary_category, FailureCategory::Unknown);
    }

    #[test]
    fn matches_multiple_categories_ordered_by_confidence() {
        let analysis = classify(&input(
            &[
                "Failed to compile shader: ps_5_0",
                "Out of memory while allocating texture",
                "low fps and stutter during gameplay",
            ],
            None,
        ));
        let cats: Vec<FailureCategory> = analysis
            .classifications
            .iter()
            .map(|m| m.category)
            .collect();
        assert!(cats.contains(&FailureCategory::ShaderCompilation));
        assert!(cats.contains(&FailureCategory::MemoryExhaustion));
        assert!(cats.contains(&FailureCategory::PerformanceDegradation));
        // high-confidence matches come before the medium-confidence one.
        assert_eq!(analysis.confidence, "high");
        the_last_is_medium(&analysis.classifications);
    }

    fn the_last_is_medium(matches: &[ClassificationMatch]) {
        let last = matches.last().unwrap();
        assert_eq!(last.confidence, "medium");
        assert_eq!(last.category, FailureCategory::PerformanceDegradation);
    }

    #[test]
    fn long_symptoms_are_bounded_in_evidence() {
        let long = format!("out of memory {}", "x".repeat(6000));
        let analysis = classify(&FailureInput {
            symptoms: vec![long],
            ..Default::default()
        });
        assert_eq!(analysis.primary_category, FailureCategory::MemoryExhaustion);
        let excerpt = &analysis.classifications[0].evidence[0].excerpt;
        assert!(excerpt.chars().count() <= MAX_EXCERPT_CHARS + 1);
        assert!(excerpt.ends_with('…'));
    }

    #[test]
    fn rule_catalog_is_non_empty_and_consistent() {
        let catalog = rule_catalog();
        assert!(catalog.len() >= 10);
        assert!(catalog.iter().any(|r| r.category == FailureCategory::AntiCheatBlocked));
        assert!(catalog.iter().any(|r| r.category == FailureCategory::ShaderCompilation));
        assert!(catalog.iter().any(|r| r.category == FailureCategory::MemoryExhaustion));
    }
}
