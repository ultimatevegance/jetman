//! Change the HTTP and HTTPS endpoints in one SystemConfiguration transaction.
//! `networksetup -setwebproxy` would turn a saved, disabled proxy on while
//! restoring its address. The native dictionary lets us restore it atomically.
use super::*;
use core_foundation::{
    array::CFArray,
    base::{CFType, CFTypeRef, TCFType},
    dictionary::{CFDictionary, CFDictionaryCreateMutableCopy, CFMutableDictionary},
    number::CFNumber,
    string::CFString,
};
use security_framework_sys::authorization::{
    AuthorizationCreate, AuthorizationFree, AuthorizationRef, errAuthorizationCanceled,
    errAuthorizationDenied, errAuthorizationInteractionNotAllowed,
};
use std::ptr::{null, null_mut};
use system_configuration_sys::{
    dynamic_store::SCDynamicStoreCopyValue, network_configuration::*, preferences::*,
    schema_definitions::kSCEntNetProxies,
};

type Config = CFDictionary<CFString, CFType>;
type MutableConfig = CFMutableDictionary<CFString, CFType>;
const SCHEMES: [&str; 2] = ["HTTP", "HTTPS"];

unsafe extern "C" {
    fn SCError() -> i32;
}

fn network_error(operation: &str, code: i32) -> anyhow::Error {
    // kSCStatusAccessError in SystemConfiguration.h. Security can also
    // return an Authorization Services status directly.
    if [
        1003,
        errAuthorizationCanceled,
        errAuthorizationDenied,
        errAuthorizationInteractionNotAllowed,
    ]
    .contains(&code)
    {
        anyhow!(ProxyAuthorizationDenied).context(format!("{operation} ({code})"))
    } else {
        anyhow!("{operation} ({code})")
    }
}

/// One Authorization Services handle per capture. macOS decides when to
/// prompt again. No credentials or rights are persisted in the backup.
#[derive(Debug)]
pub(super) struct Authorization(AuthorizationRef);

// SAFETY: Authorization Services handles are process-local and have no
// thread affinity. The manager moves exclusive ownership; it does not
// expose the pointer or allow concurrent access to the handle.
unsafe impl Send for Authorization {}

impl Authorization {
    pub(super) fn new() -> Result<Self> {
        let mut auth = null_mut();
        let status = unsafe { AuthorizationCreate(null(), null(), 0, &mut auth) };
        ensure!(
            status == 0 && !auth.is_null(),
            network_error("Cannot create macOS authorization", status)
        );
        Ok(Self(auth))
    }
}

impl Drop for Authorization {
    fn drop(&mut self) {
        unsafe { AuthorizationFree(self.0, 0) };
    }
}

struct LockedPreferences<'a> {
    prefs: CFType,
    // Keep the authorization alive until after unlocking and releasing prefs.
    _authorization: &'a Authorization,
}

impl Drop for LockedPreferences<'_> {
    fn drop(&mut self) {
        unsafe { SCPreferencesUnlock(self.prefs.as_CFTypeRef()) };
    }
}

/// Call only for Create/Copy functions returning a retained CF object.
unsafe fn retained(ptr: CFTypeRef) -> Result<CFType> {
    ensure!(!ptr.is_null(), "Cannot access macOS network preferences");
    Ok(unsafe { CFType::wrap_under_create_rule(ptr) })
}

fn read_preferences() -> Result<CFType> {
    let name = CFString::new("JetMan");
    unsafe {
        retained(SCPreferencesCreate(
            null(),
            name.as_concrete_TypeRef(),
            null(),
        ))
    }
}

fn dictionary(value: &CFType) -> Option<Config> {
    let dict = value.downcast::<CFDictionary>()?;
    // All dictionaries in a SystemConfiguration property list have string
    // keys. Keep values untyped until each individual lookup is checked.
    Some(unsafe { Config::wrap_under_get_rule(dict.as_concrete_TypeRef()) })
}

fn network_state(key: &str) -> Option<Config> {
    let key = CFString::new(key);
    let value =
        unsafe { retained(SCDynamicStoreCopyValue(null(), key.as_concrete_TypeRef())).ok()? };
    dictionary(&value)
}

pub(super) fn vpn_manages_proxy() -> bool {
    primary_has_tunnel_policy(network_state)
}

fn primary_has_tunnel_policy(read: impl Fn(&str) -> Option<Config>) -> bool {
    // IPv4 and IPv6 may have different primaries, e.g. Wi-Fi and a tunnel.
    ["State:/Network/Global/IPv4", "State:/Network/Global/IPv6"]
        .into_iter()
        .filter_map(&read)
        .any(|primary| has_scoped_tunnel_policy(&primary, &read))
}

fn has_scoped_tunnel_policy(primary: &Config, read: &impl Fn(&str) -> Option<Config>) -> bool {
    // An active utun alone is not evidence that a VPN controls proxies.
    // Check the primary service and its actual scoped proxy policy. A VPN
    // service can be entirely dynamic, with no editable Setup: entry.
    let field = |key: &str| {
        primary
            .find(CFString::new(key))?
            .downcast::<CFString>()
            .map(|value| value.to_string())
    };
    let (Some(interface), Some(service)) = (field("PrimaryInterface"), field("PrimaryService"))
    else {
        return false;
    };
    if !interface
        .strip_prefix("utun")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        || service.is_empty()
        || service.contains('/')
    {
        return false;
    }
    let Some(policy) = read(&format!("State:/Network/Service/{service}/Proxies")) else {
        return false;
    };
    if policy.is_empty() {
        return false;
    }
    let nested = |config: Config, key: &str| {
        let field = config.find(CFString::new(key))?;
        dictionary(&field)
    };
    read("State:/Network/Global/Proxies")
        .and_then(|global| nested(global, "__SCOPED__"))
        .and_then(|scoped| nested(scoped, &interface))
        .is_some_and(|scope| !scope.is_empty())
}

impl<'a> LockedPreferences<'a> {
    fn open(authorization: &'a Authorization) -> Result<Self> {
        let name = CFString::new("JetMan");
        let prefs = unsafe {
            let raw = SCPreferencesCreateWithAuthorization(
                null(),
                name.as_concrete_TypeRef(),
                null(),
                authorization.0,
            );
            ensure!(
                !raw.is_null(),
                network_error("Cannot open network settings", SCError())
            );
            retained(raw)?
        };
        ensure!(
            unsafe { SCPreferencesLock(prefs.as_CFTypeRef(), 0) } != 0,
            network_error("Cannot lock network settings", unsafe { SCError() })
        );
        Ok(Self {
            prefs,
            _authorization: authorization,
        })
    }

    fn commit(&self, protocol: &CFType, config: &Config, committed: &mut bool) -> Result<()> {
        let prefs = self.prefs.as_CFTypeRef();
        ensure!(
            unsafe {
                SCNetworkProtocolSetConfiguration(
                    protocol.as_CFTypeRef(),
                    config.as_concrete_TypeRef(),
                )
            } != 0,
            "Cannot update the proxy protocol"
        );
        ensure!(
            unsafe { SCPreferencesCommitChanges(prefs) } != 0,
            network_error("Cannot save macOS proxy settings", unsafe { SCError() })
        );
        // Past this point even an Apply failure needs rollback.
        *committed = true;
        self.apply()
    }

    fn apply(&self) -> Result<()> {
        ensure!(
            unsafe { SCPreferencesApplyChanges(self.prefs.as_CFTypeRef()) } != 0,
            network_error("Cannot apply macOS proxy settings", unsafe { SCError() })
        );
        Ok(())
    }
}

fn current_service(prefs: &CFType, name: &str) -> Result<CFType> {
    let set = unsafe { retained(SCNetworkSetCopyCurrent(prefs.as_CFTypeRef()))? };
    let array = unsafe { SCNetworkSetCopyServices(set.as_CFTypeRef()) };
    ensure!(!array.is_null(), "Cannot list network services");
    let services = unsafe { CFArray::<CFType>::wrap_under_create_rule(array) };
    let mut found = None;
    for service in services.iter() {
        let ptr = service.as_CFTypeRef();
        let service_name = unsafe { SCNetworkServiceGetName(ptr) };
        if !service_name.is_null() && unsafe { CFString::wrap_under_get_rule(service_name) } == name
        {
            ensure!(
                found.is_none() && unsafe { SCNetworkServiceGetEnabled(ptr) } != 0,
                ProxyConflict
            );
            found = Some((*service).clone());
        }
    }
    found.context("Network service is no longer available")
}

fn service_id(service: &CFType) -> Result<String> {
    let id = unsafe { SCNetworkServiceGetServiceID(service.as_CFTypeRef()) };
    ensure!(!id.is_null(), ProxyConflict);
    Ok(unsafe { CFString::wrap_under_get_rule(id) }.to_string())
}

fn proxy_protocol(service: &CFType) -> Result<CFType> {
    unsafe {
        retained(SCNetworkServiceCopyProtocol(
            service.as_CFTypeRef(),
            kSCEntNetProxies,
        ))
    }
}

fn configuration(protocol: &CFType) -> Result<Config> {
    let dict = unsafe { SCNetworkProtocolGetConfiguration(protocol.as_CFTypeRef()) };
    ensure!(!dict.is_null(), "Cannot read proxy configuration");
    Ok(unsafe { Config::wrap_under_get_rule(dict) })
}

fn number(config: &Config, key: &str) -> Result<Option<i64>> {
    config
        .find(CFString::new(key))
        .map(|v| {
            v.downcast::<CFNumber>()
                .and_then(|n| n.to_i64())
                .ok_or_else(|| anyhow!(ProxyConflict))
        })
        .transpose()
}

fn endpoint(config: &Config, scheme: &str) -> Result<(ProxyEndpoint, MissingKeys)> {
    let enabled = number(config, &format!("{scheme}Enable"))?;
    ensure!(matches!(enabled, None | Some(0 | 1)), ProxyConflict);
    let host = config
        .find(CFString::new(&format!("{scheme}Proxy")))
        .map(|v| {
            v.downcast::<CFString>()
                .map(|s| s.to_string())
                .ok_or(ProxyConflict)
        })
        .transpose()?;
    let port = number(config, &format!("{scheme}Port"))?;
    let missing = MissingKeys {
        enabled: enabled.is_none(),
        host: host.is_none(),
        port: port.is_none(),
    };
    Ok((
        ProxyEndpoint {
            enabled: enabled == Some(1),
            host: host.unwrap_or_default(),
            port: port
                .unwrap_or_default()
                .try_into()
                .map_err(|_| ProxyConflict)?,
        },
        missing,
    ))
}

fn set_endpoint(
    config: &mut MutableConfig,
    scheme: &str,
    ep: &ProxyEndpoint,
    missing: MissingKeys,
) {
    for (suffix, absent, value) in [
        (
            "Enable",
            missing.enabled,
            CFNumber::from(i32::from(ep.enabled)).as_CFType(),
        ),
        ("Proxy", missing.host, CFString::new(&ep.host).as_CFType()),
        (
            "Port",
            missing.port,
            CFNumber::from(i32::from(ep.port)).as_CFType(),
        ),
    ] {
        let key = CFString::new(&format!("{scheme}{suffix}"));
        if absent {
            config.remove(key);
        } else {
            config.set(key, value);
        }
    }
}

fn mutable_copy(config: &Config) -> Result<MutableConfig> {
    let copy = unsafe { CFDictionaryCreateMutableCopy(null(), 0, config.as_concrete_TypeRef()) };
    ensure!(!copy.is_null(), "Cannot copy network preferences");
    Ok(unsafe { MutableConfig::wrap_under_create_rule(copy) })
}

fn validate_original(config: &Config, snap: &SystemProxySnapshot) -> Result<[MissingKeys; 2]> {
    for key in ["ProxyAutoConfigEnable", "ProxyAutoDiscoveryEnable"] {
        ensure!(number(config, key)?.unwrap_or(0) == 0, ProxyConflict);
    }
    let (http, first) = endpoint(config, "HTTP")?;
    let (https, second) = endpoint(config, "HTTPS")?;
    ensure!(snap.http == http && snap.https == https, ProxyConflict);
    let (socks, _) = endpoint(config, "SOCKS")?;
    ensure!(
        local_socks_port(&socks)? == snap.shared_socks_port,
        ProxyConflict
    );
    ensure!(
        !socks.enabled || (socks == http && socks == https),
        ProxyConflict
    );
    Ok([first, second])
}

pub(super) fn settings(snap: &SystemProxySnapshot) -> Result<NativeSettings> {
    let prefs = read_preferences()?;
    let service = current_service(&prefs, &snap.service)?;
    let protocol = proxy_protocol(&service)?;
    ensure!(
        unsafe { SCNetworkProtocolGetEnabled(protocol.as_CFTypeRef()) } != 0,
        ProxyConflict
    );
    Ok(NativeSettings {
        service_id: service_id(&service)?,
        missing: validate_original(&configuration(&protocol)?, snap)?,
    })
}

fn replacement(config: &Config, backup: &Backup, target: &ProxyEndpoint) -> Result<Config> {
    let expected = backup
        .native
        .as_ref()
        .context("Missing network service ID")?;
    ensure!(
        validate_original(config, &backup.original)? == expected.missing,
        ProxyConflict
    );
    let mut next = mutable_copy(config)?;
    for scheme in SCHEMES {
        set_endpoint(&mut next, scheme, target, MissingKeys::default());
    }
    Ok(next.to_immutable())
}

pub(super) fn install(
    authorization: &Authorization,
    backup: &Backup,
    target: &ProxyEndpoint,
    committed: &mut bool,
    before_commit: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let locked = LockedPreferences::open(authorization)?;
    let service = current_service(&locked.prefs, &backup.original.service)?;
    let expected = backup
        .native
        .as_ref()
        .context("Missing network service ID")?;
    ensure!(service_id(&service)? == expected.service_id, ProxyConflict);
    let protocol = proxy_protocol(&service)?;
    ensure!(
        unsafe { SCNetworkProtocolGetEnabled(protocol.as_CFTypeRef()) } != 0,
        ProxyConflict
    );
    let next = replacement(&configuration(&protocol)?, backup, target)?;
    before_commit()?;
    locked.commit(&protocol, &next, committed)
}

fn saved_protocol(prefs: &CFType, backup: &Backup) -> Result<(String, CFType)> {
    let service = if let Some(native) = &backup.native {
        let id = CFString::new(&native.service_id);
        unsafe {
            retained(SCNetworkServiceCopy(
                prefs.as_CFTypeRef(),
                id.as_concrete_TypeRef(),
            ))?
        }
    } else {
        current_service(prefs, &backup.original.service)?
    };
    let id = service_id(&service)?;
    if let Some(native) = &backup.native {
        ensure!(id == native.service_id, ProxyConflict);
    }
    Ok((id, proxy_protocol(&service)?))
}

struct RestorePlan {
    expected: Config,
    mask: [bool; 2],
    needs_commit: bool,
}

fn restored(config: &Config, backup: &Backup) -> Result<Option<RestorePlan>> {
    let mut next = mutable_copy(config)?;
    let mut changed = false;
    let mut mask = backup.restoring.unwrap_or_default();
    for (index, (scheme, old)) in SCHEMES
        .into_iter()
        .zip([&backup.original.http, &backup.original.https])
        .enumerate()
    {
        let (now, presence) = endpoint(config, scheme)?;
        let missing = backup
            .native
            .as_ref()
            .map(|s| s.missing[index])
            .unwrap_or_default();
        if should_restore(&now, old, backup.jetman_port) {
            // A retry must never acquire an endpoint skipped as an external edit.
            ensure!(backup.restoring.is_none() || mask[index], ProxyConflict);
            set_endpoint(&mut next, scheme, old, missing);
            mask[index] = true;
            changed = true;
        } else if mask[index] {
            // An interrupted restore can leave saved values on disk. Refuse
            // to overwrite a subsequent edit or accept a partial restore.
            ensure!(&now == old && presence == missing, ProxyConflict);
        }
    }
    Ok(
        (changed || backup.restoring.is_some()).then(|| RestorePlan {
            expected: next.to_immutable(),
            mask,
            needs_commit: changed,
        }),
    )
}

fn verify_restore(actual: &Config, expected: &Config) -> Result<()> {
    for scheme in SCHEMES {
        ensure!(
            endpoint(actual, scheme)? == endpoint(expected, scheme)?,
            "macOS did not restore {scheme}"
        );
    }
    Ok(())
}

fn verify_global_restore(
    backup: &Backup,
    mut read: impl FnMut() -> Result<String>,
    mut wait: impl FnMut(std::time::Duration),
) -> Result<()> {
    // An external proxy manager can replace one or both saved endpoints
    // before the dynamic store catches up. The write mask limits what we
    // may edit, not which routes can still reach our listener.
    let mask = backup.restoring.unwrap_or([true; 2]);
    let port = backup.jetman_port.context("Missing JetMan port")?;
    for attempt in 0..=5 {
        if attempt > 0 {
            wait(std::time::Duration::from_millis(100));
        }
        let state = read()?;
        let fields = global_fields(&state).context("Cannot verify effective macOS proxies")?;
        let mut still_active = false;
        for (scheme, affected) in SCHEMES.into_iter().zip(mask) {
            match proxy_route(&fields, scheme) {
                Ok(ep) => still_active |= ep.enabled && ep.port == port && loopback(&ep.host),
                Err(err) if affected => return Err(err),
                Err(_) => (),
            }
        }
        if !still_active {
            return Ok(());
        }
    }
    Err(anyhow!(
        "macOS still routes traffic to JetMan on port {port}. Check Proxies and retry recovery."
    ))
}

pub(super) fn restore(
    dir: &Path,
    backup: &mut Backup,
    authorization: Option<&Authorization>,
) -> Result<bool> {
    let changed = restore_preferences(dir, backup, authorization)?;
    // All paths, including a no-op after another app took over, must pass
    // this check before releasing our backup and temporary upstream.
    verify_global_restore(
        backup,
        || run("/usr/sbin/scutil", &["--proxy"]),
        std::thread::sleep,
    )?;
    Ok(changed)
}

fn restore_preferences(
    dir: &Path,
    backup: &mut Backup,
    authorization: Option<&Authorization>,
) -> Result<bool> {
    // Stale backups often belong to settings already changed by the user.
    // Avoid asking for authorization if none of our endpoints remain.
    let (id, initial) = saved_protocol(&read_preferences()?, backup)?;
    let current = configuration(&initial)?;
    let Some(initial_plan) = restored(&current, backup)? else {
        return Ok(false);
    };
    let recovery_authorization;
    let authorization = if let Some(existing) = authorization {
        existing
    } else {
        recovery_authorization = Authorization::new()?;
        &recovery_authorization
    };
    let locked = LockedPreferences::open(authorization)?;
    let (locked_id, protocol) = saved_protocol(&locked.prefs, backup)?;
    ensure!(locked_id == id, ProxyConflict);
    let Some(plan) = restored(&configuration(&protocol)?, backup)? else {
        return Ok(false);
    };
    for (before, after) in initial_plan.mask.into_iter().zip(plan.mask) {
        ensure!(before || !after, ProxyConflict);
    }
    record_restore(dir, backup, plan.mask)?;
    if plan.needs_commit {
        locked.commit(&protocol, &plan.expected, &mut false)?;
    } else {
        locked.apply()?;
    }
    let (actual_id, actual) = saved_protocol(&read_preferences()?, backup)?;
    ensure!(actual_id == id, ProxyConflict);
    verify_restore(&configuration(&actual)?, &plan.expected)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    #[test]
    fn distinguishes_cancelled_authorization_from_busy_preferences() {
        for code in [1003, -60005, -60006, -60007] {
            assert!(network_error("Lock", code).is::<ProxyAuthorizationDenied>());
        }
        assert!(!network_error("Lock", 3002).is::<ProxyAuthorizationDenied>());
    }

    use super::*;

    fn integer(n: i32) -> CFType {
        CFNumber::from(n).as_CFType()
    }

    #[test]
    fn only_a_primary_tunnel_with_its_own_scoped_proxy_policy_blocks_takeover() {
        fn probe(family: &str, interface: &str, scope: &str, policy: bool) -> bool {
            let settings = Config::from_CFType_pairs(&[(CFString::new("FTPPassive"), integer(1))]);
            let scoped = Config::from_CFType_pairs(&[(CFString::new(scope), settings.as_CFType())]);
            primary_has_tunnel_policy(|key| match key {
                "State:/Network/Global/Proxies" => Some(Config::from_CFType_pairs(&[(
                    CFString::new("__SCOPED__"),
                    scoped.as_CFType(),
                )])),
                "State:/Network/Service/test-id/Proxies" if policy => Some(settings.clone()),
                _ if key == format!("State:/Network/Global/{family}") => {
                    Some(Config::from_CFType_pairs(&[
                        (
                            CFString::new("PrimaryInterface"),
                            CFString::new(interface).as_CFType(),
                        ),
                        (
                            CFString::new("PrimaryService"),
                            CFString::new("test-id").as_CFType(),
                        ),
                    ]))
                }
                // A physical IPv4 primary must not hide a VPN on IPv6.
                "State:/Network/Global/IPv4" => Some(Config::from_CFType_pairs(&[
                    (
                        CFString::new("PrimaryInterface"),
                        CFString::new("en0").as_CFType(),
                    ),
                    (
                        CFString::new("PrimaryService"),
                        CFString::new("wifi").as_CFType(),
                    ),
                ])),
                _ => None,
            })
        }
        assert!(probe("IPv4", "utun13", "utun13", true));
        assert!(probe("IPv6", "utun0", "utun0", true));
        assert!(!probe("IPv6", "utun0", "utun1", true));
        assert!(!probe("IPv4", "en0", "en0", true));
        assert!(!probe("IPv4", "utun13", "en0", true));
        assert!(!probe("IPv4", "utun13", "utun13", false));
        assert!(!probe("IPv4", "utun", "utun", true));
        assert!(!primary_has_tunnel_policy(|_| None));
    }

    fn loopback_config(enabled: i32, port: i32) -> Config {
        let host = CFString::new("127.0.0.1").as_CFType();
        Config::from_CFType_pairs(&[
            (CFString::new("HTTPEnable"), integer(enabled)),
            (CFString::new("HTTPProxy"), host.clone()),
            (CFString::new("HTTPPort"), integer(port)),
            (CFString::new("HTTPSEnable"), integer(enabled)),
            (CFString::new("HTTPSProxy"), host),
            (CFString::new("HTTPSPort"), integer(port)),
            (CFString::new("ExcludeSimpleHostnames"), integer(1)),
        ])
    }

    fn target() -> ProxyEndpoint {
        ProxyEndpoint {
            enabled: true,
            host: "127.0.0.1".into(),
            port: 8888,
        }
    }

    fn backup(config: &Config, old: ProxyEndpoint) -> Result<Backup> {
        let original = SystemProxySnapshot {
            service: "Wi-Fi".into(),
            http: old.clone(),
            https: old,
            shared_socks_port: local_socks_port(&endpoint(config, "SOCKS")?.0)?,
        };
        let backup = Backup {
            native: Some(NativeSettings {
                service_id: "test-service".into(),
                missing: validate_original(config, &original)?,
            }),
            original,
            jetman_port: Some(8888),
            restoring: None,
        };
        // Recovery reads both the endpoint values and the missing-key mask from disk.
        Ok(serde_json::from_slice(&serde_json::to_vec(&backup)?)?)
    }

    #[test]
    fn shared_local_socks_is_validated_on_install_and_never_modified() -> Result<()> {
        let old = parse_endpoint("Enabled: Yes\nServer: 127.0.0.1\nPort: 7897")?;
        let mut original = mutable_copy(&loopback_config(1, 7897))?;
        set_endpoint(&mut original, "SOCKS", &old, MissingKeys::default());
        let original = original.to_immutable();
        let saved = backup(&original, old.clone())?;
        assert_eq!(saved.original.shared_socks_port, Some(7897));
        let active = replacement(&original, &saved, &target())?;
        assert_eq!(endpoint(&active, "HTTP")?.0, target());
        assert_eq!(endpoint(&active, "HTTPS")?.0, target());
        assert_eq!(endpoint(&active, "SOCKS")?.0, old);
        assert_eq!(
            restored(&active, &saved)?.unwrap().expected.as_CFType(),
            original.as_CFType()
        );
        // A simultaneous external edit blocks installation. After takeover it
        // belongs to the other app and must survive our HTTP/HTTPS restore.
        for (key, value) in [
            ("SOCKSEnable", integer(0)),
            ("SOCKSPort", integer(1080)),
            ("SOCKSProxy", CFString::new("proxy.example").as_CFType()),
            ("ProxyAutoConfigEnable", integer(1)),
        ] {
            let edit = |config| -> Result<Config> {
                let mut dict = mutable_copy(config)?;
                dict.set(CFString::new(key), value.clone());
                Ok(dict.to_immutable())
            };
            let edited = edit(&original)?;
            assert!(replacement(&edited, &saved, &target()).is_err());
            let plan = restored(&edit(&active)?, &saved)?.unwrap();
            assert_eq!(plan.expected.as_CFType(), edited.as_CFType());
        }
        Ok(())
    }

    #[test]
    fn disabled_loopback_proxies_round_trip_exactly() -> Result<()> {
        let original = loopback_config(0, 52199);
        let old = parse_endpoint("Enabled: No\nServer: 127.0.0.1\nPort: 52199")?;
        let saved = backup(&original, old)?;
        let active = replacement(&original, &saved, &target())?;
        assert_eq!(active.as_CFType(), loopback_config(1, 8888).as_CFType());
        let recovered = restored(&active, &saved)?.unwrap().expected;
        assert_eq!(recovered.as_CFType(), loopback_config(0, 52199).as_CFType());
        assert!(restored(&recovered, &saved)?.is_none());
        Ok(())
    }

    #[test]
    fn restore_distinguishes_absent_keys_from_empty_or_zero_values() -> Result<()> {
        let original = Config::from_CFType_pairs(&[
            (CFString::new("HTTPEnable"), integer(0)),
            (CFString::new("HTTPSProxy"), CFString::new("").as_CFType()),
            (CFString::new("HTTPSPort"), integer(0)),
            (CFString::new("ExcludeSimpleHostnames"), integer(1)),
        ]);
        let saved = backup(&original, ProxyEndpoint::default())?;
        let active = replacement(&original, &saved, &target())?;
        assert_eq!(active.as_CFType(), loopback_config(1, 8888).as_CFType());
        let recovered = restored(&active, &saved)?.unwrap().expected;
        assert_eq!(recovered.as_CFType(), original.as_CFType());
        Ok(())
    }

    #[test]
    fn restore_skips_external_edits_even_for_legacy_backups() -> Result<()> {
        let original = loopback_config(0, 52199);
        let old = parse_endpoint("Enabled: No\nServer: 127.0.0.1\nPort: 52199")?;
        for (scheme, other, legacy) in [("HTTP", "HTTPS", false), ("HTTPS", "HTTP", true)] {
            let mut saved = backup(&original, old.clone())?;
            if legacy {
                saved.native = None;
            }
            let mut edited = mutable_copy(&loopback_config(1, 8888))?;
            edited.set(CFString::new(&format!("{scheme}Port")), integer(7777));
            edited.set(CFString::new("ExcludeSimpleHostnames"), integer(0));
            let edited = edited.to_immutable();
            let recovered = restored(&edited, &saved)?.unwrap().expected;
            assert_eq!(endpoint(&recovered, scheme)?, endpoint(&edited, scheme)?);
            assert_eq!(endpoint(&recovered, other)?, endpoint(&original, other)?);
            assert_eq!(number(&recovered, "ExcludeSimpleHostnames")?, Some(0));
            assert!(restored(&recovered, &saved)?.is_none());
        }
        Ok(())
    }

    #[test]
    fn invalid_native_metadata_never_reaches_restore() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let original = loopback_config(0, 52199);
        let old = parse_endpoint("Enabled: No\nServer: 127.0.0.1\nPort: 52199")?;
        let mut saved = backup(&original, old)?;
        validate_backup(&saved)?;
        for id in ["", "  ", "a/b", "..", "a\0b", " id"] {
            saved.native.as_mut().unwrap().service_id = id.into();
            assert!(restore_with(dir.path(), &mut saved, |_| panic!("unexpected write")).is_err());
        }
        saved.native.as_mut().unwrap().service_id = "test-service".into();
        for i in 0..2 {
            for field in 0..3 {
                saved.original.http.enabled = true;
                saved.original.https.enabled = true;
                saved.native.as_mut().unwrap().missing[i] = MissingKeys {
                    enabled: field == 0,
                    host: field == 1,
                    port: field == 2,
                };
                assert!(
                    restore_with(dir.path(), &mut saved, |_| panic!("unexpected write")).is_err()
                );
                saved.native.as_mut().unwrap().missing[i] = MissingKeys::default();
            }
        }
        Ok(())
    }

    #[test]
    fn interrupted_restore_requires_apply_and_exact_readback_before_cleanup() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let original = loopback_config(0, 52199);
        let active = loopback_config(1, 8888);
        let mut saved = backup(
            &original,
            parse_endpoint("Enabled: No\nServer: 127.0.0.1\nPort: 52199")?,
        )?;
        let path = dir.join(BACKUP);
        fs::write(&path, serde_json::to_vec(&saved)?)?;
        let result = restore_with(dir, &mut saved, |b| {
            let plan = restored(&active, b)?.unwrap();
            assert!(plan.needs_commit);
            record_restore(dir, b, plan.mask)?;
            Err(anyhow!("apply failed after commit"))
        });
        assert_eq!(result.unwrap_err().to_string(), "apply failed after commit");
        let mut pending: Backup = serde_json::from_slice(&read_backup(&path)?)?;
        assert_eq!(pending.restoring, Some([true; 2]));
        let mut partial = mutable_copy(&original)?;
        partial.remove(CFString::new("HTTPSEnable"));
        let partial = partial.to_immutable();
        assert!(restored(&partial, &pending).is_err());
        assert!(restored(&loopback_config(1, 7777), &pending).is_err());
        for (actual, success) in [(&partial, false), (&active, false), (&original, true)] {
            let result = restore_with(dir, &mut pending, |b| {
                let plan = restored(&original, b)?.unwrap();
                assert!(!plan.needs_commit);
                verify_restore(actual, &plan.expected)?;
                Ok(true)
            });
            assert_eq!(result.is_ok(), success);
            assert_eq!(path.exists(), result.is_err());
        }
        Ok(())
    }

    #[test]
    fn stale_global_route_retains_backup_until_delayed_retry() -> Result<()> {
        for (scheme, legacy) in [("HTTP", false), ("HTTPS", true)] {
            let tmp = tempfile::tempdir()?;
            let dir = tmp.path();
            let original = loopback_config(0, 52199);
            let mut saved = backup(
                &original,
                parse_endpoint("Enabled: No\nServer: 127.0.0.1\nPort: 52199")?,
            )?;
            if legacy {
                saved.native = None;
            }
            create_backup(dir, &saved)?;
            let stale = format!(
                "<dictionary> {{\n{scheme}Enable : 1\n{scheme}Proxy : localhost\n{scheme}Port : 8888\n}}"
            );
            let mut elapsed = std::time::Duration::ZERO;
            let result = restore_with(dir, &mut saved, |b| {
                let plan = restored(&loopback_config(1, 8888), b)?.unwrap();
                record_restore(dir, b, plan.mask)?;
                verify_restore(&original, &plan.expected)?;
                verify_global_restore(b, || Ok(stale.clone()), |d| elapsed += d)?;
                Ok(true)
            });
            assert!(result.unwrap_err().to_string().contains("8888"));
            assert_eq!(elapsed.as_millis(), 500);
            let mut pending: Backup = serde_json::from_slice(&read_backup(&dir.join(BACKUP))?)?;
            assert_eq!(pending.restoring, Some([true; 2]));
            let mut readings = [stale.as_str(), "<dictionary> {\n}"].into_iter();
            restore_with(dir, &mut pending, |b| {
                let plan = restored(&original, b)?.unwrap();
                assert!(!plan.needs_commit);
                verify_global_restore(b, || Ok(readings.next().unwrap().into()), |d| elapsed += d)?;
                Ok(true)
            })?;
            assert_eq!(elapsed.as_millis(), 600);
            assert!(!SystemProxyManager::pending_recovery(dir));
        }
        Ok(())
    }

    #[test]
    fn external_restore_waits_for_effective_routes_without_overwriting_edits() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let original = loopback_config(1, 7897);
        let mut saved = backup(
            &original,
            parse_endpoint("Enabled: Yes\nServer: 127.0.0.1\nPort: 7897")?,
        )?;
        create_backup(dir, &saved)?;
        let external = loopback_config(1, 7777);
        let stale = "<dictionary> {\nHTTPSEnable : 1\nHTTPSProxy : 127.0.0.1\nHTTPSPort : 8888\n}";
        let current =
            "<dictionary> {\nHTTPSEnable : 1\nHTTPSProxy : 127.0.0.1\nHTTPSPort : 7777\n}";
        let mut check = |state: &str| {
            restore_with(dir, &mut saved, |b| {
                assert!(restored(&external, b)?.is_none());
                verify_global_restore(b, || Ok(state.to_owned()), |_| {})?;
                Ok(false)
            })
        };
        assert!(check(stale).is_err());
        assert!(SystemProxyManager::pending_recovery(dir));
        assert!(!check(current)?);
        assert!(!SystemProxyManager::pending_recovery(dir));
        Ok(())
    }

    #[test]
    fn partial_restore_checks_both_routes_for_the_listener() -> Result<()> {
        let mut saved = backup(&Config::from_CFType_pairs(&[]), ProxyEndpoint::default())?;
        saved.restoring = Some([true, false]);
        let external = "<dictionary> {\nHTTPSEnable : 1\nHTTPSProxy : ::1\nHTTPSPort : 7777\n}";
        verify_global_restore(&saved, || Ok(external.into()), |_| panic!())?;
        assert!(
            verify_global_restore(&saved, || Ok(external.replace("7777", "8888")), |_| {}).is_err()
        );
        assert!(verify_global_restore(&saved, || Ok("bad".into()), |_| panic!()).is_err());
        assert!(verify_global_restore(&saved, || Err(anyhow!("timeout")), |_| panic!()).is_err());
        Ok(())
    }

    #[test]
    fn restore_accepts_new_vpn_policies_but_still_checks_our_endpoint() -> Result<()> {
        let mut saved = backup(&Config::from_CFType_pairs(&[]), ProxyEndpoint::default())?;
        saved.restoring = Some([true, false]);
        for policy in [
            "ProxyAutoConfigEnable : 1",
            "ProxyAutoDiscoveryEnable : 1",
            "SOCKSEnable : 1",
            "__SUPPLEMENTAL__ : <array> {\n0 : <dictionary> {\nHTTPEnable : 1\n}\n}",
            "ProxyAutoConfigJavaScript : external",
            "HTTPSEnable : 1",
        ] {
            let state = |http: &str| format!("<dictionary> {{\n{policy}\n{http}\n}}");
            let restored = state("HTTPEnable : 0");
            assert!(global_routes(&restored, None).is_err());
            verify_global_restore(&saved, || Ok(restored.clone()), |_| panic!())?;
            for http in [
                "HTTPEnable : 1",
                "HTTPEnable : 1\nHTTPProxy : ::1\nHTTPPort : 8888",
            ] {
                assert!(verify_global_restore(&saved, || Ok(state(http)), |_| {}).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn retry_cannot_claim_a_previously_external_endpoint() -> Result<()> {
        let original = loopback_config(0, 52199);
        let mut saved = backup(
            &original,
            parse_endpoint("Enabled: No\nServer: 127.0.0.1\nPort: 52199")?,
        )?;
        let active = loopback_config(1, 8888);
        let mut edited = mutable_copy(&active)?;
        edited.set(CFString::new("HTTPSPort"), integer(7777));
        let plan = restored(&edited.to_immutable(), &saved)?.unwrap();
        assert_eq!(plan.mask, [true, false]);
        saved.restoring = Some(plan.mask);
        assert!(restored(&active, &saved).is_err());
        assert!(!restored(&plan.expected, &saved)?.unwrap().needs_commit);
        Ok(())
    }

    #[test]
    fn replacement_rechecks_endpoints_key_presence_and_policy() -> Result<()> {
        let original = Config::from_CFType_pairs(&[]);
        let saved = backup(&original, ProxyEndpoint::default())?;
        for (key, value) in [
            ("HTTPPort", 52199),
            ("HTTPSEnable", 0), // Same displayed value, previously absent.
            ("ProxyAutoConfigEnable", 1),
            ("ProxyAutoDiscoveryEnable", 1),
            ("SOCKSEnable", 1),
        ] {
            let mut edited = mutable_copy(&original)?;
            edited.set(CFString::new(key), integer(value));
            let result = replacement(&edited.to_immutable(), &saved, &target());
            assert!(result.unwrap_err().is::<ProxyConflict>(), "{key}");
        }
        Ok(())
    }
}
