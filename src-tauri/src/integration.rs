use super::*;
use qixu_win_core::ipc::{
    allow_desktop_foreground, desktop_mutex_name_for_current_user, pipe_name_for_current_user,
    run_pipe_server, send_pipe_message, unix_now_secs, DesktopResponse, LaunchAction,
    LauncherMessage, StartupLock, PROTOCOL_VERSION,
};
use qixu_win_core::ledger::{apply_restore, RecoveryLedger};
use qixu_win_core::path::{
    classify_path, parse_cli_args, sanitize_shell_arg, LaunchSource, PathKind,
};
use qixu_win_core::registry::{export_restore_reg_script, HkcuRegistry};
use qixu_win_core::shortcut::{ShortcutResolver, WindowsComShortcutResolver};
use qixu_win_core::takeover::{
    inspect_integration_status, set_autostart, set_context_menu, set_drive_takeover,
    set_folder_takeover, set_win_e_takeover,
};
use std::os::windows::process::CommandExt;
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    Emitter,
};

const PASSTHROUGH_ENV: &str = "QIXU_LAUNCHER_PASSTHROUGH";
static DESKTOP_INSTANCE_LOCK: std::sync::OnceLock<StartupLock> = std::sync::OnceLock::new();

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DesktopPrefs {
    pub tray_enabled: bool,
    pub close_to_tray: bool,
}

impl Default for DesktopPrefs {
    fn default() -> Self {
        Self {
            tray_enabled: true,
            close_to_tray: false,
        }
    }
}

impl DesktopPrefs {
    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }
}

pub struct StartupRequest {
    pub open_path: Option<String>,
    pub background: bool,
}

pub fn explorer_exe_path() -> PathBuf {
    let win_dir = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    win_dir.join("explorer.exe")
}

/// Spawns native Windows Explorer directly with `QIXU_LAUNCHER_PASSTHROUGH=1`
/// so virtual shell targets and fallback opens can never recurse into Qixu.
pub fn spawn_native_explorer(args: &[String]) -> Result<()> {
    let mut cmd = std::process::Command::new(explorer_exe_path());
    cmd.env(PASSTHROUGH_ENV, "1");
    for arg in args {
        let lower = arg.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "--from-context-menu"
                | "--win-e"
                | "--shell-open"
                | "--direct"
                | "--open"
                | "--background"
        ) {
            continue;
        }
        if arg.starts_with("/select,") {
            cmd.raw_arg(arg);
        } else {
            cmd.arg(arg);
        }
    }
    cmd.spawn()?;
    Ok(())
}

fn resolve_directory_target(raw: &str) -> Option<String> {
    let resolver = WindowsComShortcutResolver;
    let mut current = raw.to_string();
    for _ in 0..=2 {
        match classify_path(&current) {
            PathKind::DriveRoot(r) => return folder(&r).ok().map(|p| path_string(&p)),
            PathKind::PhysicalDirectory(d) => {
                return folder(&path_string(&d)).ok().map(|p| path_string(&p))
            }
            PathKind::Shortcut(lnk) => match resolver.resolve(&lnk) {
                Ok(res) if res.arguments.trim().is_empty() => {
                    current = sanitize_shell_arg(&res.target_path.to_string_lossy());
                }
                _ => return None,
            },
            _ => return None,
        }
    }
    None
}

/// Parses CLI arguments and performs single-instance handoff before Tauri/WebView2 initializes.
/// Returns `None` if this invocation handed off to a running instance or passed through to Explorer.
pub fn prepare_startup() -> Option<StartupRequest> {
    let raw_args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|s| s.to_string_lossy().into_owned())
        .collect();

    let background = raw_args
        .iter()
        .any(|a| a.eq_ignore_ascii_case("--background"));
    let filtered: Vec<String> = raw_args
        .iter()
        .filter(|a| !a.eq_ignore_ascii_case("--background"))
        .cloned()
        .collect();

    let req = parse_cli_args(&filtered);
    if !req.passthrough_flags.is_empty() {
        let _ = spawn_native_explorer(&req.raw_args);
        return None;
    }

    let open_path = if let Some(target) = &req.primary_target {
        match resolve_directory_target(target) {
            Some(dir) => Some(dir),
            None => {
                let _ = spawn_native_explorer(&req.raw_args);
                return None;
            }
        }
    } else {
        None
    };

    let pipe = pipe_name_for_current_user();
    let msg = LauncherMessage {
        protocol_version: PROTOCOL_VERSION,
        action: if open_path.is_some() {
            LaunchAction::OpenPath
        } else {
            LaunchAction::FocusDefault
        },
        source: if req.source == LaunchSource::Unknown {
            LaunchSource::Direct
        } else {
            req.source
        },
        path: open_path.clone(),
        raw_args: filtered,
        timestamp_unix: unix_now_secs(),
    };
    let forward = || {
        if let Ok(resp) = send_pipe_message(&pipe, &msg, 500) {
            if resp.ok && resp.protocol_version == PROTOCOL_VERSION {
                if let Some(pid) = resp.pid {
                    allow_desktop_foreground(pid);
                }
                return true;
            }
        }
        false
    };
    if !background && forward() {
        return None;
    }
    let lock = match StartupLock::acquire(&desktop_mutex_name_for_current_user(), 50) {
        Ok(lock) => lock,
        Err(_) => {
            if !background {
                let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
                while std::time::Instant::now() < until {
                    if forward() {
                        return None;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                if let Some(path) = open_path {
                    let _ = spawn_native_explorer(&[path]);
                }
            }
            return None;
        }
    };
    let _ = DESKTOP_INSTANCE_LOCK.set(lock);

    Some(StartupRequest {
        open_path,
        background,
    })
}

fn focus_main_window(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

fn binary_paths() -> (PathBuf, PathBuf, PathBuf) {
    let desktop = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("Qixu.exe"));
    let dir = desktop.parent().unwrap_or_else(|| Path::new("."));
    let launcher = dir.join("qixu-launcher.exe");
    let recovery = dir.join("qixu-recovery.exe");
    (desktop, launcher, recovery)
}

pub fn init_desktop_integration(
    app: &tauri::AppHandle,
    engine: Shared,
    startup: &StartupRequest,
) -> Result<()> {
    if startup.background && engine.tray_enabled.load(Ordering::Relaxed) {
        if let Some(win) = app.get_webview_window("main") {
            let _ = win.hide();
        }
    }

    // Build system tray icon (visibility controlled by `tray_enabled`).
    let open_item = MenuItem::with_id(app, "open", "打开栖序", true, None::<&str>)?;
    let new_tab_item = MenuItem::with_id(app, "new_tab", "新建浏览标签页", true, None::<&str>)?;
    let integration_item = MenuItem::with_id(
        app,
        "settings_integration",
        "系统集成设置",
        true,
        None::<&str>,
    )?;
    let restore_item = MenuItem::with_id(app, "restore_all", "查看恢复选项…", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "退出栖序", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &open_item,
            &new_tab_item,
            &integration_item,
            &restore_item,
            &quit_item,
        ],
    )?;

    let mut tray_builder = TrayIconBuilder::with_id("qixu-tray")
        .tooltip("栖序 Qixu")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                focus_main_window(tray.app_handle());
            }
        })
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => focus_main_window(app),
            "new_tab" => {
                focus_main_window(app);
                let _ = app.emit("qixu:navigate-page", json!({ "action": "new_tab" }));
            }
            "settings_integration" => {
                focus_main_window(app);
                let _ = app.emit(
                    "qixu:navigate-page",
                    json!({ "action": "settings_integration" }),
                );
            }
            "restore_all" => {
                focus_main_window(app);
                let _ = app.emit(
                    "qixu:navigate-page",
                    json!({ "action": "settings_integration" }),
                );
            }
            "quit" => {
                let engine = app.state::<Shared>();
                if engine.writing.load(std::sync::atomic::Ordering::Acquire) {
                    focus_main_window(app);
                    let _ = app.emit("qixu:busy", ());
                    return;
                }
                engine.quitting.store(true, Ordering::Relaxed);
                engine.pipe_stop.store(true, Ordering::Relaxed);
                qixu_win_core::ipc::wake_pipe_server(&pipe_name_for_current_user());
                app.exit(0);
            }
            _ => {}
        });

    if let Some(icon) = app.default_window_icon() {
        tray_builder = tray_builder.icon(icon.clone());
    }
    let tray = tray_builder.build(app)?;
    let _ = tray.set_visible(engine.tray_enabled.load(Ordering::Relaxed));

    // Start single-instance Named Pipe server for qixu-launcher and secondary Qixu launches.
    let app_handle = app.clone();
    let engine_pipe = engine.clone();
    let stop_flag = engine.pipe_stop.clone();
    std::thread::spawn(move || {
        let pipe = pipe_name_for_current_user();
        let _ = run_pipe_server(&pipe, stop_flag, move |msg| {
            let pid = Some(std::process::id());
            match msg.action {
                LaunchAction::Ping => DesktopResponse {
                    protocol_version: PROTOCOL_VERSION,
                    ok: true,
                    pid,
                    message: None,
                },
                LaunchAction::FocusDefault => {
                    focus_main_window(&app_handle);
                    DesktopResponse {
                        protocol_version: PROTOCOL_VERSION,
                        ok: true,
                        pid,
                        message: None,
                    }
                }
                LaunchAction::OpenPath => {
                    let route = msg.path.as_deref().and_then(resolve_directory_target);
                    if let Some(dir) = route {
                        // The renderer subscribes before draining the initial requests.
                        let queued = {
                            let mut pending = engine_pipe.pending_open.lock().unwrap();
                            if let Some(paths) = pending.as_mut() {
                                if !paths.contains(&dir) {
                                    paths.push(dir.clone())
                                }
                                true
                            } else {
                                false
                            }
                        };
                        focus_main_window(&app_handle);
                        if !queued {
                            let _ = app_handle
                                .emit("qixu:open-path", json!({ "path": dir, "newTab": true }));
                        }
                        DesktopResponse {
                            protocol_version: PROTOCOL_VERSION,
                            ok: true,
                            pid,
                            message: None,
                        }
                    } else {
                        DesktopResponse {
                            protocol_version: PROTOCOL_VERSION,
                            ok: false,
                            pid,
                            message: Some("路径不是可浏览的本地文件夹".into()),
                        }
                    }
                }
            }
        });
    });

    Ok(())
}

fn build_status_json(engine: &Engine) -> Result<Value> {
    let (desktop, launcher, recovery) = binary_paths();
    let ledger_path = RecoveryLedger::default_path();
    let status =
        inspect_integration_status(&HkcuRegistry, &ledger_path, &desktop, &launcher, &recovery)?;
    let mut val = serde_json::to_value(status)?;
    if let Some(obj) = val.as_object_mut() {
        obj.insert(
            "tray_enabled".into(),
            json!(engine.tray_enabled.load(Ordering::Relaxed)),
        );
        obj.insert(
            "close_to_tray".into(),
            json!(engine.close_to_tray.load(Ordering::Relaxed)),
        );
    }
    Ok(val)
}

#[tauri::command]
pub fn startup_target(engine: State<Shared>) -> Vec<String> {
    engine
        .pending_open
        .lock()
        .unwrap()
        .take()
        .unwrap_or_default()
}

#[tauri::command]
pub async fn integration_status(engine: State<'_, Shared>) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || build_status_json(&e)).await
}

#[tauri::command]
pub async fn integration_toggle(
    app: tauri::AppHandle,
    engine: State<'_, Shared>,
    feature: String,
    enabled: bool,
    force: bool,
) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || {
        if force {
            bail!("桌面端不支持强制覆盖外部配置")
        }
        let _lock = qixu_win_core::ipc::lock_integration()?;
        match feature.as_str() {
            "tray" => {
                let mut prefs = e.prefs.lock().unwrap();
                let mut next = prefs.clone();
                next.tray_enabled = enabled;
                if !enabled {
                    next.close_to_tray = false;
                }
                let tray = app
                    .tray_by_id("qixu-tray")
                    .ok_or_else(|| anyhow::anyhow!("托盘不可用"))?;
                tray.set_visible(enabled)?;
                if let Err(err) = next.save(&e.prefs_path) {
                    let _ = tray.set_visible(prefs.tray_enabled);
                    return Err(err);
                }
                e.tray_enabled.store(enabled, Ordering::Relaxed);
                e.close_to_tray.store(next.close_to_tray, Ordering::Relaxed);
                *prefs = next;
                return build_status_json(&e);
            }
            "close_to_tray" => {
                if enabled && !e.tray_enabled.load(Ordering::Relaxed) {
                    bail!("请先启用系统托盘常驻")
                }
                let mut prefs = e.prefs.lock().unwrap();
                let mut next = prefs.clone();
                next.close_to_tray = enabled;
                next.save(&e.prefs_path)?;
                *prefs = next;
                e.close_to_tray.store(enabled, Ordering::Relaxed);
                return build_status_json(&e);
            }
            _ => {}
        }

        let (desktop, launcher, recovery) = binary_paths();
        if enabled && feature != "autostart" && !launcher.is_file() {
            bail!(
                "未找到同目录路由代理 {}，请先编译并放置 qixu-launcher.exe",
                launcher.display()
            );
        }
        if enabled
            && matches!(feature.as_str(), "win_e" | "folder_open" | "drive_open")
            && !recovery.is_file()
        {
            bail!(
                "未找到同目录恢复程序 {}，请先编译并放置 qixu-recovery.exe",
                recovery.display()
            );
        }

        let ledger_path = RecoveryLedger::default_path();
        let mut ledger = RecoveryLedger::load_or_default(&ledger_path)?;
        let backend = HkcuRegistry;

        match feature.as_str() {
            "win_e" => set_win_e_takeover(
                &backend,
                &mut ledger,
                &ledger_path,
                &launcher,
                Some(&desktop),
                enabled,
                force,
                false,
            )?,
            "folder_open" => set_folder_takeover(
                &backend,
                &mut ledger,
                &ledger_path,
                &launcher,
                Some(&desktop),
                enabled,
                force,
                false,
            )?,
            "drive_open" => set_drive_takeover(
                &backend,
                &mut ledger,
                &ledger_path,
                &launcher,
                Some(&desktop),
                enabled,
                force,
                false,
            )?,
            "context_menu" => {
                set_context_menu(
                    &backend,
                    &mut ledger,
                    &ledger_path,
                    &launcher,
                    Some(&desktop),
                    enabled,
                    force,
                    false,
                )?;
            }
            "autostart" => set_autostart(
                &backend,
                &mut ledger,
                &ledger_path,
                &desktop,
                &launcher,
                enabled,
                force,
                false,
            )?,
            _ => bail!("未知的系统集成开关: {feature}"),
        }

        build_status_json(&e)
    })
    .await
}

#[tauri::command]
pub async fn integration_restore_all(engine: State<'_, Shared>, force: bool) -> Reply<Value> {
    let e = engine.inner().clone();
    work(move || {
        if force {
            bail!("桌面端不支持强制覆盖外部配置")
        }
        let _lock = qixu_win_core::ipc::lock_integration()?;
        let ledger_path = RecoveryLedger::default_path();
        let mut ledger = RecoveryLedger::load_or_default(&ledger_path)?;
        let plan = apply_restore(&HkcuRegistry, &mut ledger, &ledger_path, force, false)?;
        let status = build_status_json(&e)?;
        Ok(json!({ "plan": plan, "status": status }))
    })
    .await
}

#[tauri::command]
pub async fn integration_export_restore(window: tauri::Window) -> Reply<Option<String>> {
    let file = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("导出 Windows 资源管理器恢复脚本")
        .set_file_name("restore-qixu-explorer.reg")
        .add_filter("Registry Script", &["reg"])
        .save_file()
        .await;

    let Some(handle) = file else {
        return Ok(None);
    };
    let dest = handle.path().to_path_buf();
    work(move || {
        let ledger_path = RecoveryLedger::default_path();
        let ledger = RecoveryLedger::load_or_default(&ledger_path)?;
        let script = export_restore_reg_script(&ledger.entries);
        fs::write(&dest, qixu_win_core::registry::reg_file_bytes(&script))?;
        Ok(Some(path_string(&dest)))
    })
    .await
}

#[tauri::command]
pub async fn integration_open_recovery_dir() -> Reply<()> {
    work(|| {
        let ledger_path = RecoveryLedger::default_path();
        if let Some(dir) = ledger_path.parent() {
            fs::create_dir_all(dir)?;
            spawn_native_explorer(&[path_string(dir)])?;
        }
        Ok(())
    })
    .await
}
