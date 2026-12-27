#!/usr/bin/env python3
"""
NOVA PLAY — Compatibility Network (Phase 7) end-to-end verification.

Runs against an isolated temporary SQLite database (NOVA_E2E_DB overrides path)
so it never touches the user's real app database. Every nova-core invocation is
a separate process, exactly like the SwiftUI app's IPC usage.

Covers:
  - Compatibility Passport export from a stored, game-linked diagnostic report
    (SHA-256 canonical digest; optional host section)
  - Passport import: integrity verification, tamper rejection, idempotent local
    cache, provenance (export/import), list/delete
  - Optional signed community profiles (Ed25519 via the nova-network-sign
    developer CLI): unsigned, valid-signature-untrusted-key, trusted-key,
    tampered rejection, local trust list add/remove with trust re-evaluation
  - Filtering by game fingerprint and audit trail
  - SQLite schema migration version 4

Build first:
    cargo build -p nova-core -p nova-network

Usage:
    python3 scripts/verify_network_e2e.py
"""
import json
import os
import shutil
import sqlite3
import struct
import subprocess
import sys
import tempfile

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CORE = os.environ.get(
    "NOVA_CORE_PATH", os.path.join(REPO_ROOT, "target", "debug", "nova-core")
)
SIGNER = os.environ.get(
    "NOVA_SIGNER_PATH", os.path.join(REPO_ROOT, "target", "debug", "nova-network-sign")
)
DB_PATH = os.environ.get(
    "NOVA_E2E_DB", os.path.join(tempfile.gettempdir(), "nova-network-e2e.db")
)
ENV = {**os.environ, "NOVA_DB_PATH": DB_PATH}

failures = []


def check(cond, msg):
    if cond:
        print(f"  [OK] {msg}")
    else:
        print(f"  [FAIL] {msg}")
        failures.append(msg)


def call(reqs):
    p = subprocess.Popen(
        [CORE],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        env=ENV,
    )
    inp = "".join(json.dumps(r) + "\n" for r in reqs)
    out, err = p.communicate(inp, timeout=30)
    lines = [line for line in out.strip().split("\n") if line.strip()]
    return [json.loads(line) for line in lines], err


def call_one(req_id, method, params):
    res, err = call([{"id": req_id, "version": "1.0", "method": method, "params": params}])
    if not res:
        raise RuntimeError(f"{method}: no response (stderr: {err})")
    return res[0]


def reset_db():
    for suffix in ("", "-wal", "-shm"):
        try:
            os.remove(DB_PATH + suffix)
        except FileNotFoundError:
            pass


def make_fixture():
    """Create a tiny valid PE32+ game executable + engine hint in a temp folder."""
    root = tempfile.mkdtemp(prefix="nova-network-fixture-")
    buf = bytearray(512)
    buf[0:2] = b"MZ"
    struct.pack_into("<I", buf, 0x3C, 128)
    buf[128:132] = b"PE\0\0"
    struct.pack_into("<H", buf, 132, 0x8664)           # COFF machine: x86_64
    struct.pack_into("<H", buf, 132 + 20, 112)         # optional header size
    struct.pack_into("<H", buf, 132 + 24, 0x20B)       # PE32+ magic
    struct.pack_into("<H", buf, 132 + 24 + 68, 2)      # subsystem: GUI
    with open(os.path.join(root, "Game.exe"), "wb") as f:
        f.write(buf)
    with open(os.path.join(root, "UnityPlayer.dll"), "w", encoding="utf-8") as f:
        f.write("UnityPlayer.dll stub marker")
    return root


def run_signer(args, extra_env=None):
    env = {**os.environ, **(extra_env or {})}
    r = subprocess.run([SIGNER] + args, capture_output=True, text=True, env=env, timeout=30)
    return r.returncode, r.stdout, r.stderr


def base_profile(profile_id, fingerprint):
    return {
        "schema_version": "1.0",
        "kind": "nova.community_profile",
        "id": profile_id,
        "created_at": "2026-12-26T00:00:00Z",
        "game": {"name": "Game.exe", "fingerprint_sha256": fingerprint},
        "author": "e2e-tester",
        "outcome": "Works",
        "runtime": "Wine 9.0 (community)",
        "graphics_backend": "dxvk",
        "macos_version": "26.3",
        "hardware": "Apple M2, 16 GB",
        "execution_tested": True,
        "confidence": "medium",
        "notes": "Launched with -dx11; played 30 minutes.",
        "evidence": ["Observed 30 minutes of gameplay in a community test"],
        "signature": None,
    }


def main():
    if not os.path.isfile(CORE):
        print(f"nova-core not found at {CORE}. Build it with: cargo build -p nova-core")
        return 2
    if not os.path.isfile(SIGNER):
        print(f"nova-network-sign not found at {SIGNER}. Build it with: cargo build -p nova-network")
        return 2
    reset_db()
    fixture = make_fixture()
    work = tempfile.mkdtemp(prefix="nova-network-work-")

    print("=" * 60)
    print("NOVA PLAY — Compatibility Network End-to-End Verification")
    print(f"DB: {DB_PATH}")
    print("=" * 60)

    try:
        # 1. Produce a real stored report linked to a scanned game.
        res = call_one("h1", "hardware.getProfile", {})
        check(res["ok"], "hardware.getProfile responds ok")
        res = call_one("s1", "games.scanFolder", {"path": fixture})
        check(res["ok"] and len(res["result"]["games"]) >= 1, "games.scanFolder finds the fixture game")
        game = res["result"]["games"][0]
        game_id = game["id"]
        fingerprint = game["fingerprint_sha256"]
        check(len(fingerprint) == 64, f"game fingerprint present: {fingerprint[:12]}...")
        check(game["dna"] is not None, "game DNA produced by scan")

        res = call_one("d1", "diagnostics.generate", {
            "game_id": game_id,
            "game_name": game["display_name"],
            "game_path": game["path"],
            "game_dna": game["dna"],
        })
        check(res["ok"], "diagnostics.generate responds ok")
        report = res["result"]
        report_id = report["id"]
        check(report["execution_tested"] is False, "report is honest: execution_tested=false")

        # 2. Export a Compatibility Passport from the stored report.
        res = call_one("p1", "network.export_passport", {"report_id": report_id})
        check(res["ok"], f"network.export_passport responds ok ({res.get('error')})")
        exported = res["result"]
        passport = exported["passport"]
        digest = exported["digest"]
        check(passport["kind"] == "nova.compatibility_passport", "passport kind")
        check(passport["schema_version"] == "1.0", "passport schema_version")
        check(passport["provenance"]["origin"] == "local_export", "provenance origin local_export")
        check(passport["game"]["name"] == game["display_name"], "passport carries game name")
        check(passport["game"]["fingerprint_sha256"] == fingerprint,
              "passport carries the scanned game fingerprint")
        check(passport["diagnostic"]["source_report_id"] == report_id,
              "passport diagnostic links back to source report")
        check(passport["diagnostic"]["execution_tested"] is False,
              "passport preserves execution_tested=false")
        check(passport["diagnostic"]["status"] == report["status"],
              "passport diagnostic status matches report")
        check(passport["integrity"]["algorithm"] == "sha256", "integrity algorithm sha256")
        check(passport["integrity"]["digest"] == digest and len(digest) == 64,
              "integrity digest is 64 hex chars and matches response digest")
        check(exported["suggested_filename"].endswith(".json"), "suggested filename is .json")
        check(passport["host"].get("cpu_arch") is not None,
              f"host section included: cpu_arch={passport['host'].get('cpu_arch')}")

        res = call_one("p2", "network.export_passport", {"report_id": report_id, "include_host": False})
        check(res["ok"], "export without host responds ok")
        no_host = res["result"]["passport"]
        check(no_host["host"].get("model_name") is None and no_host["host"].get("gpu_name") is None,
              "include_host=false leaves host section empty")
        check(no_host["id"] != passport["id"], "each export gets a new passport id")

        res = call_one("p3", "network.export_passport", {"report_id": "does-not-exist"})
        check(not res["ok"] and res["error"]["code"] == "NOT_FOUND",
              f"export for unknown report -> NOT_FOUND ({res.get('error', {}).get('code')})")
        res = call_one("p4", "network.export_passport", {})
        check(not res["ok"] and res["error"]["code"] == "INVALID_PARAMS",
              "export without report_id -> INVALID_PARAMS")

        # 3. Local cache lists both exports with provenance.
        res = call_one("p5", "network.list_passports", {})
        entries = res["result"]["passports"]
        check(res["ok"] and len(entries) == 2, f"both exported passports cached: {len(entries)}")
        check(all(e["origin"] == "export" for e in entries), "cached entries marked origin=export")
        check(all(e["report_id"] == report_id for e in entries), "cached entries keep report_id")
        check(any(e["id"] == passport["id"] and e["digest"] == digest for e in entries),
              "cached entry matches exported passport and digest")

        # 4. Tampering is detected by the integrity digest and never cached.
        tampered = json.loads(json.dumps(passport))
        tampered["diagnostic"]["verdict"] = "Runs flawlessly at 120 FPS (fabricated)"
        res = call_one("p6", "network.import_passport", {"passport": tampered})
        check(not res["ok"] and res["error"]["code"] == "INTEGRITY_MISMATCH",
              f"tampered passport -> INTEGRITY_MISMATCH ({res.get('error', {}).get('code')})")
        details = res.get("error", {}).get("details") or {}
        check(details.get("expected_digest") == digest and len(details.get("computed_digest", "")) == 64,
              "integrity error exposes expected/computed digests")

        extra = json.loads(json.dumps(passport))
        extra["injected_field"] = "sneaky"
        res = call_one("p7", "network.import_passport", {"passport": extra})
        check(not res["ok"] and res["error"]["code"] == "INTEGRITY_MISMATCH",
              "unknown extra field -> INTEGRITY_MISMATCH")

        unsigned_passport = json.loads(json.dumps(passport))
        unsigned_passport["integrity"]["digest"] = ""
        res = call_one("p8", "network.import_passport", {"passport": unsigned_passport})
        check(not res["ok"] and res["error"]["code"] == "INVALID_FORMAT",
              f"missing digest -> INVALID_FORMAT ({res.get('error', {}).get('code')})")

        res = call_one("p9", "network.import_passport", {"passport": "not-an-object"})
        check(not res["ok"] and res["error"]["code"] == "INVALID_PARAMS",
              "non-object passport -> INVALID_PARAMS")

        res = call_one("p10", "network.list_passports", {})
        check(len(res["result"]["passports"]) == 2, "tampered/invalid passports were not cached")

        # 5. Delete the exported cache entry, then import the original passport:
        #    it must verify and be cached with origin=import, then be idempotent.
        res = call_one("p11", "network.delete_passport", {"id": passport["id"]})
        check(res["ok"] and res["result"]["deleted"] is True, "delete cached passport")
        res = call_one("p12", "network.delete_passport", {"id": passport["id"]})
        check(not res["ok"] and res["error"]["code"] == "NOT_FOUND",
              "deleting a missing passport -> NOT_FOUND")

        res = call_one("p13", "network.import_passport", {"passport": passport})
        check(res["ok"], f"valid passport import ok ({res.get('error')})")
        imported = res["result"]
        check(imported["digest"] == digest, "import returns verified digest")
        check(imported["cached"] is True and imported["already_cached"] is False,
              "first import cached (not already cached)")
        check(imported["verification"]["integrity"] == "verified"
              and imported["verification"]["algorithm"] == "sha256",
              "import verification result is verified/sha256")
        check(imported["verification"]["signed"] is False,
              "import verification is honest: passport is not signed")
        check(any("not a new evaluation" in n for n in imported["verification"]["notes"]),
              "import notes state the diagnostic is the exporter's report")

        res = call_one("p14", "network.import_passport", {"passport": passport})
        check(res["ok"] and res["result"]["already_cached"] is True
              and res["result"]["replaced_different_content"] is False,
              "re-importing same passport is idempotent")

        res = call_one("p15", "network.list_passports", {})
        entries = res["result"]["passports"]
        check(len(entries) == 2, f"passport cache count after delete+import: {len(entries)}")
        imp = [e for e in entries if e["id"] == passport["id"]]
        check(len(imp) == 1 and imp[0]["origin"] == "import",
              "imported passport cached with origin=import")
        check(imp[0]["report_id"] == report_id and imp[0]["game_fingerprint"] == fingerprint,
              "imported cache row keeps report_id and fingerprint")
        check(imp[0]["passport"]["diagnostic"]["verdict"] == passport["diagnostic"]["verdict"],
              "cached passport payload matches imported content")

        # 6. Community profiles: unsigned, signed, tampered, trust list.
        unsigned = base_profile("prof-unsigned", fingerprint)
        res = call_one("c1", "network.import_profile", {"profile": unsigned})
        check(res["ok"], f"unsigned profile import ok ({res.get('error')})")
        check(res["result"]["trust"]["signature_status"] == "unsigned"
              and res["result"]["trust"]["trust_level"] == "unverified",
              "unsigned profile -> unsigned/unverified")
        check(any("not a verified result" in n for n in res["result"]["trust"]["notes"]),
              "unsigned profile notes disclaim verification")

        bad = base_profile("prof-bad", fingerprint)
        bad["outcome"] = "DefinitelyWorks"
        res = call_one("c2", "network.import_profile", {"profile": bad})
        check(not res["ok"] and res["error"]["code"] == "INVALID_FORMAT",
              f"invalid outcome -> INVALID_FORMAT ({res.get('error', {}).get('code')})")
        res = call_one("c3", "network.import_profile", {})
        check(not res["ok"] and res["error"]["code"] == "INVALID_PARAMS",
              "missing profile -> INVALID_PARAMS")

        # Sign with the developer CLI (Ed25519, out-of-band key).
        code, out, err = run_signer(["keygen"])
        check(code == 0, f"signer keygen ok ({err.strip()[:80]})")
        key = json.loads(out)
        seed_hex = key["private_key_seed_hex"]
        public_hex = key["public_key_hex"]
        key_id = key["key_id"]
        check(len(seed_hex) == 64 and len(public_hex) == 64 and len(key_id) == 16,
              "keygen outputs Ed25519 seed/public key/key_id")
        check("secret" in key["warning"].lower(), "keygen warns to keep the seed secret")

        signed_in = os.path.join(work, "profile-in.json")
        signed_out = os.path.join(work, "profile-signed.json")
        with open(signed_in, "w", encoding="utf-8") as f:
            json.dump(base_profile("prof-signed", fingerprint), f)
        code, out, err = run_signer(["sign", signed_in, signed_out],
                                    {"NOVA_PROFILE_SIGNING_KEY": seed_hex})
        check(code == 0, f"signer sign ok ({err.strip()[:120]})")
        signed_summary = json.loads(out)
        check(signed_summary["algorithm"] == "ed25519" and signed_summary["key_id"] == key_id,
              "signed profile reports ed25519/key_id")
        with open(signed_out, "r", encoding="utf-8") as f:
            signed_profile = json.load(f)
        sig = signed_profile["signature"]
        check(sig["algorithm"] == "ed25519" and sig["public_key_hex"] == public_hex
              and len(sig["signature_hex"]) == 128, "signature block well-formed")

        code, out, _ = run_signer(["verify", signed_out])
        check(code == 0 and json.loads(out)["trust_level"] == "signature_verified",
              "signer verify without trusted key -> signature_verified")
        code, out, _ = run_signer(["verify", signed_out, "--trusted-key", public_hex])
        check(code == 0 and json.loads(out)["trust_level"] == "trusted_key",
              "signer verify with trusted key -> trusted_key")

        res = call_one("c4", "network.import_profile", {"profile": signed_profile})
        check(res["ok"], f"signed profile import ok ({res.get('error')})")
        check(res["result"]["trust"]["signature_status"] == "valid"
              and res["result"]["trust"]["trust_level"] == "signature_verified",
              "signed by untrusted key -> valid/signature_verified")
        check(res["result"]["trust"]["key_id"] == key_id, "trust reports verified key_id")
        check(any("not in your local trusted-key list" in n
                  for n in res["result"]["trust"]["notes"]),
              "notes state key is not locally trusted")

        res = call_one("c5", "network.import_profile", {"profile": signed_profile})
        check(res["ok"] and res["result"]["already_cached"] is True
              and res["result"]["replaced_different_content"] is False,
              "re-importing signed profile is idempotent")

        tampered_profile = json.loads(json.dumps(signed_profile))
        tampered_profile["notes"] = "Played flawlessly at 120 FPS"
        res = call_one("c6", "network.import_profile", {"profile": tampered_profile})
        check(not res["ok"] and res["error"]["code"] == "INVALID_SIGNATURE",
              f"tampered signed profile -> INVALID_SIGNATURE ({res.get('error', {}).get('code')})")

        stolen_sig = json.loads(json.dumps(signed_profile))
        stolen_sig["id"] = "prof-other"
        stolen_sig["game"]["fingerprint_sha256"] = "b" * 64
        res = call_one("c7", "network.import_profile", {"profile": stolen_sig})
        check(not res["ok"] and res["error"]["code"] == "INVALID_SIGNATURE",
              "signature does not transfer to a different profile")

        res = call_one("c8", "network.list_profiles", {})
        check(res["ok"] and len(res["result"]["profiles"]) == 2,
              f"two profiles cached, tampered ones rejected: {len(res.get('result', {}).get('profiles', []))}")

        res = call_one("c9", "network.add_trusted_key",
                       {"public_key_hex": public_hex, "label": "E2E community key"})
        check(res["ok"], f"add trusted key ok ({res.get('error')})")
        check(res["result"]["already_present"] is False and res["result"]["key"]["key_id"] == key_id,
              "trusted key added with derived key_id")
        check(res["result"]["key"]["label"] == "E2E community key", "trusted key label stored")
        check(res["result"]["profiles_updated"] == 1,
              f"trusted key re-evaluates cached profiles: updated={res['result']['profiles_updated']}")

        res = call_one("c10", "network.add_trusted_key", {"public_key_hex": public_hex.upper()})
        check(res["ok"] and res["result"]["already_present"] is True
              and res["result"]["profiles_updated"] == 0,
              "re-adding same key is idempotent (case-insensitive)")
        check(res["result"]["key"]["label"] == "E2E community key", "existing label preserved")

        res = call_one("c11", "network.add_trusted_key", {"public_key_hex": "zz"})
        check(not res["ok"] and res["error"]["code"] == "INVALID_KEY",
              f"invalid public key -> INVALID_KEY ({res.get('error', {}).get('code')})")

        res = call_one("c12", "network.trusted_keys", {})
        check(res["ok"] and len(res["result"]["keys"]) == 1
              and res["result"]["keys"][0]["key_id"] == key_id,
              "trusted key list returns the local key")

        res = call_one("c13", "network.list_profiles", {})
        by_id = {p["id"]: p for p in res["result"]["profiles"]}
        signed_row = by_id["prof-signed"]
        check(signed_row["trust_level"] == "trusted_key"
              and signed_row["signature_status"] == "valid"
              and signed_row["key_id"] == key_id,
              "signed profile upgraded to trusted_key after adding key")
        check(any("authenticates the signing key, not the truth" in n
                  for n in signed_row["trust"]["notes"]),
              "trusted_key still does not claim truth of the report")
        check(signed_row["profile"]["outcome"] == "Works" and signed_row["execution_tested"] is True,
              "cached profile payload intact")
        check(by_id["prof-unsigned"]["trust_level"] == "unverified",
              "unsigned profile remains unverified after trusting a key")

        for label, fp, expected in [
            ("matching fingerprint", fingerprint, 2),
            ("uppercase fingerprint", fingerprint.upper(), 2),
            ("other fingerprint", "b" * 64, 0),
        ]:
            res = call_one("c14", "network.list_profiles", {"game_fingerprint": fp})
            check(res["ok"] and len(res["result"]["profiles"]) == expected,
                  f"filter by {label}: {len(res.get('result', {}).get('profiles', []))} == {expected}")
        res = call_one("c15", "network.list_profiles", {"game_fingerprint": "not-hex"})
        check(not res["ok"] and res["error"]["code"] == "INVALID_PARAMS",
              "invalid fingerprint filter -> INVALID_PARAMS")

        res = call_one("c16", "network.remove_trusted_key", {"key_id": key_id})
        check(res["ok"] and res["result"]["removed"] is True and res["result"]["profiles_updated"] == 1,
              "removing trusted key downgrades cached profile")
        res = call_one("c17", "network.remove_trusted_key", {"key_id": key_id})
        check(not res["ok"] and res["error"]["code"] == "NOT_FOUND",
              "removing missing trusted key -> NOT_FOUND")
        res = call_one("c18", "network.list_profiles", {})
        by_id = {p["id"]: p for p in res["result"]["profiles"]}
        check(by_id["prof-signed"]["trust_level"] == "signature_verified",
              "profile returns to signature_verified after key removal")

        res = call_one("c19", "network.delete_profile", {"id": "prof-unsigned"})
        check(res["ok"] and res["result"]["deleted"] is True, "delete cached profile")
        res = call_one("c20", "network.delete_profile", {"id": "prof-unsigned"})
        check(not res["ok"] and res["error"]["code"] == "NOT_FOUND",
              "deleting missing profile -> NOT_FOUND")

        # 7. Schema migration + audit trail via SQLite.
        for suffix in ("-wal", "-shm"):
            try:
                os.remove(DB_PATH + suffix)
            except FileNotFoundError:
                pass
        con = sqlite3.connect(DB_PATH)
        versions = [r[0] for r in con.execute("SELECT version FROM schema_migrations ORDER BY version")]
        check(4 in versions, f"schema_migrations includes v4: {versions}")
        tables = {r[0] for r in con.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        for t in ("passports", "community_profiles", "trusted_keys"):
            check(t in tables, f"table {t} exists")
        actions = [r[0] for r in con.execute("SELECT action FROM audit_log WHERE action LIKE 'network.%'")]
        check(len(actions) >= 12, f"network audit entries recorded: {len(actions)}")
        for needed in ("network.export_passport", "network.import_passport",
                       "network.import_profile", "network.add_trusted_key",
                       "network.remove_trusted_key", "network.delete_passport",
                       "network.delete_profile"):
            check(needed in actions, f"audit contains {needed}")
        con.close()
    finally:
        shutil.rmtree(fixture, ignore_errors=True)
        shutil.rmtree(work, ignore_errors=True)

    print()
    if failures:
        print(f"FAILURES ({len(failures)}):")
        for f in failures:
            print(f"  - {f}")
        return 1
    print("ALL COMPATIBILITY NETWORK CHECKS PASSED")
    return 0


if __name__ == "__main__":
    sys.exit(main())
