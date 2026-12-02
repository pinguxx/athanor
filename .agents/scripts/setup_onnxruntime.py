#!/usr/bin/env python3
"""
Download and configure ONNX Runtime binary for Athanor's RAG test suite.
Sets ORT_DYLIB_PATH for fastembed / ort-load-dynamic in GitHub Actions CI.
"""

import os
import platform
import shutil
import sys
import urllib.request
import zipfile

VERSION = "1.18.1"
NUGET_URL = f"https://www.nuget.org/api/v2/package/Microsoft.ML.OnnxRuntime/{VERSION}"


def detect_rid_and_lib():
    plat = sys.platform
    arch = platform.machine().lower()
    is_arm = "arm" in arch or "aarch64" in arch

    if plat.startswith("linux"):
        return ("linux-arm64" if is_arm else "linux-x64"), "libonnxruntime.so"
    if plat == "darwin":
        return ("osx-arm64" if is_arm else "osx-x64"), "libonnxruntime.dylib"
    if plat in ("win32", "cygwin"):
        return ("win-arm64" if is_arm else "win-x64"), "onnxruntime.dll"
    return None, None


def setup_onnxruntime():
    repo_root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
    dest_dir = os.path.join(repo_root, ".onnxruntime")
    os.makedirs(dest_dir, exist_ok=True)

    rid, lib_name = detect_rid_and_lib()
    if not rid:
        print(f"[ERROR] Unsupported platform: {sys.platform}", file=sys.stderr)
        return 1

    native_dir = os.path.join(dest_dir, f"onnxruntime-{rid}-{VERSION}")
    target_lib = os.path.join(native_dir, lib_name)

    if not os.path.exists(target_lib):
        nupkg_path = os.path.join(dest_dir, f"Microsoft.ML.OnnxRuntime.{VERSION}.nupkg")
        if not os.path.exists(nupkg_path):
            print(f"[INFO] Downloading ONNX Runtime {VERSION} from NuGet ({NUGET_URL})...")
            urllib.request.urlretrieve(NUGET_URL, nupkg_path)

        os.makedirs(native_dir, exist_ok=True)
        prefix = f"runtimes/{rid}/native/"
        print(f"[INFO] Extracting {prefix} to {native_dir}...")
        with zipfile.ZipFile(nupkg_path, "r") as z:
            for member in z.namelist():
                if member.startswith(prefix) and not member.endswith("/"):
                    filename = os.path.basename(member)
                    out_path = os.path.join(native_dir, filename)
                    with z.open(member) as src, open(out_path, "wb") as dst:
                        shutil.copyfileobj(src, dst)

    if not os.path.exists(target_lib):
        print(f"[ERROR] Could not find {lib_name} in {native_dir}", file=sys.stderr)
        return 1

    lib_path = os.path.abspath(target_lib)
    lib_dir = os.path.dirname(lib_path)
    print(f"[SUCCESS] ONNX Runtime library located at: {lib_path}")

    # Copy native runtime libraries to target/debug and target/debug/deps
    for sub in ["", "deps"]:
        t_dir = os.path.join(repo_root, "target", "debug", sub)
        try:
            os.makedirs(t_dir, exist_ok=True)
            for fname in os.listdir(native_dir):
                if fname.endswith((".so", ".dylib", ".dll")):
                    shutil.copy2(os.path.join(native_dir, fname), os.path.join(t_dir, fname))
            print(f"[INFO] Copied ONNX Runtime libraries to {t_dir}")
        except Exception as e:
            print(f"[WARN] Could not copy to {t_dir}: {e}")

    # Export environment variables for GitHub Actions
    github_env = os.environ.get("GITHUB_ENV")
    if github_env:
        with open(github_env, "a", encoding="utf-8") as f:
            f.write(f"ORT_DYLIB_PATH={lib_path}\n")
            f.write("HF_ENDPOINT=https://huggingface.co\n")
            if sys.platform.startswith("linux"):
                f.write(f"LD_LIBRARY_PATH={lib_dir}:{os.environ.get('LD_LIBRARY_PATH', '')}\n")
            elif sys.platform == "darwin":
                f.write(f"DYLD_LIBRARY_PATH={lib_dir}:{os.environ.get('DYLD_LIBRARY_PATH', '')}\n")
        print(f"[ENV] Written ORT_DYLIB_PATH to GITHUB_ENV: {lib_path}")

    github_path = os.environ.get("GITHUB_PATH")
    if github_path:
        with open(github_path, "a", encoding="utf-8") as f:
            f.write(f"{lib_dir}\n")
        print(f"[PATH] Written {lib_dir} to GITHUB_PATH")

    return 0


if __name__ == "__main__":
    sys.exit(setup_onnxruntime())
