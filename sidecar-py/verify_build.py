import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
PROJECT_ROOT = ROOT.parent
TAURI_RES = PROJECT_ROOT / "src-tauri" / "resources"
SIDECAR_DIR = TAURI_RES / "sidecar"
ASSETS_DIR = TAURI_RES / "offline_assets"
RPC_PREFIX = "__PL_RPC__:"


def verify() -> None:
    exe_name = "paperloom-sidecar.exe" if sys.platform == "win32" else "paperloom-sidecar"
    exe = SIDECAR_DIR / exe_name
    assert exe.exists(), f"Missing frozen sidecar binary: {exe}"

    zips = list(ASSETS_DIR.glob("offline_assets_*.zip"))
    assert zips, f"Missing offline_assets_*.zip in {ASSETS_DIR}"
    zip_mb = zips[0].stat().st_size / (1024 * 1024)
    assert zip_mb > 100.0, f"Offline assets zip unexpectedly small: {zip_mb:.1f} MB"

    internal = SIDECAR_DIR / "_internal"
    assert internal.exists(), f"Missing _internal dir in {SIDECAR_DIR}"

    # Verify rapidocr models were bundled
    rapidocr_onnx = list(internal.rglob("*rapidocr*/*.onnx")) + list(
        (internal / "rapidocr_onnxruntime").rglob("*.onnx")
        if (internal / "rapidocr_onnxruntime").exists()
        else []
    )
    assert len(rapidocr_onnx) >= 2, (
        f"Expected >= 2 RapidOCR ONNX models bundled, found {len(rapidocr_onnx)}"
    )

    # Verify babeldoc rust extension bundled
    rust_il = list(internal.rglob("*_rust_il*"))
    assert rust_il, "Missing babeldoc._rust_il compiled extension in bundle"

    # Live smoke test: launch frozen exe with isolated temp data dir and invoke health_check RPC
    with tempfile.TemporaryDirectory(prefix="pl_verify_") as tmp:
        env = os.environ.copy()
        env["PAPERLOOM_DATA_DIR"] = tmp
        env["PAPERLOOM_OFFLINE_ASSETS_DIR"] = str(ASSETS_DIR)
        env["PYTHONUNBUFFERED"] = "1"
        env["PYTHONUTF8"] = "1"

        stderr_file = Path(tmp) / "verify_stderr.log"
        with open(stderr_file, "w", encoding="utf-8") as stderr_fh:
            proc = subprocess.Popen(
                [str(exe)],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=stderr_fh,
                env=env,
                text=True,
                encoding="utf-8",
            )
            try:
                assert proc.stdin is not None and proc.stdout is not None
                req = json.dumps({"id": "hc-1", "method": "health_check", "params": {}}) + "\n"
                proc.stdin.write(req)
                proc.stdin.flush()

                health_res = None
                for line in proc.stdout:
                    line = line.strip()
                    if not line:
                        continue
                    assert line.startswith(RPC_PREFIX), f"Unclean stdout leaked into RPC pipe: {line!r}"
                    msg = json.loads(line[len(RPC_PREFIX) :])
                    if msg.get("id") == "hc-1":
                        health_res = msg
                        break

                assert health_res is not None, "Did not receive health_check response from frozen sidecar"
                assert "error" not in health_res, f"health_check failed: {health_res}"
                res = health_res["result"]
                assert res.get("ready") is True, f"Sidecar not ready: {res}"
                assert res.get("doclayout_ready") is True, f"DocLayout not ready: {res}"
                assert res.get("rapidocr_ready") is True, f"RapidOCR not ready: {res}"

                # Send raw UTF-8 Chinese payload (like Rust serde_json does!) to verify zero GBK corruption
                utf8_req = (
                    json.dumps(
                        {"id": "utf8-1", "method": "cancel_task", "params": {"task_id": "测试中文路径_文献翻译开发"}},
                        ensure_ascii=False,
                    )
                    + "\n"
                )
                proc.stdin.write(utf8_req)
                proc.stdin.flush()
                utf8_res = None
                for line in proc.stdout:
                    line = line.strip()
                    if not line:
                        continue
                    assert line.startswith(RPC_PREFIX), f"Unclean stdout: {line!r}"
                    msg = json.loads(line[len(RPC_PREFIX) :])
                    if msg.get("id") == "utf8-1":
                        utf8_res = msg
                        break
                assert utf8_res is not None and utf8_res["result"]["task_id"] == "测试中文路径_文献翻译开发", (
                    f"UTF-8 Chinese round-trip corrupted: {utf8_res}"
                )

                # Send graceful shutdown
                proc.stdin.write(json.dumps({"id": "sd-1", "method": "shutdown", "params": {}}) + "\n")
                proc.stdin.flush()
                proc.wait(timeout=10)
                print("[verify_build] ALL CHECKS PASSED:")
                print(f"  - Exe: {exe}")
                print(f"  - Offline assets: {zips[0].name} ({zip_mb:.1f} MB)")
                print(f"  - RapidOCR ONNX models: {len(rapidocr_onnx)}")
                print(f"  - BabelDOC Rust ext: {[p.name for p in rust_il]}")
                print(f"  - Live health_check: {json.dumps(res, ensure_ascii=False)}")
            finally:
                if proc.poll() is None:
                    proc.kill()


if __name__ == "__main__":
    verify()
