#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod capture;
mod config;
mod demo;
mod ui;
mod worker;

use config::{Preferences, load_or_init_rules};
use gpui::{prelude::*, *};
use jetman_os::SystemProxyManager;
use std::{
    borrow::Cow,
    cell::RefCell,
    rc::Rc,
    sync::{Arc, Mutex},
};
use worker::WorkerHandle;

struct Assets;
impl AssetSource for Assets {
    fn load(&self, name: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let path = if name == "icons/x.svg" {
            ui::icons::Icon::X.path()
        } else {
            name
        };
        match ui::icons::load(path) {
            Some(bytes) => Ok(Some(Cow::Borrowed(bytes))),
            None => gpui_kit::assets::Assets.load(name),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}

const DEFAULT_WIDTH: f32 = 1280.;
const DEFAULT_HEIGHT: f32 = 820.;
const MIN_WIDTH: f32 = 900.;
const MIN_HEIGHT: f32 = 600.;

fn report_shutdown(report: worker::ShutdownReport) {
    let mut warnings = Vec::new();
    if let Some(error) = report.proxy_error {
        eprintln!("JetMan proxy restoration failed: {error}");
        warnings.push(ui::i18n::t("start.quit_error"));
    }
    if let Some(error) = report.browser_error {
        eprintln!("JetMan browser shutdown failed: {error}");
        warnings.push(ui::i18n::t("start.browser_quit_error"));
    }
    #[cfg(target_os = "macos")]
    if !warnings.is_empty() {
        // The last GPUI window may already be closed. Pass localized text as
        // data, never as an AppleScript expression or a shell command.
        let _ = std::process::Command::new("/usr/bin/osascript")
            .args([
                "-e",
                "on run argv",
                "-e",
                "display alert \"JetMan\" message (item 1 of argv) as warning giving up after 60",
                "-e",
                "end run",
            ])
            .arg(warnings.join("\n"))
            .spawn();
    }
}

fn main() -> anyhow::Result<()> {
    let root = jetman_os::app_data_dir()?;
    let sys_proxy = Arc::new(Mutex::new(SystemProxyManager::default()));

    // Install production panic hook: log crash diagnostics and always restore OS System Proxy
    {
        let panic_root = root.clone();
        let panic_sys_proxy = sys_proxy.clone();
        let prev_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if let Ok(mut mgr) = panic_sys_proxy.try_lock()
                && mgr.is_active()
            {
                let _ = mgr.disable_and_restore(&panic_root);
            } else {
                let _ = SystemProxyManager::recover_stale_backup(&panic_root);
            }
            let log_path = panic_root.join("crash.log");
            let entry = format!("[{}] JetMan panic: {info}\n", jiff::Timestamp::now());
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log_path)
            {
                use std::io::Write;
                let _ = f.write_all(entry.as_bytes());
            }
            prev_hook(info);
        }));
    }

    let mut prefs = Preferences::load(&root);
    if let Ok(app_env) = std::env::var("JETMAN_APPEARANCE") {
        match app_env.to_ascii_lowercase().as_str() {
            "light" => prefs.appearance = config::Appearance::Light,
            "dark" => prefs.appearance = config::Appearance::Dark,
            "system" => prefs.appearance = config::Appearance::System,
            _ => {}
        }
    }
    let rules = load_or_init_rules(&root);
    let upstream = (!prefs.upstream_proxy.trim().is_empty()).then(|| prefs.upstream_proxy.clone());

    let worker = WorkerHandle::spawn(worker::WorkerStartConfig {
        sys_proxy: sys_proxy.clone(),
        data_dir: root.clone(),
        port: prefs.proxy_port,
        allow_lan: prefs.allow_lan,
        ssl_decrypt_all: prefs.ssl_decrypt_all,
        ssl_bypass_hosts: prefs.ssl_bypass_hosts.clone(),
        upstream_proxy: upstream,
        throttle: prefs.network_profile.config(),
        rules: rules.clone(),
        mcp_enabled: prefs.mcp_enabled,
        mcp_port: prefs.mcp_port,
    })?;
    let worker_cell = Rc::new(RefCell::new(Some(worker)));

    let app = gpui_kit::application().with_assets(Assets);
    app.run(move |cx| {
        gpui_kit::init(cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        ui::install(&prefs, cx);

        let shutdown_cell = worker_cell.clone();
        cx.on_app_quit(move |_| {
            // The worker restores before closing its listener. An unsuccessful
            // restore keeps the backup for the recovery controls on next launch.
            if let Some(w) = shutdown_cell.borrow_mut().take() {
                report_shutdown(w.shutdown());
            }
            async {}
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(DEFAULT_WIDTH), px(DEFAULT_HEIGHT)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(MIN_WIDTH), px(MIN_HEIGHT))),
            window_background: ui::theme::background(&prefs),
            app_owns_titlebar_drag: cfg!(target_os = "macos"),
            titlebar: Some(TitlebarOptions {
                title: Some("JetMan".into()),
                appears_transparent: cfg!(target_os = "macos"),
                traffic_light_position: Some(point(px(20.), px(16.))),
            }),
            app_id: Some("app.justus.JetMan".into()),
            focus: true,
            ..Default::default()
        };

        let prefs_for_window = prefs.clone();
        let rules_for_window = rules.clone();
        let root_for_window = root.clone();
        let worker_ref = worker_cell.clone();

        let opening = gpui_kit::open_window(options, cx, move |window, cx| {
            let guard = worker_ref.borrow();
            let handle = guard.as_ref().expect("worker initialized");
            cx.new(|cx| {
                ui::JetMan::new(
                    root_for_window,
                    prefs_for_window,
                    rules_for_window,
                    handle,
                    window,
                    cx,
                )
            })
        });
        cx.spawn(async move |cx| {
            if let Err(err) = opening.await {
                eprintln!("JetMan window error: {err:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });

    Ok(())
}
