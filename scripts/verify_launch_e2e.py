#!/usr/bin/env python3
"""E2E determinista para launch controlado + análisis de frame-time logs (Fase 8).

No requiere Wine/CrossOver/GPTK: usa un runtime mock (script ejecutable) y
un CSV de frame-times sintético-pero-realista generado por el propio test
(datos medidos simulados como archivo, no inventados por el producto).
"""
from __future__ import annotations
import json, os, socket, subprocess, tempfile, time, uuid, stat
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CORE = ROOT / "target" / "debug" / "nova-core"
if not CORE.exists():
    raise SystemExit(f"missing {CORE}; build with: cargo build -p nova-core")


def rpc(proc, method, params, req_id=1):
    req = {"id": str(req_id), "version": "1.0", "method": method, "params": params}
    proc.stdin.write((json.dumps(req) + "\n").encode())
    proc.stdin.flush()
    line = proc.stdout.readline()
    if not line:
        raise RuntimeError(f"no response for {method}")
    return json.loads(line)


def ok(name, resp):
    if not resp.get("ok"):
        raise SystemExit(f"FAIL {name}: {resp}")
    print(f"OK  {name}")
    return resp["result"]


def expect_err(name, resp, code):
    if resp.get("ok") or resp.get("error", {}).get("code") != code:
        raise SystemExit(f"FAIL {name}: expected {code}, got {resp}")
    print(f"OK  {name}")


def main():
    tmp = Path(tempfile.mkdtemp(prefix="nova-launch-e2e-"))
    db = tmp / "nova.db"
    env = os.environ.copy()
    env["NOVA_DB_PATH"] = str(db)
    proc = subprocess.Popen([str(CORE)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
    try:
        # Prepare fake game and mock runtime.
        game = tmp / "Game.exe"
        game.write_bytes(b"MZ")
        runtime = tmp / "mock-runtime.sh"
        runtime.write_text("#!/bin/sh\necho \"game=$1 arg=$2\"\necho \"prefix=$WINEPREFIX\"\necho \"warn\" >&2\nexit 0\n")
        runtime.chmod(runtime.stat().st_mode | stat.S_IXUSR)

        ok("core.getInfo", rpc(proc, "core.getInfo", {}, 1))
        scan = ok("games.scanFolder", rpc(proc, "games.scanFolder", {"path": str(tmp)}, 2))
        games = scan.get("games", [])
        assert games, scan
        game_id = games[0]["id"]

        # Launch with mock runtime.
        start = ok("launch.start", rpc(proc, "launch.start", {
            "game_id": game_id,
            "runtime_executable": str(runtime),
            "runtime_kind": "wine",
            "extra_args": ["-windowed"],
            "timeout_secs": 30,
        }, 3))
        launch = start["launch"]
        launch_id = launch["id"]
        assert launch["status"] == "running"
        assert launch["pid"] > 0
        assert launch["prefix_dir"].endswith(game_id)

        # Poll until finished.
        final = None
        for _ in range(60):
            st = ok("launch.status", rpc(proc, "launch.status", {"id": launch_id}, 4))
            if st["launch"]["status"] != "running":
                final = st["launch"]
                break
            time.sleep(0.1)
        assert final, "launch did not finish"
        assert final["status"] == "exited"
        assert final["exit_code"] == 0
        assert "game=" in (final.get("stdout_tail") or "")
        assert "-windowed" in (final.get("stdout_tail") or "")
        assert "prefix=" in (final.get("stdout_tail") or "")
        assert "warn" in (final.get("stderr_tail") or "")
        assert final.get("duration_ms") is not None

        listing = ok("launch.list", rpc(proc, "launch.list", {"game_id": game_id}, 5))
        assert listing["count"] == 1

        # Bad inputs.
        expect_err("launch.start missing game", rpc(proc, "launch.start", {"runtime_executable": str(runtime)}, 6), "INVALID_PARAMS")
        expect_err("launch.start relative runtime", rpc(proc, "launch.start", {"game_id": game_id, "runtime_executable": "wine"}, 7), "INVALID_PARAMS")
        expect_err("launch.status missing", rpc(proc, "launch.status", {"id": "nope"}, 8), "NOT_FOUND")

        # Frame-time log analysis (real CSV parsing, deterministic stats).
        rows = ["frame_time_ms,timestamp_ms"]
        t = 0.0
        for i in range(120):
            ft = 40.0 if i % 40 == 0 else 10.0
            rows.append(f"{ft},{t}")
            t += ft
        csv = "\n".join(rows) + "\n"
        analysis = ok("benchmark.analyze_frame_log", rpc(proc, "benchmark.analyze_frame_log", {
            "content": csv,
            "source_name": "capture.csv",
            "format": "auto"
        }, 9))
        a = analysis["analysis"]
        assert a["format"] == "nova_csv"
        assert a["frame_count"] == 120
        assert a["stutters_detected"] == 3
        assert a["fps_average"] > 0
        assert "NOVA did not capture" in a["methodology"]
        suggested = analysis["suggested_result"]
        assert suggested["completed"] is True
        assert suggested["source"] == "frame_log:nova_csv"

        expect_err("benchmark.analyze_frame_log bad format", rpc(proc, "benchmark.analyze_frame_log", {"content": csv, "format": "nope"}, 10), "INVALID_PARAMS")
        expect_err("benchmark.analyze_frame_log malformed", rpc(proc, "benchmark.analyze_frame_log", {"content": "frame_time_ms\n10\n"}, 11), "INVALID_FORMAT")

        # LLM status/model selection (no Ollama required)
        st = ok("intelligence.llm_status", rpc(proc, "intelligence.llm_status", {}, 12))
        assert st["api"] in ("ollama", "openai")
        setm = ok("intelligence.set_llm_model", rpc(proc, "intelligence.set_llm_model", {"model": "qwen3:4b-instruct-2507-q4_K_M"}, 13))
        assert setm["stored_model"] == "qwen3:4b-instruct-2507-q4_K_M"
        cleared = ok("intelligence.set_llm_model clear", rpc(proc, "intelligence.set_llm_model", {"model": None}, 14))
        assert cleared["stored_model"] is None

        print("ALL OK")
    finally:
        try:
            proc.terminate()
            proc.wait(timeout=2)
        except Exception:
            try: proc.kill()
            except Exception: pass

if __name__ == "__main__":
    main()
