//! Compatibility Network (Phase 7): portable Compatibility Passports and
//! optional signed community profiles with local provenance/trust.
//!
//! This crate is pure and offline: no HTTP client, no sync, no browsing. It
//! defines the documents exchanged as JSON files, their integrity digest, the
//! optional Ed25519 signature over community profiles, and trust evaluation
//! against a local trusted-key list. File I/O and SQLite persistence live in
//! `nova-core` / the macOS app.

use chrono::Utc;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

pub const PASSPORT_KIND: &str = "nova.compatibility_passport";
pub const PROFILE_KIND: &str = "nova.community_profile";
pub const SCHEMA_VERSION: &str = "1.0";
pub const PROFILE_SIGNATURE_ALGORITHM: &str = "ed25519";
pub const PASSPORT_INTEGRITY_ALGORITHM: &str = "sha256";

pub const OUTCOMES: [&str; 4] = ["Works", "Partial", "Broken", "Unknown"];
pub const PROFILE_CONFIDENCES: [&str; 3] = ["low", "medium", "high"];

pub const MAX_SHORT_CHARS: usize = 500;
pub const MAX_TEXT_CHARS: usize = 4000;
pub const MAX_NOTES_CHARS: usize = 8000;
pub const MAX_LIST_ITEMS: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum NetworkError {
    #[error("invalid format: {0}")]
    InvalidFormat(String),
    #[error("integrity check failed: stored digest {expected}, computed {actual}")]
    IntegrityMismatch { expected: String, actual: String },
    #[error("invalid signature: {0}")]
    InvalidSignature(String),
    #[error("invalid key: {0}")]
    InvalidKey(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
}

// ---------------------------------------------------------------------------
// Canonical JSON + SHA-256 helpers
// ---------------------------------------------------------------------------

/// Ordena recursivamente as claves dos obxectos para unha serialización
/// canónica independente da orde de inserción (necesaria para digest e
/// sinaturas estables).
fn sorted_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for key in keys {
                out.insert(key.clone(), sorted_value(&map[key]));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted_value).collect()),
        other => other.clone(),
    }
}

pub fn canonical_json_bytes(value: &Value) -> Vec<u8> {
    serde_json::to_vec(&sorted_value(value)).unwrap_or_default()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

fn is_hex_of_len(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_hex64(s: &str) -> bool {
    is_hex_of_len(s, 64)
}

fn check_chars(field: &str, value: &str, max: usize) -> Result<(), NetworkError> {
    if value.chars().count() > max {
        return Err(NetworkError::InvalidFormat(format!(
            "{field} exceeds {max} characters"
        )));
    }
    Ok(())
}

fn check_list(field: &str, items: &[String], max_items: usize, max_chars: usize) -> Result<(), NetworkError> {
    if items.len() > max_items {
        return Err(NetworkError::InvalidFormat(format!(
            "{field} has too many items ({} > {max_items})",
            items.len()
        )));
    }
    for (i, item) in items.iter().enumerate() {
        check_chars(&format!("{field}[{i}]"), item, max_chars)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Compatibility Passport
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct PassportProvenance {
    /// `local_export` para pasaportes creados por NOVA.
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub created_by: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct PassportGame {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub fingerprint_sha256: String,
    #[serde(default)]
    pub size_bytes: Option<u64>,
    #[serde(default)]
    pub arch: Option<String>,
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub engine_confidence: Option<String>,
    #[serde(default)]
    pub graphics_apis: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct PassportHost {
    #[serde(default)]
    pub model_name: Option<String>,
    #[serde(default)]
    pub cpu_arch: Option<String>,
    #[serde(default)]
    pub gpu_name: Option<String>,
    #[serde(default)]
    pub macos_version: Option<String>,
    #[serde(default)]
    pub memory_gb: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct PassportRecommendation {
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub confidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct PassportDiagnostic {
    #[serde(default)]
    pub source_report_id: String,
    #[serde(default)]
    pub generated_at: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub verdict: String,
    #[serde(default)]
    pub confidence: String,
    #[serde(default)]
    pub recommended_runtime: Option<PassportRecommendation>,
    #[serde(default)]
    pub recommended_graphics_backend: Option<PassportRecommendation>,
    #[serde(default)]
    pub recommended_profile: String,
    #[serde(default)]
    pub blockers: Vec<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub evidence: Vec<String>,
    #[serde(default)]
    pub execution_tested: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct PassportIntegrity {
    #[serde(default)]
    pub algorithm: String,
    #[serde(default)]
    pub digest: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct CompatibilityPassport {
    #[serde(default)]
    pub schema_version: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub provenance: PassportProvenance,
    #[serde(default)]
    pub game: PassportGame,
    #[serde(default)]
    pub host: PassportHost,
    #[serde(default)]
    pub diagnostic: PassportDiagnostic,
    #[serde(default)]
    pub integrity: PassportIntegrity,
}

/// Bosquexo de pasaporte construído por `nova-core` a partir do reporte, xogo,
/// Game DNA e hardware xa almacenados.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PassportDraft {
    pub game: PassportGame,
    pub host: PassportHost,
    pub diagnostic: PassportDiagnostic,
}

/// Valida o contido semántico do pasaporte (despois de verificar o digest).
pub fn validate_passport(passport: &CompatibilityPassport) -> Result<(), NetworkError> {
    let bad = |msg: &str| Err(NetworkError::InvalidFormat(msg.to_string()));
    if passport.kind != PASSPORT_KIND {
        return Err(NetworkError::InvalidFormat(format!(
            "unexpected passport kind '{}' (expected '{PASSPORT_KIND}')",
            passport.kind
        )));
    }
    if passport.schema_version != SCHEMA_VERSION {
        return Err(NetworkError::InvalidFormat(format!(
            "unsupported passport schema_version '{}' (supported: '{SCHEMA_VERSION}')",
            passport.schema_version
        )));
    }
    if passport.id.trim().is_empty() || passport.id.chars().count() > 100 {
        return bad("passport id is missing or too long");
    }
    if passport.created_at.trim().is_empty() || passport.created_at.chars().count() > 60 {
        return bad("passport created_at is missing or too long");
    }
    if passport.provenance.origin.trim().is_empty() || passport.provenance.origin.chars().count() > 60 {
        return bad("passport provenance.origin is missing or too long");
    }
    check_chars("provenance.created_by", &passport.provenance.created_by, MAX_SHORT_CHARS)?;
    check_chars("provenance.note", &passport.provenance.note, MAX_TEXT_CHARS)?;

    if passport.game.name.trim().is_empty() || passport.game.name.chars().count() > MAX_SHORT_CHARS {
        return bad("passport game.name is missing or too long");
    }
    if !is_hex64(&passport.game.fingerprint_sha256) {
        return bad("passport game.fingerprint_sha256 must be 64 hexadecimal characters");
    }
    if let Some(ref arch) = passport.game.arch {
        check_chars("game.arch", arch, MAX_SHORT_CHARS)?;
    }
    if let Some(ref engine) = passport.game.engine {
        check_chars("game.engine", engine, MAX_SHORT_CHARS)?;
    }
    if let Some(ref conf) = passport.game.engine_confidence {
        check_chars("game.engine_confidence", conf, 60)?;
    }
    check_list("game.graphics_apis", &passport.game.graphics_apis, 50, MAX_SHORT_CHARS)?;

    if let Some(ref model) = passport.host.model_name {
        check_chars("host.model_name", model, MAX_SHORT_CHARS)?;
    }
    if let Some(ref arch) = passport.host.cpu_arch {
        check_chars("host.cpu_arch", arch, MAX_SHORT_CHARS)?;
    }
    if let Some(ref gpu) = passport.host.gpu_name {
        check_chars("host.gpu_name", gpu, MAX_SHORT_CHARS)?;
    }
    if let Some(ref os) = passport.host.macos_version {
        check_chars("host.macos_version", os, MAX_SHORT_CHARS)?;
    }

    let d = &passport.diagnostic;
    if d.generated_at.trim().is_empty() || d.generated_at.chars().count() > 60 {
        return bad("passport diagnostic.generated_at is missing or too long");
    }
    if d.status.trim().is_empty() || d.status.chars().count() > 200 {
        return bad("passport diagnostic.status is missing or too long");
    }
    check_chars("diagnostic.verdict", &d.verdict, MAX_TEXT_CHARS)?;
    check_chars("diagnostic.confidence", &d.confidence, 60)?;
    check_chars("diagnostic.recommended_profile", &d.recommended_profile, 200)?;
    check_chars("diagnostic.source_report_id", &d.source_report_id, 100)?;
    for (name, rec) in [
        ("recommended_runtime", &d.recommended_runtime),
        ("recommended_graphics_backend", &d.recommended_graphics_backend),
    ] {
        if let Some(r) = rec {
            check_chars(&format!("diagnostic.{name}.value"), &r.value, MAX_SHORT_CHARS)?;
            check_chars(&format!("diagnostic.{name}.reason"), &r.reason, MAX_TEXT_CHARS)?;
            check_chars(&format!("diagnostic.{name}.confidence"), &r.confidence, 60)?;
        }
    }
    check_list("diagnostic.blockers", &d.blockers, MAX_LIST_ITEMS, MAX_TEXT_CHARS)?;
    check_list("diagnostic.warnings", &d.warnings, MAX_LIST_ITEMS, MAX_TEXT_CHARS)?;
    check_list("diagnostic.evidence", &d.evidence, MAX_LIST_ITEMS * 2, MAX_TEXT_CHARS)?;
    Ok(())
}

/// Calcula o digest SHA-256 canónico do pasaporte usando `integrity.digest = ""`.
fn compute_passport_digest(value: &Value) -> Result<String, NetworkError> {
    let mut clone = value.clone();
    let integrity = clone
        .get_mut("integrity")
        .and_then(|v| v.as_object_mut())
        .ok_or_else(|| NetworkError::InvalidFormat("passport has no integrity object".into()))?;
    integrity.insert("digest".to_string(), Value::String(String::new()));
    Ok(sha256_hex(&canonical_json_bytes(&clone)))
}

/// Verifica o digest declarado en `integrity.digest` contra o contido canónico.
/// Devolve o digest verificado.
pub fn verify_passport_digest(value: &Value) -> Result<String, NetworkError> {
    let integrity = value
        .get("integrity")
        .and_then(|v| v.as_object())
        .ok_or_else(|| NetworkError::InvalidFormat("passport has no integrity object".into()))?;
    let algorithm = integrity
        .get("algorithm")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if algorithm != PASSPORT_INTEGRITY_ALGORITHM {
        return Err(NetworkError::InvalidFormat(format!(
            "unsupported passport integrity algorithm '{algorithm}'"
        )));
    }
    let declared = integrity
        .get("digest")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !is_hex64(declared) {
        return Err(NetworkError::InvalidFormat(
            "passport integrity.digest must be 64 hexadecimal characters".into(),
        ));
    }
    let computed = compute_passport_digest(value)?;
    if computed != declared {
        return Err(NetworkError::IntegrityMismatch {
            expected: declared.to_string(),
            actual: computed,
        });
    }
    Ok(computed)
}

/// Sela o pasaporte: calcula e escribe `integrity.algorithm` + `digest`.
pub fn seal_passport(passport: &mut CompatibilityPassport) -> Result<String, NetworkError> {
    passport.integrity.algorithm = PASSPORT_INTEGRITY_ALGORITHM.to_string();
    passport.integrity.digest = String::new();
    let value = serde_json::to_value(&*passport)
        .map_err(|e| NetworkError::InvalidFormat(format!("cannot serialize passport: {e}")))?;
    let digest = compute_passport_digest(&value)?;
    passport.integrity.digest = digest.clone();
    Ok(digest)
}

/// Constrúe e sela un pasaporte novo a partir dun bosquexo validado.
pub fn build_passport(draft: PassportDraft) -> Result<CompatibilityPassport, NetworkError> {
    let mut passport = CompatibilityPassport {
        schema_version: SCHEMA_VERSION.to_string(),
        kind: PASSPORT_KIND.to_string(),
        id: Uuid::new_v4().to_string(),
        created_at: Utc::now().to_rfc3339(),
        provenance: PassportProvenance {
            origin: "local_export".to_string(),
            created_by: "NOVA PLAY".to_string(),
            note: "Static compatibility diagnostic exported locally. Not an execution test; the host section describes the machine that produced the report, not necessarily your Mac.".to_string(),
        },
        game: draft.game,
        host: draft.host,
        diagnostic: draft.diagnostic,
        integrity: PassportIntegrity::default(),
    };
    validate_passport(&passport)?;
    seal_passport(&mut passport)?;
    Ok(passport)
}

/// Verifica o digest e valida un pasaporte importado (Value de JSON).
/// Devolve o pasaporte tipado e o digest verificado.
pub fn parse_passport(value: &Value) -> Result<(CompatibilityPassport, String), NetworkError> {
    let digest = verify_passport_digest(value)?;
    let passport: CompatibilityPassport = serde_json::from_value(value.clone())
        .map_err(|e| NetworkError::InvalidFormat(format!("malformed passport JSON: {e}")))?;
    validate_passport(&passport)?;
    Ok((passport, digest))
}

// ---------------------------------------------------------------------------
// Community profiles + Ed25519 signatures + trust evaluation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct ProfileGame {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub fingerprint_sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct ProfileSignature {
    /// Só `ed25519`.
    #[serde(default)]
    pub algorithm: String,
    /// Primeiros 16 caracteres hex de SHA-256(public_key).
    #[serde(default)]
    pub key_id: String,
    /// 32 bytes en hex (64 caracteres).
    #[serde(default)]
    pub public_key_hex: String,
    /// 64 bytes en hex (128 caracteres).
    #[serde(default)]
    pub signature_hex: String,
    #[serde(default)]
    pub signed_at: String,
}

/// Perfil comunitario opcional: unha afirmación dun usuario sobre un xogo
/// (fingerprint), con resultado, runtime/backend, notas e evidencia. Pode ir
/// asinado con Ed25519. A sinatura autentica a clave, non a veracidade.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct CommunityProfile {
    #[serde(default)]
    pub schema_version: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub game: ProfileGame,
    #[serde(default)]
    pub author: Option<String>,
    /// `Works` | `Partial` | `Broken` | `Unknown`
    #[serde(default)]
    pub outcome: String,
    #[serde(default)]
    pub runtime: String,
    #[serde(default)]
    pub graphics_backend: String,
    #[serde(default)]
    pub macos_version: String,
    #[serde(default)]
    pub hardware: String,
    /// Se o autor probou realmente a execución.
    #[serde(default)]
    pub execution_tested: bool,
    /// `low` | `medium` | `high`
    #[serde(default)]
    pub confidence: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub evidence: Vec<String>,
    #[serde(default)]
    pub signature: Option<ProfileSignature>,
}

/// Deterministic key fingerprint: first 16 hex chars of SHA-256(public key).
pub fn key_id_for_public_key(public_key: &[u8; 32]) -> String {
    let digest = sha256_hex(public_key);
    digest[..16].to_string()
}

pub fn validate_public_key_hex(public_key_hex: &str) -> Result<([u8; 32], String, String), NetworkError> {
    let trimmed = public_key_hex.trim();
    if !is_hex64(trimmed) {
        return Err(NetworkError::InvalidKey(
            "public key must be 64 hexadecimal characters (32-byte Ed25519 key)".into(),
        ));
    }
    let bytes = hex::decode(trimmed)
        .map_err(|e| NetworkError::InvalidKey(format!("public key is not valid hex: {e}")))?;
    let mut key = [0u8; 32];
    key.copy_from_slice(&bytes);
    // Rexeita puntos que non son claves públicas Ed25519 válidas.
    VerifyingKey::from_bytes(&key)
        .map_err(|e| NetworkError::InvalidKey(format!("not a valid Ed25519 public key: {e}")))?;
    let normalized = hex::encode(key);
    let key_id = key_id_for_public_key(&key);
    Ok((key, key_id, normalized))
}

fn parse_private_key_hex(private_key_hex: &str) -> Result<[u8; 32], NetworkError> {
    let trimmed = private_key_hex.trim();
    if !is_hex64(trimmed) {
        return Err(NetworkError::InvalidKey(
            "private key seed must be 64 hexadecimal characters (32 bytes)".into(),
        ));
    }
    let bytes = hex::decode(trimmed)
        .map_err(|e| NetworkError::InvalidKey(format!("private key is not valid hex: {e}")))?;
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&bytes);
    Ok(seed)
}

/// Valida o perfil (forma, esquema, límites, outcome e confidence).
pub fn validate_profile(profile: &CommunityProfile) -> Result<(), NetworkError> {
    let bad = |msg: &str| Err(NetworkError::InvalidFormat(msg.to_string()));
    if profile.kind != PROFILE_KIND {
        return Err(NetworkError::InvalidFormat(format!(
            "unexpected profile kind '{}' (expected '{PROFILE_KIND}')",
            profile.kind
        )));
    }
    if profile.schema_version != SCHEMA_VERSION {
        return Err(NetworkError::InvalidFormat(format!(
            "unsupported profile schema_version '{}' (supported: '{SCHEMA_VERSION}')",
            profile.schema_version
        )));
    }
    if profile.id.trim().is_empty() || profile.id.chars().count() > 100 {
        return bad("profile id is missing or too long");
    }
    if profile.created_at.trim().is_empty() || profile.created_at.chars().count() > 60 {
        return bad("profile created_at is missing or too long");
    }
    if profile.game.name.trim().is_empty() || profile.game.name.chars().count() > MAX_SHORT_CHARS {
        return bad("profile game.name is missing or too long");
    }
    if !is_hex64(&profile.game.fingerprint_sha256) {
        return bad("profile game.fingerprint_sha256 must be 64 hexadecimal characters");
    }
    if let Some(ref author) = profile.author {
        check_chars("profile.author", author, 200)?;
    }
    if !OUTCOMES.contains(&profile.outcome.as_str()) {
        return Err(NetworkError::InvalidFormat(format!(
            "profile outcome '{}' is not one of {}",
            profile.outcome,
            OUTCOMES.join(" | ")
        )));
    }
    if !PROFILE_CONFIDENCES.contains(&profile.confidence.as_str()) {
        return Err(NetworkError::InvalidFormat(format!(
            "profile confidence '{}' is not one of {}",
            profile.confidence,
            PROFILE_CONFIDENCES.join(" | ")
        )));
    }
    check_chars("profile.runtime", &profile.runtime, 2000)?;
    check_chars("profile.graphics_backend", &profile.graphics_backend, 200)?;
    check_chars("profile.macos_version", &profile.macos_version, 200)?;
    check_chars("profile.hardware", &profile.hardware, MAX_SHORT_CHARS)?;
    check_chars("profile.notes", &profile.notes, MAX_NOTES_CHARS)?;
    check_list("profile.evidence", &profile.evidence, 50, MAX_TEXT_CHARS)?;
    if let Some(ref sig) = profile.signature {
        check_chars("profile.signature.signed_at", &sig.signed_at, 60)?;
    }
    Ok(())
}

/// Bytes canónicos asinados: o perfil sen o bloque `signature`, con claves
/// ordenadas recursivamente.
pub fn profile_signing_bytes(profile: &CommunityProfile) -> Result<Vec<u8>, NetworkError> {
    let mut value = serde_json::to_value(profile)
        .map_err(|e| NetworkError::InvalidFormat(format!("cannot serialize profile: {e}")))?;
    if let Some(obj) = value.as_object_mut() {
        obj.remove("signature");
    }
    Ok(canonical_json_bytes(&value))
}

/// Asina o perfil cunha semilla privada Ed25519 en hex (32 bytes). A semilla
/// non se almacena nin se devolve. O perfil debe ser válido.
pub fn sign_profile(profile: &mut CommunityProfile, private_key_seed_hex: &str) -> Result<(), NetworkError> {
    validate_profile(profile)?;
    let seed = parse_private_key_hex(private_key_seed_hex)?;
    let signing_key = SigningKey::from_bytes(&seed);
    let verifying_key: VerifyingKey = signing_key.verifying_key();
    let public_bytes = verifying_key.to_bytes();
    let payload = profile_signing_bytes(profile)?;
    // Ed25519 (RFC 8032) é determinista: sen RNG.
    let signature: Signature = signing_key.sign(&payload);
    profile.signature = Some(ProfileSignature {
        algorithm: PROFILE_SIGNATURE_ALGORITHM.to_string(),
        key_id: key_id_for_public_key(&public_bytes),
        public_key_hex: hex::encode(public_bytes),
        signature_hex: hex::encode(signature.to_bytes()),
        signed_at: Utc::now().to_rfc3339(),
    });
    // Autoverificación inmediata: nunca devolver un perfil cunha sinatura mala.
    verify_profile_signature(profile)?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedSignature {
    pub key_id: String,
    pub public_key_hex: String,
    pub signed_at: String,
}

/// Verifica a sinatura Ed25519 do perfil. `Ok(None)` = perfil sen asinar.
/// `Err(InvalidSignature)` = sinatura presente pero inválida (debe rexeitarse).
pub fn verify_profile_signature(profile: &CommunityProfile) -> Result<Option<VerifiedSignature>, NetworkError> {
    let sig = match &profile.signature {
        None => return Ok(None),
        Some(sig) => sig,
    };
    if sig.algorithm != PROFILE_SIGNATURE_ALGORITHM {
        return Err(NetworkError::InvalidSignature(format!(
            "unsupported signature algorithm '{}' (only '{PROFILE_SIGNATURE_ALGORITHM}')",
            sig.algorithm
        )));
    }
    let (public_key, key_id, public_key_normalized) = validate_public_key_hex(&sig.public_key_hex)
        .map_err(|e| NetworkError::InvalidSignature(format!("bad public key: {e}")))?;
    if sig.key_id != key_id {
        return Err(NetworkError::InvalidSignature(format!(
            "key_id '{}' does not match public key fingerprint '{key_id}'",
            sig.key_id
        )));
    }
    if !is_hex_of_len(&sig.signature_hex, 128) {
        return Err(NetworkError::InvalidSignature(
            "signature_hex must be 128 hexadecimal characters".into(),
        ));
    }
    let sig_bytes = hex::decode(&sig.signature_hex)
        .map_err(|e| NetworkError::InvalidSignature(format!("signature is not valid hex: {e}")))?;
    let mut sig_arr = [0u8; 64];
    sig_arr.copy_from_slice(&sig_bytes);
    let signature = Signature::from_bytes(&sig_arr);
    let verifying_key = VerifyingKey::from_bytes(&public_key)
        .map_err(|e| NetworkError::InvalidSignature(format!("bad public key: {e}")))?;
    let payload = profile_signing_bytes(profile)?;
    verifying_key
        .verify_strict(&payload, &signature)
        .map_err(|_| {
            NetworkError::InvalidSignature(
                "signature does not match the profile content and public key".into(),
            )
        })?;
    Ok(Some(VerifiedSignature {
        key_id,
        public_key_hex: public_key_normalized,
        signed_at: sig.signed_at.clone(),
    }))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct TrustedKeyRecord {
    pub key_id: String,
    pub public_key_hex: String,
    pub label: Option<String>,
    pub added_at: String,
}

/// Resultado de avaliar a confianza dun perfil comunitario fronte á lista
/// local de claves confiables.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProfileTrust {
    /// `unsigned` | `valid`
    pub signature_status: String,
    /// `unverified` | `signature_verified` | `trusted_key`
    pub trust_level: String,
    pub key_id: Option<String>,
    pub notes: Vec<String>,
}

pub const SIGNATURE_STATUS_UNSIGNED: &str = "unsigned";
pub const SIGNATURE_STATUS_VALID: &str = "valid";
pub const TRUST_UNVERIFIED: &str = "unverified";
pub const TRUST_SIGNATURE_VERIFIED: &str = "signature_verified";
pub const TRUST_TRUSTED_KEY: &str = "trusted_key";

/// Avalía a sinatura e o nivel de confianza. Un perfil con sinatura inválida
/// produce `Err(InvalidSignature)` (non se debe cachear). Un perfil asinado por
/// unha clave válida pero non confiable é `signature_verified`, nunca
/// "trusted": a sinatura autentica a clave, non a veracidade das afirmacións.
pub fn evaluate_profile_trust(
    profile: &CommunityProfile,
    trusted_keys: &[TrustedKeyRecord],
) -> Result<ProfileTrust, NetworkError> {
    let mut notes: Vec<String> = vec![
        "Community profile: this is a user-submitted report, not a verified result for your Mac.".to_string(),
    ];
    if !profile.execution_tested {
        notes.push("Author marked execution_tested=false: the outcome was not execution-tested.".to_string());
    }
    if profile.evidence.is_empty() {
        notes.push("No evidence items were supplied by the author.".to_string());
    }
    match verify_profile_signature(profile)? {
        None => {
            notes.push("Unsigned profile: content is self-asserted and not authenticated by any key.".to_string());
            Ok(ProfileTrust {
                signature_status: SIGNATURE_STATUS_UNSIGNED.to_string(),
                trust_level: TRUST_UNVERIFIED.to_string(),
                key_id: None,
                notes,
            })
        }
        Some(v) => {
            let trusted = trusted_keys.iter().any(|k| {
                k.key_id == v.key_id && k.public_key_hex.eq_ignore_ascii_case(&v.public_key_hex)
            });
            if trusted {
                notes.push(format!(
                    "Signature is valid and key {} is in your local trusted-key list. This authenticates the signing key, not the truth of the claims.",
                    v.key_id
                ));
                Ok(ProfileTrust {
                    signature_status: SIGNATURE_STATUS_VALID.to_string(),
                    trust_level: TRUST_TRUSTED_KEY.to_string(),
                    key_id: Some(v.key_id),
                    notes,
                })
            } else {
                notes.push(format!(
                    "Signature is valid for key {}, but that key is not in your local trusted-key list. Treat the content as unverified.",
                    v.key_id
                ));
                Ok(ProfileTrust {
                    signature_status: SIGNATURE_STATUS_VALID.to_string(),
                    trust_level: TRUST_SIGNATURE_VERIFIED.to_string(),
                    key_id: Some(v.key_id),
                    notes,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fingerprint_a() -> String {
        "a".repeat(64)
    }

    fn sample_draft() -> PassportDraft {
        PassportDraft {
            game: PassportGame {
                name: "Game.exe".into(),
                fingerprint_sha256: fingerprint_a(),
                size_bytes: Some(1234),
                arch: Some("x86_64".into()),
                engine: Some("Unity".into()),
                engine_confidence: Some("high".into()),
                graphics_apis: vec!["DirectX 11".into()],
            },
            host: PassportHost {
                model_name: Some("Mac16,1".into()),
                cpu_arch: Some("arm64".into()),
                gpu_name: Some("Apple M4".into()),
                macos_version: Some("26.3".into()),
                memory_gb: Some(16),
            },
            diagnostic: PassportDiagnostic {
                source_report_id: "rep-1".into(),
                generated_at: "2026-12-26T00:00:00Z".into(),
                status: "Experimental".into(),
                verdict: "Potentially runnable... Execution was not tested.".into(),
                confidence: "low".into(),
                recommended_runtime: None,
                recommended_graphics_backend: Some(PassportRecommendation {
                    value: "DXVK".into(),
                    reason: "DX11 detected".into(),
                    confidence: "low".into(),
                }),
                recommended_profile: "Balanced".into(),
                blockers: vec![],
                warnings: vec!["No execution test performed.".into()],
                evidence: vec!["Binary: PE32+ x86_64".into()],
                execution_tested: false,
            },
        }
    }

    fn sample_profile_value() -> Value {
        json!({
            "schema_version": "1.0",
            "kind": PROFILE_KIND,
            "id": "prof-1",
            "created_at": "2026-12-26T00:00:00Z",
            "game": { "name": "Game.exe", "fingerprint_sha256": fingerprint_a() },
            "author": "tester",
            "outcome": "Works",
            "runtime": "Wine 9.0 (community)",
            "graphics_backend": "dxvk",
            "macos_version": "26.3",
            "hardware": "Apple M2, 16 GB",
            "execution_tested": true,
            "confidence": "medium",
            "notes": "Launch options: -dx11",
            "evidence": ["Launched and played for 30 minutes"],
            "signature": null
        })
    }

    fn sample_profile() -> CommunityProfile {
        serde_json::from_value(sample_profile_value()).unwrap()
    }

    fn seed_hex() -> String {
        hex::encode([7u8; 32])
    }

    #[test]
    fn passport_builds_seals_and_parses() {
        let passport = build_passport(sample_draft()).unwrap();
        assert_eq!(passport.kind, PASSPORT_KIND);
        assert_eq!(passport.schema_version, "1.0");
        assert_eq!(passport.provenance.origin, "local_export");
        assert_eq!(passport.integrity.algorithm, "sha256");
        assert!(is_hex64(&passport.integrity.digest));
        validate_passport(&passport).unwrap();

        let value = serde_json::to_value(&passport).unwrap();
        let (parsed, digest) = parse_passport(&value).unwrap();
        assert_eq!(parsed, passport);
        assert_eq!(digest, passport.integrity.digest);
        // Re-selar produce o mesmo digest (determinista).
        let mut again = passport.clone();
        again.integrity.digest.clear();
        let digest2 = seal_passport(&mut again).unwrap();
        assert_eq!(digest, digest2);
    }

    #[test]
    fn passport_digest_detects_tampering_and_detects_field_edits() {
        let passport = build_passport(sample_draft()).unwrap();
        let mut value = serde_json::to_value(&passport).unwrap();
        value["diagnostic"]["status"] = json!("Experimental");
        // Editar un campo invalida o digest.
        value["diagnostic"]["verdict"] = json!("Totally works, 100% verified!");
        let err = parse_passport(&value).unwrap_err();
        assert!(matches!(err, NetworkError::IntegrityMismatch { .. }), "got {err:?}");

        // Editar a evidencia tamén.
        let mut value = serde_json::to_value(&passport).unwrap();
        value["game"]["name"] = json!("OtherGame.exe");
        assert!(matches!(
            parse_passport(&value).unwrap_err(),
            NetworkError::IntegrityMismatch { .. }
        ));

        // Un campo descoñecido engadido tamén se detecta.
        let mut value = serde_json::to_value(&passport).unwrap();
        value["extra_field"] = json!("sneaky");
        assert!(matches!(
            parse_passport(&value).unwrap_err(),
            NetworkError::IntegrityMismatch { .. }
        ));
    }

    #[test]
    fn passport_digest_is_canonical_across_object_key_order() {
        let passport = build_passport(sample_draft()).unwrap();
        let value = serde_json::to_value(&passport).unwrap();

        fn reorder_reverse(v: &Value) -> Value {
            match v {
                Value::Object(map) => {
                    let mut keys: Vec<&String> = map.keys().collect();
                    keys.sort();
                    keys.reverse();
                    let mut out = serde_json::Map::new();
                    for k in keys {
                        out.insert(k.clone(), reorder_reverse(&map[k]));
                    }
                    Value::Object(out)
                }
                Value::Array(a) => Value::Array(a.iter().map(reorder_reverse).collect()),
                other => other.clone(),
            }
        }
        let reordered = reorder_reverse(&value);
        // A orde de inserción non debe cambiar os bytes canónicos nin o digest.
        assert_eq!(canonical_json_bytes(&value), canonical_json_bytes(&reordered));
        assert_eq!(canonical_json_bytes(&reordered), canonical_json_bytes(&sorted_value(&value)));
        let (parsed, digest) = parse_passport(&reordered).unwrap();
        assert_eq!(digest, passport.integrity.digest);
        assert_eq!(parsed.id, passport.id);
    }

    #[test]
    fn passport_validation_rejects_bad_documents() {
        // Kind incorrecto -> formato inválido (non é un pasaporte).
        let mut passport = build_passport(sample_draft()).unwrap();
        passport.kind = "nova.other".into();
        seal_passport(&mut passport).unwrap();
        let value = serde_json::to_value(&passport).unwrap();
        assert!(matches!(parse_passport(&value).unwrap_err(), NetworkError::InvalidFormat(_)));

        // Sen digest.
        let mut value = serde_json::to_value(build_passport(sample_draft()).unwrap()).unwrap();
        value["integrity"]["digest"] = json!("");
        assert!(matches!(parse_passport(&value).unwrap_err(), NetworkError::InvalidFormat(_)));

        // Algoritmo descoñecido.
        let mut value = serde_json::to_value(build_passport(sample_draft()).unwrap()).unwrap();
        value["integrity"]["algorithm"] = json!("md5");
        assert!(matches!(parse_passport(&value).unwrap_err(), NetworkError::InvalidFormat(_)));

        // Fingerprint inválido.
        let mut draft = sample_draft();
        draft.game.fingerprint_sha256 = "xyz".into();
        assert!(matches!(build_passport(draft).unwrap_err(), NetworkError::InvalidFormat(_)));

        // Nome baleiro.
        let mut draft = sample_draft();
        draft.game.name = "   ".into();
        assert!(matches!(build_passport(draft).unwrap_err(), NetworkError::InvalidFormat(_)));

        // Estado baleiro.
        let mut draft = sample_draft();
        draft.diagnostic.status = String::new();
        assert!(build_passport(draft).unwrap_err().to_string().contains("status"));

        // Texto excesivo.
        let mut draft = sample_draft();
        draft.diagnostic.warnings = vec!["x".repeat(MAX_TEXT_CHARS + 1)];
        assert!(matches!(build_passport(draft).unwrap_err(), NetworkError::InvalidFormat(_)));
    }

    #[test]
    fn profile_validation_accepts_valid_and_rejects_bad() {
        let profile = sample_profile();
        validate_profile(&profile).unwrap();

        let mut bad = sample_profile();
        bad.outcome = "DefinitelyWorks".into();
        assert!(validate_profile(&bad).unwrap_err().to_string().contains("outcome"));

        let mut bad = sample_profile();
        bad.confidence = "certain".into();
        assert!(validate_profile(&bad).unwrap_err().to_string().contains("confidence"));

        let mut bad = sample_profile();
        bad.kind = "nova.compatibility_passport".into();
        assert!(validate_profile(&bad).unwrap_err().to_string().contains("kind"));

        let mut bad = sample_profile();
        bad.game.fingerprint_sha256 = "1234".into();
        assert!(validate_profile(&bad).unwrap_err().to_string().contains("fingerprint"));

        let mut bad = sample_profile();
        bad.notes = "x".repeat(MAX_NOTES_CHARS + 1);
        assert!(validate_profile(&bad).unwrap_err().to_string().contains("notes"));

        let mut bad = sample_profile();
        bad.evidence = vec!["x".repeat(MAX_TEXT_CHARS + 1)];
        assert!(matches!(validate_profile(&bad).unwrap_err(), NetworkError::InvalidFormat(_)));

        let mut bad = sample_profile();
        bad.id = String::new();
        assert!(matches!(validate_profile(&bad).unwrap_err(), NetworkError::InvalidFormat(_)));
    }

    #[test]
    fn signing_and_verifying_roundtrip_is_deterministic() {
        let mut a = sample_profile();
        assert!(a.signature.is_none());
        assert_eq!(verify_profile_signature(&a).unwrap(), None);

        sign_profile(&mut a, &seed_hex()).unwrap();
        let sig = a.signature.clone().unwrap();
        assert_eq!(sig.algorithm, "ed25519");
        assert!(is_hex64(&sig.public_key_hex));
        assert_eq!(sig.signature_hex.len(), 128);
        let pub_bytes: [u8; 32] = hex::decode(&sig.public_key_hex)
            .unwrap()
            .try_into()
            .unwrap();
        assert_eq!(sig.key_id, key_id_for_public_key(&pub_bytes));
        assert_eq!(sig.key_id.len(), 16);
        assert!(!sig.signed_at.is_empty());

        let verified = verify_profile_signature(&a).unwrap().unwrap();
        assert_eq!(verified.key_id, sig.key_id);
        assert_eq!(verified.public_key_hex, sig.public_key_hex);

        // JSON roundtrip (Value -> struct) must still verify.
        let roundtrip_value = serde_json::to_value(&a).unwrap();
        let roundtrip: CommunityProfile = serde_json::from_value(roundtrip_value).unwrap();
        assert_eq!(roundtrip, a);
        verify_profile_signature(&roundtrip).unwrap();

        // A mesma clave + mesma mensaxe => mesma sinatura (Ed25519 determinista).
        let mut b = sample_profile();
        sign_profile(&mut b, &seed_hex()).unwrap();
        assert_eq!(a.signature.as_ref().unwrap().signature_hex, b.signature.as_ref().unwrap().signature_hex);

        // O contido asinado cobre todos os campos agás signature.
        let mut tampered = a.clone();
        tampered.notes = "Played flawlessly at 120 FPS".into();
        assert!(matches!(
            verify_profile_signature(&tampered).unwrap_err(),
            NetworkError::InvalidSignature(_)
        ));

        let mut tampered = a.clone();
        tampered.outcome = "Broken".into();
        assert!(matches!(
            verify_profile_signature(&tampered).unwrap_err(),
            NetworkError::InvalidSignature(_)
        ));
        // A sinatura non se pode trasladar a outro perfil.
        let mut other = sample_profile();
        other.id = "prof-2".into();
        other.signature = a.signature.clone();
        assert!(matches!(
            verify_profile_signature(&other).unwrap_err(),
            NetworkError::InvalidSignature(_)
        ));
    }

    #[test]
    fn signature_rejects_bad_keys_algorithms_and_ids() {
        let mut a = sample_profile();
        sign_profile(&mut a, &seed_hex()).unwrap();

        let mut bad = a.clone();
        bad.signature.as_mut().unwrap().algorithm = "rsa".into();
        assert!(matches!(verify_profile_signature(&bad).unwrap_err(), NetworkError::InvalidSignature(_)));

        let mut bad = a.clone();
        bad.signature.as_mut().unwrap().key_id = "0000000000000000".into();
        assert!(matches!(verify_profile_signature(&bad).unwrap_err(), NetworkError::InvalidSignature(_)));

        let mut bad = a.clone();
        bad.signature.as_mut().unwrap().signature_hex = "zz".repeat(64);
        assert!(matches!(verify_profile_signature(&bad).unwrap_err(), NetworkError::InvalidSignature(_)));

        let mut bad = a.clone();
        bad.signature.as_mut().unwrap().public_key_hex = "00".repeat(32);
        // Clave pública todo ceros: pode ser inválida ou simplemente non verificar.
        assert!(verify_profile_signature(&bad).is_err());

        // Clave privada mal formada.
        let mut p = sample_profile();
        assert!(matches!(
            sign_profile(&mut p, "short").unwrap_err(),
            NetworkError::InvalidKey(_)
        ));
        assert!(matches!(
            register_key("not-a-key").unwrap_err(),
            NetworkError::InvalidKey(_)
        ));
    }

    #[test]
    fn trust_evaluation_unsigned_signed_and_trusted() {
        let unsigned = sample_profile();
        let trust = evaluate_profile_trust(&unsigned, &[]).unwrap();
        assert_eq!(trust.signature_status, SIGNATURE_STATUS_UNSIGNED);
        assert_eq!(trust.trust_level, TRUST_UNVERIFIED);
        assert!(trust.key_id.is_none());
        assert!(trust.notes.iter().any(|n| n.contains("Unsigned")));
        assert!(trust.notes.iter().any(|n| n.contains("not a verified result")));

        let mut signed = sample_profile();
        sign_profile(&mut signed, &seed_hex()).unwrap();
        let key = register_key(&signed.signature.as_ref().unwrap().public_key_hex).unwrap();

        // Asinado por unha clave que o usuario non confía.
        let trust = evaluate_profile_trust(&signed, &[]).unwrap();
        assert_eq!(trust.signature_status, SIGNATURE_STATUS_VALID);
        assert_eq!(trust.trust_level, TRUST_SIGNATURE_VERIFIED);
        assert_eq!(trust.key_id.as_deref(), Some(key.key_id.as_str()));
        assert!(trust.notes.iter().any(|n| n.contains("not in your local trusted-key list")));

        // Coa clave na lista local de confianza.
        let trust = evaluate_profile_trust(&signed, &[key.clone()]).unwrap();
        assert_eq!(trust.trust_level, TRUST_TRUSTED_KEY);
        assert!(trust.notes.iter().any(|n| n.contains("authenticates the signing key, not the truth")));

        // Un rexistro co mesmo key_id pero outra public key non conta.
        let mut fake = key.clone();
        fake.public_key_hex = hex::encode([9u8; 32]);
        let trust = evaluate_profile_trust(&signed, &[fake]).unwrap();
        assert_eq!(trust.trust_level, TRUST_SIGNATURE_VERIFIED);

        // Perfil manipulado despois de asinar -> erro, nunca "valid".
        let mut tampered = signed.clone();
        tampered.notes = "changed".into();
        assert!(matches!(
            evaluate_profile_trust(&tampered, &[key]).unwrap_err(),
            NetworkError::InvalidSignature(_)
        ));

        // execution_tested=false e sen evidencia engade notas honestas.
        let mut untested = sample_profile();
        untested.execution_tested = false;
        untested.evidence.clear();
        let trust = evaluate_profile_trust(&untested, &[]).unwrap();
        assert!(trust.notes.iter().any(|n| n.contains("execution_tested=false")));
        assert!(trust.notes.iter().any(|n| n.contains("No evidence items")));
    }

    fn register_key(public_key_hex: &str) -> Result<TrustedKeyRecord, NetworkError> {
        let (_, key_id, normalized) = validate_public_key_hex(public_key_hex)?;
        Ok(TrustedKeyRecord {
            key_id,
            public_key_hex: normalized,
            label: None,
            added_at: "2026-12-26T00:00:00Z".into(),
        })
    }

    #[test]
    fn key_derivation_and_validation() {
        // Clave pública Ed25519 válida derivada da semilla de proba [7u8; 32].
        let pub_bytes = SigningKey::from_bytes(&[7u8; 32]).verifying_key().to_bytes();
        let pub_hex = hex::encode(pub_bytes);
        let (key, key_id, normalized) = validate_public_key_hex(&pub_hex).unwrap();
        assert_eq!(normalized, hex::encode(key));
        assert_eq!(normalized, pub_hex);
        assert_eq!(key_id.len(), 16);
        assert_eq!(key_id, key_id_for_public_key(&key));
        // Espazos ao redor e maiúsculas normalízanse.
        let upper = format!("  {}  ", pub_hex.to_uppercase());
        let (_, key_id2, normalized2) = validate_public_key_hex(&upper).unwrap();
        assert_eq!(key_id, key_id2);
        assert_eq!(normalized, normalized2);
        assert!(matches!(
            validate_public_key_hex("1234").unwrap_err(),
            NetworkError::InvalidKey(_)
        ));
        assert!(matches!(
            validate_public_key_hex(&"zz".repeat(32)).unwrap_err(),
            NetworkError::InvalidKey(_)
        ));
        // Punto que non está na curva: rexeitado.
        assert!(matches!(
            validate_public_key_hex(&hex::encode([7u8; 32])).unwrap_err(),
            NetworkError::InvalidKey(_)
        ));
    }
}
