import os
import sys
import threading
from pathlib import Path

_INIT_LOCK = threading.Lock()
_ASSETS_RESTORED = False
_DOCLAYOUT_MODEL = None
_RAPIDOCR_ENGINE = None


def configure_babeldoc_home() -> Path:
    """Ensure BabelDOC cache lives inside PaperLoomData or project toolchain dir."""
    data_dir = os.environ.get("PAPERLOOM_DATA_DIR")
    if data_dir:
        home = Path(data_dir) / "babeldoc_home"
    else:
        home = Path(os.environ.get("USERPROFILE") or Path.home())
    home.mkdir(parents=True, exist_ok=True)
    os.environ["USERPROFILE"] = str(home)
    os.environ["HOME"] = str(home)
    cache_dir = home / ".cache" / "babeldoc"
    tiktoken_dir = cache_dir / "tiktoken"
    tiktoken_dir.mkdir(parents=True, exist_ok=True)
    os.environ["TIKTOKEN_CACHE_DIR"] = str(tiktoken_dir)
    return cache_dir


def find_offline_assets_zip() -> Path | None:
    candidates: list[Path] = []
    env_dir = os.environ.get("PAPERLOOM_OFFLINE_ASSETS_DIR")
    if env_dir:
        candidates.append(Path(env_dir))

    # Relative to frozen executable or source script
    if getattr(sys, "frozen", False):
        exe_dir = Path(sys.executable).resolve().parent
        candidates.append(exe_dir.parent / "offline_assets")
        candidates.append(exe_dir / "offline_assets")
    else:
        here = Path(__file__).resolve().parent
        candidates.append(here / "offline_assets")
        candidates.append(here.parent / "src-tauri" / "resources" / "offline_assets")

    for d in candidates:
        if d.is_dir():
            zips = sorted(d.glob("offline_assets_*.zip"))
            if zips:
                return zips[0]
    return None


def ensure_offline_assets_ready() -> dict:
    """Restore bundled BabelDOC offline assets once into local cache and verify models."""
    global _ASSETS_RESTORED
    cache_dir = configure_babeldoc_home()

    with _INIT_LOCK:
        # Patch babeldoc.const paths in case babeldoc was imported before env changes
        import babeldoc.const as bconst

        bconst.CACHE_FOLDER = cache_dir
        bconst.TIKTOKEN_CACHE_FOLDER = cache_dir / "tiktoken"
        bconst.TIKTOKEN_CACHE_FOLDER.mkdir(parents=True, exist_ok=True)
        os.environ["TIKTOKEN_CACHE_DIR"] = str(bconst.TIKTOKEN_CACHE_FOLDER)

        import babeldoc.assets.assets as bassets

        zip_path = find_offline_assets_zip()
        if not _ASSETS_RESTORED:
            if zip_path is not None and zip_path.exists():
                bassets.restore_offline_assets_package(zip_path)
            _ASSETS_RESTORED = True

        onnx_path = bassets.get_cache_file_path(
            "doclayout_yolo_docstructbench_imgsz1024.onnx", "models"
        )
        doclayout_ready = onnx_path.exists()

        rapidocr_ready = False
        try:
            import rapidocr_onnxruntime  # noqa: F401

            rapidocr_ready = True
        except Exception:
            rapidocr_ready = False

        return {
            "ready": bool(doclayout_ready),
            "doclayout_ready": bool(doclayout_ready),
            "doclayout_model_path": str(onnx_path),
            "rapidocr_ready": rapidocr_ready,
            "cache_dir": str(cache_dir),
            "offline_assets_zip": str(zip_path) if zip_path else None,
        }


def get_doclayout_model():
    global _DOCLAYOUT_MODEL
    if _DOCLAYOUT_MODEL is not None:
        return _DOCLAYOUT_MODEL
    ensure_offline_assets_ready()
    with _INIT_LOCK:
        if _DOCLAYOUT_MODEL is None:
            from babeldoc.docvision.doclayout import DocLayoutModel

            _DOCLAYOUT_MODEL = DocLayoutModel.load_onnx()
    return _DOCLAYOUT_MODEL


def get_rapidocr_engine():
    global _RAPIDOCR_ENGINE
    if _RAPIDOCR_ENGINE is not None:
        return _RAPIDOCR_ENGINE
    with _INIT_LOCK:
        if _RAPIDOCR_ENGINE is None:
            from rapidocr_onnxruntime import RapidOCR

            _RAPIDOCR_ENGINE = RapidOCR()
    return _RAPIDOCR_ENGINE
