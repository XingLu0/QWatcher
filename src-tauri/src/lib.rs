mod config;
mod messages;
mod monitor;
mod notify_listener;
mod shortcuts;
mod uia;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tauri::tray::{TrayIconBuilder, TrayIconEvent};
use tauri::webview::WebviewWindowBuilder;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, Position, Size, WebviewUrl, WindowEvent,
};
use tauri_plugin_global_shortcut::{
    GlobalShortcutExt, Shortcut as HotkeyCombo, ShortcutEvent, ShortcutState,
};

use config::AppConfig;

/// 全局热键动作（M2/P2-1）
#[derive(Clone, Copy, PartialEq)]
// Toggle 前缀是刻意的：三个动作都是"按下切换一次"语义
#[allow(clippy::enum_variant_names)]
pub enum HotkeyAction {
    ToggleOverlay,
    ToggleLock,
    TogglePause,
}

/// 全局共享状态（轮询线程、命令、托盘共用）
pub struct SharedState {
    pub config: RwLock<AppConfig>,
    pub status_uia: Mutex<Option<StatusEvent>>,
    pub status_notify: Mutex<Option<StatusEvent>>,
    pub startup_warnings: Vec<String>,
    /// 容量为 1 的唤醒队列，重复事件可合并，不必在空闲时持续轮询。
    pub geometry_dirty: SyncSender<()>,
    pub uia_wake: SyncSender<()>,
    /// 已成功注册的全局热键表（parse 后的组合键 -> 动作），apply_shortcuts 维护
    pub shortcut_map: RwLock<Vec<(HotkeyCombo, HotkeyAction)>>,
    /// 快捷键注册失败信息（冲突/格式无效），None=全部正常；设置页拉取展示
    pub shortcut_error: Mutex<Option<String>>,
    /// 监听线程门阀：true=丢弃新通知（暂停或通知通道停用，P0-3/P2-11）
    pub notify_gate: Arc<AtomicBool>,
    pub inbox: Mutex<messages::Inbox>,
}

/// 通道标识
#[derive(Clone, Copy, serde::Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Uia,
    Notify,
}

/// 单通道健康状态事件（P0-2：分通道上报，通道挂了用户看得见）
#[derive(Clone, serde::Serialize, PartialEq)]
pub struct StatusEvent {
    pub channel: Channel,
    pub ok: bool,
    pub waiting: bool,
    pub detail: String,
}

/// 前端启动时拉取的双通道状态快照
#[derive(Clone, serde::Serialize)]
pub struct StatusSnapshot {
    pub uia: Option<StatusEvent>,
    pub notify: Option<StatusEvent>,
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 按配置应用悬浮窗可见性
fn apply_config_to_windows(app: &AppHandle, cfg: &AppConfig) {
    if let Some(w) = app.get_webview_window("overlay") {
        let _ = if cfg.overlay_visible {
            w.show()
        } else {
            w.hide()
        };
    }
}

/// 表单、托盘、热键和几何记忆共用同一写锁。先持久化再发布，避免旧快照覆盖新值，
/// 也避免两个写入者同时使用 config.json.tmp。窗口调用和事件广播必须放在锁外。
fn update_config(app: &AppHandle, edit: impl FnOnce(&mut AppConfig)) -> Result<(), String> {
    let state = app.state::<SharedState>();
    let (cfg, visibility_changed, shortcuts_changed, wake, broadcast) = {
        let mut current = state.config.write().unwrap();
        let mut next = current.clone();
        edit(&mut next);
        if *current == next {
            return Ok(());
        }
        config::save(app, &next).map_err(|e| {
            log::warn!("保存配置失败：{e}");
            format!("无法保存配置，请检查配置目录的写入权限和磁盘空间。{e}")
        })?;
        let visibility = current.overlay_visible != next.overlay_visible;
        let shortcuts = current.shortcut_toggle_overlay != next.shortcut_toggle_overlay
            || current.shortcut_toggle_lock != next.shortcut_toggle_lock
            || current.shortcut_toggle_pause != next.shortcut_toggle_pause;
        let wake = current.paused != next.paused
            || current.uia_enabled != next.uia_enabled
            || current.poll_interval_ms != next.poll_interval_ms
            || current.watchlist != next.watchlist;
        if wake || current.notify_enabled != next.notify_enabled {
            state
                .notify_gate
                .store(next.paused || !next.notify_enabled, Ordering::Relaxed);
            state.inbox.lock().unwrap().configure(&next, now_millis());
        }
        // 几何变化不影响表单和卡片。避免后台线程把旧的非几何配置广播回前端。
        let mut comparable = current.clone();
        comparable.overlay_x = next.overlay_x;
        comparable.overlay_y = next.overlay_y;
        comparable.overlay_w = next.overlay_w;
        comparable.overlay_h = next.overlay_h;
        let broadcast = comparable != next;
        *current = next.clone();
        (next, visibility, shortcuts, wake, broadcast)
    };
    if wake {
        let _ = state.uia_wake.try_send(());
    }
    if visibility_changed {
        apply_config_to_windows(app, &cfg);
    }
    if shortcuts_changed {
        apply_shortcuts(app);
    }
    if broadcast {
        let _ = app.emit("config:updated", &cfg);
    }
    Ok(())
}

#[tauri::command]
fn get_config(state: tauri::State<SharedState>) -> AppConfig {
    state.config.read().unwrap().clone()
}

/// 前端挂载时主动拉取双通道状态快照，消除事件竞态
#[tauri::command]
fn get_status(state: tauri::State<SharedState>) -> StatusSnapshot {
    StatusSnapshot {
        uia: state.status_uia.lock().unwrap().clone(),
        notify: state.status_notify.lock().unwrap().clone(),
    }
}

/// React 严格模式可能重复拉取，窗口内的「知道了」只影响当前界面。
#[tauri::command]
fn get_startup_warnings(state: tauri::State<SharedState>) -> Vec<String> {
    state.startup_warnings.clone()
}

#[tauri::command]
fn save_config(app: AppHandle, patch: config::SettingsPatch) -> Result<(), String> {
    update_config(&app, |cfg| cfg.apply(patch))
}

#[tauri::command]
fn set_paused(app: AppHandle, paused: bool) -> Result<(), String> {
    update_config(&app, |cfg| cfg.paused = paused)
}

/// 手动扫描当前 QQ 会话列表。
/// 必须在独立线程执行：UIAutomation::new() 以 MTA 初始化 COM，
/// 而 Tauri 同步命令运行在已 STA 初始化的主线程，直接调用会报 RPC_E_CHANGED_MODE。
#[tauri::command]
async fn scan_conversations() -> Result<Vec<uia::ConversationItem>, String> {
    tauri::async_runtime::spawn_blocking(uia::read_conversations)
        .await
        .map_err(|e| format!("扫描线程错误: {e}"))?
}

/// 导出无障碍树（调试用），同样必须在独立线程执行
#[tauri::command]
async fn dump_qq_tree(max_depth: usize, max_children: usize) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || uia::dump_tree(max_depth, max_children))
        .await
        .map_err(|e| format!("导出线程错误: {e}"))?
}

/// interactive=true 悬浮窗可交互（可拖动/调大小）；false = 鼠标完全穿透。
/// 锁定时顺带把当前窗口几何写入配置（位置/大小记忆；日常拖动由 flush 线程防抖保存）。
/// focus=false 供全局热键路径：游戏内解锁不抢焦点（P0-5），用户点击悬浮窗时自然获得交互。
fn apply_interactive(app: &AppHandle, interactive: bool, focus: bool) -> Result<(), String> {
    let w = app.get_webview_window("overlay").ok_or("悬浮窗不可用")?;
    let geometry = if interactive {
        None
    } else {
        w.outer_position().ok().zip(w.outer_size().ok())
    };
    let previous = app
        .state::<SharedState>()
        .config
        .read()
        .unwrap()
        .overlay_locked;
    w.set_ignore_cursor_events(!interactive)
        .map_err(|e| e.to_string())?;
    let result = update_config(app, |cfg| {
        if let Some((pos, size)) = geometry {
            cfg.overlay_x = Some(pos.x);
            cfg.overlay_y = Some(pos.y);
            cfg.overlay_w = Some(size.width);
            cfg.overlay_h = Some(size.height);
        }
        cfg.overlay_locked = !interactive;
    });
    if let Err(e) = result {
        let _ = w.set_ignore_cursor_events(previous);
        return Err(e);
    }
    if interactive && focus {
        let _ = w.set_focus();
    }
    Ok(())
}

#[tauri::command]
fn set_overlay_interactive(
    app: AppHandle,
    interactive: bool,
    focus: Option<bool>,
) -> Result<(), String> {
    apply_interactive(&app, interactive, focus.unwrap_or(true))
}

/// 清除记忆的悬浮窗几何并移回主屏（设置页「重置悬浮窗位置」按钮，P1-8）
#[tauri::command]
fn reset_overlay_geometry(app: AppHandle) -> Result<(), String> {
    update_config(&app, |cfg| {
        cfg.overlay_x = None;
        cfg.overlay_y = None;
        cfg.overlay_w = None;
        cfg.overlay_h = None;
    })?;
    if let Some(w) = app.get_webview_window("overlay") {
        if let Ok(Some(m)) = w.primary_monitor() {
            let (mp, ms) = (m.position(), m.size());
            let ws = w.outer_size().unwrap_or_default();
            let x = mp.x + ((ms.width as i32 - ws.width as i32) / 2).max(0);
            let y = mp.y + ((ms.height as i32 - ws.height as i32) / 4).max(0);
            let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
        }
    }
    Ok(())
}

/// 开机自启开关（FR-3）。插件以 `--silent` 参数写注册表 Run 项，
/// 自启时静默进托盘不弹窗。返回 enable/disable 后的实际状态。
#[tauri::command]
fn toggle_autostart(app: AppHandle, enabled: bool) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    let m = app.autolaunch();
    if enabled {
        m.enable().map_err(|e| format!("开启开机自启失败：{e}"))?;
    } else {
        m.disable().map_err(|e| format!("关闭开机自启失败：{e}"))?;
    }
    m.is_enabled().map_err(|e| e.to_string())
}

/// 当前是否已开启开机自启（设置页挂载时回显）
#[tauri::command]
fn get_autostart(app: AppHandle) -> bool {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().unwrap_or(false)
}

/// 快捷键注册结果（冲突/格式无效信息），None=全部正常
#[tauri::command]
fn get_shortcut_error(state: tauri::State<SharedState>) -> Option<String> {
    state.shortcut_error.lock().unwrap().clone()
}

/// P2-7：近 24h 关注词命中计数（辅助判断关注词是否过宽/过窄；仅内存不落盘）
#[tauri::command]
fn get_watch_hits(state: tauri::State<SharedState>) -> Vec<(String, u32)> {
    state.inbox.lock().unwrap().hits(now_millis())
}

/// 默认诊断只输出明确允许分享的状态和计数，避免把旧版调试日志、原始 UI 树
/// 或第三方错误文本中的会话名、消息正文、桌面窗口标题一起写进文件。
fn diagnostics_summary(cfg: &AppConfig, status: &StatusSnapshot, shortcut_error: bool) -> String {
    fn health(enabled: bool, paused: bool, status: &Option<StatusEvent>) -> &'static str {
        match (enabled, paused, status) {
            (false, _, _) => "已停用",
            (_, true, _) => "已暂停",
            (_, _, None) => "初始化中",
            (_, _, Some(s)) if s.waiting => "等待 QQ",
            (_, _, Some(s)) if s.ok => "正常",
            _ => "异常",
        }
    }
    format!(
        "版本 v{}\n系统 {}\n关注词数 {}\n轮询间隔 {} ms\n最多显示 {} 条\n自动过期 {} 秒\n\
         悬浮窗锁定 {}\n性能模式 {}\n通知通道 {}\n会话列表通道 {}\n快捷键注册异常 {}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        cfg.watchlist.len(),
        cfg.poll_interval_ms,
        cfg.max_messages,
        cfg.auto_hide_seconds,
        cfg.overlay_locked,
        cfg.performance_mode,
        health(cfg.notify_enabled, cfg.paused, &status.notify),
        health(cfg.uia_enabled, cfg.paused, &status.uia),
        shortcut_error
    )
}

#[tauri::command]
async fn export_diagnostics(app: AppHandle) -> Result<String, String> {
    let state = app.state::<SharedState>();
    let cfg = state.config.read().unwrap().clone();
    let status = get_status(state.clone());
    let stamp = now_millis();
    let summary = diagnostics_summary(
        &cfg,
        &status,
        state.shortcut_error.lock().unwrap().is_some(),
    );
    let mut s = format!("QWatcher 诊断信息\n生成时间（Unix 毫秒）{stamp}\n{summary}");
    if cfg.uia_enabled && !cfg.paused {
        match tauri::async_runtime::spawn_blocking(uia::pane_summary).await {
            Ok(Ok(n)) => s.push_str(&format!("QQ 会话列表节点数 {n}\n")),
            _ => s.push_str("未定位到 QQ 会话列表\n"),
        }
    }
    let dir = config::data_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = dir.join(format!("diagnostics-{stamp}.txt"));
    std::fs::write(&out, s).map_err(|e| format!("写入失败: {e}"))?;
    use tauri_plugin_opener::OpenerExt;
    let _ = app.opener().reveal_item_in_dir(&out);
    Ok(out.display().to_string())
}

/// 关闭到托盘和最小化是两种状态。恢复主窗口后，按入口决定是否跳转。
#[tauri::command]
fn show_main_window(app: AppHandle, page: Option<String>) -> Result<(), String> {
    let w = app.get_webview_window("main").ok_or("找不到主窗口")?;
    w.show().map_err(|err| err.to_string())?;
    if w.is_minimized().unwrap_or(false) {
        w.unminimize().map_err(|err| err.to_string())?;
    }
    w.set_focus().map_err(|err| err.to_string())?;
    if let Some(page) = page {
        app.emit_to("main", "nav:page", page)
            .map_err(|err| err.to_string())?;
    }
    Ok(())
}

/// 托盘面板动作入口（前端 TrayMenu 点击后 invoke；替代 v2.8 移除的原生菜单 on_menu_event）。
/// 除 quit 外统一收起面板，下次打开时推送最新状态。
#[tauri::command]
fn tray_action(app: AppHandle, action: String) -> Result<(), String> {
    match action.as_str() {
        "toggle-overlay" | "toggle-pause" => {
            update_config(&app, |cfg| {
                if action == "toggle-overlay" {
                    cfg.overlay_visible = !cfg.overlay_visible;
                } else {
                    cfg.paused = !cfg.paused;
                }
            })?;
        }
        "clear" => {
            // P2-8：一键清空悬浮窗卡片（overlay 窗口监听 qq:clear）
            let _ = app.emit("qq:clear", ());
        }
        "open-settings" => show_main_window(app.clone(), None)?,
        "open-diagnostics" => show_main_window(app.clone(), Some("diagnostics".into()))?,
        "dismiss" => {}
        "quit" => app.exit(0),
        _ => return Err(format!("未知托盘动作: {action}")),
    }
    if let Some(w) = app.get_webview_window("tray-menu") {
        let _ = w.hide();
    }
    Ok(())
}

/// 按当前配置注册全局热键（启动时与配置变化后调用，P2-1）。
/// 单条失败（被其他程序占用 / 格式无效 / 配置内重复）不阻塞其余键位，
/// 汇总写入 shortcut_error 供设置页展示（NFR-4：原因 + 可执行动作）。
fn apply_shortcuts(app: &AppHandle) {
    let state = app.state::<SharedState>();
    let cfg = state.config.read().unwrap().clone();
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();

    let entries: [(&str, &str, HotkeyAction); 3] = [
        (
            cfg.shortcut_toggle_overlay.trim(),
            "显示/隐藏悬浮窗",
            HotkeyAction::ToggleOverlay,
        ),
        (
            cfg.shortcut_toggle_lock.trim(),
            "锁定/解锁悬浮窗",
            HotkeyAction::ToggleLock,
        ),
        (
            cfg.shortcut_toggle_pause.trim(),
            "暂停/恢复监听",
            HotkeyAction::TogglePause,
        ),
    ];
    let mut map: Vec<(HotkeyCombo, HotkeyAction)> = Vec::new();
    let mut errs: Vec<String> = Vec::new();
    for (combo, name, action) in &entries {
        let t = *combo;
        if t.is_empty() {
            continue; // 空串 = 该动作禁用热键
        }
        let Ok(sc) = t.parse::<HotkeyCombo>() else {
            errs.push(format!(
                "快捷键「{t}」（{name}）格式无效，请在设置中重新录制"
            ));
            continue;
        };
        if let Some((_, prev_action)) = map.iter().find(|(k, _)| *k == sc) {
            let prev_name = entries
                .iter()
                .find(|e| e.2 == *prev_action)
                .map(|e| e.1)
                .unwrap_or("其他动作");
            errs.push(format!(
                "{}与{}的快捷键重复（{}），请修改其一",
                name,
                prev_name,
                shortcuts::pretty_shortcut(t)
            ));
            continue;
        }
        if let Err(e) = gs.register(sc) {
            errs.push(format!(
                "「{}」（{name}）注册失败：{e}。可能已被其他程序占用，请更换键位或关闭占用该组合的程序",
                shortcuts::pretty_shortcut(t)
            ));
            continue;
        }
        map.push((sc, *action));
    }
    *state.shortcut_map.write().unwrap() = map;
    let err_text = if errs.is_empty() {
        None
    } else {
        Some(errs.join("\n"))
    };
    *state.shortcut_error.lock().unwrap() = err_text.clone();
    match err_text {
        None => log::info!(
            "[hotkey] 全局快捷键注册完成（{} 个启用）",
            entries.iter().filter(|e| !e.0.is_empty()).count()
        ),
        Some(t) => log::warn!("[hotkey] 存在未生效的快捷键：{t}"),
    }
}

/// 全局热键分发：仅按下沿触发（松开忽略）。所有动作均不抢焦点——
/// overlay 开关只切换显隐；解锁后用户点击悬浮窗时自然获得交互（P0-5 红线）。
fn handle_hotkey(app: &AppHandle, shortcut: &HotkeyCombo, event: ShortcutEvent) {
    if event.state() != ShortcutState::Pressed {
        return;
    }
    let hit = app
        .state::<SharedState>()
        .shortcut_map
        .read()
        .unwrap()
        .iter()
        .find(|(k, _)| k == shortcut)
        .map(|(_, a)| *a);
    let result = match hit {
        Some(HotkeyAction::ToggleOverlay) => update_config(app, |cfg| cfg.overlay_visible ^= true),
        Some(HotkeyAction::ToggleLock) => {
            let locked = app
                .state::<SharedState>()
                .config
                .read()
                .unwrap()
                .overlay_locked;
            apply_interactive(app, locked, false)
        }
        Some(HotkeyAction::TogglePause) => update_config(app, |cfg| cfg.paused ^= true),
        None => return,
    };
    if let Err(error) = result {
        let _ = app.emit_to("main", "config:error", error);
    }
}

/// 拖动结束 800ms 后才读一次窗口位置。静止期间线程阻塞等待，不再每 300ms 唤醒。
fn geometry_flush_loop(app: AppHandle, dirty: Receiver<()>) {
    while dirty.recv().is_ok() {
        while dirty.recv_timeout(Duration::from_millis(800)).is_ok() {}
        let Some(w) = app.get_webview_window("overlay") else {
            continue;
        };
        let (Ok(pos), Ok(size)) = (w.outer_position(), w.outer_size()) else {
            continue;
        };
        if let Err(error) = update_config(&app, |cfg| {
            cfg.overlay_x = Some(pos.x);
            cfg.overlay_y = Some(pos.y);
            cfg.overlay_w = Some(size.width);
            cfg.overlay_h = Some(size.height);
        }) {
            let _ = app.emit_to("main", "config:error", error);
        }
    }
}

/// 逐屏寻找最近的可见左上角。整个桌面的包围矩形可能包含 L 形布局里的空白区。
fn clamp_to_virtual_desktop(x: i32, y: i32, monitors: &[(i32, i32, u32, u32)]) -> (i32, i32) {
    const MARGIN: u32 = 120;
    monitors
        .iter()
        .map(|&(left, top, width, height)| {
            let right = left.saturating_add_unsigned(width.saturating_sub(MARGIN));
            let bottom = top.saturating_add_unsigned(height.saturating_sub(MARGIN));
            (x.clamp(left, right), y.clamp(top, bottom))
        })
        .min_by_key(|&(px, py)| {
            i128::from(x.abs_diff(px)).pow(2) + i128::from(y.abs_diff(py)).pow(2)
        })
        .unwrap_or((x, y))
}

/// 托盘面板的逻辑尺寸。前端按窗口实宽布局，定位时再计算系统缩放。
const TRAY_MENU_LOGICAL: (f64, f64) = (186.0, 285.0);

/// 推送给托盘面板的状态（头部运行态 + 两处勾选）
#[derive(Clone, serde::Serialize)]
struct TrayState {
    overlay_visible: bool,
    paused: bool,
    notify_enabled: bool,
    uia_enabled: bool,
}

/// 预建隐藏的托盘面板窗（setup 调用一次；show_tray_menu 容错路径也会调用）
fn create_tray_menu_window(app: &AppHandle) -> tauri::Result<tauri::WebviewWindow> {
    WebviewWindowBuilder::new(app, "tray-menu", WebviewUrl::App("index.html".into()))
        .title("QWatcher")
        .visible(false)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(false)
        .resizable(false)
        .focused(false)
        .disable_drag_drop_handler()
        .inner_size(TRAY_MENU_LOGICAL.0, TRAY_MENU_LOGICAL.1)
        .build()
}

/// 坐标均为物理像素，以图标所在显示器的原点和缩放为准。
fn tray_position(
    (left, top, width, height): (f64, f64, f64, f64),
    (ix, iy, iw, ih): (f64, f64, f64, f64),
    scale: f64,
) -> PhysicalPosition<f64> {
    let (pw, ph) = (TRAY_MENU_LOGICAL.0 * scale, TRAY_MENU_LOGICAL.1 * scale);
    let gap = 8.0 * scale;
    let x = ix + iw / 2.0 - pw;
    let y = if iy + ih > top + height * 0.7 {
        iy - ph - gap
    } else {
        iy + ih + gap
    };
    let x = x.clamp(left + gap, (left + width - pw - gap).max(left + gap));
    let y = y.clamp(top + gap, (top + height - ph - gap).max(top + gap));
    PhysicalPosition::new(x.round(), y.round())
}

/// 弹出托盘面板：任务栏在屏幕下半 → 面板弹到图标上方，否则下方；右缘对齐并 clamp 进显示器。
/// 光标/图标矩形与 set_position 全程物理 px 直传，避免 DPI 换算错位。
fn show_tray_menu(
    app: &AppHandle,
    cursor: PhysicalPosition<f64>,
    icon: tauri::Rect,
) -> tauri::Result<()> {
    let win = match app.get_webview_window("tray-menu") {
        Some(w) => w,
        None => create_tray_menu_window(app)?, // 预建窗丢失时重建（容错）
    };
    let monitor = win
        .monitor_from_point(cursor.x, cursor.y)?
        .or(win.primary_monitor()?);
    let (bounds, scale) = match monitor {
        Some(m) => {
            let (p, size) = (m.position(), m.size());
            (
                (
                    p.x as f64,
                    p.y as f64,
                    size.width as f64,
                    size.height as f64,
                ),
                m.scale_factor(),
            )
        }
        None => ((0.0, 0.0, 1920.0, 1080.0), win.scale_factor()?),
    };
    // Rect 的 position/size 是枚举（Position/Size），取物理值参与计算
    let (ix, iy, iw, ih) = match (icon.position, icon.size) {
        (Position::Physical(p), Size::Physical(s)) => {
            (p.x as f64, p.y as f64, s.width as f64, s.height as f64)
        }
        // 非物理坐标（不应发生在 Windows）：退化为以光标为图标锚点
        _ => (cursor.x, cursor.y, 16.0 * scale, 16.0 * scale),
    };
    win.set_position(tray_position(bounds, (ix, iy, iw, ih), scale))?;
    // 打开前推送当前状态，面板头部与勾选态即时正确
    let cfg = app.state::<SharedState>().config.read().unwrap().clone();
    let _ = app.emit_to(
        "tray-menu",
        "tray:state",
        TrayState {
            overlay_visible: cfg.overlay_visible,
            paused: cfg.paused,
            notify_enabled: cfg.notify_enabled,
            uia_enabled: cfg.uia_enabled,
        },
    );
    win.show()?;
    win.set_focus()?;
    Ok(())
}

/// 构建系统托盘。v2.8：原生 Win32 菜单换成自定义托盘面板（照概念稿 04 区块）——
/// 原生菜单无法自定义样式（图标菜单项/头部状态/悬停高亮都做不到），
/// 点击托盘图标（左/右键）弹出无边框 Webview 窗「tray-menu」。
fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let mut tray = TrayIconBuilder::with_id("tray")
        .tooltip("QQ 消息悬浮窗")
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            // 左/右键都弹面板；position/rect 为物理 px，与 set_position 同单位直传
            if let TrayIconEvent::Click { position, rect, .. } = event {
                if let Err(e) = show_tray_menu(tray.app_handle(), position, rect) {
                    log::warn!("托盘面板弹出失败: {e}");
                }
            }
        });
    // 图标缺失时优雅降级为空图标，不再 panic（P3-11）
    match app.default_window_icon() {
        Some(icon) => tray = tray.icon(icon.clone()),
        None => log::warn!("默认窗口图标缺失，托盘将以系统默认图标运行"),
    }
    tray.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 日志（P3-3）：release 落盘 Info（仅通道健康/错误等诊断信息，不含消息正文，NFR-1）；
    // debug 构建追加控制台输出便于开发排查。
    // （Stdout 目标仅在 debug 下 push，release 里 mut 会闲置，故压掉 unused_mut）
    #[allow(unused_mut)]
    let mut targets = vec![tauri_plugin_log::Target::new(
        tauri_plugin_log::TargetKind::LogDir {
            file_name: Some("qwatcher".into()),
        },
    )];
    #[cfg(debug_assertions)]
    targets.push(
        tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout)
            // 过滤 tao/wry 事件循环的无害 DEBUG 噪音（第二轮验收确认干扰读日志），仅保留 Warn 以上
            .filter(|meta| {
                let t = meta.target();
                if t.starts_with("tao::") || t.starts_with("wry::") {
                    meta.level() <= log::Level::Warn
                } else {
                    true
                }
            }),
    );

    // FR-3：--silent 静默启动（自启注册表项附带该参数）——只进托盘不弹设置窗
    let silent = std::env::args().any(|a| a == "--silent");

    tauri::Builder::default()
        // 单实例（FR-4）：必须最先注册（官方要求），二次启动经 WM_COPYDATA 唤起首实例设置窗后自行退出
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            let _ = show_main_window(app.clone(), None);
        }))
        .plugin(tauri_plugin_opener::init())
        // 开机自启（FR-3）：enable() 写 Run 项 `exe路径 --silent`，开机静默进托盘
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--silent"]),
        ))
        // 全局快捷键（P2-1）：具体注册表由 setup 里的 apply_shortcuts 按配置维护，此处只挂分发器
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(handle_hotkey)
                .build(),
        )
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(if cfg!(debug_assertions) {
                    log::LevelFilter::Debug
                } else {
                    log::LevelFilter::Info
                })
                .targets(targets)
                .build(),
        )
        .setup(move |app| {
            let handle = app.handle().clone();
            let (cfg, warning) = config::load_with_warning(&handle);

            // --silent 静默启动：隐藏设置窗（overlay 仍按 overlay_visible 配置走）
            if silent {
                if let Some(w) = handle.get_webview_window("main") {
                    let _ = w.hide();
                }
            }

            // 启动时应用悬浮窗几何（clamp 到虚拟桌面防不可达）/锁定态/可见性
            if let Some(w) = handle.get_webview_window("overlay") {
                if let (Some(x), Some(y)) = (cfg.overlay_x, cfg.overlay_y) {
                    let monitors: Vec<(i32, i32, u32, u32)> = w
                        .available_monitors()
                        .map(|ms| {
                            ms.iter()
                                .map(|m| {
                                    (
                                        m.position().x,
                                        m.position().y,
                                        m.size().width,
                                        m.size().height,
                                    )
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let (cx, cy) = clamp_to_virtual_desktop(x, y, &monitors);
                    let _ = w.set_position(tauri::PhysicalPosition::new(cx, cy));
                }
                if let (Some(wd), Some(ht)) = (cfg.overlay_w, cfg.overlay_h) {
                    let _ = w.set_size(tauri::PhysicalSize::new(wd, ht));
                }
                let _ = w.set_ignore_cursor_events(cfg.overlay_locked);
                if !cfg.overlay_visible {
                    let _ = w.hide();
                }
            }

            let (geometry_dirty, geometry_rx) = mpsc::sync_channel(1);
            let (uia_wake, uia_rx) = mpsc::sync_channel(1);
            let mut inbox = messages::Inbox::default();
            inbox.configure(&cfg, now_millis());
            app.manage(SharedState {
                notify_gate: Arc::new(AtomicBool::new(cfg.paused || !cfg.notify_enabled)),
                config: RwLock::new(cfg),
                inbox: Mutex::new(inbox),
                status_uia: Mutex::new(None),
                status_notify: Mutex::new(None),
                startup_warnings: warning.into_iter().collect(),
                geometry_dirty,
                uia_wake,
                shortcut_map: RwLock::new(Vec::new()),
                shortcut_error: Mutex::new(None),
            });

            build_tray(app)?;

            // 预建隐藏的托盘面板窗（点击托盘图标时 show，避免首次点击的建窗延迟）
            create_tray_menu_window(&handle)?;

            // 全局快捷键按配置注册（P2-1）；失败不阻塞启动，信息见设置页
            apply_shortcuts(&handle);

            let h = handle.clone();
            thread::spawn(move || geometry_flush_loop(h, geometry_rx));
            monitor::start(handle, uia_rx);
            Ok(())
        })
        .on_window_event(|window, event| {
            match event {
                // 设置窗口点 X = 隐藏到托盘（退出走托盘菜单）
                WindowEvent::CloseRequested { api, .. } if window.label() == "main" => {
                    api.prevent_close();
                    let _ = window.hide();
                }
                // 悬浮窗拖动/缩放 → 打脏标记，由 flush 线程防抖保存（P1-8）
                WindowEvent::Moved(_) | WindowEvent::Resized(_) if window.label() == "overlay" => {
                    if let Some(state) = window.app_handle().try_state::<SharedState>() {
                        let _ = state.geometry_dirty.try_send(());
                    }
                }
                // 托盘面板失焦即收起（点击面板外部关闭；Esc 走 tray_action dismiss）
                WindowEvent::Focused(false) if window.label() == "tray-menu" => {
                    let _ = window.hide();
                }
                _ => {}
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            get_status,
            get_startup_warnings,
            save_config,
            set_paused,
            set_overlay_interactive,
            reset_overlay_geometry,
            scan_conversations,
            dump_qq_tree,
            toggle_autostart,
            get_autostart,
            get_shortcut_error,
            get_watch_hits,
            export_diagnostics,
            show_main_window,
            tray_action
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_export_omits_user_input_and_free_text() {
        let cfg = AppConfig {
            watchlist: vec!["私密群名".into()],
            ..Default::default()
        };
        let status = StatusSnapshot {
            uia: Some(StatusEvent {
                channel: Channel::Uia,
                ok: false,
                waiting: false,
                detail: "私密消息内容".into(),
            }),
            notify: None,
        };
        let text = diagnostics_summary(&cfg, &status, true);
        assert!(text.contains("关注词数 1"));
        assert!(text.contains("会话列表通道 异常"));
        assert!(!text.contains("私密"));
    }

    #[test]
    fn windows_use_real_monitor_origins() {
        let offset = [(0, 0, 1920, 1080), (-1280, -720, 1280, 720)];
        assert_eq!(clamp_to_virtual_desktop(-600, 50, &offset), (-600, -120));
        let p = tray_position(
            (-1920.0, -1080.0, 1920.0, 1080.0),
            (-80.0, -48.0, 32.0, 32.0),
            1.5,
        );
        assert_eq!((p.x, p.y), (-343.0, -488.0));
        let p = tray_position(
            (1920.0, 300.0, 1280.0, 720.0),
            (1920.0, 300.0, 16.0, 16.0),
            1.0,
        );
        assert_eq!((p.x, p.y), (1928.0, 324.0));
    }

    #[test]
    fn clamp_keeps_window_on_screen() {
        // 单屏 1920x1080：越界位置被拉回可见区
        let monitors = vec![(0, 0, 1920, 1080)];
        assert_eq!(clamp_to_virtual_desktop(-500, -500, &monitors), (0, 0));
        assert_eq!(clamp_to_virtual_desktop(5000, 5000, &monitors), (1800, 960));
        assert_eq!(clamp_to_virtual_desktop(100, 100, &monitors), (100, 100));
        // 双屏（副屏在右侧）：右屏坐标合法
        let dual = vec![(0, 0, 1920, 1080), (1920, 0, 1920, 1080)];
        assert_eq!(clamp_to_virtual_desktop(2500, 100, &dual), (2500, 100));
        assert_eq!(clamp_to_virtual_desktop(9999, 100, &dual), (3720, 100));
        // 空显示器列表：原样返回
        assert_eq!(clamp_to_virtual_desktop(7, 8, &[]), (7, 8));
    }
}
