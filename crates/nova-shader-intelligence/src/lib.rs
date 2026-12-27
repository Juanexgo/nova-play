use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Entrada de una diagnosis de shaders. El contexto (engine/API/backend) es
/// opcional; los síntomas son necesarios para una coincidencia respaldada por
/// evidencia.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ShaderDiagnosisInput {
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub graphics_api: Option<String>,
    #[serde(default)]
    pub backend: Option<String>,
    #[serde(default)]
    pub runtime: Option<String>,
    #[serde(default)]
    pub symptoms: Vec<String>,
}

/// Entrada del catálogo de problemas conocidos de shaders. Es conocimiento
/// estático y determinista (no se descarga nada ni se ejecutan juegos).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShaderIssue {
    pub id: String,
    pub title: String,
    pub summary: String,
    /// Motores aplicables en minúsculas (`any` = cualquiera).
    pub engines: Vec<String>,
    /// APIs canónicas: `dx9`, `dx11`, `dx12`, `vulkan`, `opengl`, `any`.
    pub graphics_apis: Vec<String>,
    /// Backends: `dxvk`, `d3dmetal`, `wined3d`, `moltenvk`, `vkd3d`, `any`.
    pub backends: Vec<String>,
    pub symptom_patterns: Vec<String>,
    pub likely_causes: Vec<String>,
    pub diagnostic_steps: Vec<String>,
    /// Sugerencias NO verificadas para probar en experimentos AutoLab.
    /// NOVA nunca las aplica automáticamente.
    pub candidate_mitigations: Vec<String>,
    /// Base de la entrada del catálogo (transparencia).
    pub evidence_basis: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MatchedSymptom {
    pub source: String,
    pub excerpt: String,
}

/// Coincidencia del catálogo respaldada por al menos un síntoma textual.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShaderMatch {
    pub issue_id: String,
    pub title: String,
    pub summary: String,
    pub confidence: String,
    pub matched_symptoms: Vec<MatchedSymptom>,
    /// Dimensiones de contexto que coinciden, p. ej. `["engine=Unity", "graphics_api=dx11"]`.
    pub context_matched: Vec<String>,
    pub likely_causes: Vec<String>,
    pub diagnostic_steps: Vec<String>,
    pub candidate_mitigations: Vec<String>,
    pub evidence_basis: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShaderDiagnosis {
    pub id: String,
    pub diagnosed_at: String,
    pub engine: Option<String>,
    pub graphics_api: Option<String>,
    pub backend: Option<String>,
    pub matches: Vec<ShaderMatch>,
    /// IDs de entradas del catálogo relevantes al contexto pero sin síntomas
    /// coincidentes (posibilidades, no hallazgos).
    pub context_candidates: Vec<String>,
    pub notes: Vec<String>,
}

const MAX_SYMPTOMS: usize = 200;
const MAX_SYMPTOM_CHARS: usize = 4000;
const MAX_EXCERPT_CHARS: usize = 200;
const MAX_EXPLICIT_MATCHES: usize = 5;
const MAX_CONTEXT_CANDIDATES: usize = 8;

fn issue(
    id: &str,
    title: &str,
    summary: &str,
    engines: &[&str],
    graphics_apis: &[&str],
    backends: &[&str],
    symptom_patterns: &[&str],
    likely_causes: &[&str],
    diagnostic_steps: &[&str],
    candidate_mitigations: &[&str],
    evidence_basis: &[&str],
) -> ShaderIssue {
    ShaderIssue {
        id: id.to_string(),
        title: title.to_string(),
        summary: summary.to_string(),
        engines: engines.iter().map(|s| s.to_string()).collect(),
        graphics_apis: graphics_apis.iter().map(|s| s.to_string()).collect(),
        backends: backends.iter().map(|s| s.to_string()).collect(),
        symptom_patterns: symptom_patterns.iter().map(|s| s.to_string()).collect(),
        likely_causes: likely_causes.iter().map(|s| s.to_string()).collect(),
        diagnostic_steps: diagnostic_steps.iter().map(|s| s.to_string()).collect(),
        candidate_mitigations: candidate_mitigations.iter().map(|s| s.to_string()).collect(),
        evidence_basis: evidence_basis.iter().map(|s| s.to_string()).collect(),
    }
}

/// Catálogo estático de problemas conocidos de shaders/pipeline en capas de
/// traducción sobre macOS. Las entradas son asociaciones heurísticas; nunca
/// afirman que un juego concreto falla.
pub fn catalog() -> Vec<ShaderIssue> {
    vec![
        issue(
            "shader-compile-dx11",
            "D3D11 shader compilation failure under translation",
            "Direct3D 11 shader bytecode (DXBC) is translated by DXVK, D3DMetal or WineD3D; some bytecode constructs or shader model features may be rejected by the translator.",
            &["any"],
            &["dx11"],
            &["dxvk", "d3dmetal", "wined3d", "any"],
            &[
                "failed to compile shader",
                "shader compilation failed",
                "shader compilation error",
                "error compiling shader",
                "unable to compile shader",
                "shader compile error",
                "compile shader failed",
            ],
            &[
                "Shader bytecode uses a feature not supported by the active translation backend.",
                "Backend shader compiler or cache state is corrupted or incomplete.",
            ],
            &[
                "Capture the complete shader compile error text (shader stage/model if present).",
                "Confirm which graphics backend was active for the run.",
                "Check whether the game offers a DX9/DX10 fallback mode.",
            ],
            &[
                "Test an alternative graphics backend in AutoLab (for example DXVK vs D3DMetal vs WineD3D).",
                "Check game config or launch options for a different DirectX mode; validate with a measured A/B run.",
            ],
            &[
                "Catalog rule keyed by Direct3D 11 context and explicit shader-compile error phrases.",
            ],
        ),
        issue(
            "shader-compile-dx12",
            "D3D12 pipeline state (DXIL/PSO) compilation failure",
            "Direct3D 12 games compile pipeline state objects (PSOs) containing DXIL shaders. Translation to Metal (D3DMetal / vkd3d-proton) may fail on unsupported shader features or pipeline state combinations.",
            &["any"],
            &["dx12"],
            &["vkd3d", "d3dmetal", "dxvk", "any"],
            &[
                "failed to compile shader",
                "shader compilation failed",
                "pipeline state",
                "pso creation failed",
                "failed to create pipeline",
                "pipeline cache failed",
                "dxil",
                "shader model 6",
            ],
            &[
                "DXIL shader feature or shader model 6.x construct unsupported by the translation layer.",
                "Pipeline state object creation rejected by the backend.",
            ],
            &[
                "Capture the full PSO/shader error text including shader stage or hash if reported.",
                "Confirm the game is using Direct3D 12 and which backend/runtime is active.",
                "Check whether the game has a DX11 mode or config toggle.",
            ],
            &[
                "Compare backends in AutoLab (e.g., D3DMetal vs vkd3d-proton path) with measured benchmark results.",
                "Try a DX11 launch option or config if the game provides one; verify with a measured run.",
            ],
            &[
                "Catalog rule keyed by Direct3D 12 context and pipeline/shader compilation error phrases.",
            ],
        ),
        issue(
            "shader-cache-stutter",
            "Shader/pipeline cache compilation stutter",
            "First-run or uncached shader/pipeline compilation can cause frame-time spikes and stutter that may decrease after caches are populated or when using a warm cache.",
            &["any"],
            &["dx11", "dx12", "vulkan", "any"],
            &["dxvk", "d3dmetal", "vkd3d", "moltenvk", "any"],
            &[
                "shader cache",
                "compiling shaders",
                "shader compilation stutter",
                "pipeline cache",
                "first launch stutter",
                "stutter",
                "micro-stutter",
                "microstutter",
                "frame time spikes",
            ],
            &[
                "One-time pipeline/shader compilation during gameplay.",
                "Incomplete or cold shader cache on first run.",
                "Cache cannot be written or is being rebuilt each run.",
            ],
            &[
                "Record a baseline benchmark with snapshots over time (do not rely on a single average FPS).",
                "Repeat the same sequence after caches are warm to see whether stutter decreases.",
                "Check whether the cache directory is writable by the runtime prefix.",
            ],
            &[
                "Warm the cache before the measured run and compare against a cold-cache baseline in AutoLab.",
                "Test another backend in AutoLab if stutter persists after warm-up.",
            ],
            &[
                "Catalog rule keyed by shader/pipeline cache and stutter wording; confidence stays low unless context also matches.",
            ],
        ),
        issue(
            "shader-moltenvk-spirv",
            "SPIR-V to Metal shader conversion failure (MoltenVK)",
            "Vulkan games running through MoltenVK convert SPIR-V shaders to Metal Shading Language (MSL). Unsupported SPIR-V capabilities or MSL compiler errors can abort shader creation.",
            &["any"],
            &["vulkan"],
            &["moltenvk", "vkd3d", "any"],
            &[
                "moltenvk",
                "spir-v",
                "spirv",
                "vk_error_shader",
                "cannot convert spir-v",
                "msl compiler",
                "metal shader compiler",
            ],
            &[
                "SPIR-V capability or extension not supported by the MoltenVK version in use.",
                "Generated MSL rejected by the Metal compiler.",
            ],
            &[
                "Capture the MoltenVK/Vulkan error text and shader stage.",
                "Confirm whether the game uses Vulkan natively or via D3D translation (vkd3d/DXVK).",
            ],
            &[
                "Test a Direct3D translation path instead of native Vulkan in AutoLab if the game supports both.",
                "Check for a runtime update that ships a newer MoltenVK; verify with measured runs.",
            ],
            &[
                "Catalog rule keyed by Vulkan/MoltenVK context and SPIR-V/MSL error phrases.",
            ],
        ),
        issue(
            "shader-dx9-legacy",
            "Legacy Direct3D 9 shader model / fixed-function path",
            "Direct3D 9 titles may rely on legacy shader models or fixed-function pipeline behavior that WineD3D/DXVK translate differently from native Windows drivers.",
            &["any"],
            &["dx9"],
            &["wined3d", "dxvk", "any"],
            &[
                "shader model 2",
                "shader model 3",
                "vs_2_0",
                "vs_3_0",
                "ps_2_0",
                "ps_3_0",
                "fixed function",
                "shader version unsupported",
                "d3d9 shader",
            ],
            &[
                "Legacy shader model or fixed-function state not fully emulated by the backend.",
                "Game expects vendor-specific Direct3D 9 driver behavior.",
            ],
            &[
                "Capture the shader stage/model mentioned in the error.",
                "Confirm the active backend and whether DXVK or WineD3D is handling D3D9.",
            ],
            &[
                "Compare WineD3D vs DXVK for Direct3D 9 in AutoLab with measured results.",
                "Check game config for a different shader or renderer setting.",
            ],
            &[
                "Catalog rule keyed by Direct3D 9 context and legacy shader model / fixed-function phrases.",
            ],
        ),
        issue(
            "shader-cache-write-failure",
            "Shader/pipeline cache cannot be persisted",
            "If the runtime prefix or cache directory is read-only or lacks permissions, shader caches may be rebuilt every run, causing repeated stutter or cache errors.",
            &["any"],
            &["any"],
            &["any"],
            &[
                "failed to write shader cache",
                "shader cache write",
                "pipeline cache write",
                "cache permission denied",
                "failed to create shader cache",
                "shader cache directory",
                "cache is read-only",
            ],
            &[
                "Cache directory not writable inside the runtime prefix.",
                "Disk full or read-only volume.",
            ],
            &[
                "Capture the exact cache path and permission error.",
                "Check free disk space and whether the prefix/cache directory is writable.",
            ],
            &[
                "Ensure the cache/prefix directory is user-writable before measuring performance again.",
            ],
            &[
                "Catalog rule keyed by explicit cache write/permission error phrases.",
            ],
        ),
        issue(
            "shader-metal-validation-d3dmetal",
            "Metal shader compiler or validation error (D3DMetal)",
            "D3DMetal translates Direct3D shaders and pipeline state to Metal. Metal compiler or validation errors indicate a construct the translation path could not lower.",
            &["any"],
            &["dx11", "dx12", "any"],
            &["d3dmetal"],
            &[
                "metal shader compiler",
                "metal compiler error",
                "metal validation",
                "mtlcompile",
                "mtlrenderpipelinestate",
                "d3dmetal shader",
            ],
            &[
                "Translated Metal Shading Language rejected by the Metal compiler.",
                "Unsupported graphics feature for the current Metal family/GPU.",
            ],
            &[
                "Capture the full Metal compiler/validation message if available.",
                "Confirm the host Metal family and the active backend.",
            ],
            &[
                "Test an alternative backend (DXVK/WineD3D) in AutoLab and compare measured results.",
            ],
            &[
                "Catalog rule keyed by D3DMetal context and explicit Metal compiler/validation phrases.",
            ],
        ),
        issue(
            "shader-memory-spike",
            "Shader compilation under unified-memory pressure",
            "Shader/pipeline compilation can spike memory use. On unified-memory Macs with limited RAM, simultaneous shader compilation may contribute to allocation failures.",
            &["any"],
            &["any"],
            &["any"],
            &[
                "shader compilation out of memory",
                "out of memory compiling shader",
                "out of memory during shader",
                "metal compiler out of memory",
                "shader memory allocation failed",
            ],
            &[
                "Pipeline compilation spike exceeds available unified memory.",
                "Other processes or game assets consume memory concurrently.",
            ],
            &[
                "Capture the exact allocation/OOM message and which stage triggered it.",
                "Record memory pressure and host RAM; check baseline benchmark memory metrics.",
            ],
            &[
                "Reduce graphics settings that increase shader/pipeline variants and compare measured memory use in AutoLab.",
                "Close other memory-heavy applications before measuring (user-controlled, no system changes by NOVA).",
            ],
            &[
                "Catalog rule keyed by combined shader + memory-exhaustion phrases.",
            ],
        ),
    ]
}

fn truncate_chars(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}

fn clean(input: Option<&str>) -> Option<String> {
    input
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("any"))
        .map(|s| s.to_string())
}

fn compact_alnum(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_lowercase()
}

/// Normaliza APIs comunes a la forma canónica del catálogo:
/// "DirectX 11", "DX11", "D3D11" → `dx11`; "Vulkan" → `vulkan`; etc.
pub fn normalize_api(raw: &str) -> Option<String> {
    let compact = compact_alnum(raw);
    if compact.is_empty() || compact == "any" || compact == "unspecified" {
        return None;
    }
    if compact.contains("vulkan") {
        return Some("vulkan".to_string());
    }
    if compact.contains("opengl") {
        return Some("opengl".to_string());
    }
    for prefix in ["directx", "d3d", "dx"] {
        if let Some(rest) = compact.strip_prefix(prefix) {
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                return Some(format!("dx{rest}"));
            }
        }
    }
    Some(compact)
}

fn normalize_engine(raw: &str) -> String {
    compact_alnum(raw)
}

fn normalize_backend(raw: &str) -> String {
    compact_alnum(raw)
}

fn candidate_matches(input: &str, candidates: &[String]) -> bool {
    candidates.iter().any(|c| {
        let cand = compact_alnum(c);
        cand == "any" || cand == input || input.contains(&cand) || cand.contains(input)
    })
}

fn issue_matches_api(issue: &ShaderIssue, api: &str) -> bool {
    issue.graphics_apis.iter().any(|c| {
        let cand = compact_alnum(c);
        cand == "any" || cand == api
    })
}

fn collect_symptoms(symptoms: &[String]) -> Vec<String> {
    symptoms
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .take(MAX_SYMPTOMS)
        .collect()
}

/// Diagnostica posibles problemas de shaders a partir de síntomas y contexto.
///
/// - `matches`: entradas del catálogo con al menos un síntoma coincidente.
///   Confianza `medium` si además coincide el contexto (engine/API/backend) o
///   hay ≥2 síntomas coincidentes; `low` en caso contrario.
/// - `context_candidates`: entradas relevantes al contexto pero sin síntoma
///   coincidente (no son hallazgos).
pub fn diagnose(input: &ShaderDiagnosisInput) -> ShaderDiagnosis {
    let engine_raw = clean(input.engine.as_deref());
    let api_raw = clean(input.graphics_api.as_deref());
    let backend_raw = clean(input.backend.as_deref());
    let runtime_raw = clean(input.runtime.as_deref());

    let engine = engine_raw.as_deref().map(normalize_engine);
    let api = api_raw.as_deref().and_then(normalize_api);
    let backend = backend_raw.as_deref().map(normalize_backend);

    let symptoms = collect_symptoms(&input.symptoms);
    let lowered: Vec<String> = symptoms
        .iter()
        .map(|s| s.chars().take(MAX_SYMPTOM_CHARS).collect::<String>().to_lowercase())
        .collect();

    let any_context = engine.is_some() || api.is_some() || backend.is_some() || runtime_raw.is_some();

    let mut matches: Vec<ShaderMatch> = Vec::new();
    let mut context_candidates: Vec<String> = Vec::new();
    let catalog_entries = catalog();

    for entry in &catalog_entries {
        let mut engine_matched = false;
        let mut api_matched = false;
        let mut backend_matched = false;
        let mut context_matched: Vec<String> = Vec::new();

        if let Some(ref e) = engine {
            engine_matched = candidate_matches(e, &entry.engines);
            if engine_matched {
                context_matched.push(format!("engine={}", engine_raw.as_deref().unwrap_or_default()));
            }
        }
        if let Some(ref a) = api {
            api_matched = issue_matches_api(entry, a);
            if api_matched {
                context_matched.push(format!("graphics_api={a}"));
            }
        }
        if let Some(ref b) = backend {
            backend_matched = candidate_matches(b, &entry.backends);
            if backend_matched {
                context_matched.push(format!("backend={}", backend_raw.as_deref().unwrap_or_default()));
            }
        }

        let explicit_context_dims = [engine.is_some(), api.is_some(), backend.is_some()]
            .iter()
            .filter(|x| **x)
            .count();
        let matched_dims = [
            engine.is_some() && engine_matched,
            api.is_some() && api_matched,
            backend.is_some() && backend_matched,
        ]
        .iter()
        .filter(|x| **x)
        .count();

        // Una dimensión explícita que contradice la entrada (p. ej. API DX11 del
        // usuario frente a una entrada DX12) descarta la entrada por completo.
        let contradicts = (engine.is_some() && !engine_matched)
            || (api.is_some() && !api_matched)
            || (backend.is_some() && !backend_matched);
        if contradicts {
            continue;
        }

        // Tras descartar contradicciones, todas las dimensiones especificadas
        // coinciden; la entrada es relevante al contexto si se especificó alguna.
        let context_relevant = explicit_context_dims > 0 && matched_dims == explicit_context_dims;

        let mut matched_symptoms: Vec<MatchedSymptom> = Vec::new();
        for (i, hay) in lowered.iter().enumerate() {
            if entry
                .symptom_patterns
                .iter()
                .any(|p| hay.contains(&p.to_lowercase()))
            {
                matched_symptoms.push(MatchedSymptom {
                    source: format!("symptom[{i}]"),
                    excerpt: truncate_chars(&symptoms[i], MAX_EXCERPT_CHARS),
                });
            }
        }

        if matched_symptoms.is_empty() {
            if context_relevant && context_candidates.len() < MAX_CONTEXT_CANDIDATES {
                context_candidates.push(entry.id.clone());
            }
            continue;
        }
        if matches.len() >= MAX_EXPLICIT_MATCHES {
            continue;
        }

        let confidence = if !context_matched.is_empty() || matched_symptoms.len() >= 2 {
            "medium"
        } else {
            "low"
        };

        matches.push(ShaderMatch {
            issue_id: entry.id.clone(),
            title: entry.title.clone(),
            summary: entry.summary.clone(),
            confidence: confidence.to_string(),
            matched_symptoms,
            context_matched,
            likely_causes: entry.likely_causes.clone(),
            diagnostic_steps: entry.diagnostic_steps.clone(),
            candidate_mitigations: entry.candidate_mitigations.clone(),
            evidence_basis: entry.evidence_basis.clone(),
        });
    }

    let mut notes: Vec<String> = Vec::new();
    if symptoms.is_empty() {
        notes.push(
            "No symptom text supplied; matches require at least one shader symptom. Context candidates are catalog entries relevant to the selected context, not findings.".to_string(),
        );
    }
    if !any_context && symptoms.is_empty() {
        notes.push("Provide shader symptoms and/or engine/API/backend context.".to_string());
    }
    if matches.is_empty() && !symptoms.is_empty() {
        notes.push("No shader catalog issue matched the supplied symptoms.".to_string());
    }
    if !matches.is_empty() {
        notes.push(
            "Matches are rule-based catalog associations from symptom text and context; they are not a verified diagnosis.".to_string(),
        );
    }
    if !context_candidates.is_empty() {
        notes.push(format!(
            "{} catalog entr{} relevant to the selected context had no matching symptom text and {} listed only as context candidates.",
            context_candidates.len(),
            if context_candidates.len() == 1 { "y" } else { "ies" },
            if context_candidates.len() == 1 { "is" } else { "are" },
        ));
    }
    if matches
        .iter()
        .any(|m| !m.candidate_mitigations.is_empty())
    {
        notes.push(
            "Candidate mitigations are unverified suggestions for controlled experiments (e.g., AutoLab) and are never applied automatically.".to_string(),
        );
    }

    ShaderDiagnosis {
        id: Uuid::new_v4().to_string(),
        diagnosed_at: Utc::now().to_rfc3339(),
        engine: engine_raw,
        graphics_api: api_raw,
        backend: backend_raw,
        matches,
        context_candidates,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(
        engine: Option<&str>,
        api: Option<&str>,
        backend: Option<&str>,
        symptoms: &[&str],
    ) -> ShaderDiagnosisInput {
        ShaderDiagnosisInput {
            engine: engine.map(str::to_string),
            graphics_api: api.map(str::to_string),
            backend: backend.map(str::to_string),
            runtime: None,
            symptoms: symptoms.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn catalog_has_entries_with_required_fields() {
        let entries = catalog();
        assert!(entries.len() >= 6);
        for e in &entries {
            assert!(!e.id.is_empty());
            assert!(!e.title.is_empty());
            assert!(!e.symptom_patterns.is_empty());
            assert!(!e.likely_causes.is_empty());
            assert!(!e.diagnostic_steps.is_empty());
            assert!(!e.evidence_basis.is_empty());
            assert!(!e.graphics_apis.is_empty());
            assert!(!e.backends.is_empty());
            assert!(!e.engines.is_empty());
        }
    }

    #[test]
    fn symptom_plus_context_gives_medium_confidence() {
        let d = diagnose(&input(
            Some("Unity"),
            Some("DirectX 11"),
            Some("dxvk"),
            &["Failed to compile shader: ps_5_0"],
        ));
        assert_eq!(d.matches.len(), 1);
        let m = &d.matches[0];
        assert_eq!(m.issue_id, "shader-compile-dx11");
        assert_eq!(m.confidence, "medium");
        assert_eq!(m.matched_symptoms.len(), 1);
        assert!(m.context_matched.iter().any(|c| c == "graphics_api=dx11"));
        assert!(m.context_matched.iter().any(|c| c.contains("dxvk")));
        assert_eq!(d.graphics_api.as_deref(), Some("DirectX 11"));
    }

    #[test]
    fn symptom_only_gives_low_confidence_and_keeps_ambiguity() {
        let d = diagnose(&input(None, None, None, &["Failed to compile shader"]));
        assert!(!d.matches.is_empty());
        // Without API context the phrase is ambiguous between DX11 and DX12 entries.
        assert!(d.matches.iter().any(|m| m.issue_id == "shader-compile-dx11"));
        for m in &d.matches {
            assert_eq!(m.confidence, "low");
            assert!(m.context_matched.is_empty());
        }
    }

    #[test]
    fn context_only_produces_candidates_not_matches() {
        let d = diagnose(&input(Some("Unity"), Some("DX11"), Some("dxvk"), &[]));
        assert!(d.matches.is_empty());
        assert!(d.context_candidates.contains(&"shader-compile-dx11".to_string()));
        assert!(d
            .notes
            .iter()
            .any(|n| n.contains("not findings")));
    }

    #[test]
    fn unrelated_symptoms_do_not_match() {
        let d = diagnose(&input(None, None, None, &["network timeout 503"]));
        assert!(d.matches.is_empty());
        assert!(d
            .notes
            .iter()
            .any(|n| n.contains("No shader catalog issue matched")));
    }

    #[test]
    fn api_normalization_handles_common_spellings() {
        assert_eq!(normalize_api("DirectX 11").as_deref(), Some("dx11"));
        assert_eq!(normalize_api("D3D12").as_deref(), Some("dx12"));
        assert_eq!(normalize_api("dx9").as_deref(), Some("dx9"));
        assert_eq!(normalize_api("Vulkan").as_deref(), Some("vulkan"));
        assert_eq!(normalize_api("OpenGL").as_deref(), Some("opengl"));
        assert_eq!(normalize_api("any"), None);
        assert_eq!(normalize_api(""), None);
    }

    #[test]
    fn two_matching_symptoms_raise_confidence_without_context() {
        let d = diagnose(&input(
            None,
            None,
            None,
            &["Failed to compile shader (vs_5_0)", "shader compilation failed"],
        ));
        assert!(!d.matches.is_empty());
        let dx11 = d
            .matches
            .iter()
            .find(|m| m.issue_id == "shader-compile-dx11")
            .unwrap();
        assert_eq!(dx11.confidence, "medium");
        assert_eq!(dx11.matched_symptoms.len(), 2);
        assert!(d.matches.iter().all(|m| m.confidence == "medium"));
    }

    #[test]
    fn context_candidates_exclude_unrelated_engines() {
        let d = diagnose(&input(None, Some("dx12"), Some("d3dmetal"), &[]));
        // DX12/D3DMetal => dx12 compile issue and metal validation entry are candidates.
        assert!(d.context_candidates.contains(&"shader-compile-dx12".to_string()));
        assert!(d.context_candidates.contains(&"shader-metal-validation-d3dmetal".to_string()));
        assert!(!d.context_candidates.contains(&"shader-dx9-legacy".to_string()));
        // D3DMetal-only entry must not appear when backend is dxvk.
        let d2 = diagnose(&input(None, Some("dx12"), Some("dxvk"), &[]));
        assert!(!d2
            .context_candidates
            .contains(&"shader-metal-validation-d3dmetal".to_string()));
    }

    #[test]
    fn matches_include_unverified_mitigation_warning() {
        let d = diagnose(&input(
            None,
            Some("dx11"),
            None,
            &["error compiling shader"],
        ));
        assert_eq!(d.matches.len(), 1);
        assert!(d
            .notes
            .iter()
            .any(|n| n.contains("never applied automatically")));
    }
}
