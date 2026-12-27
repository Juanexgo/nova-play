//! Developer CLI for NOVA PLAY community profiles (Phase 7).
//!
//! Signing never happens inside the app or `nova-core`: private keys are not
//! handled over IPC or stored in the database. Use this tool out-of-band:
//!
//!   nova-network-sign keygen
//!   NOVA_PROFILE_SIGNING_KEY=<seed hex> nova-network-sign sign in.json out.json
//!   nova-network-sign verify out.json [--trusted-key <public key hex>]...
//!
//! Key generation and signing are developer tooling, not part of the macOS app
//! UI. Keep the seed secret; share only the public key and signed profile.

use ed25519_dalek::SigningKey;
use nova_network::{
    evaluate_profile_trust, key_id_for_public_key, sign_profile, validate_profile,
    validate_public_key_hex, verify_profile_signature, CommunityProfile, TrustedKeyRecord,
};
use serde_json::json;
use std::fs;
use std::io::Read;
use std::process::ExitCode;

const MAX_PROFILE_FILE_BYTES: u64 = 512 * 1024;

fn usage() -> &'static str {
    "usage:\n  nova-network-sign keygen\n  nova-network-sign sign <input.json> <output.json> [--seed-file <path>]\n      (or set NOVA_PROFILE_SIGNING_KEY to the 64-char hex seed)\n  nova-network-sign verify <profile.json> [--trusted-key <public_key_hex>]...\n"
}

fn read_limited(path: &str) -> Result<String, String> {
    let meta = fs::metadata(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    if meta.len() > MAX_PROFILE_FILE_BYTES {
        return Err(format!(
            "{path} is too large ({} bytes > {MAX_PROFILE_FILE_BYTES})",
            meta.len()
        ));
    }
    fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))
}

fn keygen() -> Result<String, String> {
    let mut seed = [0u8; 32];
    let mut file = fs::File::open("/dev/urandom")
        .map_err(|e| format!("cannot open /dev/urandom: {e}"))?;
    file.read_exact(&mut seed)
        .map_err(|e| format!("cannot read random bytes: {e}"))?;
    let signing_key = SigningKey::from_bytes(&seed);
    let public = signing_key.verifying_key().to_bytes();
    let out = json!({
        "private_key_seed_hex": hex::encode(seed),
        "public_key_hex": hex::encode(public),
        "key_id": key_id_for_public_key(&public),
        "warning": "Keep private_key_seed_hex secret. Share only public_key_hex and signed profiles."
    });
    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
}

fn sign(args: &[String]) -> Result<String, String> {
    let mut positional: Vec<&String> = Vec::new();
    let mut seed_file: Option<&String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--seed-file" => {
                i += 1;
                seed_file = Some(args.get(i).ok_or("--seed-file requires a path")?);
            }
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            _ => positional.push(&args[i]),
        }
        i += 1;
    }
    if positional.len() != 2 {
        return Err("sign requires <input.json> <output.json>".to_string());
    }
    let seed_hex = match seed_file {
        Some(path) => read_limited(path)?.trim().to_string(),
        None => std::env::var("NOVA_PROFILE_SIGNING_KEY")
            .map_err(|_| "set NOVA_PROFILE_SIGNING_KEY or pass --seed-file <path>".to_string())?
            .trim()
            .to_string(),
    };
    let input = read_limited(positional[0])?;
    let value: serde_json::Value = serde_json::from_str(&input)
        .map_err(|e| format!("input is not valid JSON: {e}"))?;
    let mut profile: CommunityProfile = serde_json::from_value(value)
        .map_err(|e| format!("input is not a community profile: {e}"))?;
    validate_profile(&profile).map_err(|e| e.to_string())?;
    if profile.signature.is_some() {
        // Re-signing is allowed (replaces the signature), but make it explicit.
        profile.signature = None;
    }
    sign_profile(&mut profile, &seed_hex).map_err(|e| e.to_string())?;
    let signature = profile
        .signature
        .as_ref()
        .ok_or("signing did not produce a signature")?;
    let pretty = serde_json::to_string_pretty(&profile).map_err(|e| e.to_string())?;
    fs::write(positional[1], format!("{pretty}\n"))
        .map_err(|e| format!("cannot write {}: {e}", positional[1]))?;
    let out = json!({
        "signed": true,
        "id": profile.id,
        "algorithm": signature.algorithm,
        "key_id": signature.key_id,
        "public_key_hex": signature.public_key_hex,
        "output": positional[1],
    });
    Ok(serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?)
}

fn verify(args: &[String]) -> Result<String, String> {
    let mut path: Option<&String> = None;
    let mut trusted_hex: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--trusted-key" => {
                i += 1;
                trusted_hex.push(
                    args.get(i)
                        .ok_or("--trusted-key requires a public key hex value")?
                        .clone(),
                );
            }
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            _ => {
                if path.is_some() {
                    return Err("verify accepts a single <profile.json>".to_string());
                }
                path = Some(&args[i]);
            }
        }
        i += 1;
    }
    let path = path.ok_or("verify requires <profile.json>")?;
    let input = read_limited(path)?;
    let value: serde_json::Value = serde_json::from_str(&input)
        .map_err(|e| format!("input is not valid JSON: {e}"))?;
    let profile: CommunityProfile = serde_json::from_value(value)
        .map_err(|e| format!("input is not a community profile: {e}"))?;
    validate_profile(&profile).map_err(|e| e.to_string())?;
    let mut keys: Vec<TrustedKeyRecord> = Vec::new();
    for hex_key in &trusted_hex {
        let (_, key_id, normalized) = validate_public_key_hex(hex_key).map_err(|e| e.to_string())?;
        keys.push(TrustedKeyRecord {
            key_id,
            public_key_hex: normalized,
            label: None,
            added_at: String::new(),
        });
    }
    // Any invalid signature is an error, never "unverified".
    let verified = verify_profile_signature(&profile).map_err(|e| e.to_string())?;
    let trust = evaluate_profile_trust(&profile, &keys).map_err(|e| e.to_string())?;
    let out = json!({
        "valid": true,
        "signature_present": verified.is_some(),
        "signature_status": trust.signature_status,
        "trust_level": trust.trust_level,
        "key_id": trust.key_id,
        "notes": trust.notes,
    });
    Ok(serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("keygen") if args.len() == 1 => keygen(),
        Some("sign") => sign(&args[1..]),
        Some("verify") => verify(&args[1..]),
        _ => {
            eprint!("{}", usage());
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(out) => {
            println!("{out}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{}", json!({ "ok": false, "error": err }));
            ExitCode::from(1)
        }
    }
}
