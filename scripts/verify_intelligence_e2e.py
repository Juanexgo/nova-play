#!/usr/bin/env python3
"""
NOVA PLAY — Intelligence Layer (Phase 6) end-to-end verification.

Runs against an isolated temporary SQLite database (NOVA_E2E_DB overrides path)
so it never touches the user's real app database. Every nova-core invocation is
a separate process, matching how the SwiftUI app uses IPC.

Covers:
  - intelligence.providers / failure_rules / shader_catalog (read-only metadata)
  - failure classification from symptoms and from a compatibility report
  - shader catalog diagnosis (symptom-backed matches + context candidates)
  - evidence-bound local explanation citing report + failure + shader + benchmark
  - persistence across processes and error guards

Usage:
    python3 scripts/verify_intelligence_e2e.py
"""
import json
import os
import subprocess
import sys
import tempfile

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CORE = os.environ.get(
    "NOVA_CORE_PATH", os.path.join(REPO_ROOT, "target", "debug", "nova-core")
)
DB_PATH = os.environ.get(
    "NOVA_E2E_DB", os.path.join(tempfile.gettempdir(), "nova-intelligence-e2e.db")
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


def main():
    if not os.path.isfile(CORE):
        print(f"nova-core not found at {CORE}. Build it with: cargo build -p nova-core")
        return 2
    reset_db()

    print("=" * 60)
    print("NOVA PLAY — Intelligence Layer End-to-End Verification")
    print(f"DB: {DB_PATH}")
    print("=" * 60)

    # 1. Providers metadata: only local deterministic provider, no network.
    res = call_one("p1", "intelligence.providers", {})
    check(res["ok"], "intelligence.providers responds ok")
    providers = res["result"]["providers"]
    check(len(providers) == 1, f"exactly 1 provider registered: {len(providers)}")
    prov = providers[0]
    check(prov["id"] == "local-evidence", f"provider id: {prov['id']}")
    check(prov["kind"] == "local", "provider kind is local")
    check(prov["requires_network"] is False, "provider requires no network")
    check(prov["model"] is None, "provider uses no generative model")

    # 2. Catalogs.
    res = call_one("p2", "intelligence.failure_rules", {})
    rules = res["result"]["rules"]
    check(res["ok"] and len(rules) >= 10, f"failure rule catalog exposed: {len(rules)} rules")
    res = call_one("p3", "intelligence.shader_catalog", {})
    catalog = res["result"]["issues"]
    check(res["ok"] and len(catalog) >= 6, f"shader catalog exposed: {len(catalog)} issues")

    # 3. Failure classification from symptoms (with exit code).
    res = call_one(
        "f1",
        "intelligence.classify_failure",
        {
            "symptoms": ["Game launch failed: Easy Anti-Cheat initialization error"],
            "exit_code": 0,
        },
    )
    check(res["ok"], "intelligence.classify_failure responds ok")
    analysis1 = res["result"]
    check(analysis1["primary_category"] == "AntiCheatBlocked",
          f"primary category: {analysis1['primary_category']}")
    check(analysis1["confidence"] == "high", "anti-cheat classification confidence high")
    first = analysis1["classifications"][0]
    check(first["rule_id"] == "anticheat-named", f"rule: {first['rule_id']}")
    check(first["evidence"][0]["source"] == "symptom[0]",
          f"evidence source: {first['evidence'][0]['source']}")
    check(any("does not bypass" in n for n in analysis1["notes"]),
          "notes state anti-cheat is not bypassed")

    # 4. Failure classification from an inline compatibility report.
    report = {
        "id": "report-e2e-1",
        "game_name": "ShaderGame.exe",
        "game_path": "/games/ShaderGame.exe",
        "status": "Experimental",
        "verdict": "Potentially runnable under a compatibility runtime based on static analysis only. Execution was not tested.",
        "confidence": "low",
        "recommended_runtime": None,
        "recommended_graphics_backend": {
            "value": "DXVK",
            "reason": "DX11 detected; not verified by execution.",
            "confidence": "low",
        },
        "recommended_profile": "Balanced",
        "blockers": [],
        "warnings": ["Failed to compile shader: ps_5_0"],
        "evidence": ["Binary: PE32+ x86_64", "Engine: Unity (confidence: high)"],
        "execution_tested": False,
        "created_at": "2026-12-26T00:00:00Z",
    }
    res = call_one("f2", "intelligence.classify_failure", {"report": report})
    check(res["ok"], "classify_failure with inline report responds ok")
    analysis2 = res["result"]
    failure_shader_id = analysis2["id"]
    check(analysis2["primary_category"] == "ShaderCompilation",
          f"report classification primary: {analysis2['primary_category']}")
    check(any(m["category"] == "ShaderCompilation" for m in analysis2["classifications"]),
          "ShaderCompilation category present")
    check(analysis2["confidence"] == "high", "shader compile classification confidence high")

    res = call_one("f3", "intelligence.list_failures", {})
    stored_failures = res["result"]["classifications"]
    check(len(stored_failures) == 2, f"2 failure classifications persisted: {len(stored_failures)}")

    # 5. Shader diagnosis (symptom + context -> medium; context-only -> candidates).
    res = call_one(
        "s1",
        "intelligence.diagnose_shader",
        {
            "engine": "Unity",
            "graphics_api": "DirectX 11",
            "backend": "dxvk",
            "symptoms": ["Failed to compile shader: ps_5_0"],
        },
    )
    check(res["ok"], "intelligence.diagnose_shader responds ok")
    diagnosis = res["result"]
    shader_diag_id = diagnosis["id"]
    matches = diagnosis["matches"]
    check(len(matches) == 1, f"exactly 1 shader match: {len(matches)}")
    check(matches[0]["issue_id"] == "shader-compile-dx11", f"issue: {matches[0]['issue_id']}")
    check(matches[0]["confidence"] == "medium", "symptom + context gives medium confidence")
    check(any(c == "graphics_api=dx11" for c in matches[0]["context_matched"]),
          f"context matched: {matches[0]['context_matched']}")
    check(len(matches[0]["candidate_mitigations"]) >= 1, "candidate mitigations listed as unverified")

    res = call_one(
        "s2",
        "intelligence.diagnose_shader",
        {"engine": "Unity", "graphics_api": "DX11", "backend": "dxvk"},
    )
    check(res["ok"], "context-only shader diagnosis responds ok")
    diag_ctx = res["result"]
    check(len(diag_ctx["matches"]) == 0, "context-only diagnosis returns no matches")
    check("shader-compile-dx11" in diag_ctx["context_candidates"],
          "dx11 entry listed as context candidate")
    check(any("not findings" in n for n in diag_ctx["notes"]),
          "notes clarify context candidates are not findings")

    res = call_one("s3", "intelligence.list_shader_diagnoses", {})
    check(len(res["result"]["diagnoses"]) == 2, "2 shader diagnoses persisted")

    # 6. Store a measured AutoLab benchmark result (for explanation evidence).
    exp = call_one("a1", "autolab.create_experiment", {
        "name": "Intelligence E2E baseline",
        "game_id": "game-e2e",
        "hardware_snapshot_id": "hw-e2e",
    })["result"]
    exp_id = exp["id"]
    call_one("a2", "autolab.add_configuration", {
        "experiment_id": exp_id, "name": "Wine + DXVK", "graphics_backend": "dxvk",
    })
    call_one("a3", "autolab.start_experiment", {"experiment_id": exp_id})
    bench = call_one("a4", "autolab.add_result", {
        "experiment_id": exp_id,
        "graphics_backend": "dxvk",
        "fps_average": 46.5,
        "frame_time_avg_ms": 21.5,
        "completed": True,
        "source": "e2e-measured-import",
        "confidence": "low",
    })["result"]
    benchmark_id = bench["result_id"]
    check(bool(benchmark_id), f"stored benchmark result id: {benchmark_id[:8]}")

    # 7. Evidence-bound explanation using report + failure + shader + benchmark.
    res = call_one("e1", "intelligence.explain", {
        "report": report,
        "failure_id": failure_shader_id,
        "shader_diagnosis_id": shader_diag_id,
        "benchmark_result_id": benchmark_id,
        "constraints": ["static analysis only; no execution test"],
    })
    check(res["ok"], "intelligence.explain responds ok")
    explanation = res["result"]
    check(explanation["provider_id"] == "local-evidence", "explanation provider is local-evidence")
    check(explanation["provider_kind"] == "local", "explanation provider kind local")
    check(explanation["uses_network"] is False, "explanation uses no network")
    check("ShaderGame.exe" in explanation["subject"], f"subject: {explanation['subject']}")
    check("not an execution test" in explanation["summary"], "summary disclaims execution test")
    check(len(explanation["constraints"]) == 1, "request constraints echoed")

    supporting = explanation["supporting_evidence"]
    allowed = {e["id"] for e in supporting}
    sources = {e["source"] for e in supporting}
    for needed in ("compatibility_report", "failure_classification", "shader_catalog", "benchmark_result"):
        check(needed in sources, f"supporting evidence includes source '{needed}'")

    claims = explanation["claims"]
    check(len(claims) >= 4, f"explanation has claims: {len(claims)}")
    refs_ok = True
    for c in claims:
        refs = c.get("evidence_refs", [])
        if not refs or any(r not in allowed for r in refs):
            refs_ok = False
    check(refs_ok, "every claim cites at least one existing evidence id")
    check(claims[0]["text"].startswith("Blocker:") is False,
          "no blocker claims when report has no blockers")
    measured = [c for c in claims if c["text"].startswith("Measured:")]
    check(len(measured) == 1 and "46.50" in measured[0]["text"] and "21.50" in measured[0]["text"],
          "benchmark claim carries only measured values")
    check(all(x not in c["text"].lower() for c in claims for x in ("improvement", "delta", "faster")),
          "no speculative improvement/delta language in claims")

    res = call_one("e2", "intelligence.list_explanations", {})
    check(len(res["result"]["explanations"]) == 1, "explanation persisted and listed")

    # 8. Guards / honest errors.
    res = call_one("g1", "intelligence.explain", {})
    check(not res["ok"] and res["error"]["code"] == "INVALID_PARAMS",
          f"explain without evidence -> INVALID_PARAMS ({res.get('error', {}).get('code')})")
    res = call_one("g2", "intelligence.explain", {"report": report, "provider_id": "remote-gpt"})
    check(not res["ok"] and res["error"]["code"] == "UNKNOWN_PROVIDER",
          f"unknown provider -> UNKNOWN_PROVIDER ({res.get('error', {}).get('code')})")
    res = call_one("g3", "intelligence.explain", {"report": report, "benchmark_result_id": "nope"})
    check(not res["ok"] and res["error"]["code"] == "NOT_FOUND",
          f"unknown benchmark_result_id -> NOT_FOUND ({res.get('error', {}).get('code')})")
    res = call_one("g4", "intelligence.classify_failure", {})
    check(not res["ok"] and res["error"]["code"] == "INVALID_PARAMS",
          "classify_failure without input -> INVALID_PARAMS")
    res = call_one("g5", "intelligence.diagnose_shader", {})
    check(not res["ok"] and res["error"]["code"] == "INVALID_PARAMS",
          "diagnose_shader without input -> INVALID_PARAMS")

    print()
    if failures:
        print(f"FAILURES ({len(failures)}):")
        for f in failures:
            print(f"  - {f}")
        return 1
    print("ALL INTELLIGENCE CHECKS PASSED")
    return 0


if __name__ == "__main__":
    sys.exit(main())
