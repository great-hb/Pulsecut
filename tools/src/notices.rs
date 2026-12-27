//! Licenses of the Rust code in the program, collected for the package.
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    fs,
    path::Path,
    process::Command,
};

/// Texts that crates offer next to the license Pulsecut uses.
const OTHERS: [&str; 6] = ["APACHE", "UNLICENSE", "COPYING", "ZLIB", "0BSD", "CC0"];

fn output(command: &mut Command) -> Result<String> {
    let result = command.output()?;
    let errors = String::from_utf8_lossy(&result.stderr);
    ensure!(result.status.success(), "{errors}");
    Ok(String::from_utf8(result.stdout)?)
}
fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}
fn string(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
fn by_id(values: &Value) -> BTreeMap<&str, &Value> {
    list(values).map(|v| (string(&v["id"]), v)).collect()
}

/// The license texts in a crate, which may keep them in a folder of their own.
fn texts(folder: &Path, all: bool) -> Result<BTreeSet<String>> {
    let mut found = BTreeSet::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default();
        let name = name.to_string_lossy().to_uppercase();
        if path.is_dir() {
            if name == "LICENSES" {
                found.append(&mut texts(&path, true)?);
            }
        } else if (all || name.starts_with("LICENSE") || name.starts_with("COPYRIGHT"))
            && !OTHERS.iter().any(|other| name.contains(other))
        {
            let text = fs::read_to_string(&path)?;
            found.insert(text.replace("\r\n", "\n").trim().to_owned());
        }
    }
    Ok(found)
}

pub fn write(root: &Path, out: &Path) -> Result<()> {
    let options = [
        "metadata",
        "--format-version",
        "1",
        "--locked",
        "--filter-platform",
        "x86_64-pc-windows-msvc",
    ];
    let data = output(Command::new("cargo").args(options).current_dir(root))?;
    let data: Value = serde_json::from_str(&data)?;
    let packages = by_id(&data["packages"]);
    let nodes = by_id(&data["resolve"]["nodes"]);
    // Follow what the program links. Build scripts and tests stay out.
    let mut open: Vec<_> = packages
        .iter()
        .filter(|(_, package)| package["name"] == "pulsecut")
        .map(|(id, _)| *id)
        .collect();
    let mut used = BTreeSet::new();
    while let Some(id) = open.pop() {
        if used.insert(id) {
            open.extend(
                list(&nodes[id]["deps"])
                    .filter(|dep| list(&dep["dep_kinds"]).any(|kind| kind["kind"].is_null()))
                    .map(|dep| string(&dep["pkg"])),
            );
        }
    }
    let mut file = String::from("Rust crates in Pulsecut\n\n");
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for package in used.into_iter().map(|id| packages[id]) {
        if package["source"].is_null() {
            continue;
        }
        let [name, version, license, manifest] =
            ["name", "version", "license", "manifest_path"].map(|key| string(&package[key]));
        writeln!(
            file,
            "{name} {version}, {license}, https://crates.io/crates/{name}/{version}"
        )?;
        let folder = Path::new(manifest).parent().context("crate folder")?;
        let found = texts(folder, false)?;
        ensure!(
            !found.is_empty() || license == "MPL-2.0",
            "{name} {version} has no license file."
        );
        for text in found {
            groups
                .entry(text)
                .or_default()
                .push(format!("{name} {version}"));
        }
    }
    file.push_str("\nThe Mozilla Public License 2.0 (MPL-2.0) is at https://www.mozilla.org/MPL/2.0/.\nThe source code of the crates is available at the addresses above.\n");
    let mut groups: Vec<_> = groups
        .into_iter()
        .map(|(text, crates)| (crates.join(", "), text))
        .collect();
    groups.sort();
    for (crates, text) in groups {
        write!(file, "\n{}\n{crates}\n\n{text}\n", "=".repeat(80))?;
    }
    fs::write(out.join("Rust-crates.txt"), file)?;
    let toolchain = output(Command::new("rustc").args(["--print", "sysroot"]))?;
    let library = Path::new(toolchain.trim()).join("share/doc/rust/COPYRIGHT-library.html");
    fs::copy(library, out.join("Rust-library.html"))
        .context("copying the notices of the Rust standard library")?;
    Ok(())
}
