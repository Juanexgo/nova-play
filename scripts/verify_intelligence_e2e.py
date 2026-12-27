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
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CORE = os.environ.get(
    "NOVA_CORE_PATH", os.path.join(REPO_ROOT, "target", "debug", "nova-core")
)
DB_PATH = os.environ.get(
    "NOVA_E2E_DB", os.path.join(tempfile.gettempdir(), "nova-intelligence-e2e.db")
)
# Drop any NOVA_LLM_* inherited from the caller so the metadata checks are
# deterministic; LLM checks pass their own environment explicitly.
ENV = {
    **{k: v for k, v in os.environ.items() if not k.startswith("NOVA_LLM_")},
    "NOVA_DB_PATH": DB_PATH,
}

failures = []


def check(cond, msg):
    if cond:
        print(f"  [OK] {msg}")
    else:
        print(f"  [FAIL] {msg}")
        failures.append(msg)


def call(reqs, extra_env=None):
    env = {**ENV, **(extra_env or {})}
    p = subprocess.Popen(
        [CORE],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        env=env,
    )
    inp = "".join(json.dumps(r) + "\n" for r in reqs)
    out, err = p.communicate(inp, timeout=30)
    lines = [line for line in out.strip().split("\n") if line.strip()]
    return [json.loads(line) for line in lines], err


def call_one(req_id, method, params, extra_env=None):
    res, err = call(
        [{"id": req_id, "version": "1.0", "method": method, "params": params}],
        extra_env=extra_env,
    )
    if not res:
        raise RuntimeError(f"{method}: no response (stderr: {err})")
    return res[0]


def reset_db():
    for suffix in ("", "-wal", "-shm"):
        try:
            os.remove(DB_PATH + suffix)
        except FileNotFoundError:
            pass


class MockLlm:
    """Loopback HTTP server emulating Ollama and OpenAI-compatible chat APIs."""

    def __init__(self):
        self.mode = "valid"
        self.requests = []
        outer = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *args):
                pass

            def do_POST(self):
                length = int(self.headers.get("Content-Length", "0"))
                raw = self.rfile.read(length).decode("utf-8")
                outer.requests.append({
                    "path": self.path,
                    "headers": {k.lower(): v for k, v in self.headers.items()},
                    "body": raw,
                })
                ids = []
                try:
                    req = json.loads(raw)
                    user_content = json.loads(req["messages"][1]["content"])
                    ids = [e["id"] for e in user_content.get("evidence", [])]
                except Exception:
                    pass
                if outer.mode == "valid":
                    content = json.dumps({
                        "summary": "Mock local LLM summary from supplied evidence only. This is an evidence-bound explanation, not an execution test.",
                        "claims": [{
                            "text": "Supplied evidence item was recorded.",
                            "evidence_refs": ids[:1],
                            "confidence": "low",
                        }],
                        "limitations": ["Mock model output for E2E verification."],
                    })
                elif outer.mode == "unknown_ref":
                    content = json.dumps({
                        "summary": "Invented summary.",
                        "claims": [{"text": "Invented claim.", "evidence_refs": ["not-a-real-evidence-id"], "confidence": "high"}],
                    })
                else:
                    content = "this is not JSON"
                if self.path.endswith("/chat/completions"):
                    payload = {"choices": [{"message": {"role": "assistant", "content": content}}]}
                else:
                    payload = {"model": "e2e-local-model", "message": {"role": "assistant", "content": content}, "done": True}
                body = json.dumps(payload).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.port = self.server.server_address[1]
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()


def main():
    if not os.path.isfile(CORE):
        print(f"nova-core not found at {CORE}. Build it with: cargo build -p nova-core")
        return 2
    reset_db()

    print("=" * 60)
    print("NOVA PLAY — Intelligence Layer End-to-End Verification")
    print(f"DB: {DB_PATH}")
    print("=" * 60)

    # 1. Providers metadata: deterministic local + optional local LLM (disabled by default).
    res = call_one("p1", "intelligence.providers", {})
    check(res["ok"], "intelligence.providers responds ok")
    providers = res["result"]["providers"]
    check(len(providers) == 2, f"exactly 2 local providers registered: {len(providers)}")
    by_id = {p["id"]: p for p in providers}
    prov = by_id.get("local-evidence", {})
    check(prov.get("id") == "local-evidence", f"provider id: {prov.get('id')}")
    check(prov.get("kind") == "local", "provider kind is local")
    check(prov.get("requires_network") is False, "provider requires no network")
    check(prov.get("model") is None, "deterministic provider uses no generative model")
    check(prov.get("available") is True, "deterministic provider is available")
    llm = by_id.get("local-llm", {})
    check(llm.get("kind") == "local", "local-llm kind is local")
    check(llm.get("requires_network") is False, "local-llm requires no remote network")
    check(llm.get("available") is False, "local-llm is disabled without NOVA_LLM_MODEL")
    res = call_one("p1b", "intelligence.explain", {
        "provider_id": "local-llm",
        "extra_evidence": [{"id": "x", "source": "t", "kind": "fact", "text": "fact"}],
    })
    check(not res["ok"] and res["error"]["code"] == "PROVIDER_UNAVAILABLE",
          f"disabled local-llm -> PROVIDER_UNAVAILABLE ({res.get('error', {}).get('code')})")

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

    # 9. Optional local LLM provider (loopback mock server, no remote network).
    print()
    print("  -- Optional local LLM provider (loopback only)")
    llm = MockLlm()
    llm_env = {
        "NOVA_LLM_MODEL": "e2e-local-model",
        "NOVA_LLM_API": "ollama",
        "NOVA_LLM_BASE_URL": f"http://127.0.0.1:{llm.port}",
    }
    extra = [
        {"id": "llm-fact", "source": "e2e", "kind": "fact", "text": "Binary: PE32+ x86_64"},
        {"id": "llm-warn", "source": "e2e", "kind": "warning", "text": "No execution test performed."},
    ]
    try:
        res = call_one("l1", "intelligence.providers", {}, extra_env=llm_env)
        p2 = {p["id"]: p for p in res["result"]["providers"]}
        check(p2["local-llm"]["available"] is True,
              "local-llm becomes available when NOVA_LLM_MODEL is set")
        check(p2["local-llm"]["model"] == "e2e-local-model",
              "local-llm reports configured model")
        check(p2["local-llm"]["kind"] == "local" and p2["local-llm"]["requires_network"] is False,
              "local-llm is local and loopback-only")

        res = call_one("l2", "intelligence.explain",
                       {"provider_id": "local-llm", "extra_evidence": extra}, extra_env=llm_env)
        check(res["ok"], f"local-llm explain ok ({res.get('error')})")
        llm_expl = res["result"]
        check(llm_expl["provider_id"] == "local-llm", "explanation provider is local-llm")
        check(llm_expl["provider_kind"] == "local", "local-llm provider kind local")
        check(llm_expl["uses_network"] is False,
              "local-llm output keeps uses_network=false (loopback only)")
        check(len(llm_expl["claims"]) == 1
              and llm_expl["claims"][0]["evidence_refs"] == ["llm-fact"],
              "LLM claim cites supplied evidence id")
        check(any("loopback" in l.lower() for l in llm_expl["limitations"]),
              "LLM limitations disclose loopback local model")
        check(any("can be wrong" in l.lower() for l in llm_expl["limitations"]),
              "LLM limitations disclose model fallibility")
        check(len(llm.requests) == 1, "local LLM server received exactly one request")
        req0 = llm.requests[0]
        check(req0["path"] == "/api/chat", f"Ollama path: {req0['path']}")
        check("authorization" not in req0["headers"], "no API key header sent in Ollama mode")
        sent_body = json.loads(req0["body"])
        check(sent_body.get("model") == "e2e-local-model" and sent_body.get("stream") is False,
              "request targets configured model, non-streaming")
        user_payload = json.loads(sent_body["messages"][1]["content"])
        check([e["id"] for e in user_payload["evidence"]] == ["llm-fact", "llm-warn"],
              "only supplied evidence sent to local LLM")
        check("evidence-bound" in sent_body["messages"][0]["content"].lower(),
              "system prompt enforces evidence-bound JSON")
        check("untrusted data" in sent_body["messages"][0]["content"].lower(),
              "evidence is framed as untrusted data in system prompt")

        llm.mode = "unknown_ref"
        res = call_one("l3", "intelligence.explain",
                       {"provider_id": "local-llm", "extra_evidence": extra}, extra_env=llm_env)
        check(not res["ok"] and res["error"]["code"] == "POLICY_VIOLATION",
              f"LLM output citing unknown evidence -> POLICY_VIOLATION ({res.get('error', {}).get('code')})")
        llm.mode = "garbage"
        res = call_one("l4", "intelligence.explain",
                       {"provider_id": "local-llm", "extra_evidence": extra}, extra_env=llm_env)
        check(not res["ok"] and res["error"]["code"] == "POLICY_VIOLATION",
              f"LLM garbage output -> POLICY_VIOLATION ({res.get('error', {}).get('code')})")
        res = call_one("l5", "intelligence.list_explanations", {})
        check(len(res["result"]["explanations"]) == 2,
              "only valid explanations persisted (deterministic + local-llm)")

        llm.mode = "valid"
        openai_env = {
            **llm_env,
            "NOVA_LLM_API": "openai",
            "NOVA_LLM_API_KEY": "e2e-local-key",
            "NOVA_LLM_BASE_URL": f"http://127.0.0.1:{llm.port}/v1",
        }
        res = call_one("l6", "intelligence.explain",
                       {"provider_id": "local-llm", "extra_evidence": extra}, extra_env=openai_env)
        check(res["ok"], f"OpenAI-compatible local LLM explain ok ({res.get('error')})")
        req = llm.requests[-1]
        check(req["path"] == "/v1/chat/completions", f"OpenAI-compatible path: {req['path']}")
        check(req["headers"].get("authorization") == "Bearer e2e-local-key",
              "optional local API key header sent")

        remote_env = {**llm_env, "NOVA_LLM_BASE_URL": "http://example.com:11434"}
        res = call_one("l7", "intelligence.providers", {}, extra_env=remote_env)
        p3 = {p["id"]: p for p in res["result"]["providers"]}
        check(p3["local-llm"]["available"] is False, "non-loopback LLM endpoint is refused")
        desc = p3["local-llm"]["description"].lower()
        check("not loopback" in desc or "invalid" in desc,
              f"refusal reason surfaced: {p3['local-llm']['description']}")
        res = call_one("l8", "intelligence.explain",
                       {"provider_id": "local-llm", "extra_evidence": extra}, extra_env=remote_env)
        check(not res["ok"] and res["error"]["code"] == "PROVIDER_UNAVAILABLE",
              f"non-loopback endpoint -> PROVIDER_UNAVAILABLE ({res.get('error', {}).get('code')})")
    finally:
        llm.close()

    res = call_one("l9", "intelligence.explain",
                   {"provider_id": "local-llm", "extra_evidence": [
                       {"id": "x", "source": "e2e", "kind": "fact", "text": "fact"}
                   ]}, extra_env=llm_env)
    check(not res["ok"] and res["error"]["code"] == "PROVIDER_UNAVAILABLE",
          f"closed loopback server -> PROVIDER_UNAVAILABLE ({res.get('error', {}).get('code')})")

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
