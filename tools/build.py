"""Build a Windows x64 distribution from an explicit list of inputs."""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
from http.client import IncompleteRead
import urllib.request
from zipfile import ZipFile

from demo import demo

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "target"
XR = "https://github.com/KhronosGroup/OpenXR-SDK-Source/releases/download/release-1.1.65/openxr_loader_windows-1.1.65.zip"
XR_SHA = "859d7de35b7a968112db770b09ed8bddeed3cb16fd8ae070643a857676bea6fd"


def run(*args, **kwargs):
    subprocess.run(args, check=True, **kwargs)


def sha(file):
    return hashlib.sha256(file.read_bytes()).hexdigest()


def loader(out):
    archive = TARGET / "xr.zip"
    if not archive.is_file() or sha(archive) != XR_SHA:
        print("Downloading the Khronos OpenXR loader", flush=True)
        for attempt in range(4):
            try:
                with urllib.request.urlopen(XR, timeout=45) as response:
                    data = response.read()
                break
            except (OSError, IncompleteRead) as exc:
                if attempt == 3:
                    raise
                print(f"Download failed ({exc}). Retrying...", flush=True)
                time.sleep(2 ** attempt)
        if hashlib.sha256(data).hexdigest() != XR_SHA:
            sys.exit("The OpenXR archive did not match its pinned SHA-256.")
        archive.write_bytes(data)
    with ZipFile(archive) as files:
        (out/"openxr_loader.dll").write_bytes(files.read("x64/bin/openxr_loader.dll"))
        (out/"OpenXR-LICENSE.txt").write_bytes(files.read("share/doc/openxr/LICENSE"))


def build(out, counters):
    # Rust panic locations may include absolute Cargo or toolchain paths.
    env = os.environ.copy()
    paths = [(ROOT, "pulsecut"), (Path.home(), "home")]
    if "CARGO_HOME" in env:
        paths.append((Path(env["CARGO_HOME"]), "cargo"))
    flags = [f"--remap-path-prefix={src}={dst}" for src, dst in paths]
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    run("cargo", "build", "--release", "--locked", "--target-dir", TARGET, env=env)
    shutil.copyfile(TARGET/"release/pulsecut.exe", out/"Pulsecut.exe")
    (out/"python").mkdir()
    for name in ("discover.py", "online.py", "song_catalog.py", "bl_board.py", "ss_board.py"):
        shutil.copyfile(ROOT/"python"/name, out/"python"/name)
    for name in ("Play Desktop.cmd", "LICENSE", "NOTICE.md", "SECURITY.md", "CONTRIBUTING.md",
                 "README.md", "requirements.txt"):
        shutil.copyfile(name, out/Path(name).name)
    (out/"assets").mkdir()
    shutil.copyfile("assets/Teko-OFL.txt", out/"assets/Teko-OFL.txt")
    (out/"docs/screenshots").mkdir(parents=True)
    shutil.copyfile("docs/replay.gif", out/"docs/replay.gif")
    for name in ("browse", "play", "keyboard", "practice", "modifiers", "player",
                 "elements", "layout", "colors", "display", "offsets", "reset-view"):
        image = Path("docs/screenshots") / (name + ".png")
        shutil.copyfile(image, out/image)
    if counters:
        runtime = out/"Counters/runtime"
        publish = out.parent / "publish"
        run("dotnet", "publish", "Counters/Counters.csproj", "-c", "Release", "-o", publish,
            "-p:UseAppHost=false", "-p:DebugType=None", "-p:DebugSymbols=false")
        runtime.mkdir(parents=True)
        for name in ("Counters.dll", "Counters.runtimeconfig.json", "Counters.deps.json",
                     "Newtonsoft.Json.dll"):
            shutil.copyfile(publish/name, runtime/name)
        (out/"Counters/NotCounters").mkdir()
        shutil.copyfile("Counters/NotCounters/LICENSE", out/"Counters/NotCounters/LICENSE")
        shutil.copyfile("Counters/Newtonsoft-LICENSE.txt", out/"Counters/Newtonsoft-LICENSE.txt")
    loader(out)
    demo(out/"CustomLevels/First Light")
    # Start Discover just as the game does, with an empty offline request.
    result = subprocess.check_output(
        ["python", "-I", "-B", "-X", "utf8", out/"python/discover.py"],
        input=b'{"op":"covers","hashes":[],"root":"CustomLevels"}', cwd=out)
    if result.strip() != b"{}":
        sys.exit("Packaged Discover worker failed its offline check.")
    run(out/"Pulsecut.exe", "--check", "--levels", out/"CustomLevels", cwd=out)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--skip-counters", action="store_true",
                        help="Skip .NET rating estimates")
    args = parser.parse_args()
    os.chdir(ROOT)
    if sys.platform != "win32":
        sys.exit("Use Windows x64 with the stable Rust MSVC toolchain.")
    for tool in ["ffmpeg", "cargo", "python"] + ([] if args.skip_counters else ["dotnet"]):
        if not shutil.which(tool):
            sys.exit(f"Missing {tool} on PATH. See the README for prerequisites.")
    TARGET.mkdir(exist_ok=True)
    # Keep the staging folder separate from every previous installation and
    # from the source tree. Never collect user data in release archives.
    name = "Pulsecut-windows-x64"
    with tempfile.TemporaryDirectory(dir=TARGET) as staging:
        out = Path(staging)/"Pulsecut"
        out.mkdir()
        build(out, not args.skip_counters)
        archive = Path(shutil.make_archive(str(TARGET/name), "zip", staging, "Pulsecut"))
    archive.with_suffix(".zip.sha256").write_text(f"{sha(archive)}  {archive.name}\n")
    print(f"Extract {archive} into a writable directory to play.")


if __name__ == "__main__":
    main()
