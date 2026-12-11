import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent
PROJECT_ROOT = ROOT.parent
TAURI_RES = PROJECT_ROOT / "src-tauri" / "resources"
OUT_SIDECAR_DIR = TAURI_RES / "sidecar"
OUT_ASSETS_DIR = TAURI_RES / "offline_assets"
LOCAL_ASSETS_DIR = ROOT / "offline_assets"
TOOLCHAIN_HOME = PROJECT_ROOT / ".toolchain" / "babeldoc_home"

IS_WIN = sys.platform == "win32"
VENV_BIN = ROOT / ".venv" / ("Scripts" if IS_WIN else "bin")
EXE_SUFFIX = ".exe" if IS_WIN else ""


def ensure_offline_assets() -> Path:
    LOCAL_ASSETS_DIR.mkdir(parents=True, exist_ok=True)
    zips = sorted(LOCAL_ASSETS_DIR.glob("offline_assets_*.zip"))
    if zips:
        print(f"[build_sidecar] Using existing offline assets: {zips[0].name}")
        return zips[0]

    print("[build_sidecar] Generating BabelDOC offline assets package...")
    TOOLCHAIN_HOME.mkdir(parents=True, exist_ok=True)
    env = os.environ.copy()
    env["USERPROFILE"] = str(TOOLCHAIN_HOME)
    env["HOME"] = str(TOOLCHAIN_HOME)
    babeldoc_exe = VENV_BIN / f"babeldoc{EXE_SUFFIX}"
    subprocess.run(
        [str(babeldoc_exe), "--generate-offline-assets", str(LOCAL_ASSETS_DIR)],
        env=env,
        check=True,
    )
    zips = sorted(LOCAL_ASSETS_DIR.glob("offline_assets_*.zip"))
    if not zips:
        raise RuntimeError("Failed to generate BabelDOC offline assets zip")
    return zips[0]


def build_pyinstaller_onedir() -> Path:
    pyinstaller_exe = VENV_BIN / f"pyinstaller{EXE_SUFFIX}"
    dist_dir = ROOT / "dist"
    build_dir = ROOT / "build"

    if dist_dir.exists():
        shutil.rmtree(dist_dir)
    if build_dir.exists():
        shutil.rmtree(build_dir)

    cmd = [
        str(pyinstaller_exe),
        "--noconfirm",
        "--clean",
        "--onedir",
        "--console",
        "--name",
        "paperloom-sidecar",
        "--distpath",
        str(dist_dir),
        "--workpath",
        str(build_dir),
        "--specpath",
        str(build_dir),
        "--collect-all",
        "babeldoc",
        "--collect-all",
        "rapidocr_onnxruntime",
        "--collect-all",
        "tiktoken",
        "--collect-all",
        "tiktoken_ext",
        "--collect-all",
        "onnxruntime",
        "--collect-all",
        "pymupdf",
        "--hidden-import",
        "tiktoken_ext.openai_public",
        "--hidden-import",
        "babeldoc._rust_il",
        "--hidden-import",
        "assets_helper",
        "--hidden-import",
        "fast_inplace",
        "--hidden-import",
        "ingest",
        "--hidden-import",
        "translator",
        str(ROOT / "main.py"),
    ]
    print(f"[build_sidecar] Running PyInstaller --onedir ({sys.platform})...")
    subprocess.run(cmd, cwd=str(ROOT), check=True)
    built = dist_dir / "paperloom-sidecar"
    if not (built / f"paperloom-sidecar{EXE_SUFFIX}").exists():
        raise RuntimeError(f"Expected binary not found at {built}")
    return built


def stage_for_tauri(built_dir: Path, assets_zip: Path) -> None:
    if OUT_SIDECAR_DIR.exists():
        shutil.rmtree(OUT_SIDECAR_DIR)
    if OUT_ASSETS_DIR.exists():
        shutil.rmtree(OUT_ASSETS_DIR)

    OUT_ASSETS_DIR.mkdir(parents=True, exist_ok=True)
    print(f"[build_sidecar] Copying frozen sidecar -> {OUT_SIDECAR_DIR}")
    shutil.copytree(built_dir, OUT_SIDECAR_DIR)

    dest_zip = OUT_ASSETS_DIR / assets_zip.name
    print(f"[build_sidecar] Copying offline assets -> {dest_zip}")
    shutil.copy2(assets_zip, dest_zip)


def main() -> None:
    assets_zip = ensure_offline_assets()
    built_dir = build_pyinstaller_onedir()
    stage_for_tauri(built_dir, assets_zip)
    print("[build_sidecar] Done! Now run verify_build.py to validate.")


if __name__ == "__main__":
    main()
