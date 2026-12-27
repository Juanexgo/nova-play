#!/usr/bin/env python3
"""
NOVA PLAY — AutoLab + Performance Autopilot end-to-end verification.

Runs against an isolated temporary SQLite database (NOVA_E2E_DB overrides path)
so it never touches the user's real app database. Every nova-core invocation is
a separate process, exactly like the SwiftUI app's IPC usage.

Usage:
    python3 scripts/verify_autolab_e2e.py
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
    "NOVA_E2E_DB", os.path.join(tempfile.gettempdir(), "nova-autolab-e2e.db")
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
    print("NOVA PLAY — AutoLab + Adaptive End-to-End Verification")
    print(f"DB: {DB_PATH}")
    print("=" * 60)

    # 1. Create experiment
    res, _ = call([{
        "id": "e1", "version": "1.0", "method": "autolab.create_experiment", "params": {
            "name": "DX11 vs DXVK comparison",
            "description": "Compare Wine+DXVK vs Wine+D3DMetal for Unity game",
            "experiment_type": "ABTest",
            "game_id": "game-uuid-123",
            "hardware_snapshot_id": "hw-uuid-456",
            "notes": "Static analysis only, no game execution",
        },
    }])
    check(res[0]["ok"], "autolab.create_experiment responds ok")
    exp = res[0]["result"]
    exp_id = exp["id"]
    check(bool(exp_id), f"Experiment has id: {exp_id[:8]}")
    check(exp["status"] == "Draft", "Experiment status: Draft")

    # 2. Add configurations
    for cfg in [
        {"experiment_id": exp_id, "name": "Wine + DXVK", "graphics_backend": "dxvk", "quality_preset": "Balanced"},
        {"experiment_id": exp_id, "name": "Wine + D3DMetal", "graphics_backend": "d3dmetal", "quality_preset": "Balanced"},
    ]:
        res, _ = call([{"id": "e2", "version": "1.0", "method": "autolab.add_configuration", "params": cfg}])
        check(res[0]["ok"], f"autolab.add_configuration: {cfg['name']}")

    # 3. Start experiment
    res, _ = call([{"id": "e3", "version": "1.0", "method": "autolab.start_experiment", "params": {"experiment_id": exp_id}}])
    check(res[0]["ok"], "autolab.start_experiment responds ok")
    check(res[0].get("result", {}).get("status") == "running", "Experiment started")

    # 4. Add benchmark results (measured snapshots)
    def make_result(backend, fps_values):
        return {
            "experiment_id": exp_id,
            "game_id": "game-uuid-123",
            "hardware_snapshot_id": "hw-uuid-456",
            "runtime_id": "wine-uuid",
            "graphics_backend": backend,
            "configuration": {"quality": "Balanced", "resolution_scale": 1.0},
            "duration_seconds": 300,
            "snapshots": [
                {"id": f"s{i}", "captured_at": "2026-12-26T00:00:00Z", "fps_average": fps,
                 "frame_time_avg_ms": 1000.0 / fps, "cpu_utilization_percent": 55.0,
                 "memory_used_bytes": 6 * 1024 * 1024 * 1024}
                for i, fps in enumerate(fps_values)
            ],
            "measurement_methodology": "frame_time_capture",
            "source": "e2e-test",
            "confidence": "low",
        }

    res, _ = call([{"id": "e4", "version": "1.0", "method": "autolab.add_result",
                    "params": make_result("dxvk", [45.0, 48.0])}])
    check(res[0]["ok"], "autolab.add_result (config A) responds ok")
    res, _ = call([{"id": "e5", "version": "1.0", "method": "autolab.add_result",
                    "params": make_result("d3dmetal", [52.0, 55.0])}])
    check(res[0]["ok"], "autolab.add_result (config B) responds ok")

    # 5. Complete experiment
    res, _ = call([{"id": "e6", "version": "1.0", "method": "autolab.complete_experiment", "params": {"experiment_id": exp_id}}])
    check(res[0]["ok"], "autolab.complete_experiment responds ok")
    check(res[0].get("result", {}).get("status") == "completed", "Experiment completed")

    # 6. List experiments
    res, _ = call([{"id": "e7", "version": "1.0", "method": "autolab.list_experiments", "params": {}}])
    exps = res[0]["result"]["experiments"]
    check(len(exps) == 1, f"1 experiment listed: {len(exps)}")

    # 7. Get experiment
    res, _ = call([{"id": "e8", "version": "1.0", "method": "autolab.get_experiment", "params": {"id": exp_id}}])
    check(res[0]["ok"], "autolab.get_experiment responds ok")
    fetched = res[0]["result"]
    check(fetched["status"] == "Completed", "Experiment status: Completed")
    check(len(fetched["configurations"]) == 2, "2 configurations")
    check(len(fetched["results"]) == 2, "2 results")
    stored_configs = fetched["configurations"]
    stored_results = fetched["results"]

    # 8. A/B comparison using stored results
    res, _ = call([{"id": "e9", "version": "1.0", "method": "autolab.compare_ab", "params": {
        "experiment_id": exp_id,
        "config_a_id": stored_configs[0]["id"],
        "config_b_id": stored_configs[1]["id"],
        "result_a": stored_results[0],
        "result_b": stored_results[1],
    }}])
    check(res[0]["ok"], "autolab.compare_ab responds ok")
    comp = res[0]["result"]
    check(comp["winner"] == "B", "A/B winner is B (D3DMetal faster)")
    check(comp["fps_delta_percent"] is not None and comp["fps_delta_percent"] > 0,
          f"FPS delta positive: {comp['fps_delta_percent']:.1f}%")
    check(comp["frame_time_delta_percent"] is not None and comp["frame_time_delta_percent"] < 0,
          f"Frame time delta negative: {comp['frame_time_delta_percent']:.1f}%")
    print(f"  A/B: Winner={comp['winner']}, FPS delta={comp['fps_delta_percent']:.1f}%, "
          f"Frame time delta={comp['frame_time_delta_percent']:.1f}%")

    # 9. Adaptive: analyze and propose using a stored baseline result
    report = {
        "id": "report1", "game_name": "Game.exe", "game_path": "/g/Game.exe",
        "status": "Experimental", "confidence": "low",
        "verdict": "Potentially runnable",
        "recommended_runtime": {"value": "Wine", "reason": "test", "confidence": "low"},
        "recommended_graphics_backend": {"value": "DXVK", "reason": "test", "confidence": "low"},
        "recommended_profile": "Balanced",
        "blockers": [],
        "warnings": ["Host has less than 8GB memory; expect severe limitations for modern games."],
        "evidence": ["Binary: PE32+ x86_64", "Engine: Unity (confidence: high)"],
        "execution_tested": False,
        "created_at": "2026-12-26T00:00:00Z",
    }
    baseline = stored_results[0]  # measured result stored in benchmark_results
    baseline_fps = baseline["fps_average"]
    res, _ = call([{"id": "e10", "version": "1.0", "method": "adaptive.analyze_and_propose", "params": {
        "report": report, "baseline": baseline,
    }}])
    check(res[0]["ok"], "adaptive.analyze_and_propose responds ok")
    proposals = res[0]["result"]["proposals"]
    check(len(proposals) >= 1, f"at least 1 proposal generated: {len(proposals)}")
    cats = [p["category"] for p in proposals]
    check("MemoryManagement" in cats, "Memory management proposal present")
    for p in proposals:
        print(f"    - {p['title']} [{p['confidence']}, risk={p['risk_level']}, applicable={p['applicable']}]")

    # 10. Apply the first applicable proposal with the stored baseline
    applicable = [p for p in proposals if p["applicable"]]
    if applicable:
        prop = applicable[0]
        res, _ = call([{"id": "e11", "version": "1.0", "method": "adaptive.apply_proposal", "params": {
            "proposal": prop,
            "baseline_result_id": baseline["id"],
        }}])
        check(res[0]["ok"], "adaptive.apply_proposal responds ok")
        record = res[0]["result"]
        check(record["status"] == "Applied", "Proposal applied")
        print(f"  Applied proposal: {prop['title']}")

        # 11. Validate against the stored baseline: +20% TARGET
        target_fps = baseline_fps * 1.20
        res, _ = call([{"id": "e12", "version": "1.0", "method": "adaptive.validate_optimization", "params": {
            "record_id": record["id"],
            "result": {"id": "post-change", "fps_average": target_fps,
                       "frame_time_avg_ms": 1000.0 / target_fps, "completed": True, "snapshots": []},
        }}])
        check(res[0]["ok"], "adaptive.validate_optimization responds ok")
        check(res[0].get("result", {}).get("status") == "validated", "Optimization validated")
        validated = res[0]["result"]
        check(validated.get("baseline_available") is True, "Stored baseline found for validation")
        delta = validated.get("improvement_delta_percent")
        check(delta is not None and abs(delta - 20.0) < 1e-6,
              f"Real FPS delta vs stored baseline: {delta} (expected 20.0)")

        # 12. Get records
        res, _ = call([{"id": "e13", "version": "1.0", "method": "adaptive.get_records", "params": {}}])
        records = res[0]["result"]["records"]
        check(len(records) == 1, f"1 optimization record stored: {len(records)}")

        # 13. Revert optimization
        res, _ = call([{"id": "e14", "version": "1.0", "method": "adaptive.revert_optimization", "params": {
            "record_id": records[0]["id"],
        }}])
        check(res[0]["ok"], "adaptive.revert_optimization responds ok")
        check(res[0].get("result", {}).get("status") == "reverted", "Optimization reverted")

        # 14. Pending proposals
        res, _ = call([{"id": "e15", "version": "1.0", "method": "adaptive.pending_proposals", "params": {}}])
        pending = res[0]["result"]["proposals"]
        check(len(pending) == len(proposals) - 1,
              f"pending proposals: {len(pending)} (applied 1 of {len(proposals)})")
    else:
        check(False, "at least one applicable proposal expected")

    print()
    if failures:
        print(f"FAILURES ({len(failures)}):")
        for f in failures:
            print(f"  - {f}")
        return 1
    print("ALL AUTOLAB + ADAPTIVE CHECKS PASSED")
    return 0


if __name__ == "__main__":
    sys.exit(main())
