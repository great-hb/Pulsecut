use std::{env, fs, path::PathBuf, process::Command};
fn main() {
    println!("cargo:rerun-if-changed=assets/pulsecut.ico");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let rc = out.join("app.rc");
    let res = out.join("app.res");
    fs::write(&rc, "1 ICON \"assets/pulsecut.ico\"\n").unwrap();
    let root =
        PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap()).join(r"Windows Kits\10\bin");
    let tool = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|d| d.path().join("x64/rc.exe"))
        .filter(|p| p.is_file())
        .max()
        .unwrap_or_else(|| "rc.exe".into());
    assert!(Command::new(tool)
        .args(["/nologo", "/fo"])
        .arg(&res)
        .arg(rc)
        .status()
        .expect("Windows SDK resource compiler")
        .success());
    println!("cargo:rustc-link-arg={}", res.display());
}
