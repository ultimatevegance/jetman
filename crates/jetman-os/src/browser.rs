//! Launch a separate browser instance without changing the default profile or OS proxy.
use anyhow::{Result, ensure};
use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use tempfile::TempDir;

/// Owns one isolated browser. Keep this handle until capture ends.
#[must_use = "dropping the session closes the browser"]
#[derive(Debug)]
pub struct BrowserSession {
    child: Child,
    profile: Option<TempDir>,
}

impl BrowserSession {
    /// Poll without waiting or performing filesystem cleanup. On a polling
    /// error retain the session so close() can report the error to the caller.
    pub fn is_running(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(Some(_)))
    }

    fn exited_within(&mut self, timeout: Duration) -> Result<bool> {
        let start = Instant::now();
        while self.child.try_wait()?.is_none() {
            let remaining = timeout.saturating_sub(start.elapsed());
            if remaining.is_zero() {
                return Ok(false);
            }
            std::thread::sleep(remaining.min(Duration::from_millis(20)));
        }
        Ok(true)
    }

    fn stop(&mut self) -> Result<()> {
        if self.child.try_wait()?.is_some() {
            return Ok(());
        }

        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            unsafe extern "C" {
                fn kill(pid: i32, signal: i32) -> i32;
            }
            const SIGTERM: i32 = 15;
            let pid = i32::try_from(self.child.id())?;
            ensure!(pid > 0, "Invalid browser child PID");
            // SAFETY: positive PID targets just this child. We are its sole
            // waiter; even if it exits now, its PID stays reserved until reaped.
            if unsafe { kill(pid, SIGTERM) } == 0 && self.exited_within(Duration::from_secs(2))? {
                return Ok(());
            }
        }

        // Windows uses the original process handle. Recheck on failure in
        // case the browser exited between polling and the kill request.
        if let Err(error) = self.child.kill() {
            if self.child.try_wait()?.is_none() {
                return Err(error.into());
            }
            return Ok(());
        }
        ensure!(
            self.exited_within(Duration::from_secs(1))?,
            "Timed out stopping the capture browser"
        );
        Ok(())
    }

    /// Stop this browser and remove its private profile. Safe to call again.
    pub fn close(&mut self) -> Result<()> {
        if self.profile.is_none() {
            return Ok(());
        }
        self.stop()?;
        if let Some(profile) = self.profile.take() {
            profile.close()?;
        }
        Ok(())
    }
}

impl Drop for BrowserSession {
    fn drop(&mut self) {
        if self.close().is_err()
            && let Some(profile) = self.profile.take()
        {
            // Never delete a profile while its browser may still be using it.
            let _ = profile.keep();
        }
    }
}

#[derive(Clone, Debug)]
pub struct CaptureBrowser {
    pub name: &'static str,
    executable: PathBuf,
}

impl CaptureBrowser {
    pub fn detect() -> Option<Self> {
        #[cfg(target_os = "macos")]
        let (roots, candidates) = (
            vec![
                PathBuf::from("/Applications"),
                directories::BaseDirs::new()?
                    .home_dir()
                    .join("Applications"),
            ],
            [
                ("Chrome", "Google Chrome.app/Contents/MacOS/Google Chrome"),
                ("Edge", "Microsoft Edge.app/Contents/MacOS/Microsoft Edge"),
                ("Brave", "Brave Browser.app/Contents/MacOS/Brave Browser"),
                ("Chromium", "Chromium.app/Contents/MacOS/Chromium"),
            ],
        );
        #[cfg(target_os = "windows")]
        let (roots, candidates) = (
            ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
                .into_iter()
                .filter_map(std::env::var_os)
                .map(PathBuf::from)
                .collect::<Vec<_>>(),
            [
                ("Chrome", "Google/Chrome/Application/chrome.exe"),
                ("Edge", "Microsoft/Edge/Application/msedge.exe"),
                ("Brave", "BraveSoftware/Brave-Browser/Application/brave.exe"),
                ("Chromium", "Chromium/Application/chrome.exe"),
            ],
        );
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let (roots, candidates) = (
            ["/usr/bin", "/usr/local/bin"].map(PathBuf::from),
            [
                ("Chrome", "google-chrome"),
                ("Chrome", "google-chrome-stable"),
                ("Chromium", "chromium"),
                ("Chromium", "chromium-browser"),
                ("Brave", "brave-browser"),
                ("Edge", "microsoft-edge"),
            ],
        );
        candidates.into_iter().find_map(|(name, relative)| {
            roots
                .iter()
                .map(|root| root.join(relative))
                .find(|path| path.is_file())
                .map(|executable| Self { name, executable })
        })
    }

    fn command(&self, profile: &Path, port: u16, url: &str) -> Command {
        let mut command = Command::new(&self.executable);
        let mut profile_arg = std::ffi::OsString::from("--user-data-dir=");
        profile_arg.push(profile);
        command
            .arg(profile_arg)
            .arg(format!("--proxy-server=http://127.0.0.1:{port}"))
            .args([
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-networking",
                "--disable-sync",
                "--disable-quic",
                if self.name == "Edge" {
                    "--inprivate"
                } else {
                    "--incognito"
                },
            ])
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    pub fn launch(&self, port: u16, check_url: &str) -> Result<BrowserSession> {
        ensure!(
            port != 0 && check_url.starts_with("http://"),
            "Invalid capture endpoint"
        );
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let profile = builder.prefix("JetMan-Browser-").tempdir()?;
        let child = self.command(profile.path(), port, check_url).spawn()?;
        Ok(BrowserSession {
            child,
            profile: Some(profile),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn fake_session(script: &str) -> (BrowserSession, PathBuf) {
        let profile = tempfile::tempdir().unwrap();
        let path = profile.path().to_owned();
        let child = Command::new("/bin/sh")
            .arg("-c")
            .arg(script)
            .current_dir(&path)
            .spawn()
            .unwrap();
        (
            BrowserSession {
                child,
                profile: Some(profile),
            },
            path,
        )
    }

    #[cfg(unix)]
    #[test]
    fn close_only_stops_its_own_child_and_drop_cleans_up() {
        let (mut first, first_path) = fake_session("exec /bin/sleep 30");
        let (mut other, other_path) = fake_session("exec /bin/sleep 30");
        std::os::unix::fs::symlink(&other_path, first_path.join("link")).unwrap();
        assert!(first.is_running());
        first.close().unwrap();
        assert!(!first.is_running());
        first.close().unwrap();
        assert!(!first_path.exists());
        assert!(other.is_running());
        assert!(other_path.is_dir());
        drop(other);
        assert!(!other_path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn natural_exit_can_be_polled_then_closed() {
        let (mut session, path) = fake_session("exit 0");
        assert!(session.exited_within(Duration::from_secs(2)).unwrap());
        assert!(!session.is_running());
        session.close().unwrap();
        assert!(!path.exists());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn close_after_ready(script: &str) -> std::process::ExitStatus {
        let (mut session, path) = fake_session(script);
        let start = Instant::now();
        while !path.join("ready").exists() {
            assert!(start.elapsed() < Duration::from_secs(3));
            std::thread::sleep(Duration::from_millis(10));
        }
        session.close().unwrap();
        assert!(!path.exists());
        session.child.try_wait().unwrap().unwrap()
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn close_offers_graceful_exit_before_forcing() {
        let status = close_after_ready("trap 'exit 42' TERM; : > ready; while :; do :; done");
        assert_eq!(status.code(), Some(42));
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn close_forces_unresponsive_child_to_exit() {
        use std::os::unix::process::ExitStatusExt;
        let status = close_after_ready("trap '' TERM; : > ready; exec /bin/sleep 30");
        assert_eq!(status.signal(), Some(9));
    }

    #[test]
    fn browser_is_isolated_and_does_not_override_certificate_validation() {
        let browser = CaptureBrowser {
            name: "Chrome",
            executable: "example".into(),
        };
        let cmd = browser.command(
            Path::new("temporary profile"),
            19301,
            "http://jetman.test/jetman-check",
        );
        let args: Vec<_> = cmd.get_args().map(|s| s.to_str().unwrap()).collect();
        assert!(args.contains(&"--user-data-dir=temporary profile"));
        assert!(args.contains(&"--proxy-server=http://127.0.0.1:19301"));
        assert!(args.contains(&"--incognito"));
        assert!(!args.iter().any(|a| a.contains("ignore-certificate")));
        assert_eq!(args.last(), Some(&"http://jetman.test/jetman-check"));
    }
}
