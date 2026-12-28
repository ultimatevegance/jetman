use anyhow::{Context, Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, TryLockError};
use std::io::Write;
use std::path::Path;

#[cfg(target_os = "macos")]
mod macos;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyEndpoint {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemProxySnapshot {
    pub service: String,
    pub http: ProxyEndpoint,
    pub https: ProxyEndpoint,
    // A local proxy may serve all three protocols on one port. We only
    // observe SOCKS to guard the HTTP redirect; we never write or restore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_socks_port: Option<u16>,
}

#[derive(Debug, Clone, Default)]
pub struct SystemProxyStatus {
    pub active: bool,
    pub service: String,
    pub previous_upstream_hint: Option<String>,
}

const BACKUP: &str = "system_proxy_backup.json";

#[derive(Debug)]
pub struct ProxyConflict;

impl std::fmt::Display for ProxyConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Cannot safely replace the current proxy settings. Use browser capture.")
    }
}

impl std::error::Error for ProxyConflict {}

#[derive(Debug)]
pub struct ProxyAuthorizationDenied;

impl std::fmt::Display for ProxyAuthorizationDenied {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("macOS did not grant permission to change network settings")
    }
}

impl std::error::Error for ProxyAuthorizationDenied {}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Backup {
    #[serde(flatten)]
    original: SystemProxySnapshot,
    #[serde(default)]
    jetman_port: Option<u16>,
    // Older snapshots have only a service name and concrete endpoint values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    native: Option<NativeSettings>,
    // Written before a restore commit. A saved configuration alone does not
    // prove that ApplyChanges succeeded, even after a process restart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    restoring: Option<[bool; 2]>,
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct NativeSettings {
    service_id: String,
    // networksetup displays missing keys as No, "" or 0. Preserve the distinction.
    missing: [MissingKeys; 2],
}

#[derive(Debug, Default, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
struct MissingKeys {
    enabled: bool,
    host: bool,
    port: bool,
}

/// A concurrent process launch may briefly duplicate our file descriptor.
/// Release ownership at the end of the session even if that copy is still open.
#[derive(Debug)]
struct ProxyLock(File);

impl Drop for ProxyLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// The lock spans the entire capture, including rollback and backup removal.
#[derive(Debug)]
struct ProxySession {
    backup: Backup,
    _lock: ProxyLock,
    authorization: macos::Authorization,
}

#[derive(Debug, Default)]
pub struct SystemProxyManager {
    session: Option<ProxySession>,
}

impl SystemProxyManager {
    pub fn is_active(&self) -> bool {
        self.session.is_some()
    }

    pub fn active_service(&self) -> Option<&str> {
        self.session
            .as_ref()
            .map(|session| session.backup.original.service.as_str())
    }

    pub fn shared_socks_port(&self) -> Option<u16> {
        self.session.as_ref()?.backup.original.shared_socks_port
    }

    pub fn recommended_service() -> Result<String> {
        detect_macos_primary_service()
    }

    /// A primary tunnel may supply its own policy even when the underlying
    /// network's saved HTTP and HTTPS proxy settings are both disabled.
    pub fn vpn_manages_proxy() -> bool {
        #[cfg(target_os = "macos")]
        {
            macos::vpn_manages_proxy()
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    /// Check global SystemConfiguration state, excluding interface-scoped overrides.
    pub fn is_effective(port: u16) -> bool {
        Self::is_effective_with_socks(port, None)
    }

    pub fn is_effective_with_socks(port: u16, shared_socks_port: Option<u16>) -> bool {
        effective_now(port, shared_socks_port).unwrap_or(false)
    }

    pub fn enable(&mut self, data_dir: &Path, port: u16) -> Result<SystemProxyStatus> {
        self.enable_with_upstream(data_dir, port, |upstream| {
            ensure!(upstream.is_none(), ProxyConflict);
            Ok(())
        })
    }

    /// Install the verified route synchronously before macOS sends traffic here.
    /// The caller owns undoing callback changes if a later step fails.
    pub fn enable_with_upstream(
        &mut self,
        data_dir: &Path,
        port: u16,
        before_redirect: impl FnOnce(Option<&str>) -> Result<()>,
    ) -> Result<SystemProxyStatus> {
        self.enable_while_running(data_dir, port, before_redirect, || true)
    }

    /// Authorization can outlive the window that requested capture. Check the
    /// worker's lifetime again under the preferences lock, before committing.
    pub fn enable_while_running(
        &mut self,
        data_dir: &Path,
        port: u16,
        before_redirect: impl FnOnce(Option<&str>) -> Result<()>,
        running: impl Fn() -> bool,
    ) -> Result<SystemProxyStatus> {
        ensure!(port > 0, "Choose a nonzero proxy port");
        ensure!(!self.is_active(), "Disable the current system proxy first");
        let lock =
            acquire_lock(data_dir)?.context("Another JetMan instance owns the system proxy")?;
        ensure!(
            !Self::pending_recovery(data_dir),
            "Recover the previous proxy backup first"
        );
        ensure!(!Self::vpn_manages_proxy(), ProxyConflict);
        let (snap, previous_upstream_hint) = prepare_redirect(port, preflight, before_redirect)?;
        let service = snap.service.clone();

        let backup = Backup {
            native: Some(macos::settings(&snap)?),
            original: snap,
            jetman_port: Some(port),
            restoring: None,
        };
        validate_backup(&backup)?;
        ensure!(running(), "JetMan is shutting down");
        let authorization = macos::Authorization::new()?;
        let target = ProxyEndpoint {
            enabled: true,
            host: "127.0.0.1".into(),
            port,
        };
        let mut committed = false;
        let mut saved = false;
        let result = macos::install(&authorization, &backup, &target, &mut committed, || {
            ensure!(running(), "JetMan is shutting down");
            // Routing can change while the authorization prompt is open.
            ensure!(!Self::vpn_manages_proxy(), ProxyConflict);
            let (current, global) = preflight()?;
            ensure!(current == backup.original, ProxyConflict);
            compatible_route(&current, &global, port)?;
            create_backup(data_dir, &backup)?;
            saved = true;
            ensure!(running(), "JetMan is shutting down");
            Ok(())
        })
            .and_then(|_| {
                let actual = snapshot(&service)?;
                ensure!(actual.http == target && actual.https == target,
                    "macOS did not apply both proxies on {service}");
                let socks_port = backup.original.shared_socks_port;
                verify_service_socks(&service, socks_port)?;
                // The dynamic store can lag behind the preferences commit.
                for attempt in 0..=5 {
                    if effective_now(port, socks_port)? {
                        return Ok(());
                    }
                    if attempt < 5 {
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                }
                Err(anyhow!(ProxyConflict).context(format!("System proxy on {service} is ineffective. Check VPN or managed proxy settings and retry.")))
            });
        if !committed {
            // A rejected authorization or a concurrent edit did not change the
            // network. Never roll back somebody else's change in that case.
            if saved {
                finish_backup(data_dir, &backup)?;
            }
            return Err(result
                .err()
                .unwrap_or_else(|| anyhow!("No proxy changes committed")));
        }
        self.session = Some(ProxySession {
            backup,
            _lock: lock,
            authorization,
        });
        if let Err(err) = result {
            if let Err(rollback) = self.disable_and_restore(data_dir) {
                return Err(anyhow!(
                    "{err:#}; rollback failed: {rollback:#}. Backup retained."
                ));
            }
            return Err(err);
        }

        Ok(SystemProxyStatus {
            active: true,
            service,
            previous_upstream_hint,
        })
    }

    pub fn disable_and_restore(&mut self, data_dir: &Path) -> Result<()> {
        if let Some(session) = &mut self.session {
            restore(data_dir, &mut session.backup, Some(&session.authorization))?;
            self.session = None;
        } else {
            Self::recover_stale_backup(data_dir)?;
        }
        Ok(())
    }

    /// Includes unreadable backups and sessions owned by other processes.
    pub fn pending_recovery(data_dir: &Path) -> bool {
        !matches!(fs::symlink_metadata(data_dir.join(BACKUP)), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    }

    /// Explicitly keep the current settings and preserve the backup for manual review.
    pub fn archive_stale_backup(data_dir: &Path) -> Result<()> {
        archive_with(data_dir, other_legacy_instance, snapshot)
    }

    /// Recover after an unclean exit, leaving live sessions alone.
    pub fn recover_stale_backup(data_dir: &Path) -> Result<bool> {
        let path = data_dir.join(BACKUP);
        if !Self::pending_recovery(data_dir) {
            return Ok(false);
        }
        let _lock = recovery_lock(data_dir)?;
        if !Self::pending_recovery(data_dir) {
            return Ok(false);
        }
        let mut backup: Backup = serde_json::from_slice(&read_backup(&path)?)
            .context("Invalid proxy backup. Review macOS Proxies manually before archiving it")?;
        validate_backup(&backup)?;
        restore(data_dir, &mut backup, None).context("Check macOS Proxies and retry recovery")
    }
}

fn recovery_lock(dir: &Path) -> Result<ProxyLock> {
    acquire_lock(dir)?.context("Another JetMan owns the proxy. Close that instance and retry")
}

fn read_backup(path: &Path) -> Result<Vec<u8>> {
    ensure!(
        fs::symlink_metadata(path)?.is_file(),
        "Expected a regular proxy backup file; inspect the data directory"
    );
    fs::read(path).context("Cannot read proxy backup; check file permissions")
}

fn validate_backup(backup: &Backup) -> Result<()> {
    ensure!(
        backup.jetman_port.is_some_and(|p| p > 0),
        "Backup has no valid JetMan port. Review macOS Proxies manually, then archive the backup"
    );
    let orig = &backup.original;
    if let Some(native) = &backup.native {
        // Service IDs are opaque, but must be a single preferences path component.
        let id = &native.service_id;
        ensure!(
            !id.trim().is_empty()
                && id.trim() == id
                && !matches!(id.as_str(), "." | "..")
                && !id.contains('/')
                && !id.contains(char::is_control),
            "Invalid network service ID in proxy backup"
        );
        for (ep, missing) in [&orig.http, &orig.https].into_iter().zip(native.missing) {
            ensure!(
                (!missing.enabled || !ep.enabled)
                    && (!missing.host || ep.host.is_empty())
                    && (!missing.port || ep.port == 0)
                    && !owned(ep, backup.jetman_port),
                "Inconsistent native proxy backup"
            );
        }
    }
    ensure!(
        backup.restoring != Some([false; 2]),
        "Invalid proxy restore state"
    );
    ensure!(
        !orig.service.trim().is_empty()
            && [&orig.http, &orig.https]
                .iter()
                .all(|ep| !ep.enabled || (!ep.host.trim().is_empty() && ep.port > 0)),
        "Invalid proxy backup. Review macOS Proxies manually before archiving it"
    );
    Ok(())
}

fn archive_with(
    dir: &Path,
    other_running: impl FnOnce() -> Result<bool>,
    current: impl FnOnce(&str) -> Result<SystemProxySnapshot>,
) -> Result<()> {
    let _lock = recovery_lock(dir)?;
    ensure!(
        !other_running()?,
        "Close other JetMan instances before archiving"
    );
    let bytes = read_backup(&dir.join(BACKUP))?;
    // Even a damaged snapshot may still identify a live JetMan endpoint.
    #[derive(Deserialize)]
    struct Owner {
        service: String,
        jetman_port: u16,
    }
    if let Ok(owner) = serde_json::from_slice::<Owner>(&bytes)
        && owner.jetman_port != 0
        && !owner.service.trim().is_empty()
    {
        let now = current(&owner.service).map_err(|e| {
            anyhow!(
                "Cannot rule out an active JetMan proxy on {}. Check the service and retry: {e:#}",
                owner.service
            )
        })?;
        ensure!(
            ![now.http, now.https]
                .iter()
                .any(|ep| owned(ep, Some(owner.jetman_port))),
            "{} still uses 127.0.0.1:{}. Retry recovery or update macOS Proxies manually before archiving",
            owner.service,
            owner.jetman_port
        );
    }
    preserve_backup(dir)
}

fn preserve_backup(dir: &Path) -> Result<()> {
    // Reserve a unique destination in the same directory before atomic rename.
    let (file, dest) = tempfile::Builder::new()
        .prefix("system_proxy_archive_")
        .suffix(".json")
        .tempfile_in(dir)?
        .keep()?;
    drop(file);
    if let Err(e) = fs::rename(dir.join(BACKUP), &dest) {
        let _ = fs::remove_file(dest);
        return Err(e).context("Cannot archive proxy backup; check directory permissions");
    }
    Ok(())
}

fn finish_backup(dir: &Path, expected: &Backup) -> Result<()> {
    let path = dir.join(BACKUP);
    let saved: Backup = serde_json::from_slice(&read_backup(&path)?)?;
    ensure!(&saved == expected, "Proxy backup changed during capture");
    fs::remove_file(path).context("Cannot remove restored proxy backup; check permissions")
}

fn snapshot(service: &str) -> Result<SystemProxySnapshot> {
    let http = read_macos_proxy(service, "-getwebproxy")?;
    let https = read_macos_proxy(service, "-getsecurewebproxy")?;
    Ok(SystemProxySnapshot {
        service: service.into(),
        http,
        https,
        shared_socks_port: None,
    })
}

fn acquire_lock(dir: &Path) -> Result<Option<ProxyLock>> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join("system_proxy.lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(ProxyLock(file))),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(err)) => Err(err.into()),
    }
}

#[cfg(target_os = "macos")]
fn other_legacy_instance() -> Result<bool> {
    // Older versions did not acquire the lock or record an owner.
    let (status, text) = crate::bounded_command::run(
        std::process::Command::new("/usr/bin/pgrep").args(["-ix", "jetman"]),
    )?;
    ensure!(
        matches!(status.code(), Some(0 | 1)),
        "Cannot check for another JetMan process ({status})"
    );
    let pid = std::process::id().to_string();
    Ok(text.lines().any(|line| line != pid))
}

#[cfg(not(target_os = "macos"))]
fn other_legacy_instance() -> Result<bool> {
    Err(anyhow!("Proxy backup archival requires macOS"))
}

#[cfg(any(target_os = "macos", test))]
fn loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host == "[::1]"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

fn prepare_redirect(
    port: u16,
    mut inspect: impl FnMut() -> Result<(SystemProxySnapshot, [ProxyEndpoint; 2])>,
    before_redirect: impl FnOnce(Option<&str>) -> Result<()>,
) -> Result<(SystemProxySnapshot, Option<String>)> {
    let (snap, global) = inspect()?;
    let upstream = compatible_route(&snap, &global, port)?;
    before_redirect(upstream.as_deref())?;
    // The lock excludes JetMan peers, but not VPNs or edits in System Settings.
    let (current, routes) = inspect()?;
    ensure!(current == snap && routes == global, ProxyConflict);
    Ok((snap, upstream))
}

fn compatible_route(
    snap: &SystemProxySnapshot,
    global: &[ProxyEndpoint; 2],
    port: u16,
) -> Result<Option<String>> {
    let ep = &snap.http;
    if let Some(socks_port) = snap.shared_socks_port {
        ensure!(
            ep.enabled && ep.host == "127.0.0.1" && ep.port == socks_port,
            ProxyConflict
        );
    }
    ensure!(ep.enabled == snap.https.enabled, ProxyConflict);
    for (local, active) in [ep, &snap.https].into_iter().zip(global) {
        if !local.enabled {
            // A dormant server is data to restore, never an upstream to use.
            ensure!(!active.enabled, ProxyConflict);
        } else {
            ensure!(local == ep && local == active, ProxyConflict);
        }
    }
    if !ep.enabled {
        return Ok(None);
    }
    // Same-port aliases can resolve to our listener.
    ensure!(ep.port != port && ep.port != 0, ProxyConflict);
    let host = ep.host.trim_end_matches('.');
    // Avoid URL authority injection and numeric hosts reinterpreted as IPv4.
    ensure!(
        ep.host.parse::<std::net::Ipv4Addr>().is_ok()
            || (ep.host.len() <= 253
                && !ep.host.ends_with("..")
                && host.split('.').all(|label| {
                    (1..=63).contains(&label.len())
                        && !label.starts_with('-')
                        && !label.ends_with('-')
                        && label
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                })
                && host
                    .rsplit('.')
                    .next()
                    .is_some_and(|last| last.starts_with(|c: char| c.is_ascii_alphabetic()))),
        ProxyConflict
    );
    Ok(Some(format!("http://{}:{}", ep.host, ep.port)))
}

#[cfg(target_os = "macos")]
fn preflight() -> Result<(SystemProxySnapshot, [ProxyEndpoint; 2])> {
    let service = detect_macos_primary_service()?;
    let mut snap = snapshot(&service)?;
    let read = |flag| run(NETWORKSETUP, &[flag, &service]);
    snap.shared_socks_port = check_service_policy(
        &read("-getproxyautodiscovery")?,
        &read("-getautoproxyurl")?,
        &read("-getsocksfirewallproxy")?,
    )?;
    let routes = global_routes(
        &run("/usr/sbin/scutil", &["--proxy"])?,
        snap.shared_socks_port,
    )?;
    Ok((snap, routes))
}

#[cfg(not(target_os = "macos"))]
fn preflight() -> Result<(SystemProxySnapshot, [ProxyEndpoint; 2])> {
    Err(anyhow!(
        "Automatic system proxy setup requires macOS. Use Targeted Capture on this OS."
    ))
}

#[cfg(any(target_os = "macos", test))]
fn check_service_policy(discovery: &str, pac: &str, socks: &str) -> Result<Option<u16>> {
    ensure!(
        discovery
            .trim()
            .eq_ignore_ascii_case("Auto Proxy Discovery: Off"),
        ProxyConflict
    );
    let mut states = pac
        .lines()
        .filter_map(|l| l.trim().strip_prefix("Enabled:"));
    ensure!(
        states.next().map(str::trim) == Some("No") && states.next().is_none(),
        ProxyConflict
    );
    let ep = parse_endpoint(socks).map_err(|_| ProxyConflict)?;
    local_socks_port(&ep)
}

fn local_socks_port(ep: &ProxyEndpoint) -> Result<Option<u16>> {
    if !ep.enabled {
        return Ok(None);
    }
    ensure!(ep.host == "127.0.0.1" && ep.port != 0, ProxyConflict);
    Ok(Some(ep.port))
}

fn verify_service_socks(service: &str, expected: Option<u16>) -> Result<()> {
    let ep = read_macos_proxy(service, "-getsocksfirewallproxy")?;
    ensure!(local_socks_port(&ep)? == expected, ProxyConflict);
    Ok(())
}

fn restore(
    dir: &Path,
    backup: &mut Backup,
    authorization: Option<&macos::Authorization>,
) -> Result<bool> {
    restore_with(dir, backup, |backup| {
        macos::restore(dir, backup, authorization)
    })
}

fn stage_backup(dir: &Path, backup: &Backup) -> Result<tempfile::NamedTempFile> {
    let mut file = tempfile::Builder::new().tempfile_in(dir)?;
    file.write_all(&serde_json::to_vec_pretty(backup)?)?;
    file.as_file().sync_all()?;
    Ok(file)
}

fn create_backup(dir: &Path, backup: &Backup) -> Result<()> {
    stage_backup(dir, backup)
        .context("Cannot save proxy backup")?
        .persist_noclobber(dir.join(BACKUP))
        .map_err(|e| e.error)
        .context(
            "Cannot create proxy backup; check permissions or recover the previous backup first",
        )?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn record_restore(dir: &Path, backup: &mut Backup, mask: [bool; 2]) -> Result<()> {
    let path = dir.join(BACKUP);
    let mut saved: Backup = serde_json::from_slice(&read_backup(&path)?)?;
    ensure!(&saved == backup, "Proxy backup changed during capture");
    if saved.restoring != Some(mask) {
        saved.restoring = Some(mask);
        validate_backup(&saved)?;
        stage_backup(dir, &saved)?.persist(path)?;
        *backup = saved;
    }
    Ok(())
}

fn restore_with(
    dir: &Path,
    backup: &mut Backup,
    apply: impl FnOnce(&mut Backup) -> Result<bool>,
) -> Result<bool> {
    validate_backup(backup)?;
    let changed = apply(backup)?;
    finish_backup(dir, backup)?;
    Ok(changed)
}

#[cfg(any(target_os = "macos", test))]
fn should_restore(now: &ProxyEndpoint, old: &ProxyEndpoint, port: Option<u16>) -> bool {
    now != old && owned(now, port)
}

fn owned(now: &ProxyEndpoint, port: Option<u16>) -> bool {
    now.enabled && now.host == "127.0.0.1" && now.port != 0 && port == Some(now.port)
}

#[cfg(target_os = "macos")]
fn run(program: &str, args: &[&str]) -> Result<String> {
    let (status, text) =
        crate::bounded_command::run(std::process::Command::new(program).args(args))?;
    ensure!(
        status.success() && !text.contains("** Error"),
        "{program} {} failed ({status}); check network settings and permissions",
        args[0]
    );
    Ok(text)
}

#[cfg(target_os = "macos")]
const NETWORKSETUP: &str = "/usr/sbin/networksetup";

#[cfg(target_os = "macos")]
fn detect_macos_primary_service() -> Result<String> {
    let order = run(NETWORKSETUP, &["-listnetworkserviceorder"])?;
    let route = run("/sbin/route", &["-n", "get", "default"]);
    if let Ok(route) = &route
        && let Ok(service) = select_service(&order, route, "")
    {
        return Ok(service);
    }
    let nwi = run("/usr/sbin/scutil", &["--nwi"])?;
    select_service(&order, route.as_deref().unwrap_or_default(), &nwi).map_err(|e| match route {
        Err(reason) => anyhow!("{e}; default route unavailable: {reason:#}"),
        Ok(_) => e,
    })
}

#[cfg(any(target_os = "macos", test))]
fn select_service(order: &str, route: &str, nwi: &str) -> Result<String> {
    let primary = route
        .lines()
        .find_map(|l| l.trim().strip_prefix("interface:"))
        .map(str::trim);
    let reachable = nwi
        .lines()
        .find_map(|l| l.trim().strip_prefix("Network interfaces:"))
        .unwrap_or_default();
    let mut service: Option<&str> = None;
    let mut fallback = Vec::new();
    let mut routed = Vec::new();
    for line in order.lines().map(str::trim) {
        if let Some(hardware) = line.strip_prefix("(Hardware Port:") {
            if let Some(name) = service.take()
                && let Some((_, device)) = hardware.rsplit_once("Device:")
                && let Some(device) = device
                    .strip_suffix(')')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                if device.starts_with("utun") {
                    continue;
                }
                if Some(device) == primary {
                    routed.push(name);
                }
                if reachable.split_whitespace().any(|d| d == device) {
                    fallback.push(name);
                }
            }
        } else if !line.is_empty() {
            service = line
                .strip_prefix('(')
                .and_then(|s| s.split_once(") "))
                .filter(|(rank, _)| rank.parse::<usize>().is_ok())
                .map(|(_, name)| name.trim())
                .filter(|name| !name.is_empty() && !name.starts_with('*'));
        }
    }
    let candidates = if routed.is_empty() { fallback } else { routed };
    match candidates.as_slice() {
        [name] => Ok((*name).into()),
        [] => Err(anyhow!(
            "No enabled macOS service matches an active interface. Connect Wi-Fi or Ethernet, check your VPN and retry."
        )),
        _ => Err(anyhow!(
            "Multiple possible macOS services: {}. Disconnect the VPN or leave only one network active and retry.",
            candidates.join(", ")
        )),
    }
}

fn effective_now(port: u16, shared_socks_port: Option<u16>) -> Result<bool> {
    #[cfg(target_os = "macos")]
    {
        Ok(effective(
            &run("/usr/sbin/scutil", &["--proxy"])?,
            port,
            shared_socks_port,
        ))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (port, shared_socks_port);
        Ok(false)
    }
}

#[cfg(any(target_os = "macos", test))]
fn effective(text: &str, port: u16, shared_socks_port: Option<u16>) -> bool {
    port != 0
        && shared_socks_port != Some(port)
        && global_routes(text, shared_socks_port).is_ok_and(|routes| {
            routes
                .iter()
                .all(|ep| ep.enabled && loopback(&ep.host) && ep.port == port)
        })
}

#[cfg(any(target_os = "macos", test))]
fn global_routes(text: &str, shared_socks_port: Option<u16>) -> Result<[ProxyEndpoint; 2]> {
    let fields = global_fields(text)?;
    // Takeover must not bypass a VPN's policy. Restoration, in contrast,
    // only needs to check endpoints that JetMan actually restored.
    for (&key, &value) in &fields {
        if !matches!(key, "HTTPEnable" | "HTTPSEnable" | "SOCKSEnable") && key.ends_with("Enable") {
            ensure!(value == "0", ProxyConflict);
        }
        ensure!(
            !matches!(key, "__SUPPLEMENTAL__" | "ProxyAutoConfigJavaScript"),
            ProxyConflict
        );
    }
    ensure!(
        local_socks_port(&proxy_route(&fields, "SOCKS")?)? == shared_socks_port,
        ProxyConflict
    );
    Ok([
        proxy_route(&fields, "HTTP")?,
        proxy_route(&fields, "HTTPS")?,
    ])
}

#[cfg(any(target_os = "macos", test))]
fn global_fields(text: &str) -> Result<std::collections::HashMap<&str, &str>> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    ensure!(lines.next() == Some("<dictionary> {"), ProxyConflict);
    let mut depth = 1usize;
    let mut fields = std::collections::HashMap::new();
    for line in lines {
        ensure!(depth > 0, ProxyConflict);
        if line == "}" {
            depth -= 1;
            continue;
        }
        if depth == 1 {
            let (key, value) = line.split_once(':').ok_or(ProxyConflict)?;
            let (key, value) = (key.trim(), value.trim());
            ensure!(fields.insert(key, value).is_none(), ProxyConflict);
        }
        if line.ends_with('{') {
            depth += 1;
        }
    }
    ensure!(depth == 0, ProxyConflict);
    Ok(fields)
}

#[cfg(any(target_os = "macos", test))]
fn proxy_route(
    fields: &std::collections::HashMap<&str, &str>,
    scheme: &str,
) -> Result<ProxyEndpoint> {
    let get = |suffix: &str| fields.get(format!("{scheme}{suffix}").as_str()).copied();
    match get("Enable") {
        Some("0") => return Ok(ProxyEndpoint::default()),
        None if get("Proxy").is_none() && get("Port").is_none() => {
            return Ok(ProxyEndpoint::default());
        }
        Some("1") => (),
        _ => return Err(ProxyConflict.into()),
    }
    let host = get("Proxy")
        .filter(|s| !s.is_empty())
        .ok_or(ProxyConflict)?;
    let port = get("Port")
        .and_then(|p| p.parse().ok())
        .filter(|p| *p != 0)
        .ok_or(ProxyConflict)?;
    Ok(ProxyEndpoint {
        enabled: true,
        host: host.into(),
        port,
    })
}

#[cfg(target_os = "macos")]
fn read_macos_proxy(service: &str, flag: &str) -> Result<ProxyEndpoint> {
    parse_endpoint(&run(NETWORKSETUP, &[flag, service])?)
}

#[cfg(any(target_os = "macos", test))]
fn parse_endpoint(text: &str) -> Result<ProxyEndpoint> {
    let field = |key: &str| -> Result<Option<&str>> {
        let mut values = text.lines().filter_map(|l| l.trim().strip_prefix(key));
        let value = values.next().map(str::trim);
        ensure!(values.next().is_none(), ProxyConflict);
        Ok(value)
    };
    let enabled = match field("Enabled:")? {
        Some("Yes") => true,
        Some("No") => false,
        _ => return Err(anyhow!("Cannot read macOS proxy state")),
    };
    ensure!(
        matches!(field("Authenticated Proxy Enabled:")?, None | Some("0")),
        ProxyConflict
    );
    let host = field("Server:")?
        .context("Missing proxy server")?
        .to_owned();
    let port = field("Port:")?
        .context("Missing proxy port")?
        .parse()
        .context("Invalid proxy port")?;
    ensure!(
        !enabled || (!host.is_empty() && port > 0),
        "Invalid enabled proxy endpoint"
    );
    Ok(ProxyEndpoint {
        enabled,
        host,
        port,
    })
}

#[cfg(not(target_os = "macos"))]
fn detect_macos_primary_service() -> Result<String> {
    Err(anyhow!(
        "Automatic system proxy setup requires macOS. Use Targeted Capture on this OS."
    ))
}

#[cfg(not(target_os = "macos"))]
fn read_macos_proxy(_: &str, _: &str) -> Result<ProxyEndpoint> {
    Err(anyhow!("System proxy reads require macOS"))
}

#[cfg(not(target_os = "macos"))]
mod macos {
    use super::*;

    #[derive(Debug)]
    pub(super) struct Authorization;

    impl Authorization {
        pub(super) fn new() -> Result<Self> {
            Err(anyhow!("System proxy changes require macOS"))
        }
    }

    pub(super) fn settings(_: &SystemProxySnapshot) -> Result<NativeSettings> {
        Err(anyhow!("System proxy changes require macOS"))
    }
    pub(super) fn install(
        _: &Authorization,
        _: &Backup,
        _: &ProxyEndpoint,
        _: &mut bool,
        _: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        Err(anyhow!("System proxy changes require macOS"))
    }
    pub(super) fn restore(_: &Path, _: &mut Backup, _: Option<&Authorization>) -> Result<bool> {
        Err(anyhow!("System proxy changes require macOS"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORDER: &str = "An asterisk (*) denotes a disabled service.
        (1) LG Monitor Controls
        (Hardware Port: LG Monitor Controls, Device: usbmodem111)
        (*) Disabled
        (Hardware Port: Ethernet, Device: en1)
        (2) *Also disabled
        (Hardware Port: Ethernet, Device: en2)
        (3) Office (wired)
        (Hardware Port: USB Ethernet, Device: en10)
        (4) Wi-Fi
        (Hardware Port: Wi-Fi, Device: en0)";

    #[test]
    fn vpn_uses_reachable_underlay_only() {
        let route = "  interface: utun13";
        assert_eq!(
            select_service(ORDER, route, "Network interfaces: utun13 en0").unwrap(),
            "Wi-Fi"
        );
        assert!(select_service(ORDER, route, "Network interfaces: utun13 en1 en2 en01").is_err());
        assert!(select_service(ORDER, "", "").is_err());
    }

    #[test]
    fn route_wins_but_ambiguous_fallback_is_refused() {
        let nwi = "Network interfaces: en0 en10";
        assert_eq!(
            select_service(ORDER, "interface: en0", nwi).unwrap(),
            "Wi-Fi"
        );
        for route in ["", "interface: utun13"] {
            assert!(
                select_service(ORDER, route, nwi)
                    .unwrap_err()
                    .to_string()
                    .contains("Multiple")
            );
        }
        assert_eq!(
            select_service(ORDER, "interface: en10", "").unwrap(),
            "Office (wired)"
        );
    }

    #[test]
    fn both_global_proxies_must_match() {
        let config = "<dictionary> {
          HTTPEnable : 1
          HTTPProxy : localhost
          HTTPPort : 8888
          HTTPSEnable : 1
          HTTPSProxy : ::1
          HTTPSPort : 8888
          __SCOPED__ : <dictionary> {
            HTTPSProxy : 127.0.0.1
            HTTPSEnable : 1
          }
        }";
        assert!(effective(config, 8888, None));
        assert!(!effective(config, 8889, None));
        assert!(!effective(
            &config.replace("::1", "proxy.example"),
            8888,
            None
        ));
        assert!(!effective(
            &config.replacen("HTTPSEnable : 1", "HTTPSEnable : 0", 1),
            8888,
            None
        ));
        assert!(!effective(
            &config.replace("HTTPPort : 8888", "HTTPPort : 9999"),
            8888,
            None
        ));
        assert!(!effective("", 8888, None));
    }

    #[test]
    fn incompatible_service_and_global_policies_are_conflicts() {
        let off = "Auto Proxy Discovery: Off";
        let no = "Enabled: No\nServer:\nPort: 0";
        check_service_policy(off, "URL: (null)\nEnabled: No", no).unwrap();
        for (discovery, pac, socks) in [
            ("Auto Proxy Discovery: On", no, no),
            (off, "Enabled: Yes", no),
            (off, no, "Enabled: Yes"),
            (off, "", no),
        ] {
            assert!(
                check_service_policy(discovery, pac, socks)
                    .unwrap_err()
                    .is::<ProxyConflict>()
            );
        }
        for field in [
            "SOCKSEnable : 1",
            "ProxyAutoConfigEnable : 1",
            "ProxyAutoDiscoveryEnable : 1",
            "HTTPEnable : 1",
            "HTTPSEnable : unknown",
            "HTTPEnable : 1\nHTTPEnable : 0",
            "__SUPPLEMENTAL__ : <array> {\n}",
        ] {
            assert!(
                global_routes(&format!("<dictionary> {{\n{field}\n}}"), None)
                    .unwrap_err()
                    .is::<ProxyConflict>()
            );
        }
        for bad in ["", "<dictionary> {", "<dictionary> {\n}\n}"] {
            assert!(global_routes(bad, None).is_err());
        }
    }

    #[test]
    fn shared_local_proxy_is_chained_only_with_matching_service_and_global_routes() -> Result<()> {
        let local = "Enabled: Yes\nServer: 127.0.0.1\nPort: 7897\nAuthenticated Proxy Enabled: 0";
        let policy =
            |socks: &str| check_service_policy("Auto Proxy Discovery: Off", "Enabled: No", socks);
        let socks = policy(local)?;
        assert_eq!(socks, Some(7897));
        assert!(policy(&local.replace("127.0.0.1", "proxy.example")).is_err());
        assert!(policy(&local.replace("Enabled: 0", "Enabled: 1")).is_err());
        let ep = parse_endpoint(local)?;
        let snap = SystemProxySnapshot {
            service: "Wi-Fi".into(),
            http: ep.clone(),
            https: ep,
            shared_socks_port: socks,
        };
        let config = |web_port, socks_port| {
            format!(
                "<dictionary> {{\nHTTPEnable : 1\nHTTPProxy : 127.0.0.1\nHTTPPort : {web_port}\n\
             HTTPSEnable : 1\nHTTPSProxy : 127.0.0.1\nHTTPSPort : {web_port}\n\
             SOCKSEnable : 1\nSOCKSProxy : 127.0.0.1\nSOCKSPort : {socks_port}\n}}"
            )
        };
        let before = config(7897, 7897);
        let routes = global_routes(&before, socks)?;
        let (_, hint) = prepare_redirect(
            8888,
            || Ok((snap.clone(), routes.clone())),
            |hint| {
                assert_eq!(hint, Some("http://127.0.0.1:7897"));
                Ok(())
            },
        )?;
        assert_eq!(hint.as_deref(), Some("http://127.0.0.1:7897"));
        assert!(compatible_route(&snap, &routes, 7897).is_err());
        assert!(global_routes(&before, None).is_err());
        assert!(global_routes(&config(7897, 1080), socks).is_err());
        assert!(
            global_routes(
                &before.replace("SOCKSProxy : 127.0.0.1", "SOCKSProxy : proxy.example"),
                socks
            )
            .is_err()
        );
        assert!(
            global_routes(&before.replace("SOCKSEnable : 1", "SOCKSEnable : 0"), socks).is_err()
        );
        assert!(
            global_routes(
                &before.replace("SOCKSEnable", "ProxyAutoConfigEnable : 1\nSOCKSEnable"),
                socks
            )
            .is_err()
        );
        let after = config(8888, 7897);
        assert!(effective(&after, 8888, socks));
        assert!(!effective(&after, 8888, None));
        assert!(!effective(&config(8888, 1080), 8888, socks));
        assert!(!effective(&before, 7897, socks));
        let mut different = snap.clone();
        different.shared_socks_port = Some(1080);
        assert!(compatible_route(&different, &routes, 8888).is_err());
        let only_socks = SystemProxySnapshot {
            shared_socks_port: socks,
            ..Default::default()
        };
        assert!(compatible_route(&only_socks, &Default::default(), 8888).is_err());
        let mut changed = snap.clone();
        changed.shared_socks_port = None;
        let mut probes = [snap, changed].into_iter();
        assert!(
            prepare_redirect(
                8888,
                || Ok((probes.next().unwrap(), routes.clone())),
                |_| Ok(())
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn refuse_mixed_routes_self_loops_and_unsafe_hosts_before_callback() {
        let direct = ProxyEndpoint::default();
        let upstream = |host: &str, port| ProxyEndpoint {
            enabled: true,
            host: host.into(),
            port,
        };
        let proxy = upstream("proxy.example", 3128);
        let other = upstream("another.example", 3128);
        let refuse = |http: &ProxyEndpoint, https: &ProxyEndpoint, global: [ProxyEndpoint; 2]| {
            let snap = SystemProxySnapshot {
                http: http.clone(),
                https: https.clone(),
                ..Default::default()
            };
            let err = prepare_redirect(
                8888,
                || Ok((snap.clone(), global.clone())),
                |_| panic!("unexpected callback"),
            )
            .unwrap_err();
            assert!(err.downcast_ref::<ProxyConflict>().is_some());
        };
        let empty = [direct.clone(), direct.clone()];
        for (http, https) in [(&direct, &proxy), (&proxy, &direct), (&proxy, &other)] {
            refuse(http, https, [http.clone(), https.clone()]);
            refuse(&direct, &direct, [http.clone(), https.clone()]);
        }
        refuse(&proxy, &proxy, empty.clone());
        refuse(&proxy, &proxy, [other.clone(), other]);
        for host in ["127.0.0.1", "LOCALHOST.", "::1", "alias.example"] {
            let ep = upstream(host, 8888);
            refuse(&ep, &ep, [ep.clone(), ep.clone()]);
        }
        for host in ["a@b", "proxy/path", "127.1", "a:90", "a?b"] {
            let ep = upstream(host, 3128);
            refuse(&ep, &ep, [ep.clone(), ep.clone()]);
        }
    }

    #[test]
    fn dormant_addresses_are_preserved_but_never_used_as_upstreams() -> Result<()> {
        let dormant = parse_endpoint("Enabled: No\nServer: 127.0.0.1\nPort: 52199")?;
        let off = global_routes("<dictionary> {\nHTTPEnable : 0\nHTTPSEnable : 0\n}", None)?;
        for https in [
            dormant.clone(),
            ProxyEndpoint::default(),
            parse_endpoint("Enabled: No\nServer: proxy.example\nPort: 3128")?,
        ] {
            let snap = SystemProxySnapshot {
                service: "Wi-Fi".into(),
                http: dormant.clone(),
                https,
                shared_socks_port: None,
            };
            let (saved, hint) = prepare_redirect(
                8888,
                || Ok((snap.clone(), off.clone())),
                |url| {
                    assert_eq!(url, None);
                    Ok(())
                },
            )?;
            assert_eq!(saved, snap);
            assert_eq!(hint, None);
            let active = ProxyEndpoint {
                enabled: true,
                ..dormant.clone()
            };
            assert!(compatible_route(&snap, &[active.clone(), active], 8888).is_err());
        }
        Ok(())
    }

    #[test]
    fn http_default_port_is_safe_unless_it_matches_the_listener() {
        let ep = parse_endpoint("Enabled: Yes\nServer: proxy.example\nPort: 80").unwrap();
        let snap = SystemProxySnapshot {
            http: ep.clone(),
            https: ep.clone(),
            ..Default::default()
        };
        let global = [ep.clone(), ep];
        let route = |port| compatible_route(&snap, &global, port);
        assert_eq!(
            route(8888).unwrap().as_deref(),
            Some("http://proxy.example:80")
        );
        assert!(route(80).unwrap_err().is::<ProxyConflict>());
    }

    #[test]
    fn callback_precedes_final_check_and_can_abort_redirect() {
        let global = global_routes(
            "<dictionary> {
            HTTPEnable : 1
            HTTPProxy : proxy.example
            HTTPPort : 3128
            HTTPSEnable : 1
            HTTPSProxy : proxy.example
            HTTPSPort : 3128
        }",
            None,
        )
        .unwrap();
        let snap = SystemProxySnapshot {
            service: "Wi-Fi".into(),
            http: global[0].clone(),
            https: global[1].clone(),
            shared_socks_port: None,
        };
        let calls = std::cell::Cell::new(0);
        let inspect = || {
            calls.set(calls.get() + 1);
            Ok((snap.clone(), global.clone()))
        };
        let expected = Some("http://proxy.example:3128");
        let (_, hint) = prepare_redirect(8888, inspect, |url| {
            assert_eq!(calls.get(), 1);
            assert_eq!(url, expected);
            Ok(())
        })
        .unwrap();
        assert_eq!(calls.get(), 2);
        assert_eq!(hint.as_deref(), expected);
        calls.set(0);
        let err = prepare_redirect(8888, inspect, |_| Err(anyhow!("callback failed"))).unwrap_err();
        assert_eq!(err.to_string(), "callback failed");
        assert_eq!(calls.get(), 1);
        let mut direct = SystemProxySnapshot::default();
        direct.https.host = "127.0.0.1".into();
        direct.https.port = 8888;
        let empty = global_routes("<dictionary> {\nSOCKSEnable : 0\n}", None).unwrap();
        let (_, hint) = prepare_redirect(
            8888,
            || Ok((direct.clone(), empty.clone())),
            |url| {
                assert!(url.is_none());
                Ok(())
            },
        )
        .unwrap();
        assert!(hint.is_none());
        let mut states = [(direct, empty), (snap, global)].into_iter();
        let err = prepare_redirect(
            8888,
            || Ok(states.next().unwrap()),
            |url| {
                assert_eq!(url, None);
                Ok(())
            },
        )
        .unwrap_err();
        assert!(err.is::<ProxyConflict>());
        assert!(states.next().is_none());
    }

    #[test]
    fn fail_closed_on_unusable_snapshot() {
        assert_eq!(
            parse_endpoint("Enabled: No\nServer:\nPort: 0").unwrap(),
            ProxyEndpoint::default()
        );
        for bad in [
            "",
            "Enabled: No",
            "Enabled: Yes\nServer:\nPort: 0",
            "Enabled: No\nServer:\nPort: bad",
            "Enabled: No\nEnabled: Yes\nServer:\nPort: 0",
            "Enabled: Yes\nServer: proxy\nPort: 80\nAuthenticated Proxy Enabled: 1",
        ] {
            assert!(parse_endpoint(bad).is_err());
        }
    }

    #[test]
    fn initial_backup_is_complete_before_publication_and_never_clobbers() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let path = dir.join(BACKUP);
        let backup = Backup {
            original: SystemProxySnapshot {
                service: "Wi-Fi".into(),
                ..Default::default()
            },
            jetman_port: Some(8888),
            native: None,
            restoring: None,
        };
        let staged = stage_backup(dir, &backup)?;
        assert!(!path.exists());
        assert_eq!(
            serde_json::from_slice::<Backup>(&read_backup(staged.path())?)?,
            backup
        );
        drop(staged);
        fs::write(&path, b"previous")?;
        assert!(create_backup(dir, &backup).is_err());
        assert_eq!(read_backup(&path)?, b"previous");
        assert_eq!(fs::read_dir(dir)?.count(), 1);
        fs::remove_file(&path)?;
        create_backup(dir, &backup)?;
        assert_eq!(
            serde_json::from_slice::<Backup>(&read_backup(&path)?)?,
            backup
        );
        Ok(())
    }

    #[test]
    fn failed_restore_retains_backup_until_success_or_no_owned_endpoints() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let path = dir.join(BACKUP);
        let mut backup = Backup {
            original: SystemProxySnapshot {
                service: "Wi-Fi".into(),
                ..Default::default()
            },
            jetman_port: Some(8888),
            native: None,
            restoring: None,
        };
        let bytes = serde_json::to_vec(&backup)?;
        for changed in [true, false] {
            fs::write(&path, &bytes)?;
            let err = restore_with(dir, &mut backup, |_| Err(anyhow!("apply failed"))).unwrap_err();
            assert_eq!(err.to_string(), "apply failed");
            assert_eq!(read_backup(&path)?, bytes);
            let mut pending = serde_json::from_slice(&read_backup(&path)?)?;
            let result = restore_with(dir, &mut pending, |saved| {
                assert_eq!(saved.jetman_port, Some(8888));
                assert!(saved.native.is_none());
                Ok(changed)
            })?;
            assert_eq!(result, changed);
            assert!(!SystemProxyManager::pending_recovery(dir));
        }
        Ok(())
    }

    #[test]
    fn restore_only_owned_endpoints_and_read_legacy_backups() {
        let legacy: Backup =
            serde_json::from_slice(&serde_json::to_vec(&SystemProxySnapshot::default()).unwrap())
                .unwrap();
        assert_eq!(legacy.jetman_port, None);
        let old = &legacy.original.http;
        let mut current = parse_endpoint("Enabled: Yes\nServer: 127.0.0.1\nPort: 8888").unwrap();
        assert!(should_restore(&current, old, Some(8888)));
        assert!(!should_restore(&current, old, None));
        assert!(!should_restore(&current, old, Some(7777)));
        assert!(!should_restore(&current, &current, Some(8888)));
        current.enabled = false;
        assert!(!should_restore(&current, old, Some(8888)));
        current.enabled = true;
        current.host = "other.example".into();
        assert!(!should_restore(&current, old, None));
        assert!(!should_restore(&current, old, Some(8888)));
    }

    #[test]
    fn lock_releases_on_session_end_while_a_duplicate_handle_is_open() {
        let dir = tempfile::tempdir().unwrap();
        let lock = recovery_lock(dir.path()).unwrap();
        let duplicate = lock.0.try_clone().unwrap();
        assert!(acquire_lock(dir.path()).unwrap().is_none());
        drop(lock);
        let next = recovery_lock(dir.path()).unwrap();
        drop(duplicate);
        assert!(acquire_lock(dir.path()).unwrap().is_none());
        drop(next);
        assert!(acquire_lock(dir.path()).unwrap().is_some());
    }

    #[test]
    fn unresolved_files_survive_retry_and_archive_without_clobbering() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let path = dir.join(BACKUP);
        let legacy = serde_json::to_vec(&SystemProxySnapshot {
            service: "Wi-Fi".into(),
            ..Default::default()
        })
        .unwrap();
        assert!(!SystemProxyManager::pending_recovery(dir));
        for bytes in [b"broken".as_slice(), &legacy] {
            fs::write(&path, bytes).unwrap();
            assert!(SystemProxyManager::pending_recovery(dir));
            let lock = recovery_lock(dir).unwrap();
            assert!(SystemProxyManager::recover_stale_backup(dir).is_err());
            assert!(archive_with(dir, || panic!(), |_| panic!()).is_err());
            drop(lock);
            assert!(SystemProxyManager::recover_stale_backup(dir).is_err());
            assert!(archive_with(dir, || Ok(true), |_| panic!()).is_err());
            assert!(archive_with(dir, || Err(anyhow!("timeout")), |_| panic!()).is_err());
            assert_eq!(fs::read(&path).unwrap(), bytes);
            archive_with(dir, || Ok(false), |_| panic!()).unwrap();
            assert!(!SystemProxyManager::pending_recovery(dir));
        }
        let archived: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("system_proxy_archive_")
            })
            .map(|e| fs::read(e.path()).unwrap())
            .collect();
        assert_eq!(archived.len(), 2);
        assert!(archived.contains(&legacy) && archived.contains(&b"broken".to_vec()));
    }

    #[test]
    fn archive_checks_both_endpoints_even_with_partial_snapshot() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::write(
            dir.join(BACKUP),
            br#"{"service":"Wi-Fi","jetman_port":8888}"#,
        )
        .unwrap();
        let ours = parse_endpoint("Enabled: Yes\nServer: 127.0.0.1\nPort: 8888").unwrap();
        for secure in [false, true] {
            let err = archive_with(
                dir,
                || Ok(false),
                |service| {
                    assert_eq!(service, "Wi-Fi");
                    let mut now = SystemProxySnapshot::default();
                    if secure {
                        now.https = ours.clone();
                    } else {
                        now.http = ours.clone();
                    }
                    Ok(now)
                },
            )
            .unwrap_err();
            assert!(err.to_string().contains("8888"), "{err:#}");
        }
        assert!(archive_with(dir, || Ok(false), |_| Err(anyhow!("unavailable"))).is_err());
        assert!(SystemProxyManager::pending_recovery(dir));
        archive_with(dir, || Ok(false), |_| Ok(SystemProxySnapshot::default())).unwrap();
        assert!(!SystemProxyManager::pending_recovery(dir));
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "read-only diagnostic requiring an active macOS network service"]
    fn local_read_only_preflight() -> Result<()> {
        let (snap, hint) = prepare_redirect(8888, preflight, |_| Ok(()))?;
        macos::settings(&snap)?;
        println!(
            "Native settings match; HTTP enabled: {}, HTTPS enabled: {}, upstream: {}, tunnel policy: {}",
            snap.http.enabled,
            snap.https.enabled,
            hint.is_some(),
            SystemProxyManager::vpn_manages_proxy()
        );
        Ok(())
    }
}
