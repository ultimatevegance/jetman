use anyhow::{Context, Result, bail, ensure};
use std::io::{Read, Seek};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

pub(crate) fn run(command: &mut Command) -> Result<(ExitStatus, String)> {
    let label = format!(
        "{} {}",
        command.get_program().to_string_lossy(),
        command
            .get_args()
            .next()
            .unwrap_or_default()
            .to_string_lossy()
    );
    capture(command, Duration::from_secs(3)).map_err(|e| anyhow::anyhow!("{label}: {e:#}"))
}

fn capture(command: &mut Command, timeout: Duration) -> Result<(ExitStatus, String)> {
    // A pipe can fill before exit, or stay open in a descendant after exit.
    // Only stdout is consumed. Never surface potentially sensitive stderr.
    let mut output = tempfile::tempfile()?;
    let mut child = command
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(Stdio::null())
        .spawn()
        .context("could not start command")?;
    let start = Instant::now();
    let status = loop {
        let failure = match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            Ok(None) => format!("timed out after {timeout:?}"),
            Err(e) => format!("cannot check command: {e}"),
        };
        let killed = child.kill();
        let cleanup = Instant::now();
        while cleanup.elapsed() < Duration::from_millis(200) {
            match child.try_wait() {
                Ok(Some(_)) => bail!("{failure}"),
                Ok(None) => std::thread::sleep(Duration::from_millis(5)),
                Err(_) => break,
            }
        }
        // A process stuck inside the kernel can outlive even a successful kill.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        killed.with_context(|| format!("{failure}; cannot terminate command"))?;
        bail!("{failure}; still waiting for termination in background");
    };
    output.rewind()?;
    let mut text = String::new();
    const LIMIT: u64 = 1024 * 1024;
    output.take(LIMIT + 1).read_to_string(&mut text)?;
    ensure!(text.len() <= LIMIT as usize, "command output too large");
    Ok((status, text))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn handles_large_output_and_nonzero_exit() {
        let (status, text) = run(Command::new("/bin/sh")
            .args(["-c", "printf '%200000s' x; printf '%200000s' y >&2; exit 7"]))
        .unwrap();
        assert_eq!(status.code(), Some(7));
        assert_eq!(text.len(), 200000);
    }

    #[test]
    fn times_out_own_synthetic_child() {
        let start = Instant::now();
        let err = capture(
            Command::new("/bin/sleep").arg("10"),
            Duration::from_millis(40),
        )
        .unwrap_err();
        assert!(err.to_string().contains("timed out"));
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}
