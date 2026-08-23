mod config;
mod notify_listener;
mod shortcuts;
mod uia;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use tauri_plugin_global_shortcut::{
    GlobalShortcutExt, Shortcut as HotkeyCombo, ShortcutEvent, ShortcutState,
};
use uiautomation::UIAutomation;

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
    pub config: Arc<RwLock<AppConfig>>,
    /// UIA 通道最新状态缓存
    pub status_uia: Arc<Mutex<Option<StatusEvent>>>,
    /// 通知通道最新状态缓存
    pub status_notify: Arc<Mutex<Option<StatusEvent>>>,
    /// 启动警告（如配置损坏提示）；设置页拉取一次即清空
    pub startup_warnings: Arc<Mutex<Vec<String>>>,
    /// 悬浮窗几何脏标记（Moved/Resized 防抖落盘，P1-8）
    pub geometry_dirty: Arc<Mutex<Option<Instant>>>,
    /// 已成功注册的全局热键表（parse 后的组合键 -> 动作），apply_shortcuts 维护
    pub shortcut_map: Arc<RwLock<Vec<(HotkeyCombo, HotkeyAction)>>>,
    /// 快捷键注册失败信息（冲突/格式无效），None=全部正常；设置页拉取展示
    pub shortcut_error: Arc<Mutex<Option<String>>>,
    /// 监听线程门阀：true=丢弃新通知（暂停或通知通道停用，P0-3/P2-11）；由 sync_all 统一维护
    pub notify_gate: Arc<AtomicBool>,
    /// P2-7：关注词命中时间戳（近 24h 滑窗，仅内存），get_watch_hits 展示
    pub watch_hits: Arc<Mutex<HashMap<String, Vec<i64>>>>,
}

/// 托盘透明度档位（0%-100% 每 10% 一档）
const OPACITY_LEVELS: [f64; 11] = [0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0];

/// 托盘菜单项句柄（用于同步勾选态）
struct TrayItems {
    overlay: CheckMenuItem<tauri::Wry>,
    pause: CheckMenuItem<tauri::Wry>,
    win_opacity_items: Vec<CheckMenuItem<tauri::Wry>>,
    txt_opacity_items: Vec<CheckMenuItem<tauri::Wry>>,
}

/// 通道标识
#[derive(Clone, Copy, serde::Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Uia,
    Notify,
}

/// 推送给前端 overlay 的新消息事件。
/// P3-9：后端直接给结构化 sender/text，前端不再二次解析（消灭 URL 误拆）。
#[derive(Clone, serde::Serialize)]
pub struct MessageEvent {
    pub chat: String,
    pub sender: String,
    pub text: String,
    pub at: i64,
}

/// 单通道健康状态事件（P0-2：分通道上报，通道挂了用户看得见）
#[derive(Clone, serde::Serialize, PartialEq)]
pub struct StatusEvent {
    pub channel: Channel,
    pub ok: bool,
    pub detail: String,
    pub paused: bool,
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

/// FNV-1a 64 位哈希（P1-2：去重 key 用完整内容哈希，
/// 替代旧"内容前 20 字符"——10s 内同前缀的不同长消息不再被误吞）
fn fnv1a_hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9f8c_e484_2225;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// 关注匹配（P1-9/P2-7）：仅针对**会话名**双向包含、大小写不敏感；
/// 条目支持「主词|别名」写法（任一别名命中即算该条命中，返回整条目作去重 key）；
/// 1 字符关注词不参与匹配（防大范围误报）。纯函数便于单测。
fn match_watch(watchlist: &[String], chat_name: &str) -> Option<String> {
    let name_lower = chat_name.to_lowercase();
    if name_lower.is_empty() {
        return None;
    }
    for entry in watchlist {
        for word in entry.split('|') {
            let w = word.trim();
            if w.chars().count() < 2 {
                continue;
            }
            let wl = w.to_lowercase();
            if name_lower.contains(&wl) || wl.contains(&name_lower) {
                return Some(entry.clone());
            }
        }
    }
    None
}

/// P2-7：记录关注词命中时间戳（近 24h 滑窗，仅内存不落盘，辅助调优关注词）
fn record_watch_hit(hits: &Mutex<HashMap<String, Vec<i64>>>, entry: &str) {
    hits.lock()
        .unwrap()
        .entry(entry.to_string())
        .or_default()
        .push(now_millis());
}

/// 把通知通道的"发送者：内容"全文拆成 (sender, text)（P3-9 后端结构化）。
/// 规则：优先全角冒号；ASCII 冒号仅在不像 URL/时间时拆分
/// （防 "https://…"、"20:01" 被误拆出假发送者）。
fn split_sender(body: &str) -> (String, String) {
    if let Some(i) = body.find('：') {
        let sender = body[..i].trim();
        if !sender.is_empty() && sender.chars().count() <= 30 {
            return (
                sender.to_string(),
                body[i + '：'.len_utf8()..].trim().to_string(),
            );
        }
        return (String::new(), body.to_string());
    }
    if let Some(i) = body.find(':') {
        let sender = body[..i].trim();
        let looks_url = body[i..].starts_with("://") || sender.contains('.');
        let looks_time = !sender.is_empty() && sender.chars().all(|c| c.is_ascii_digit());
        if !looks_url && !looks_time && sender.chars().count() <= 30 {
            return (sender.to_string(), body[i + 1..].trim_start().to_string());
        }
    }
    (String::new(), body.to_string())
}

/// 指数退避毫秒：第 n 次 → min(2^n * 1s, 30s)
fn backoff_ms(attempt: u32) -> u64 {
    (1000u64 << attempt.min(5)).min(30_000)
}

/// 去重双窗口（P1-10）：同通道短窗口防连报；跨通道长窗口压制"回声"。
/// 实测场景：QQ 隐藏期间通知通道已弹过的消息，置前台后 UIA 用旧基线对比出
/// "变化"再次上报，21s 后旧的单窗口（10s）已失效导致重复弹卡。
const DEDUP_SAME_CHANNEL_MS: i64 = 10_000;
const DEDUP_CROSS_CHANNEL_MS: i64 = 600_000;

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

/// 持久化 + 应用 + 广播 + 同步托盘勾选态
fn sync_all(app: &AppHandle) {
    let cfg = app.state::<SharedState>().config.read().unwrap().clone();
    // 监听线程侧门阀：暂停或通知通道停用时丢弃新通知（P0-3/P2-11）。
    // 所有改动配置的路径（命令/托盘）都经过本函数，门阀在此统一收敛。
    if let Some(st) = app.try_state::<SharedState>() {
        st.notify_gate
            .store(cfg.paused || !cfg.notify_enabled, Ordering::Relaxed);
    }
    let _ = config::save(app, &cfg);
    apply_config_to_windows(app, &cfg);
    let _ = app.emit("config:updated", &cfg);
    if let Some(items) = app.try_state::<TrayItems>() {
        let _ = items.overlay.set_checked(cfg.overlay_visible);
        let _ = items.pause.set_checked(cfg.paused);
        // 透明度档位勾选同步（背景/文字两组，按整百分数比对，都不相等则全不勾）
        let cur_win = (cfg.opacity * 100.0).round() as i32;
        for (item, lvl) in items.win_opacity_items.iter().zip(OPACITY_LEVELS) {
            let _ = item.set_checked((lvl * 100.0).round() as i32 == cur_win);
        }
        let cur_txt = (cfg.text_opacity * 100.0).round() as i32;
        for (item, lvl) in items.txt_opacity_items.iter().zip(OPACITY_LEVELS) {
            let _ = item.set_checked((lvl * 100.0).round() as i32 == cur_txt);
        }
    }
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

/// 启动警告（配置损坏备份等）；取走即清空，避免重复打扰
#[tauri::command]
fn get_startup_warnings(state: tauri::State<SharedState>) -> Vec<String> {
    std::mem::take(&mut *state.startup_warnings.lock().unwrap())
}

#[tauri::command]
fn save_config(
    state: tauri::State<SharedState>,
    app: AppHandle,
    config: AppConfig,
) -> Result<(), String> {
    let old = state.config.read().unwrap().clone();
    let shortcuts_changed = old.shortcut_toggle_overlay != config.shortcut_toggle_overlay
        || old.shortcut_toggle_lock != config.shortcut_toggle_lock
        || old.shortcut_toggle_pause != config.shortcut_toggle_pause;
    *state.config.write().unwrap() = config;
    // 走统一同步路径：持久化 + 应用窗口 + 门阀 + 广播 + 同步托盘勾选态
    sync_all(&app);
    if shortcuts_changed {
        apply_shortcuts(&app);
    }
    Ok(())
}

/// 暂停/恢复监听（设置页与托盘共用实现，热键也走这里）。
/// 同时更新两个通道的状态缓存与事件，UI 两行立即反映。
fn apply_paused(app: &AppHandle, paused: bool) -> Result<(), String> {
    {
        let state = app.state::<SharedState>();
        {
            let mut cfg = state.config.write().unwrap();
            cfg.paused = paused;
        }
        let detail = if paused {
            "已暂停监听"
        } else {
            "已恢复，正在监听"
        };
        for (channel, cache) in [
            (Channel::Uia, &state.status_uia),
            (Channel::Notify, &state.status_notify),
        ] {
            let s = StatusEvent {
                channel,
                ok: true,
                detail: detail.into(),
                paused,
            };
            *cache.lock().unwrap() = Some(s.clone());
            let event = match channel {
                Channel::Uia => "qq:status",
                Channel::Notify => "qq:notify-status",
            };
            let _ = app.emit(event, &s);
        }
    }
    sync_all(app);
    Ok(())
}

#[tauri::command]
fn set_paused(app: AppHandle, paused: bool) -> Result<(), String> {
    apply_paused(&app, paused)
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
    let state = app.state::<SharedState>();
    let Some(w) = app.get_webview_window("overlay") else {
        return Ok(());
    };
    if !interactive {
        // 锁定前记住当前位置与大小
        if let (Ok(pos), Ok(size)) = (w.outer_position(), w.outer_size()) {
            let mut cfg = state.config.write().unwrap();
            cfg.overlay_x = Some(pos.x);
            cfg.overlay_y = Some(pos.y);
            cfg.overlay_w = Some(size.width);
            cfg.overlay_h = Some(size.height);
        }
    }
    {
        let mut cfg = state.config.write().unwrap();
        cfg.overlay_locked = !interactive;
    }
    w.set_ignore_cursor_events(!interactive)
        .map_err(|e| e.to_string())?;
    if interactive && focus {
        let _ = w.set_focus();
    }
    let cfg = state.config.read().unwrap().clone();
    let _ = config::save(app, &cfg);
    let _ = app.emit("config:updated", &cfg);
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
fn reset_overlay_geometry(state: tauri::State<SharedState>, app: AppHandle) -> Result<(), String> {
    {
        let mut cfg = state.config.write().unwrap();
        cfg.overlay_x = None;
        cfg.overlay_y = None;
        cfg.overlay_w = None;
        cfg.overlay_h = None;
    }
    if let Some(w) = app.get_webview_window("overlay") {
        if let Ok(Some(m)) = w.primary_monitor() {
            let (mp, ms) = (m.position(), m.size());
            let ws = w.outer_size().unwrap_or_default();
            let x = mp.x + ((ms.width as i32 - ws.width as i32) / 2).max(0);
            let y = mp.y + ((ms.height as i32 - ws.height as i32) / 4).max(0);
            let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
        }
    }
    let cfg = state.config.read().unwrap().clone();
    config::save(&app, &cfg)?;
    let _ = app.emit("config:updated", &cfg);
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
    let cutoff = now_millis() - 24 * 3600 * 1000;
    let mut map = state.watch_hits.lock().unwrap();
    let mut out: Vec<(String, u32)> = map
        .iter_mut()
        .map(|(k, v)| {
            v.retain(|t| *t >= cutoff);
            (k.clone(), v.len() as u32)
        })
        .filter(|(_, c)| *c > 0)
        .collect();
    map.retain(|_, v| !v.is_empty());
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// P2-10：一键导出诊断信息（版本/配置摘要/通道状态/快捷键错误/QQ 树摘要/日志尾部）。
/// 用户手动触发并明示导出路径（NFR-1 白名单第三类）；release 日志本就不含消息正文。
/// 时间戳由前端生成传入（避免后端引日期库），仅保留文件名安全字符。
#[tauri::command]
async fn export_diagnostics(app: AppHandle, stamp: String) -> Result<String, String> {
    // 先在锁作用域内取齐状态快照（锁不得跨 await），再去做慢的 UIA 树遍历
    let mut s;
    {
        let state = app.state::<SharedState>();
        let cfg = state.config.read().unwrap().clone();
        let pkg = app.package_info();

        let mut head = String::new();
        head.push_str("QWatcher 诊断信息\n");
        head.push_str(&format!("生成时间: {stamp}\n"));
        head.push_str(&format!("版本: v{}\n", pkg.version));
        head.push_str(&format!("系统: {}\n\n", std::env::consts::OS));

        head.push_str("== 配置摘要 ==\n");
        head.push_str(&format!(
            "关注词数: {}；轮询间隔: {}ms；最多显示: {} 条\n",
            cfg.watchlist.len(),
            cfg.poll_interval_ms,
            cfg.max_messages
        ));
        head.push_str(&format!(
            "通知通道启用: {}；UIA 通道启用: {}；暂停中: {}；悬浮窗锁定: {}；性能模式: {}；自动过期: {}s\n\n",
            cfg.notify_enabled, cfg.uia_enabled, cfg.paused, cfg.overlay_locked, cfg.performance_mode, cfg.auto_hide_seconds
        ));

        head.push_str("== 通道状态 ==\n");
        if let Some(st) = state.status_uia.lock().unwrap().as_ref() {
            head.push_str(&format!("UIA: ok={} {}\n", st.ok, st.detail));
        }
        if let Some(st) = state.status_notify.lock().unwrap().as_ref() {
            head.push_str(&format!("通知: ok={} {}\n", st.ok, st.detail));
        }
        if let Some(err) = state.shortcut_error.lock().unwrap().as_ref() {
            head.push_str(&format!("快捷键注册异常: {err}\n"));
        }
        s = head;
    }

    let safe_stamp: String = stamp
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();

    // QQ 窗口树摘要（COM 遍历较慢，放阻塞线程池；QQ 未运行时其余诊断内容不受影响）
    match tauri::async_runtime::spawn_blocking(|| uia::dump_tree(10, 20)).await {
        Ok(Ok(tree)) => {
            s.push_str("\n== QQ 窗口树摘要 ==\n");
            s.push_str(&tree);
            s.push('\n');
        }
        _ => s.push_str("\n== QQ 窗口树摘要 ==\n读取失败（QQ 未运行或窗口不可见）\n"),
    }

    // 日志尾部（release 仅健康/错误诊断信息）
    if let Ok(log_dir) = app.path().app_log_dir() {
        let log_path = log_dir.join("qwatcher.log");
        if let Ok(bytes) = std::fs::read(&log_path) {
            const TAIL: usize = 16 * 1024;
            let start = bytes.len().saturating_sub(TAIL);
            let mut tail = &bytes[start..];
            // 截到 UTF-8 边界
            while !tail.is_empty() && std::str::from_utf8(tail).is_err() {
                tail = &tail[1..];
            }
            s.push_str("\n== 日志尾部（最后 16KB）==\n");
            s.push_str(&String::from_utf8_lossy(tail));
        }
    }

    let dir = config::data_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = dir.join(format!("diagnostics-{safe_stamp}.txt"));
    std::fs::write(&out, &s).map_err(|e| format!("写入失败: {e}"))?;

    use tauri_plugin_opener::OpenerExt;
    let _ = app.opener().reveal_item_in_dir(&out);
    Ok(out.display().to_string())
}

/// 唤起主窗口（overlay 首次引导的「打开设置」按钮用，P2-9）
#[tauri::command]
fn show_main_window(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// 更新指定通道的状态（变化才 emit，并写入缓存供前端启动时拉取）
fn update_status(
    app: &AppHandle,
    cache: &Arc<Mutex<Option<StatusEvent>>>,
    last: &mut Option<StatusEvent>,
    s: StatusEvent,
) {
    let changed = last.as_ref() != Some(&s);
    *last = Some(s.clone());
    *cache.lock().unwrap() = Some(s.clone());
    if changed {
        let _ = match s.channel {
            Channel::Uia => app.emit("qq:status", &s),
            Channel::Notify => app.emit("qq:notify-status", &s),
        };
    }
}

/// 构造通知通道状态上报闭包：缓存 + 去重 emit + 落盘日志（P0-2/P3-3）。
/// 日志只含通道健康信息，不含消息正文（NFR-1）。
fn make_notify_reporter(
    app: &AppHandle,
    config: Arc<RwLock<AppConfig>>,
    cache: Arc<Mutex<Option<StatusEvent>>>,
) -> notify_listener::StatusReporter {
    let app = app.clone();
    let last: Arc<Mutex<Option<StatusEvent>>> = Arc::new(Mutex::new(None));
    Arc::new(move |ok, detail| {
        let paused = config.read().unwrap().paused;
        let s = StatusEvent {
            channel: Channel::Notify,
            ok,
            detail,
            paused,
        };
        {
            let mut l = last.lock().unwrap();
            let changed = l.as_ref() != Some(&s);
            *l = Some(s.clone());
            if !changed {
                *cache.lock().unwrap() = Some(s);
                return;
            }
        }
        if ok {
            log::info!("[notify] {}", s.detail);
        } else {
            log::warn!("[notify] {}", s.detail);
        }
        *cache.lock().unwrap() = Some(s.clone());
        let _ = app.emit("qq:notify-status", &s);
    })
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
    match hit {
        Some(HotkeyAction::ToggleOverlay) => {
            app.state::<SharedState>()
                .config
                .write()
                .unwrap()
                .overlay_visible ^= true;
            sync_all(app);
        }
        Some(HotkeyAction::ToggleLock) => {
            let locked = app
                .state::<SharedState>()
                .config
                .read()
                .unwrap()
                .overlay_locked;
            let _ = apply_interactive(app, locked, false);
        }
        Some(HotkeyAction::TogglePause) => {
            let paused = app.state::<SharedState>().config.read().unwrap().paused;
            let _ = apply_paused(app, !paused);
        }
        None => {}
    }
}

/// P1-1：QQ 未运行时的有效轮询间隔 = 基础间隔 × 2^n，封顶 10s
fn backoff_poll(base_ms: u64, streak: u32) -> u64 {
    base_ms
        .max(500)
        .saturating_mul(1u64 << streak.min(4))
        .min(10_000)
}

/// P1-1 进程预筛：QQNT 主进程名为 QQ.exe。Toolhelp 快照枚举微秒级开销，
/// QQ 未运行时跳过 UIA 读取，省掉昂贵的 COM 无障碍树遍历。
fn qq_running() -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    // SAFETY: Toolhelp 快照枚举，句柄用完即关；仅读进程名
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return true; // 枚举失败按"在运行"处理：宁可照常轮询也不错误降频
        };
        let mut found = false;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let name = String::from_utf16_lossy(&entry.szExeFile);
                if name
                    .split('\0')
                    .next()
                    .unwrap_or_default()
                    .eq_ignore_ascii_case("qq.exe")
                {
                    found = true;
                    break;
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(HANDLE(snap.0));
        found
    }
}

/// 悬浮窗几何防抖落盘线程（P1-8）：
/// Moved/Resized 事件只打脏标记，本线程每 300ms 检查、静止 ≥800ms 才写盘——
/// 拖完不锁定直接退出也不丢位置。
fn geometry_flush_loop(
    app: AppHandle,
    config: Arc<RwLock<AppConfig>>,
    dirty: Arc<Mutex<Option<Instant>>>,
) {
    loop {
        thread::sleep(Duration::from_millis(300));
        let Some(t) = *dirty.lock().unwrap() else {
            continue;
        };
        if t.elapsed() < Duration::from_millis(800) {
            continue;
        }
        *dirty.lock().unwrap() = None;
        let Some(w) = app.get_webview_window("overlay") else {
            continue;
        };
        let (Ok(pos), Ok(size)) = (w.outer_position(), w.outer_size()) else {
            continue;
        };
        {
            let mut cfg = config.write().unwrap();
            cfg.overlay_x = Some(pos.x);
            cfg.overlay_y = Some(pos.y);
            cfg.overlay_w = Some(size.width);
            cfg.overlay_h = Some(size.height);
        }
        let cfg = config.read().unwrap().clone();
        let _ = config::save(&app, &cfg);
    }
}

/// 把悬浮窗位置 clamp 到虚拟桌面内，左上角至少留出 MARGIN 可见像素，
/// 防止"拔掉副屏 + 锁定穿透"后窗口不可达（P1-8）。
fn clamp_to_virtual_desktop(x: i32, y: i32, monitors: &[(i32, i32, u32, u32)]) -> (i32, i32) {
    const MARGIN: i32 = 120;
    if monitors.is_empty() {
        return (x, y);
    }
    let min_x = monitors.iter().map(|m| m.0).min().unwrap_or(0);
    let min_y = monitors.iter().map(|m| m.1).min().unwrap_or(0);
    let max_x = monitors
        .iter()
        .map(|m| m.0.saturating_add(m.2 as i32))
        .max()
        .unwrap_or(0);
    let max_y = monitors
        .iter()
        .map(|m| m.1.saturating_add(m.3 as i32))
        .max()
        .unwrap_or(0);
    (
        x.clamp(min_x, (max_x - MARGIN).max(min_x)),
        y.clamp(min_y, (max_y - MARGIN).max(min_y)),
    )
}

/// 后台轮询线程：双通道调度 -> 白名单过滤 -> 内容去重 -> 推送新消息。
/// - UIA 惰性初始化：COM 创建失败按指数退避重试并上报，绝不永久退出（P0-4/NFR-2）；
/// - 无论关注列表是否为空都执行读取，保证状态及时上报。
fn poll_loop(
    app: AppHandle,
    config: Arc<RwLock<AppConfig>>,
    status_uia: Arc<Mutex<Option<StatusEvent>>>,
    status_notify: Arc<Mutex<Option<StatusEvent>>>,
    notify_gate: Arc<AtomicBool>,
) {
    // diff 基线：会话名 -> (发送者, 预览, 未读数)。
    // P1-4：不再使用含时间文本的 raw_name，跨天重渲染不会误报；
    // 读取失败时不清空：QQ 最小化期间保留快照，恢复后仍能对比补报。
    let mut last: HashMap<String, (String, String, u32)> = HashMap::new();
    let mut last_status: Option<StatusEvent> = None;
    let mut reader = uia::ConversationReader::new();
    let mut uia: Option<UIAutomation> = None;
    let mut uia_attempts: u32 = 0;
    let mut next_init_at = Instant::now();
    // P1-1：QQ 连续缺席轮数（指数降频）；P2-11：UIA 停用只上报一次
    let mut qq_miss_streak: u32 = 0;
    let mut uia_disabled_reported = false;

    // 通道1（主力）：UserNotificationListener（STA 线程，官方 API，实时读通知中心）。
    // 通过 channel 把新通知发到本循环，统一去重后 emit。
    // notify_gate = 暂停 || 通知通道停用（P0-3/P2-11），由 sync_all 统一维护。
    let (notify_tx, notify_rx) = std::sync::mpsc::channel::<notify_listener::NotifyItem>();
    let report = make_notify_reporter(&app, config.clone(), status_notify.clone());
    notify_listener::spawn(notify_tx, 800, notify_gate, report);

    // 内容去重："{关注词}|{核心内容哈希}" -> (上次上报时间, 通道)。
    // 同通道短窗口防连报；跨通道长窗口压制回声（P1-10：QQ 置前台时 UIA 补报
    // 数分钟前通知通道已弹过的内容，10s 短窗挡不住）。
    let mut last_emit_at: HashMap<String, (i64, Channel)> = HashMap::new();
    // 暂停边沿检测：恢复瞬间清空通道内残留（标志传播间隙漏入的旧通知）
    let mut was_paused = true;
    // 调试日志去重（仅内容变化时打印，避免每秒刷屏）
    #[cfg(debug_assertions)]
    let mut last_dbg: Option<String> = None;
    // P1-5：去重表每小时清理一次，长期运行不无界增长
    let mut last_dedup_gc = Instant::now();

    loop {
        let cfg = config.read().unwrap().clone();

        if last_dedup_gc.elapsed() >= Duration::from_secs(3600) {
            last_dedup_gc = Instant::now();
            let now = now_millis();
            // 保留跨通道长窗内的条目即可（更旧的已不可能再命中）
            last_emit_at.retain(|_, (t, _)| now - *t < DEDUP_CROSS_CHANNEL_MS * 2);
        }

        // P1-1 进程预筛：QQ 未运行时指数拉长本轮睡眠（封顶 10s），
        // 省掉无谓的 COM 无障碍树遍历；通知通道照常工作（系统级 API，开销可忽略）
        let mut interval = cfg.poll_interval_ms.max(500);
        let qq_up = qq_running();
        if cfg.uia_enabled {
            if qq_up {
                qq_miss_streak = 0;
            } else {
                qq_miss_streak += 1;
                interval = backoff_poll(interval, qq_miss_streak);
                if qq_miss_streak == 1 {
                    update_status(
                        &app,
                        &status_uia,
                        &mut last_status,
                        StatusEvent {
                            channel: Channel::Uia,
                            ok: true,
                            detail: "未检测到 QQ 进程，已自动降低轮询频率；QQ 启动后立即恢复"
                                .into(),
                            paused: false,
                        },
                    );
                }
            }
        }
        thread::sleep(Duration::from_millis(interval));

        if cfg.paused {
            last.clear();
            update_status(
                &app,
                &status_uia,
                &mut last_status,
                StatusEvent {
                    channel: Channel::Uia,
                    ok: true,
                    detail: "已暂停监听".into(),
                    paused: true,
                },
            );
            was_paused = true;
            continue;
        }
        if was_paused {
            while notify_rx.try_recv().is_ok() {}
            was_paused = false;
        }

        // ---- 通道1（主力）：UserNotificationListener 新通知（全文，实时）----
        while let Ok(n) = notify_rx.try_recv() {
            let Some(w) = match_watch(&cfg.watchlist, &n.chat) else {
                continue;
            };
            record_watch_hit(&app.state::<SharedState>().watch_hits, &w);
            let (sender, text) = split_sender(&n.body);
            let key_src = if sender.is_empty() {
                text.clone()
            } else {
                format!("{sender}：{text}")
            };
            let key = format!("{w}|{:016x}", fnv1a_hash(&key_src));
            if take_emit_slot(&mut last_emit_at, &key, Channel::Notify) {
                // 消息正文仅 debug 构建记录（NFR-1）
                #[cfg(debug_assertions)]
                log::debug!("[notify] 新通知: {} | {}", n.chat, n.body);
                let _ = app.emit(
                    "qq:new-message",
                    MessageEvent {
                        chat: n.chat.clone(),
                        sender,
                        text,
                        at: now_millis(),
                    },
                );
            }
        }

        // ---- P2-11 通道开关：UIA 停用时跳过读取与初始化 ----
        if !cfg.uia_enabled {
            if !uia_disabled_reported {
                uia_disabled_reported = true;
                update_status(
                    &app,
                    &status_uia,
                    &mut last_status,
                    StatusEvent {
                        channel: Channel::Uia,
                        ok: true,
                        detail: "UIA 通道已在设置中停用".into(),
                        paused: false,
                    },
                );
            }
            // 停用期间清空基线：重新启用后从零对比，不会拿停用期间的旧快照补报
            last.clear();
            continue;
        }
        uia_disabled_reported = false;
        // P1-1：QQ 未运行——降频睡眠已在循环头部处理，本轮直接跳过昂贵的树遍历
        if !qq_up {
            continue;
        }

        // ---- UIA 惰性初始化（P0-4：失败退避重试，期间通知通道照常工作）----
        if uia.is_none() && Instant::now() >= next_init_at {
            match UIAutomation::new() {
                Ok(u) => {
                    log::info!("[uia] 初始化成功");
                    // 旧实例的元素指针已作废，pane 缓存一并重置
                    reader = uia::ConversationReader::new();
                    uia = Some(u);
                    uia_attempts = 0;
                }
                Err(e) => {
                    uia_attempts += 1;
                    next_init_at = Instant::now() + Duration::from_millis(backoff_ms(uia_attempts));
                    update_status(
                        &app,
                        &status_uia,
                        &mut last_status,
                        StatusEvent {
                            channel: Channel::Uia,
                            ok: false,
                            detail: format!("UIA 初始化失败，重试中（第 {uia_attempts} 次）：{e}"),
                            paused: false,
                        },
                    );
                    continue;
                }
            }
        }
        let Some(uia_ref) = uia.as_ref() else {
            continue;
        };

        // ---- 通道2：UIA 会话列表（前台；覆盖"当前打开的会话"——它们不产生系统通知）----
        match reader.read(uia_ref) {
            Ok(items) => {
                // 调试日志：验证 QQ 后台/最小化时会话列表数据是否仍在更新（仅变化时打印）
                #[cfg(debug_assertions)]
                {
                    let summary: Vec<String> = items
                        .iter()
                        .take(4)
                        .map(|i| {
                            format!(
                                "{}[{}]{}",
                                i.chat_name,
                                i.unread.map(|n| n.to_string()).unwrap_or_default(),
                                i.preview
                            )
                        })
                        .collect();
                    let s = format!("{:?}", summary);
                    if last_dbg.as_deref() != Some(&s) {
                        log::debug!("[poll] ok {}条: {}", items.len(), s);
                        last_dbg = Some(s);
                    }
                }
                let detail = if cfg.watchlist.is_empty() {
                    "已连接 QQ（关注列表为空）".to_string()
                } else {
                    "已连接 QQ，正在监听".to_string()
                };
                update_status(
                    &app,
                    &status_uia,
                    &mut last_status,
                    StatusEvent {
                        channel: Channel::Uia,
                        ok: true,
                        detail,
                        paused: false,
                    },
                );

                if cfg.watchlist.is_empty() {
                    last.clear();
                    continue;
                }

                let mut cur: HashMap<String, (String, String, u32)> = HashMap::new();
                for it in items {
                    // P1-9：只匹配会话名；不再兜底匹配含消息预览的 raw_name
                    let Some(w) = match_watch(&cfg.watchlist, &it.chat_name) else {
                        continue;
                    };
                    record_watch_hit(&app.state::<SharedState>().watch_hits, &w);
                    let unread_now = it.unread.unwrap_or(0);
                    cur.insert(
                        it.chat_name.clone(),
                        (it.sender.clone(), it.preview.clone(), unread_now),
                    );
                    if let Some((prev_sender, prev_preview, prev_unread)) = last.get(&it.chat_name)
                    {
                        // 变化判定（P1-4）：预览/发送者变化，或未读数增长；
                        // 时间文本已不在基准内，跨天重渲染不误报
                        let changed = *prev_sender != it.sender
                            || *prev_preview != it.preview
                            || unread_now > *prev_unread;
                        if changed {
                            // 去重 key 用核心内容（P1-10：不含"另有 N 条未展示"注记，
                            // 保证与通知通道同一消息算出同一个 key，跨通道长窗才能命中）
                            let key_src = if it.sender.is_empty() {
                                it.preview.clone()
                            } else {
                                format!("{}：{}", it.sender, it.preview)
                            };
                            let key = format!("{w}|{:016x}", fnv1a_hash(&key_src));
                            if take_emit_slot(&mut last_emit_at, &key, Channel::Uia) {
                                let mut text = it.preview.clone();
                                // 会话列表预览只含最后一条：未读增量>1 时标注漏掉的条数
                                let missed = unread_now.saturating_sub(*prev_unread + 1);
                                if missed > 0 {
                                    text.push_str(&format!("（另有 {missed} 条未展示）"));
                                }
                                let _ = app.emit(
                                    "qq:new-message",
                                    MessageEvent {
                                        chat: it.chat_name.clone(),
                                        sender: it.sender.clone(),
                                        text,
                                        at: now_millis(),
                                    },
                                );
                            }
                        }
                    }
                }
                last = cur;
            }
            Err(e) => {
                // 调试日志：错误文本变化时才打印（避免后台期间每秒刷屏）
                #[cfg(debug_assertions)]
                {
                    if last_dbg.as_deref() != Some(e.as_str()) {
                        log::debug!("[poll] err: {e}");
                        last_dbg = Some(e.clone());
                    }
                }
                // 不清空基线：QQ 最小化/窗口不可见时 UIA 可能读不到，
                // 保留上轮快照，恢复后可对比出期间的变化
                update_status(
                    &app,
                    &status_uia,
                    &mut last_status,
                    StatusEvent {
                        channel: Channel::Uia,
                        ok: false,
                        detail: format!("{e}（QQ 窗口不可见时暂停读取，恢复后自动继续）"),
                        paused: false,
                    },
                );
            }
        }
    }
}

/// 内容去重：同一 key 在窗口内只允许一次上报。
/// 双窗口：同通道按短窗口（连发相同内容 10s 后仍可正常上报）；
/// 跨通道按长窗口（P1-10：压制另一通道数分钟后的回声/补报）。
fn take_emit_slot(map: &mut HashMap<String, (i64, Channel)>, key: &str, channel: Channel) -> bool {
    let now = now_millis();
    if let Some((t, ch)) = map.get(key) {
        let window = if *ch == channel {
            DEDUP_SAME_CHANNEL_MS
        } else {
            DEDUP_CROSS_CHANNEL_MS
        };
        if now - *t < window {
            return false;
        }
    }
    map.insert(key.to_string(), (now, channel));
    true
}

/// 生成一组透明度档位菜单项（prefix=win/txt，id 如 win20/txt100）
fn build_opacity_items(
    app: &tauri::App,
    prefix: &str,
    cur_pct: i32,
) -> tauri::Result<Vec<CheckMenuItem<tauri::Wry>>> {
    let mut items = Vec::new();
    for lvl in OPACITY_LEVELS {
        let pct = (lvl * 100.0).round() as i32;
        items.push(CheckMenuItem::with_id(
            app,
            format!("{prefix}{pct}"),
            format!("{pct}%"),
            true,
            pct == cur_pct,
            None::<&str>,
        )?);
    }
    Ok(items)
}

/// 构建系统托盘。按语义分组（分隔线隔开）：
/// 设置 / 悬浮窗+清空 / 透明度 / 暂停 / 退出
fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let cfg = app.state::<SharedState>().config.read().unwrap().clone();

    let settings = MenuItem::with_id(app, "settings", "显示设置", true, None::<&str>)?;
    let overlay = CheckMenuItem::with_id(
        app,
        "overlay",
        "显示悬浮窗",
        true,
        cfg.overlay_visible,
        None::<&str>,
    )?;
    let pause = CheckMenuItem::with_id(app, "pause", "暂停监听", true, cfg.paused, None::<&str>)?;
    let clear_msgs = MenuItem::with_id(app, "clear-msgs", "清空消息", true, None::<&str>)?;
    let win_items = build_opacity_items(app, "win", (cfg.opacity * 100.0).round() as i32)?;
    let txt_items = build_opacity_items(app, "txt", (cfg.text_opacity * 100.0).round() as i32)?;
    let win_refs: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = win_items
        .iter()
        .map(|i| i as &dyn tauri::menu::IsMenuItem<tauri::Wry>)
        .collect();
    let txt_refs: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = txt_items
        .iter()
        .map(|i| i as &dyn tauri::menu::IsMenuItem<tauri::Wry>)
        .collect();
    let win_menu = Submenu::with_id_and_items(app, "win-opacity", "背景透明度", true, &win_refs)?;
    let txt_menu = Submenu::with_id_and_items(app, "txt-opacity", "文字透明度", true, &txt_refs)?;
    // 分隔线按语义分组：设置 ‖ 悬浮窗+清空 ‖ 透明度 ‖ 暂停 ‖ 退出
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let sep4 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &settings,
            &sep1,
            &overlay,
            &clear_msgs,
            &sep2,
            &win_menu,
            &txt_menu,
            &sep3,
            &pause,
            &sep4,
            &quit,
        ],
    )?;

    app.manage(TrayItems {
        overlay: overlay.clone(),
        pause: pause.clone(),
        win_opacity_items: win_items,
        txt_opacity_items: txt_items,
    });

    let mut tray = TrayIconBuilder::with_id("tray")
        .tooltip("QQ 消息悬浮窗")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "settings" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.set_focus();
                }
            }
            "overlay" => {
                let state = app.state::<SharedState>();
                let mut cfg = state.config.write().unwrap();
                cfg.overlay_visible = !cfg.overlay_visible;
                drop(cfg);
                sync_all(app);
            }
            "pause" => {
                let state = app.state::<SharedState>();
                let mut cfg = state.config.write().unwrap();
                cfg.paused = !cfg.paused;
                drop(cfg);
                sync_all(app);
            }
            "clear-msgs" => {
                // P2-8：托盘一键清空悬浮窗卡片（overlay 窗口监听 qq:clear）
                let _ = app.emit("qq:clear", ());
            }
            id if id.starts_with("win") => {
                // 托盘背景透明度档位：win20..win100
                if let Ok(pct) = id[3..].parse::<i32>() {
                    if OPACITY_LEVELS
                        .iter()
                        .any(|l| (l * 100.0).round() as i32 == pct)
                    {
                        app.state::<SharedState>().config.write().unwrap().opacity =
                            pct as f64 / 100.0;
                        sync_all(app);
                    }
                }
            }
            id if id.starts_with("txt") => {
                // 托盘文字透明度档位：txt20..txt100
                if let Ok(pct) = id[3..].parse::<i32>() {
                    if OPACITY_LEVELS
                        .iter()
                        .any(|l| (l * 100.0).round() as i32 == pct)
                    {
                        app.state::<SharedState>()
                            .config
                            .write()
                            .unwrap()
                            .text_opacity = pct as f64 / 100.0;
                        sync_all(app);
                    }
                }
            }
            "quit" => app.exit(0),
            _ => {}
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
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.set_focus();
            }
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

            let shared_config = Arc::new(RwLock::new(cfg));
            let status_uia = Arc::new(Mutex::new(None::<StatusEvent>));
            let status_notify = Arc::new(Mutex::new(None::<StatusEvent>));
            let startup_warnings = Arc::new(Mutex::new(warning.into_iter().collect::<Vec<_>>()));
            let geometry_dirty: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
            let shortcut_map = Arc::new(RwLock::new(Vec::new()));
            let shortcut_error = Arc::new(Mutex::new(None::<String>));
            // 监听线程门阀（P0-3/P2-11）：初始值 = 暂停 || 通知通道停用，后续由 sync_all 维护
            let notify_gate = {
                let c = shared_config.read().unwrap();
                Arc::new(AtomicBool::new(c.paused || !c.notify_enabled))
            };
            app.manage(SharedState {
                config: shared_config.clone(),
                status_uia: status_uia.clone(),
                status_notify: status_notify.clone(),
                startup_warnings,
                geometry_dirty: geometry_dirty.clone(),
                shortcut_map,
                shortcut_error,
                notify_gate: notify_gate.clone(),
                watch_hits: Arc::new(Mutex::new(HashMap::new())),
            });

            build_tray(app)?;

            // 全局快捷键按配置注册（P2-1）；失败不阻塞启动，信息见设置页
            apply_shortcuts(&handle);

            let h = handle.clone();
            let c = shared_config.clone();
            let d = geometry_dirty;
            thread::spawn(move || geometry_flush_loop(h, c, d));

            thread::spawn(move || {
                poll_loop(
                    handle,
                    shared_config,
                    status_uia,
                    status_notify,
                    notify_gate,
                )
            });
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
                    let state = window.app_handle().state::<SharedState>();
                    *state.geometry_dirty.lock().unwrap() = Some(Instant::now());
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
            show_main_window
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv1a_hash_stable_and_discriminating() {
        assert_eq!(fnv1a_hash("abc"), fnv1a_hash("abc"));
        assert_ne!(fnv1a_hash("abc"), fnv1a_hash("abd"));
    }

    #[test]
    fn take_emit_slot_window() {
        let mut map = HashMap::new();
        assert!(take_emit_slot(&mut map, "k", Channel::Notify));
        // 同通道窗口内拒绝
        assert!(!take_emit_slot(&mut map, "k", Channel::Notify));
        // 不同 key 互不影响
        assert!(take_emit_slot(&mut map, "other", Channel::Notify));
    }

    #[test]
    fn take_emit_slot_cross_channel_suppression() {
        // P1-10 回归：通知通道弹过 21s 后（已超同通道短窗），
        // UIA 通道补报同一内容必须被跨通道长窗压制
        let mut map = HashMap::new();
        map.insert("k".to_string(), (now_millis() - 21_000, Channel::Notify));
        // 同通道：已过 10s 短窗 → 允许再次上报（连发相同内容不被误吞）
        assert!(take_emit_slot(&mut map, "k", Channel::Notify));
        // 换个 key 重放同场景，验证跨通道压制
        map.insert("k2".to_string(), (now_millis() - 21_000, Channel::Notify));
        assert!(!take_emit_slot(&mut map, "k2", Channel::Uia));
        // 跨通道超过长窗（10min）→ 放行（用户真的又收到一条相同消息）
        map.insert("k3".to_string(), (now_millis() - 601_000, Channel::Notify));
        assert!(take_emit_slot(&mut map, "k3", Channel::Uia));
    }

    #[test]
    fn match_watch_cases() {
        let wl = vec!["开黑小队".to_string()];
        // 精确命中
        assert_eq!(match_watch(&wl, "开黑小队").as_deref(), Some("开黑小队"));
        // 子串：会话名包含关注词
        assert_eq!(
            match_watch(&wl, "[开黑小队]（五排）").as_deref(),
            Some("开黑小队")
        );
        // 反向：关注词包含会话名（用户粘贴了带后缀的完整名）
        assert_eq!(match_watch(&wl, "开黑").as_deref(), Some("开黑小队"));
        // 不相关会话
        assert_eq!(match_watch(&wl, "闲聊群"), None);
        // P1-9 回归：关注词仅出现在消息预览中不再命中（匹配只针对会话名）
        assert_eq!(match_watch(&["会议".to_string()], "摸鱼群"), None);
        // 1 字符关注词不参与匹配
        assert_eq!(match_watch(&["1".to_string()], "群123"), None);
        // P2-7：英文大小写不敏感
        let wl = vec!["Ranked Squad".to_string()];
        assert_eq!(
            match_watch(&wl, "ranked squad").as_deref(),
            Some("Ranked Squad")
        );
        assert_eq!(
            match_watch(&wl, "RANKED SQUAD（5 排）").as_deref(),
            Some("Ranked Squad")
        );
        // P2-7：「主词|别名」任一命中即算该条命中，返回整条目
        let wl = vec!["开黑小队|黑店".to_string()];
        assert_eq!(
            match_watch(&wl, "黑店2群").as_deref(),
            Some("开黑小队|黑店")
        );
        assert_eq!(
            match_watch(&wl, "开黑小队").as_deref(),
            Some("开黑小队|黑店")
        );
        // 别名里的 1 字符词不参与匹配，但主词仍可用
        let wl = vec!["开黑小队|A".to_string()];
        assert_eq!(match_watch(&wl, "开黑").as_deref(), Some("开黑小队|A"));
        assert_eq!(match_watch(&wl, "A群"), None);
        // 空关注列表 / 空会话名
        assert_eq!(match_watch(&[], "任意"), None);
        assert_eq!(match_watch(&wl, ""), None);
    }

    #[test]
    fn split_sender_cases() {
        assert_eq!(
            split_sender("张三：你好"),
            ("张三".to_string(), "你好".to_string())
        );
        assert_eq!(
            split_sender("李四: hi"),
            ("李四".to_string(), "hi".to_string())
        );
        // P3-9 回归：URL 不误拆出发送者
        assert_eq!(
            split_sender("https://example.com/a:b"),
            (String::new(), "https://example.com/a:b".to_string())
        );
        // 纯数字前缀（时间）不误拆
        assert_eq!(split_sender("20:01"), (String::new(), "20:01".to_string()));
        // 无冒号原样返回
        assert_eq!(split_sender("666"), (String::new(), "666".to_string()));
        // 空发送者（冒号开头）不拆
        assert_eq!(
            split_sender("：正文"),
            (String::new(), "：正文".to_string())
        );
    }

    #[test]
    fn backoff_ms_caps_at_30s() {
        assert_eq!(backoff_ms(0), 1000);
        assert_eq!(backoff_ms(1), 2000);
        assert_eq!(backoff_ms(5), 30_000);
        assert_eq!(backoff_ms(9), 30_000);
    }

    #[test]
    fn backoff_poll_caps_at_10s_and_never_below_base() {
        // P1-1：QQ 未运行时基础间隔 × 2^n 封顶 10s
        assert_eq!(backoff_poll(1000, 0), 1000);
        assert_eq!(backoff_poll(1000, 1), 2000);
        assert_eq!(backoff_poll(1000, 2), 4000);
        assert_eq!(backoff_poll(1000, 3), 8000);
        assert_eq!(backoff_poll(1000, 4), 10_000); // 封顶（16000 → 10000）
        assert_eq!(backoff_poll(1000, 99), 10_000);
        // 基础间隔本身较大时不被拉低
        assert_eq!(backoff_poll(5000, 0), 5000);
        assert_eq!(backoff_poll(5000, 1), 10_000);
        // 极小配置钳到 500 下限
        assert_eq!(backoff_poll(100, 0), 500);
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
