use anyhow::{ensure, Context, Result};
use std::{
    fs,
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

/// Collect binary output without unbounded pipe buffering on Windows.
pub fn binary(cmd: &mut Command) -> Result<Vec<u8>> {
    binary_cancellable(cmd, None)
}

pub fn binary_cancellable(
    cmd: &mut Command,
    cancel: Option<&mut dyn FnMut() -> bool>,
) -> Result<Vec<u8>> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "pulsecut-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).context("creating temporary media directory")?;
    let out = dir.join("data");
    let err = dir.join("log");
    let result = (|| {
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(fs::File::create(&out)?)
            .stderr(fs::File::create(&err)?)
            .spawn()
            .with_context(|| format!("launching {:?}", cmd.get_program()))?;
        cmd.stdout(Stdio::null()).stderr(Stdio::null());
        let status = if let Some(cancel) = cancel {
            loop {
                if let Some(status) = child.try_wait()? {
                    break status;
                }
                if cancel() {
                    let _ = child.kill();
                    let _ = child.wait();
                    anyhow::bail!("Selection changed");
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        } else {
            child.wait()?
        };
        ensure!(
            status.success(),
            "{:?}: {}",
            cmd.get_program(),
            fs::read_to_string(&err).unwrap_or_default()
        );
        Ok(fs::read(&out)?)
    })();
    let _ = fs::remove_file(out);
    let _ = fs::remove_file(err);
    let _ = fs::remove_dir(dir);
    result
}
