//! Relay desktop app (#183, #664): runs the server in this process, sits in the tray, shows the panel, starts at
//! login.
//!
//! It does not replace the web UI; it runs and looks after the server. Nothing here is reachable from web
//! content: the webview has no Tauri permissions (capabilities/default.json), the server is started only from
//! Rust (backend.rs), and the panel is loaded through a loopback proxy that pins the panel's certificate
//! (proxy.rs).
//!
//!   relay-desktop --reset-owner USERNAME | --restore-backup FILE [--passphrase] [--to DATABASE] | --fingerprint | --leave-pair
//!
//! runs one command at the keyboard and exits, with Relay stopped.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// A panic in the shell takes Relay down with it, so shipped code returns errors (tests may still `expect`).
#![cfg_attr(not(test), warn(clippy::expect_used))]

mod awake;
mod backend;
mod deeplink;
mod geometry;
mod notify;
mod paths;
mod proxy;
mod rollback;
mod settings;
mod tray;
mod updater;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use backend::{Backend, Status};
#[cfg(target_os = "macos")]
use tauri::menu::{Menu, MenuItem, MenuItemKind};
use tauri::webview::{NewWindowFeatures, NewWindowResponse};
use tauri::{AppHandle, Manager, RunEvent, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent, Wry};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt as _};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_deep_link::DeepLinkExt;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_window_state::AppHandleExt as _;

#[cfg(target_os = "macos")]
const APP_QUIT: &str = "app_quit";

struct Shell {
    backend: Backend,
    proxy_port: u16,
    /// The start-up page's own URL, so the window can come back to it.
    splash_url: Mutex<Option<Url>>,
    /// A linked page waiting for the panel to come up. Held while `on_panel` changes, so a link is not lost.
    pending: Mutex<Option<&'static str>>,
    on_panel: AtomicBool,
    quitting: AtomicBool,
}

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("main")
}

fn shell(app: &AppHandle) -> tauri::State<'_, Shell> {
    app.state::<Shell>()
}

pub fn open_panel(app: &AppHandle) {
    if let Some(w) = window(app) {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// The panel's address in the app, at `page` or at its home.
fn panel_url(proxy_port: u16, page: Option<&str>) -> Option<Url> {
    let mut url = Url::parse(&format!("http://127.0.0.1:{proxy_port}/admin")).ok()?;
    url.set_fragment(page);
    Some(url)
}

/// Open Relay at the first allowed `relay://` link (deeplink.rs). Any other link does nothing at all. A link only
/// ever navigates: with the panel not up yet, the page is kept for when it is.
fn follow(app: &AppHandle, urls: &[Url]) {
    let Some(page) = urls.iter().find_map(deeplink::page) else { return };
    {
        let sh = shell(app);
        let mut pending = sh.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !sh.on_panel.load(Ordering::SeqCst) {
            *pending = Some(page);
        } else if let (Some(w), Some(url)) = (window(app), panel_url(sh.proxy_port, Some(page))) {
            let _ = w.navigate(url);
        }
    }
    open_panel(app);
}

/// A link the panel opens in a new window (`target="_blank"`, `window.open`). The system webview drops these unless
/// the shell answers, so every link of that kind went nowhere. A page of the panel itself (the board editor, a
/// viewer preview through the proxy) opens in another Relay window that shares the panel's sign-in; anything else
/// (a viewer address, another product's site) opens in the default browser.
fn on_new_window(app: AppHandle, proxy_port: u16) -> impl Fn(Url, NewWindowFeatures) -> NewWindowResponse<Wry> + Send + 'static {
    move |url, features| {
        let ours = url.scheme() == "http" && url.host_str() == Some("127.0.0.1") && url.port() == Some(proxy_port);
        if ours {
            if let Some(w) = panel_window(&app, proxy_port, &url, features) {
                return NewWindowResponse::Create { window: w };
            }
        } else if matches!(url.scheme(), "http" | "https" | "mailto") {
            let _ = open::that(url.as_str());
        }
        NewWindowResponse::Deny
    }
}

/// Another window on the panel. It is built from the opener's webview configuration (`features`) so it shares
/// the sign-in, and the webview then loads the link into it.
fn panel_window(app: &AppHandle, proxy_port: u16, url: &Url, features: NewWindowFeatures) -> Option<WebviewWindow> {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let label = format!("panel-{}", NEXT.fetch_add(1, Ordering::SeqCst));
    WebviewWindowBuilder::new(app, label, WebviewUrl::External("about:blank".parse().ok()?))
        .window_features(features)
        .title("Relay")
        .inner_size(1280.0, 860.0)
        .min_inner_size(640.0, 480.0)
        .on_document_title_changed(|w, title| {
            let _ = w.set_title(if title.is_empty() { "Relay" } else { &title });
        })
        .on_new_window(on_new_window(app.clone(), proxy_port))
        .build()
        .map_err(|e| eprintln!("could not open {url}: {e}"))
        .ok()
}

/// What the start-up page shows for a backend state (kind is a CSS class on the page).
fn splash_state(snap: &backend::Snapshot) -> serde_json::Value {
    let (kind, title, detail) = match snap.status {
        Status::Error => ("error", "Relay is not running", snap.message.clone()),
        Status::Stopped => ("error", "Relay has stopped", String::new()),
        _ if !snap.message.is_empty() => ("starting", "Starting Relay", snap.message.clone()),
        _ => ("starting", "Starting Relay", "This takes a few seconds.".into()),
    };
    serde_json::json!({ "kind": kind, "title": title, "detail": detail, "log": snap.log_tail })
}

fn push_splash(app: &AppHandle, snap: &backend::Snapshot) {
    if let Some(w) = window(app) {
        let _ = w.eval(format!("window.__relay && window.__relay({})", splash_state(snap)));
    }
}

/// Keep the window, the tray and the start-at-login default in step with the backend.
fn on_backend_change(app: &AppHandle, snap: backend::Snapshot) {
    if let Some(t) = tray::get(app) {
        t.update(&snap);
    }
    let sh = shell(app);
    rollback::on_backend(app, snap.status);
    let live = matches!(snap.status, Status::Running | Status::Capturing);
    if let Some(w) = window(app) {
        let mut pending = sh.pending.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if live && !sh.on_panel.swap(true, Ordering::SeqCst) {
            if let Some(u) = panel_url(sh.proxy_port, pending.take()) {
                let _ = w.navigate(u);
            }
            drop(pending);
            first_run_defaults(app);
        } else if !live {
            if sh.on_panel.swap(false, Ordering::SeqCst) {
                if let Some(u) = sh.splash_url.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
                    let _ = w.navigate(u);
                }
            }
            push_splash(app, &snap);
        }
    }
}

/// Tell the operator, who cannot see the window, that something stopped (notify.rs decides when).
fn tell(app: &AppHandle, watcher: &mut notify::Watcher, snap: &backend::Snapshot) {
    let hidden = window(app).is_some_and(|w| !w.is_visible().unwrap_or(true) || w.is_minimized().unwrap_or(false));
    if let Some(note) = watcher.see(snap, hidden, std::time::Instant::now()) {
        if let Err(e) = app.notification().builder().title(note.title).body(note.body).show() {
            eprintln!("could not show a notification: {e}");
        }
    }
}

/// Start at login is on by default after first-run setup, once; after that it is the user's choice.
fn first_run_defaults(app: &AppHandle) {
    let mut s = settings::load();
    if s.autostart_initialised {
        return;
    }
    s.autostart_initialised = true;
    settings::save(&s);
    let _ = app.autolaunch().enable();
    if let Some(t) = tray::get(app) {
        let _ = t.autostart.set_checked(true);
    }
}

fn viewer_link(app: &AppHandle) -> Option<String> {
    let snap = shell(app).backend.snapshot();
    let info = snap.info?;
    let host = info.ips.first().cloned().unwrap_or_else(|| "127.0.0.1".into());
    let port = if info.viewer_port == 80 { String::new() } else { format!(":{}", info.viewer_port) };
    Some(format!("http://{host}{port}/"))
}

pub fn on_menu(app: &AppHandle, id: &str) {
    let sh = shell(app);
    match id {
        "open_panel" => open_panel(app),
        "open_browser" => {
            // The firmware flasher needs Web Serial, which the system webviews do not have.
            let port = sh.backend.pins.admin_port.load(Ordering::SeqCst);
            if port != 0 {
                let _ = open::that(format!("https://127.0.0.1:{port}/admin"));
            }
        }
        "copy_link" => {
            if let Some(link) = viewer_link(app) {
                let _ = app.clipboard().write_text(link);
            }
        }
        "fingerprint" => {
            let fp = sh.backend.snapshot().info.map_or_default(|i| i.fingerprint);
            app.dialog()
                .message(format!(
                    "SHA-256 fingerprint of the panel certificate:\n\n{fp}\n\nCheck it against what a browser shows when it warns about the certificate."
                ))
                .title("Certificate fingerprint")
                .show(|_| {});
        }
        "open_logs" => {
            let _ = std::fs::create_dir_all(paths::logs_dir());
            let _ = open::that(paths::logs_dir());
        }
        "open_state" => {
            let _ = open::that(paths::state_dir());
        }
        "restart" => sh.backend.restart(),
        "updates" => updater::on_menu(app),
        "autostart" => {
            let manager = app.autolaunch();
            let on = manager.is_enabled().unwrap_or(false);
            let _ = if on { manager.disable() } else { manager.enable() };
            if let Some(t) = tray::get(app) {
                let _ = t.autostart.set_checked(manager.is_enabled().unwrap_or(!on));
            }
        }
        "leave_pair" => leave_pair(app),
        "quit" => begin_quit(app),
        _ => {}
    }
}

/// Ask, then end the pairing on this spare and say how it went.
fn leave_pair(app: &AppHandle) {
    let asking = app.clone();
    app.dialog()
        .message("This computer stops being a spare and starts as a new install. Its copy of Relay is kept in the backups folder. The main computer goes on alone.")
        .title("Stop being a spare?")
        .buttons(MessageDialogButtons::OkCancelCustom("Stop being a spare".into(), "Cancel".into()))
        .show(move |ok| {
            if ok {
                tauri::async_runtime::spawn(async move {
                    let backend = shell(&asking).backend.clone();
                    let said = backend.leave_pair().await;
                    asking.dialog().message(said).title("Spare server").show(|_| {});
                });
            }
        });
}

/// The Mac menu's own Quit ends the process through AppKit, past the graceful stop, so it is replaced (with
/// Cmd+Q) by one that goes through [`begin_quit`]. The rest is Tauri's default menu.
#[cfg(target_os = "macos")]
fn mac_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::default(app)?;
    // The first submenu is the app's own, and its last item is Quit.
    if let Some(MenuItemKind::Submenu(first)) = menu.items()?.into_iter().next() {
        if let Some(last) = first.items()?.len().checked_sub(1) {
            first.remove_at(last)?;
        }
        first.append(&MenuItem::with_id(
            app,
            APP_QUIT,
            "Quit Relay",
            true,
            Some("CmdOrCtrl+Q"),
        )?)?;
    }
    Ok(menu)
}

/// The app is ending, whichever way (the Dock's Quit, a logout, a restart): nothing is left running.
fn on_exit(app: &AppHandle) {
    if let Some(sh) = app.try_state::<Shell>() {
        sh.quitting.store(true, Ordering::SeqCst);
        // Returns at once if `begin_quit` or an update has already stopped it.
        tauri::async_runtime::block_on(sh.backend.quit());
    }
    // A restart starts the next process right after this.
    rollback::release_instance();
}

/// Stop the backend gracefully (it is force-killed after a timeout), then exit. No backend is left behind.
fn begin_quit(app: &AppHandle) {
    if shell(app).quitting.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let backend = shell(&app).backend.clone();
        backend.quit().await;
        app.exit(0);
    });
}

#[cfg(unix)]
async fn wait_for_termination() {
    use tokio::signal::unix::{signal, SignalKind};
    let (Ok(mut term), Ok(mut int)) = (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) else { return };
    tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
}

#[cfg(not(unix))]
async fn wait_for_termination() {
    let _ = tokio::signal::ctrl_c().await;
}

fn explain_tray_once(app: &AppHandle) {
    let mut s = settings::load();
    if s.tray_notice_shown {
        return;
    }
    s.tray_notice_shown = true;
    settings::save(&s);
    app.dialog()
        .message("Relay is still running. Closing this window keeps captions going; Relay lives in the tray (the menu bar on a Mac). Use Quit Relay from its menu to stop it.")
        .title("Relay keeps running")
        .show(|_| {});
}

/// What the server reads from the environment, set before any thread starts.
fn prepare_environment(resources: Option<&std::path::Path>) {
    std::env::set_var("RELAY_HOME", paths::state_dir());
    std::env::set_var("RELAY_VERSION", env!("CARGO_PKG_VERSION"));
    // Remote access runs the cloudflared that ships with the app; Relay downloads nothing at run time.
    let name = if cfg!(windows) { "cloudflared.exe" } else { "cloudflared" };
    if let Some(bundled) = resources.map(|r| r.join("relay-files").join(name)).filter(|p| p.is_file()) {
        if std::env::var_os("RELAY_CLOUDFLARED").is_none() {
            std::env::set_var("RELAY_CLOUDFLARED", bundled);
        }
    }
}

/// `--reset-owner` and the other keyboard commands: the exit code, or `None` to open the app.
fn command() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.iter().any(|a| matches!(a.as_str(), "--reset-owner" | "--restore-backup" | "--fingerprint" | "--leave-pair")) {
        return None;
    }
    // The installed Windows app has no console of its own, so it opens one to ask and answer in.
    #[cfg(all(windows, not(debug_assertions)))]
    // SAFETY: AllocConsole takes no arguments and only fails when there already is a console.
    unsafe {
        windows_sys::Win32::System::Console::AllocConsole();
    }
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
    let code = runtime.block_on(relay_server::cli::run(&args))?;
    #[cfg(all(windows, not(debug_assertions)))]
    {
        println!("\n  Press Enter to close this window.");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    Some(code.into())
}

fn main() {
    if let Some(code) = relay_server::diarize_if_asked() {
        std::process::exit(code.into());
    }
    let context = tauri::generate_context!();
    let resources = tauri::utils::platform::resource_dir(context.package_info(), &tauri::Env::default()).ok();
    prepare_environment(resources.as_deref());
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    if let Some(code) = command() {
        std::process::exit(code);
    }
    // An update on trial that failed is undone before anything starts (rollback.rs).
    if let rollback::Launch::Exit = rollback::on_launch() {
        return;
    }
    let minimized = std::env::args().any(|a| a == "--minimized");

    let built = tauri::Builder::default()
        // First, so a second launch is caught before anything else. A link in its arguments is handed to the
        // deep-link plugin by this one, and `follow` decides whether the window opens.
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if !args.iter().skip(1).any(|a| deeplink::is_link(a)) {
                open_panel(app);
            }
        }))
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec!["--minimized"])))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .plugin(geometry::plugin());
    #[cfg(target_os = "macos")]
    let built = built.menu(mac_menu).on_menu_event(|app, event| {
        if event.id().as_ref() == APP_QUIT {
            begin_quit(app);
        }
    });
    let built = built
        .on_page_load(|webview, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
                let app = webview.app_handle();
                if let Some(sh) = app.try_state::<Shell>() {
                    if sh.on_panel.load(Ordering::SeqCst) {
                        updater::push(app); // the panel is a fresh page: show an offered update on it
                    } else {
                        push_splash(app, &sh.backend.snapshot());
                    }
                }
            }
        })
        .setup(move |app| {
            let handle = app.handle().clone();
            backend::init_logging();
            let app_dir = backend::app_dir(app.path().resource_dir().ok());
            let version = app.package_info().version.to_string();
            let backend = backend::spawn(move || relay_server::launch::Launch::standalone(app_dir.clone(), version.clone()))?;
            app.manage(updater::Updates::new());
            let updates = handle.clone();
            let shell_routes: proxy::ShellRoutes = std::sync::Arc::new(move |method, path, token| updater::http(&updates, method, path, token));
            let proxy_port = tauri::async_runtime::block_on(proxy::start(std::sync::Arc::clone(&backend.pins), shell_routes))?;
            let autostart_on = handle.autolaunch().is_enabled().unwrap_or(false);
            app.manage(tray::build(&handle, autostart_on)?);
            // The main window is built here, not from the config alone, so it can answer links that open a window.
            let main = app.config().app.windows.iter().find(|w| w.label == "main").cloned().ok_or("no main window config")?;
            let built = WebviewWindowBuilder::from_config(&handle, &main)?.on_new_window(on_new_window(handle.clone(), proxy_port)).build()?;
            geometry::fit(&built);
            let splash = window(&handle).and_then(|w| w.url().ok());
            app.manage(Shell {
                backend: backend.clone(),
                proxy_port,
                splash_url: Mutex::new(splash),
                pending: Mutex::new(None),
                on_panel: AtomicBool::new(false),
                quitting: AtomicBool::new(false),
            });
            if !minimized {
                open_panel(&handle);
            }
            let linked = handle.clone();
            handle.deep_link().on_open_url(move |event| follow(&linked, &event.urls()));
            // Started by a link (Windows and Linux read it from the arguments; macOS sends it as an event).
            if let Ok(Some(urls)) = handle.deep_link().get_current() {
                follow(&handle, &urls);
            }
            // The installers register the scheme; an AppImage has none, so it registers itself.
            #[cfg(target_os = "linux")]
            if std::env::var_os("APPIMAGE").is_some() {
                if let Err(e) = handle.deep_link().register_all() {
                    eprintln!("could not register relay:// links: {e}");
                }
            }
            updater::spawn_checks(&handle);
            rollback::show_notice(&handle);
            // A logout, shutdown or `kill` is a quit too: the backend is stopped gracefully first.
            let quit_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                wait_for_termination().await;
                begin_quit(&quit_handle);
            });
            let mut rx = backend.state;
            tauri::async_runtime::spawn(async move {
                let mut watcher = notify::Watcher::default();
                let mut awake = awake::Awake::default();
                loop {
                    let snap = rx.borrow_and_update().clone();
                    tell(&handle, &mut watcher, &snap);
                    awake.follow(snap.status);
                    on_backend_change(&handle, snap);
                    if rx.changed().await.is_err() {
                        break;
                    }
                }
            });
            Ok(())
        })
        .on_window_event(|w, event| {
            // Only the main window hides on close (Relay keeps running); a board or other panel window just closes.
            if let (WindowEvent::CloseRequested { api, .. }, "main") = (event, w.label()) {
                api.prevent_close();
                // Saved here too, not only on exit, so a machine that loses power keeps it.
                let _ = w.app_handle().save_window_state(geometry::FLAGS);
                let _ = w.hide();
                explain_tray_once(w.app_handle());
            }
        })
        .build(context);
    let app = match built {
        Ok(app) => app,
        Err(e) => {
            eprintln!("error while building Relay: {e}");
            std::process::exit(1);
        }
    };

    app.run(|handle, event| match event {
        // Closing the last window must not end the app, and an exit that did not come from Quit still
        // stops the backend gracefully first. A restart cannot be prevented, and is stopped in `on_exit`.
        RunEvent::ExitRequested { api, code, .. } => {
            if let Some(sh) = handle.try_state::<Shell>() {
                if !sh.quitting.load(Ordering::SeqCst) && code != Some(tauri::RESTART_EXIT_CODE) {
                    api.prevent_exit();
                    if code.is_some() {
                        begin_quit(handle);
                    }
                }
            }
        }
        RunEvent::Exit => on_exit(handle),
        // The Dock icon, or opening Relay again on a Mac, which starts no second process to hand over.
        #[cfg(target_os = "macos")]
        RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } => open_panel(handle),
        _ => {}
    });
}
