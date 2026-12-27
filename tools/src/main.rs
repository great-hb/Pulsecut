//! Development tools. "package" builds the release archive from an explicit
//! list of inputs, "notes" rebuilds the note meshes from ChroViewer's source.
mod demo;
mod notes;
mod notices;

use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    process::Command,
};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

const NAME: &str = "Pulsecut-windows-x64.zip";
const XR: &str = "https://github.com/KhronosGroup/OpenXR-SDK-Source/releases/download/release-1.1.65/openxr_loader_windows-1.1.65.zip";
const XR_SHA: &str = "859d7de35b7a968112db770b09ed8bddeed3cb16fd8ae070643a857676bea6fd";
const FILES: [&str; 25] = [
    "Play Desktop.cmd",
    "LICENSE",
    "NOTICE.md",
    "SECURITY.md",
    "CONTRIBUTING.md",
    "README.md",
    "licenses/MIT.txt",
    "licenses/OpenXR.txt",
    "licenses/Teko.txt",
    "licenses/Vorbis.txt",
    "docs/replay.gif",
    "docs/screenshots/browse.png",
    "docs/screenshots/play.png",
    "docs/screenshots/keyboard.png",
    "docs/screenshots/practice.png",
    "docs/screenshots/modifiers.png",
    "docs/screenshots/player.png",
    "docs/screenshots/elements.png",
    "docs/screenshots/layout.png",
    "docs/screenshots/colors.png",
    "docs/screenshots/display.png",
    "docs/screenshots/offsets.png",
    "docs/screenshots/reset-view.png",
    "docs/screenshots/sabers.png",
    "docs/screenshots/audio.png",
];

fn run(command: &mut Command) -> Result<()> {
    let program = command.get_program().to_string_lossy().into_owned();
    let status = command
        .status()
        .with_context(|| format!("starting {program}"))?;
    ensure!(status.success(), "{program} failed ({status})");
    Ok(())
}
fn sha(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

/// A pinned download, kept in the target folder.
fn fetch(target: &Path, name: &str, url: &str, digest: &str) -> Result<Vec<u8>> {
    let file = target.join(name);
    if let Ok(data) = fs::read(&file) {
        if sha(&data) == digest {
            return Ok(data);
        }
    }
    println!("Downloading {url}");
    // Windows includes curl.
    let options = [
        "-fsSL",
        "--retry",
        "4",
        "--retry-all-errors",
        "--max-time",
        "120",
    ];
    run(Command::new("curl.exe")
        .args(options)
        .arg("-o")
        .arg(&file)
        .arg(url))?;
    let data = fs::read(&file)?;
    ensure!(
        sha(&data) == digest,
        "{url} did not match its pinned SHA-256."
    );
    Ok(data)
}
fn loader(target: &Path, out: &Path) -> Result<()> {
    let mut files = ZipArchive::new(Cursor::new(fetch(target, "xr.zip", XR, XR_SHA)?))?;
    let mut data = Vec::new();
    files
        .by_name("x64/bin/openxr_loader.dll")?
        .read_to_end(&mut data)?;
    fs::write(out.join("openxr_loader.dll"), data)?;
    Ok(())
}
/// Every local link in the packed documents has to lead to a packed file.
fn links(out: &Path) -> Result<()> {
    for name in FILES.iter().filter(|name| name.ends_with(".md")) {
        let text = fs::read_to_string(out.join(name))?;
        for link in text.split("](").skip(1) {
            let link = link.split([')', '#']).next().unwrap_or_default();
            ensure!(
                link.contains("://") || out.join(link).exists(),
                "{name} links to {link}, which is missing in the package."
            );
        }
    }
    Ok(())
}

fn build(root: &Path, target: &Path, out: &Path) -> Result<()> {
    // Rust panic locations may include absolute Cargo or toolchain paths.
    let mut paths = vec![(root.to_path_buf(), "pulsecut")];
    paths.extend(env::var_os("USERPROFILE").map(|p| (p.into(), "home")));
    paths.extend(env::var_os("CARGO_HOME").map(|p| (p.into(), "cargo")));
    let mut flags: Vec<_> = paths
        .iter()
        .map(|(from, to)| format!("--remap-path-prefix={}={to}", from.display()))
        .collect();
    // Link the C runtime into the executable so players need no redistributable.
    flags.extend(["-C".into(), "target-feature=+crt-static".into()]);
    run(Command::new("cargo")
        .args([
            "build",
            "--release",
            "--locked",
            "--package",
            "pulsecut",
            "--target-dir",
        ])
        .arg(target)
        .env("CARGO_ENCODED_RUSTFLAGS", flags.join("\x1f"))
        .current_dir(root))?;
    fs::create_dir_all(out.join("docs/screenshots"))?;
    fs::create_dir_all(out.join("licenses"))?;
    let exe = out.join("Pulsecut.exe");
    fs::copy(target.join("release/pulsecut.exe"), &exe)?;
    for name in FILES {
        fs::copy(root.join(name), out.join(name)).with_context(|| format!("copying {name}"))?;
    }
    loader(target, out)?;
    notices::write(root, &out.join("licenses"))?;
    links(out)?;
    let levels = out.join("CustomLevels");
    demo::write(&levels.join("Demo song"))?;
    run(Command::new(exe)
        .args(["--check", "--levels"])
        .arg(levels)
        .current_dir(out))
}

fn files(folder: &Path, list: &mut Vec<PathBuf>) -> Result<()> {
    let mut entries = fs::read_dir(folder)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for path in entries.into_iter().map(|entry| entry.path()) {
        if path.is_dir() {
            files(&path, list)?;
        } else {
            list.push(path);
        }
    }
    Ok(())
}
fn archive(staging: &Path) -> Result<Vec<u8>> {
    let mut list = Vec::new();
    files(staging, &mut list)?;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    // Ready for the player's own files.
    for name in ["CustomSabers", "HitScoreVisualizer"] {
        zip.add_directory(format!("Pulsecut/{name}"), options)?;
    }
    for path in list {
        let name = path
            .strip_prefix(staging)?
            .to_string_lossy()
            .replace('\\', "/");
        zip.start_file(name, options)?;
        zip.write_all(&fs::read(path)?)?;
    }
    Ok(zip.finish()?.into_inner())
}
fn package(root: &Path) -> Result<()> {
    let target = root.join("target");
    // Keep the staging folder separate from every previous installation and
    // from the source tree. Never collect user data in release archives.
    let staging = target.join(format!("package-{}", std::process::id()));
    let out = staging.join("Pulsecut");
    fs::create_dir_all(&out)?;
    let data = build(root, &target, &out).and_then(|()| archive(&staging));
    fs::remove_dir_all(&staging)?;
    let data = data?;
    let file = target.join(NAME);
    fs::write(&file, &data)?;
    let sum = target.join(format!("{NAME}.sha256"));
    fs::write(sum, format!("{}  {NAME}\n", sha(&data)))?;
    println!(
        "Extract {} into a writable directory to play.",
        file.display()
    );
    Ok(())
}

fn main() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = root.parent().context("missing project folder")?;
    let args: Vec<_> = env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["package"] => package(root),
        ["notes", source] => {
            notes::write(Path::new(source), &root.join("assets/notes/chroviewer.bin"))
        }
        _ => bail!("Use \"package\" or \"notes CHROVIEWER_FOLDER\"."),
    }
}
