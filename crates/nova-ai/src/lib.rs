use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;
use uuid::Uuid;

mod llm;
pub use llm::{
    list_local_models, LocalLlmApi, LocalLlmConfig, LocalLlmProvider, LocalModelInfo,
    DEFAULT_OLLAMA_BASE_URL, DEFAULT_OPENAI_BASE_URL, LOCAL_LLM_PROVIDER_ID,
    MAX_LLM_RESPONSE_BYTES,
};

/// Provedor local por defecto: un explicador determinista por plantillas que
/// SÓLO compone texto a partir de evidencias suministradas e cita cada
/// evidencia. Non usa LLM nin rede. O provedor opcional `local-llm` (Ollama /
/// OpenAI-compatible en loopback) comparte a mesma política de evidencias.
pub const LOCAL_PROVIDER_ID: &str = "local-evidence";
pub const MAX_EVIDENCE_ITEMS: usize = 64;
pub const MAX_EVIDENCE_TEXT_CHARS: usize = 2000;
const MAX_CONSTRAINTS: usize = 20;
const MAX_CONSTRAINT_CHARS: usize = 300;

/// Elemento de evidencia trazable que puede citarse en una explicación.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvidenceItem {
    /// Identificador único dentro de una petición (p. ej. `report-blocker-1`).
    pub id: String,
    /// Origen lógico (`compatibility_report`, `failure_classification`,
    /// `shader_catalog`, `benchmark_result`, `game_dna`, ...).
    #[serde(default)]
    pub source: String,
    /// `blocker` | `warning` | `fact` | `measurement` | `classification` | `shader`
    #[serde(default)]
    pub kind: String,
    pub text: String,
    #[serde(default)]
    pub confidence: Option<String>,
}

impl EvidenceItem {
    pub fn effective_kind(&self) -> &str {
        let k = self.kind.trim();
        if k.is_empty() {
            "fact"
        } else {
            k
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ExplanationRequest {
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub evidence: Vec<EvidenceItem>,
    /// Restricciones declaradas por quien pide la explicación (se devuelven tal cual).
    #[serde(default)]
    pub constraints: Vec<String>,
}

/// Afirmación de la explicación. Toda afirmación debe citar al menos una
/// evidencia existente de la petición.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExplanationClaim {
    pub text: String,
    pub evidence_refs: Vec<String>,
    pub confidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Explanation {
    pub id: String,
    pub subject: String,
    pub provider_id: String,
    pub provider_name: String,
    /// `local` (determinista, sin red). Los proveedores remotos no existen aún.
    pub provider_kind: String,
    pub uses_network: bool,
    pub summary: String,
    pub claims: Vec<ExplanationClaim>,
    pub cited_evidence_ids: Vec<String>,
    /// La evidencia completa que respalda la explicación (copia de la petición).
    pub supporting_evidence: Vec<EvidenceItem>,
    pub constraints: Vec<String>,
    pub limitations: Vec<String>,
    pub generated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    /// `local` | `remote`
    pub kind: String,
    pub requires_network: bool,
    pub available: bool,
    pub description: String,
    /// `None` para el proveedor determinista local (no usa modelo generativo).
    pub model: Option<String>,
    pub limitations: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    NoEvidence,
    InvalidRequest(String),
    UnknownProvider(String),
    ProviderUnavailable(String),
    PolicyViolation(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProviderError::NoEvidence => {
                write!(f, "No evidence supplied: cannot produce an evidence-bound explanation")
            }
            ProviderError::InvalidRequest(msg) => write!(f, "Invalid explanation request: {msg}"),
            ProviderError::UnknownProvider(id) => write!(f, "Unknown explanation provider: {id}"),
            ProviderError::ProviderUnavailable(id) => {
                write!(f, "Explanation provider unavailable: {id}")
            }
            ProviderError::PolicyViolation(msg) => {
                write!(f, "Explanation rejected by evidence policy: {msg}")
            }
        }
    }
}

impl std::error::Error for ProviderError {}

/// Contrato de un proveedor de explicaciones. Cualquier proveedor futuro
/// (p. ej. un LLM local/remoto) debe implementar este trait y pasar por
/// `validate_explanation`, que exige que cada afirmación cite evidencia real.
pub trait ExplanationProvider: Send + Sync {
    fn info(&self) -> ProviderInfo;
    fn explain(&self, request: &ExplanationRequest) -> Result<Explanation, ProviderError>;
}

/// Valida la petición: debe haber evidencia, IDs únicos, textos no vacíos y
/// cotas de tamaño (defensa contra payloads enormes o ambiguos).
pub fn validate_request(request: &ExplanationRequest) -> Result<(), ProviderError> {
    if request.evidence.is_empty() {
        return Err(ProviderError::NoEvidence);
    }
    if request.evidence.len() > MAX_EVIDENCE_ITEMS {
        return Err(ProviderError::InvalidRequest(format!(
            "Too many evidence items ({} > max {})",
            request.evidence.len(),
            MAX_EVIDENCE_ITEMS
        )));
    }
    let mut seen: HashSet<&str> = HashSet::new();
    for (i, item) in request.evidence.iter().enumerate() {
        let id = item.id.trim();
        if id.is_empty() {
            return Err(ProviderError::InvalidRequest(format!(
                "evidence[{i}] has an empty id"
            )));
        }
        if !seen.insert(id) {
            return Err(ProviderError::InvalidRequest(format!(
                "duplicate evidence id '{id}'"
            )));
        }
        if item.source.trim().is_empty() {
            return Err(ProviderError::InvalidRequest(format!(
                "evidence '{id}' has an empty source"
            )));
        }
        if item.text.trim().is_empty() {
            return Err(ProviderError::InvalidRequest(format!(
                "evidence '{id}' has empty text"
            )));
        }
        if item.text.chars().count() > MAX_EVIDENCE_TEXT_CHARS {
            return Err(ProviderError::InvalidRequest(format!(
                "evidence '{id}' text exceeds {MAX_EVIDENCE_TEXT_CHARS} characters"
            )));
        }
    }
    Ok(())
}

/// Política de salida: toda afirmación cita ≥1 evidencia y todas las
/// referencias existen en la evidencia suministrada. Se aplica a cualquier
/// proveedor antes de devolver la explicación.
pub fn validate_explanation(
    explanation: &Explanation,
    evidence: &[EvidenceItem],
) -> Result<(), ProviderError> {
    if explanation.claims.is_empty() {
        return Err(ProviderError::PolicyViolation(
            "explanation has no claims".into(),
        ));
    }
    if explanation.uses_network {
        return Err(ProviderError::PolicyViolation(
            "network-using provider output is not permitted in this phase".into(),
        ));
    }
    let allowed: HashSet<&str> = evidence.iter().map(|e| e.id.trim()).collect();
    let mut cited: HashSet<&str> = HashSet::new();
    for claim in &explanation.claims {
        if claim.text.trim().is_empty() {
            return Err(ProviderError::PolicyViolation(
                "claim with empty text".into(),
            ));
        }
        if claim.evidence_refs.is_empty() {
            return Err(ProviderError::PolicyViolation(format!(
                "claim is not backed by evidence: '{}'",
                claim.text
            )));
        }
        for r in &claim.evidence_refs {
            if !allowed.contains(r.as_str()) {
                return Err(ProviderError::PolicyViolation(format!(
                    "claim cites unknown evidence reference '{r}'"
                )));
            }
            cited.insert(r.as_str());
        }
    }
    for id in &explanation.cited_evidence_ids {
        if !allowed.contains(id.as_str()) {
            return Err(ProviderError::PolicyViolation(format!(
                "cited_evidence_ids contains unknown reference '{id}'"
            )));
        }
    }
    Ok(())
}

fn normalize_confidence(raw: Option<&str>) -> String {
    match raw.map(|s| s.trim().to_lowercase()).as_deref() {
        Some("high") => "high".to_string(),
        Some("medium") => "medium".to_string(),
        Some("very_low") => "very_low".to_string(),
        _ => "low".to_string(),
    }
}

fn kind_priority(kind: &str) -> u8 {
    match kind.to_lowercase().as_str() {
        "blocker" => 0,
        "warning" => 1,
        "measurement" => 2,
        "classification" => 3,
        "shader" => 4,
        "fact" => 5,
        _ => 6,
    }
}

fn kind_label(kind: &str) -> &'static str {
    match kind.to_lowercase().as_str() {
        "blocker" => "Blocker",
        "warning" => "Warning",
        "measurement" => "Measured",
        "classification" => "Rule finding",
        "shader" => "Shader catalog match",
        "fact" => "Evidence",
        _ => "Evidence",
    }
}

/// Normaliza as restricións da petición (trim, non baleiras, acoutadas).
pub(crate) fn clean_constraints(constraints: &[String]) -> Vec<String> {
    constraints
        .iter()
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .take(MAX_CONSTRAINTS)
        .map(|c| c.chars().take(MAX_CONSTRAINT_CHARS).collect())
        .collect()
}

/// Proveedor local determinista: compone resumen, afirmaciones y limitaciones
/// estrictamente a partir de la evidencia recibida. Misma evidencia ⇒ mismas
/// afirmaciones (sólo cambian `id` y `generated_at`).
pub struct LocalEvidenceProvider;

impl LocalEvidenceProvider {
    pub fn new() -> Self {
        LocalEvidenceProvider
    }
}

impl Default for LocalEvidenceProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl ExplanationProvider for LocalEvidenceProvider {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: LOCAL_PROVIDER_ID.to_string(),
            name: "Local evidence-bound explainer".to_string(),
            kind: "local".to_string(),
            requires_network: false,
            available: true,
            description: "Deterministic template provider that composes an explanation strictly from supplied, traceable evidence items. Every claim cites its evidence IDs. No LLM and no network access.".to_string(),
            model: None,
            limitations: vec![
                "Template-based, not a language model; wording is fixed by evidence kind.".to_string(),
                "Cannot add facts, causes, or predictions beyond the supplied evidence.".to_string(),
            ],
        }
    }

    fn explain(&self, request: &ExplanationRequest) -> Result<Explanation, ProviderError> {
        validate_request(request)?;

        // Orden determinista: por prioridad de tipo (blockers primero) y luego
        // por el orden original de la evidencia.
        let mut ordered: Vec<(usize, &EvidenceItem)> = request.evidence.iter().enumerate().collect();
        ordered.sort_by_key(|(i, item)| (kind_priority(item.effective_kind()), *i));

        let blockers = request
            .evidence
            .iter()
            .filter(|e| e.effective_kind().eq_ignore_ascii_case("blocker"))
            .count();
        let warnings = request
            .evidence
            .iter()
            .filter(|e| e.effective_kind().eq_ignore_ascii_case("warning"))
            .count();
        let measurements = request
            .evidence
            .iter()
            .filter(|e| e.effective_kind().eq_ignore_ascii_case("measurement"))
            .count();
        let findings = request
            .evidence
            .iter()
            .filter(|e| {
                let k = e.effective_kind().to_lowercase();
                k == "classification" || k == "shader"
            })
            .count();
        let total = request.evidence.len();

        let summary = if blockers > 0 {
            format!(
                "The supplied evidence records {blockers} blocker(s), {warnings} warning(s), {measurements} measurement(s), {findings} rule finding(s), and {} other item(s) ({total} total). The recorded evidence indicates one or more potential blockers; this is a static, evidence-bound summary, not an execution test.",
                total.saturating_sub(blockers + warnings + measurements + findings)
            )
        } else {
            format!(
                "The supplied evidence records no blockers ({warnings} warning(s), {measurements} measurement(s), {findings} rule finding(s), and {} other item(s); {total} total). This is a static, evidence-bound summary, not an execution test.",
                total.saturating_sub(warnings + measurements + findings)
            )
        };

        let claims: Vec<ExplanationClaim> = ordered
            .iter()
            .map(|(_, item)| ExplanationClaim {
                text: format!(
                    "{}: {}",
                    kind_label(item.effective_kind()),
                    item.text.trim()
                ),
                evidence_refs: vec![item.id.trim().to_string()],
                confidence: normalize_confidence(item.confidence.as_deref()),
            })
            .collect();

        let mut cited_evidence_ids: Vec<String> = Vec::new();
        for claim in &claims {
            for r in &claim.evidence_refs {
                if !cited_evidence_ids.contains(r) {
                    cited_evidence_ids.push(r.clone());
                }
            }
        }

        let constraints: Vec<String> = clean_constraints(&request.constraints);

        let mut limitations = vec![
            "Local deterministic provider: the explanation is composed only from the supplied evidence items. No external model, network access, or game execution is involved.".to_string(),
            "Claims restate or organize supplied evidence; they do not add facts, diagnoses, or performance predictions.".to_string(),
        ];
        if !constraints.is_empty() {
            limitations.push(format!(
                "{} request constraint(s) were recorded with the request.",
                constraints.len()
            ));
        }

        let explanation = Explanation {
            id: Uuid::new_v4().to_string(),
            subject: {
                let s = request.subject.trim();
                if s.is_empty() {
                    "NOVA PLAY evidence summary".to_string()
                } else {
                    s.to_string()
                }
            },
            provider_id: LOCAL_PROVIDER_ID.to_string(),
            provider_name: self.info().name,
            provider_kind: "local".to_string(),
            uses_network: false,
            summary,
            claims,
            cited_evidence_ids,
            supporting_evidence: request.evidence.clone(),
            constraints,
            limitations,
            generated_at: Utc::now().to_rfc3339(),
        };

        validate_explanation(&explanation, &request.evidence)?;
        Ok(explanation)
    }
}

/// Registro de provedores. Inclúe sempre o explicador local determinista e o
/// provedor LLM local opcional (activo só se está configurado por contorno e
/// apunta a loopback). Non hai provedores remotos rexistrados.
pub struct ProviderRegistry {
    providers: Vec<Box<dyn ExplanationProvider>>,
}

impl ProviderRegistry {
    pub fn new() -> Self {
        ProviderRegistry {
            providers: Vec::new(),
        }
    }

    /// Registro por defecto: explicador determinista + LLM local opcional
    /// (`local-llm`, desactivado/dispoñible segundo `NOVA_LLM_*`).
    pub fn with_defaults() -> Self {
        Self::with_defaults_and_model(None)
    }

    /// Igual ca `with_defaults`, pero se `NOVA_LLM_MODEL` non está definido
    /// usa `local_model` (p. ex. o modelo de Ollama escollido na UI e gardado
    /// en SQLite). O contorno sempre ten prioridade.
    pub fn with_defaults_and_model(local_model: Option<&str>) -> Self {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(LocalEvidenceProvider::new()));
        registry.register(Box::new(LocalLlmProvider::from_env_and_model(local_model)));
        registry
    }

    /// Rexistro só co explicador determinista (sen LLM local).
    pub fn deterministic_only() -> Self {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(LocalEvidenceProvider::new()));
        registry
    }

    pub fn register(&mut self, provider: Box<dyn ExplanationProvider>) {
        self.providers.push(provider);
    }

    pub fn list(&self) -> Vec<ProviderInfo> {
        self.providers.iter().map(|p| p.info()).collect()
    }

    pub fn get(&self, id: &str) -> Option<&dyn ExplanationProvider> {
        self.providers
            .iter()
            .find(|p| p.info().id == id)
            .map(|p| p.as_ref())
    }

    /// Ejecuta el proveedor solicitado y aplica la política de evidencias a la
    /// salida. Un proveedor desconocido o no disponible produce error.
    pub fn explain(
        &self,
        provider_id: &str,
        request: &ExplanationRequest,
    ) -> Result<Explanation, ProviderError> {
        validate_request(request)?;
        let provider = self
            .get(provider_id)
            .ok_or_else(|| ProviderError::UnknownProvider(provider_id.to_string()))?;
        if !provider.info().available {
            return Err(ProviderError::ProviderUnavailable(
                provider_id.to_string(),
            ));
        }
        let explanation = provider.explain(request)?;
        validate_explanation(&explanation, &request.evidence)?;
        Ok(explanation)
    }
}

impl Default for ProviderRegistry {
    fn default() -> Self {
        Self::with_defaults()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evidence(id: &str, kind: &str, text: &str, conf: &str) -> EvidenceItem {
        EvidenceItem {
            id: id.to_string(),
            source: "test".to_string(),
            kind: kind.to_string(),
            text: text.to_string(),
            confidence: Some(conf.to_string()),
        }
    }

    fn sample_request() -> ExplanationRequest {
        ExplanationRequest {
            subject: "Game.exe".to_string(),
            evidence: vec![
                evidence("e-fact", "fact", "Binary: PE32+ x86_64", "high"),
                evidence("e-blocker", "blocker", "Possible anti-cheat signal detected.", "low"),
                evidence("e-warning", "warning", "No execution test performed.", "low"),
                evidence("e-bench", "measurement", "Average FPS 45.0", "low"),
            ],
            constraints: vec!["static analysis only".to_string()],
        }
    }

    #[test]
    fn local_provider_produces_claims_that_cite_real_evidence() {
        let provider = LocalEvidenceProvider::new();
        let req = sample_request();
        let explanation = provider.explain(&req).unwrap();

        assert_eq!(explanation.provider_id, LOCAL_PROVIDER_ID);
        assert_eq!(explanation.provider_kind, "local");
        assert!(!explanation.uses_network);
        assert_eq!(explanation.claims.len(), req.evidence.len());
        assert!(explanation.summary.contains("1 blocker(s)"));
        assert!(explanation.summary.contains("not an execution test"));
        assert_eq!(explanation.subject, "Game.exe");
        assert_eq!(explanation.constraints, vec!["static analysis only".to_string()]);

        let allowed: HashSet<&str> = req.evidence.iter().map(|e| e.id.as_str()).collect();
        for claim in &explanation.claims {
            assert!(!claim.evidence_refs.is_empty());
            for r in &claim.evidence_refs {
                assert!(allowed.contains(r.as_str()), "unknown ref {r}");
            }
        }
        // Blockers are listed first in the explanation.
        assert!(explanation.claims[0].text.starts_with("Blocker:"));
        assert_eq!(explanation.claims[0].evidence_refs, vec!["e-blocker".to_string()]);
        assert_eq!(explanation.cited_evidence_ids.len(), req.evidence.len());
        validate_explanation(&explanation, &req.evidence).unwrap();
    }

    #[test]
    fn local_provider_is_deterministic_in_claims() {
        let provider = LocalEvidenceProvider::new();
        let req = sample_request();
        let a = provider.explain(&req).unwrap();
        let b = provider.explain(&req).unwrap();
        assert_eq!(a.claims, b.claims);
        assert_eq!(a.summary, b.summary);
        assert_eq!(a.limitations, b.limitations);
        assert_ne!(a.id, b.id);
    }

    #[test]
    fn empty_evidence_is_rejected_not_invented() {
        let provider = LocalEvidenceProvider::new();
        let req = ExplanationRequest {
            subject: "Game.exe".into(),
            evidence: vec![],
            constraints: vec![],
        };
        assert_eq!(provider.explain(&req).unwrap_err(), ProviderError::NoEvidence);
        let registry = ProviderRegistry::with_defaults();
        assert_eq!(
            registry.explain(LOCAL_PROVIDER_ID, &req).unwrap_err(),
            ProviderError::NoEvidence
        );
    }

    #[test]
    fn request_validation_rejects_bad_evidence() {
        let mut req = sample_request();
        req.evidence.push(evidence("e-fact", "fact", "duplicate id", "low"));
        assert!(matches!(
            validate_request(&req).unwrap_err(),
            ProviderError::InvalidRequest(_)
        ));

        let mut req = sample_request();
        req.evidence[0].text = "x".repeat(MAX_EVIDENCE_TEXT_CHARS + 1);
        assert!(matches!(
            validate_request(&req).unwrap_err(),
            ProviderError::InvalidRequest(_)
        ));

        let mut req = sample_request();
        req.evidence[0].text = "   ".into();
        assert!(matches!(
            validate_request(&req).unwrap_err(),
            ProviderError::InvalidRequest(_)
        ));
    }

    #[test]
    fn policy_rejects_claims_without_refs_or_with_unknown_refs() {
        let req = sample_request();
        let provider = LocalEvidenceProvider::new();
        let mut explanation = provider.explain(&req).unwrap();

        let mut bad = explanation.clone();
        bad.claims[0].evidence_refs.clear();
        assert!(matches!(
            validate_explanation(&bad, &req.evidence).unwrap_err(),
            ProviderError::PolicyViolation(_)
        ));

        bad = explanation.clone();
        bad.claims[0].evidence_refs = vec!["not-in-evidence".into()];
        assert!(matches!(
            validate_explanation(&bad, &req.evidence).unwrap_err(),
            ProviderError::PolicyViolation(_)
        ));

        explanation.uses_network = true;
        assert!(matches!(
            validate_explanation(&explanation, &req.evidence).unwrap_err(),
            ProviderError::PolicyViolation(_)
        ));
    }

    #[test]
    fn registry_exposes_only_local_providers() {
        let registry = ProviderRegistry::with_defaults();
        let providers = registry.list();
        assert_eq!(providers.len(), 2);
        let local = providers
            .iter()
            .find(|p| p.id == LOCAL_PROVIDER_ID)
            .unwrap();
        assert_eq!(local.kind, "local");
        assert!(!local.requires_network);
        assert!(local.available);
        assert!(local.model.is_none());
        let llm = providers
            .iter()
            .find(|p| p.id == LOCAL_LLM_PROVIDER_ID)
            .unwrap();
        assert_eq!(llm.kind, "local");
        assert!(!llm.requires_network);

        let req = sample_request();
        assert_eq!(
            registry.explain("remote-gpt", &req).unwrap_err(),
            ProviderError::UnknownProvider("remote-gpt".into())
        );
        let explanation = registry.explain(LOCAL_PROVIDER_ID, &req).unwrap();
        assert_eq!(explanation.claims.len(), 4);
        assert_eq!(ProviderRegistry::deterministic_only().list().len(), 1);
    }

    #[test]
    fn unavailable_provider_is_reported() {
        struct Unavailable;
        impl ExplanationProvider for Unavailable {
            fn info(&self) -> ProviderInfo {
                ProviderInfo {
                    id: "remote-stub".into(),
                    name: "Remote stub".into(),
                    kind: "remote".into(),
                    requires_network: true,
                    available: false,
                    description: "not implemented".into(),
                    model: None,
                    limitations: vec![],
                }
            }
            fn explain(&self, _request: &ExplanationRequest) -> Result<Explanation, ProviderError> {
                Err(ProviderError::ProviderUnavailable("remote-stub".into()))
            }
        }
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(Unavailable));
        let req = sample_request();
        assert_eq!(
            registry.explain("remote-stub", &req).unwrap_err(),
            ProviderError::ProviderUnavailable("remote-stub".into())
        );
    }
}
