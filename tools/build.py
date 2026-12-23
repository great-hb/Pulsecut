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
PYTHON = "https://www.python.org/ftp/python/3.13.17/python-3.13.17-embed-amd64.zip"
PYTHON_SHA = "9e35319bffedab8b36ad44d8f377cb4f1733bcec257a0b6d04d94f01486ddb38"
WHEELS = [
    ("Pillow==13.0.0",
     "https://files.pythonhosted.org/packages/d7/ed/1b16fb66a37e1b9e41370b93b2c614c7da761a5b2a41dc333f7af4639962/pillow-13.0.0-cp313-cp313-win_amd64.whl",
     "9dda0788a9932776a75d8bcc020076edc308ce2508b51f6739a45e3158b3fc42"),
    ("protobuf==7.37.1",
     "https://files.pythonhosted.org/packages/42/58/ad17a11e101083565f338e9d21aa31bff4a10a81cbfec25f3dc6153bee11/protobuf-7.37.1-cp310-abi3-win_amd64.whl",
     "95e9203bdda228df098d4edee78602d00d31939189cddebd488e2c3990834cc8"),
]


def run(*args, **kwargs):
    subprocess.run(args, check=True, **kwargs)


def sha(file):
    return hashlib.sha256(file.read_bytes()).hexdigest()


def fetch(name, url, digest):
    file = TARGET / name
    if not file.is_file() or sha(file) != digest:
        print(f"Downloading {url.rsplit('/', 1)[1]}", flush=True)
        for attempt in range(4):
            try:
                with urllib.request.urlopen(url, timeout=45) as response:
                    data = response.read()
                break
            except (OSError, IncompleteRead) as exc:
                if attempt == 3:
                    raise
                print(f"Download failed ({exc}). Retrying...", flush=True)
                time.sleep(2 ** attempt)
        if hashlib.sha256(data).hexdigest() != digest:
            sys.exit(f"{url} did not match its pinned SHA-256.")
        file.write_bytes(data)
    return file


def loader(out):
    with ZipFile(fetch("xr.zip", XR, XR_SHA)) as files:
        (out/"openxr_loader.dll").write_bytes(files.read("x64/bin/openxr_loader.dll"))
        (out/"OpenXR-LICENSE.txt").write_bytes(files.read("share/doc/openxr/LICENSE"))


def interpreter(out):
    """Unpack a private Python with the packages the workers import."""
    runtime = out/"runtime"
    with ZipFile(fetch("python.zip", PYTHON, PYTHON_SHA)) as files:
        files.extractall(runtime)
    pins = (ROOT/"requirements.txt").read_text().split()
    for pin, url, digest in WHEELS:
        if pin not in pins:
            sys.exit(f"Update the {pin} wheel in tools/build.py to match requirements.txt.")
        with ZipFile(fetch(pin.split("==")[0] + ".whl", url, digest)) as files:
            files.extractall(runtime/"site-packages")
    paths = next(runtime.glob("python*._pth"))
    paths.write_text(paths.read_text() + "site-packages\n")
    return runtime/"python.exe"


def build(out, counters):
    # Rust panic locations may include absolute Cargo or toolchain paths.
    env = os.environ.copy()
    paths = [(ROOT, "pulsecut"), (Path.home(), "home")]
    if "CARGO_HOME" in env:
        paths.append((Path(env["CARGO_HOME"]), "cargo"))
    flags = [f"--remap-path-prefix={src}={dst}" for src, dst in paths]
    # Link the C runtime into the executable so players need no redistributable.
    flags += ["-C", "target-feature=+crt-static"]
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    run("cargo", "build", "--release", "--locked", "--target-dir", TARGET, env=env)
    shutil.copyfile(TARGET/"release/pulsecut.exe", out/"Pulsecut.exe")
    (out/"python").mkdir()
    for name in ("discover.py", "online.py", "song_catalog.py", "bl_board.py", "ss_board.py"):
        shutil.copyfile(ROOT/"python"/name, out/"python"/name)
    for name in ("Play Desktop.cmd", "LICENSE", "NOTICE.md", "SECURITY.md", "CONTRIBUTING.md",
                 "README.md"):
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
            "-p:DebugType=None", "-p:DebugSymbols=false")
        runtime.mkdir(parents=True)
        for name in ("Counters.exe", "Counters.exe.config", "Newtonsoft.Json.dll"):
            shutil.copyfile(publish/name, runtime/name)
        (out/"Counters/NotCounters").mkdir()
        shutil.copyfile("Counters/NotCounters/LICENSE", out/"Counters/NotCounters/LICENSE")
        shutil.copyfile("Counters/Newtonsoft-LICENSE.txt", out/"Counters/Newtonsoft-LICENSE.txt")
    loader(out)
    python = interpreter(out)
    demo(out/"CustomLevels/First Light")
    # Start Discover just as the game does, with an empty offline request.
    result = subprocess.check_output(
        [python, "-I", "-B", "-X", "utf8", out/"python/discover.py"],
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
    for tool in ["cargo", "python"] + ([] if args.skip_counters else ["dotnet"]):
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
