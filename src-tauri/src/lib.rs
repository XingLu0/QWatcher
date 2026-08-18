mod config;
mod notify_listener;
mod uia;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use uiautomation::UIAutomation;

use config::AppConfig;

/// 全局共享状态（轮询线程、命令、托盘共用）
pub struct SharedState {
    pub config: Arc<RwLock<AppConfig>>,
    pub status: Arc<Mutex<Option<StatusEvent>>>,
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

/// 推送给前端 overlay 的新消息事件
#[derive(Clone, serde::Serialize)]
pub struct MessageEvent {
    pub chat: String,
    pub preview: String,
    pub at: i64,
}

/// QQ 连接状态事件
#[derive(Clone, serde::Serialize, PartialEq)]
pub struct StatusEvent {
    pub ok: bool,
    pub detail: String,
    pub paused: bool,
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
        let _ = if cfg.overlay_visible { w.show() } else { w.hide() };
    }
}

/// 持久化 + 应用 + 广播 + 同步托盘勾选态
fn sync_all(app: &AppHandle) {
    let cfg = app.state::<SharedState>().config.read().unwrap().clone();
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

/// 前端挂载时主动拉取状态，消除事件竞态（修复"卡在等待上报"）
#[tauri::command]
fn get_status(state: tauri::State<SharedState>) -> Option<StatusEvent> {
    state.status.lock().unwrap().clone()
}

#[tauri::command]
fn save_config(state: tauri::State<SharedState>, app: AppHandle, config: AppConfig) -> Result<(), String> {
    *state.config.write().unwrap() = config;
    // 走统一同步路径：持久化 + 应用窗口 + 广播 + 同步托盘勾选态
    // （修复：设置页改透明度后托盘子菜单勾选不更新）
    sync_all(&app);
    Ok(())
}

/// 暂停/恢复监听（设置页与托盘共用路径）
#[tauri::command]
fn set_paused(state: tauri::State<SharedState>, app: AppHandle, paused: bool) -> Result<(), String> {
    {
        let mut cfg = state.config.write().unwrap();
        cfg.paused = paused;
    }
    // 立即更新状态缓存，不等下一轮轮询
    let s = StatusEvent { ok: true, detail: if paused { "已暂停监听".into() } else { "已恢复，正在监听".into() }, paused };
    *app.state::<SharedState>().status.lock().unwrap() = Some(s.clone());
    let _ = app.emit("qq:status", &s);
    sync_all(&app);
    Ok(())
}

/// 手动扫描当前 QQ 会话列表。
/// 必须在独立线程执行：UIAutomation::new() 以 MTA 初始化 COM，
/// 而 Tauri 同步命令运行在已 STA 初始化的主线程，直接调用会报 RPC_E_CHANGED_MODE
/// （即"无法在设置线程模式后对其加以更改"）。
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
/// 锁定时顺带把当前窗口几何写入配置（位置/大小记忆）。
#[tauri::command]
fn set_overlay_interactive(state: tauri::State<SharedState>, app: AppHandle, interactive: bool) -> Result<(), String> {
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
    w.set_ignore_cursor_events(!interactive).map_err(|e| e.to_string())?;
    if interactive {
        let _ = w.set_focus();
    }
    let cfg = state.config.read().unwrap().clone();
    let _ = config::save(&app, &cfg);
    let _ = app.emit("config:updated", &cfg);
    Ok(())
}

/// 前端主动保存悬浮窗几何（备用接口）
#[tauri::command]
fn save_overlay_geometry(state: tauri::State<SharedState>, app: AppHandle, x: i32, y: i32, w: u32, h: u32) -> Result<(), String> {
    {
        let mut cfg = state.config.write().unwrap();
        cfg.overlay_x = Some(x);
        cfg.overlay_y = Some(y);
        cfg.overlay_w = Some(w);
        cfg.overlay_h = Some(h);
    }
    let cfg = state.config.read().unwrap().clone();
    config::save(&app, &cfg)
}

/// 更新状态（去重后 emit 并写入缓存）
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
        let _ = app.emit("qq:status", &s);
    }
}

/// 后台轮询线程：读取会话列表 -> 与上轮快照对比 -> 白名单过滤 -> 推送新消息。
/// 无论关注列表是否为空都执行读取，保证状态及时上报（修复"卡在等待上报"）。
fn poll_loop(app: AppHandle, shared: Arc<RwLock<AppConfig>>, cache: Arc<Mutex<Option<StatusEvent>>>) {
    let uia = match UIAutomation::new() {
        Ok(u) => u,
        Err(e) => {
            update_status(&app, &cache, &mut None, StatusEvent {
                ok: false,
                detail: format!("UIA 初始化失败: {e}"),
                paused: false,
            });
            return;
        }
    };

    // 基线：会话名 -> (比对文本, 未读数)。读取失败时不清空：QQ 最小化/重渲染
    // 期间保留快照，恢复后仍能对比出变化并补报最新消息。
    let mut last: HashMap<String, (String, u32)> = HashMap::new();
    let mut last_status: Option<StatusEvent> = None;
    let mut reader = uia::ConversationReader::new();
    // 通道1（主力）：UserNotificationListener（STA 线程，官方 API，实时读通知中心全文）。
    // 通过 channel 把新通知发到本循环，统一去重后 emit。
    let (notify_tx, notify_rx) = std::sync::mpsc::channel::<notify_listener::NotifyItem>();
    notify_listener::spawn(notify_tx, 800);
    // 内容去重："{watchlist}|{内容前20字}" -> 上次上报时间。双通道（通知/UIA）
    // 按内容去重——同一消息跨通道双报被吞，不同内容（连发多条）都会上报。
    let mut last_emit_at: HashMap<String, i64> = HashMap::new();
    // 调试日志去重（仅内容变化时打印，避免每秒刷屏）
    #[cfg(debug_assertions)]
    let mut last_dbg: Option<String> = None;

    loop {
        let cfg = shared.read().unwrap().clone();
        thread::sleep(Duration::from_millis(cfg.poll_interval_ms.max(500)));

        if cfg.paused {
            last.clear();
            update_status(&app, &cache, &mut last_status, StatusEvent {
                ok: true,
                detail: "已暂停监听".into(),
                paused: true,
            });
            continue;
        }

        let watch_match = |chat: &str| -> Option<String> {
            cfg.watchlist
                .iter()
                .find(|w| !w.is_empty() && (w.contains(chat) || chat.contains(w.as_str())))
                .cloned()
        };

        // ---- 通道1（主力）：UserNotificationListener 新通知（全文，实时）----
        while let Ok(n) = notify_rx.try_recv() {
            let Some(w) = watch_match(&n.chat) else { continue };
            if take_emit_slot(&mut last_emit_at, &format!("{w}|{}", &n.body.chars().take(20).collect::<String>()), 10_000) {
                #[cfg(debug_assertions)]
                eprintln!("[notify] 新通知: {} | {}", n.chat, n.body);
                let _ = app.emit(
                    "qq:new-message",
                    MessageEvent { chat: n.chat.clone(), preview: n.body.clone(), at: now_millis() },
                );
            }
        }

        // ---- 通道2：UIA 会话列表（前台；覆盖"当前打开的会话"——它们不产生系统通知）----
        match reader.read(&uia) {
            Ok(items) => {
                // 调试日志：验证 QQ 后台/最小化时会话列表数据是否仍在更新（仅变化时打印）
                #[cfg(debug_assertions)]
                {
                    let summary: Vec<String> = items
                        .iter()
                        .take(4)
                        .map(|i| format!("{}[{}]{}", i.chat_name, i.unread.map(|n| n.to_string()).unwrap_or_default(), i.preview))
                        .collect();
                    let s = format!("{:?}", summary);
                    if last_dbg.as_deref() != Some(&s) {
                        eprintln!("[poll] ok {}条: {}", items.len(), s);
                        last_dbg = Some(s);
                    }
                }
                let detail = if cfg.watchlist.is_empty() {
                    "已连接 QQ（关注列表为空）".to_string()
                } else {
                    "已连接 QQ，正在监听".to_string()
                };
                update_status(&app, &cache, &mut last_status, StatusEvent { ok: true, detail, paused: false });

                if cfg.watchlist.is_empty() {
                    last.clear();
                    continue;
                }

                let mut cur: HashMap<String, (String, u32)> = HashMap::new();
                for it in items {
                    let matched_w = cfg
                        .watchlist
                        .iter()
                        .find(|w| !w.is_empty() && (it.chat_name.contains(w.as_str()) || it.raw_name.contains(w.as_str())));
                    let Some(w) = matched_w else {
                        continue;
                    };
                    let unread_now = it.unread.unwrap_or(0);
                    if let Some((prev_raw, prev_unread)) = last.get(&it.chat_name) {
                        // 变化判定：预览文本变化，或未读数增长（相同内容连发也能触发）
                        if prev_raw != &it.raw_name || unread_now > *prev_unread {
                            // 结构化预览："发送者：内容"（发送者为空则只有内容）
                            let mut preview = if it.sender.is_empty() {
                                it.preview.clone()
                            } else {
                                format!("{}：{}", it.sender, it.preview)
                            };
                            // 会话列表预览只含最后一条：未读增量>1 时标注漏掉的条数
                            // （QQ 最小化期间的多条消息只能拿到最新一条，用角标增量提示）
                            let missed = unread_now.saturating_sub(prev_unread + 1);
                            if missed > 0 {
                                preview.push_str(&format!("（另有 {missed} 条未展示）"));
                            }
                            let key = format!("{}|{}", w, preview.chars().take(20).collect::<String>());
                            if take_emit_slot(&mut last_emit_at, &key, 10_000) {
                                let _ = app.emit(
                                    "qq:new-message",
                                    MessageEvent { chat: it.chat_name.clone(), preview, at: now_millis() },
                                );
                            }
                        }
                    }
                    cur.insert(it.chat_name, (it.raw_name, unread_now));
                }
                last = cur;
            }
            Err(e) => {
                // 调试日志：错误文本变化时才打印（避免后台期间每秒刷屏）
                #[cfg(debug_assertions)]
                {
                    if last_dbg.as_deref() != Some(e.as_str()) {
                        eprintln!("[poll] err: {e}");
                        last_dbg = Some(e.clone());
                    }
                }
                // 不清空基线：QQ 最小化/窗口不可见时 UIA 可能读不到，
                // 保留上轮快照，恢复后可对比出期间的变化（修复恢复后消息全丢）
                update_status(&app, &cache, &mut last_status, StatusEvent {
                    ok: false,
                    detail: format!("{e}（QQ 窗口不可见时暂停读取，恢复后自动继续）"),
                    paused: false,
                });
            }
        }
    }
}

/// 去重窗口：同一 key 在 window_ms 内只允许一次上报（按内容去重，跨通道防双报）。
/// 返回 true=本次允许上报（并占用窗口）。
fn take_emit_slot(map: &mut HashMap<String, i64>, key: &str, window_ms: i64) -> bool {
    let now = now_millis();
    match map.get(key) {
        Some(t) if now - *t < window_ms => false,
        _ => {
            map.insert(key.to_string(), now);
            true
        }
    }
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

/// 构建系统托盘（显示设置 / 显示悬浮窗 / 背景与文字透明度 / 暂停监听 / 退出）
fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let cfg = app.state::<SharedState>().config.read().unwrap().clone();

    let settings = MenuItem::with_id(app, "settings", "显示设置", true, None::<&str>)?;
    let overlay = CheckMenuItem::with_id(app, "overlay", "显示悬浮窗", true, cfg.overlay_visible, None::<&str>)?;
    let pause = CheckMenuItem::with_id(app, "pause", "暂停监听", true, cfg.paused, None::<&str>)?;
    let win_items = build_opacity_items(app, "win", (cfg.opacity * 100.0).round() as i32)?;
    let txt_items = build_opacity_items(app, "txt", (cfg.text_opacity * 100.0).round() as i32)?;
    let win_refs: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> =
        win_items.iter().map(|i| i as &dyn tauri::menu::IsMenuItem<tauri::Wry>).collect();
    let txt_refs: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> =
        txt_items.iter().map(|i| i as &dyn tauri::menu::IsMenuItem<tauri::Wry>).collect();
    let win_menu = Submenu::with_id_and_items(app, "win-opacity", "背景透明度", true, &win_refs)?;
    let txt_menu = Submenu::with_id_and_items(app, "txt-opacity", "文字透明度", true, &txt_refs)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&settings, &overlay, &win_menu, &txt_menu, &pause, &sep, &quit])?;

    app.manage(TrayItems {
        overlay: overlay.clone(),
        pause: pause.clone(),
        win_opacity_items: win_items,
        txt_opacity_items: txt_items,
    });

    let icon = app
        .default_window_icon()
        .cloned()
        .expect("默认图标缺失（icons 配置异常）");

    TrayIconBuilder::with_id("tray")
        .icon(icon)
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
            id if id.starts_with("win") => {
                // 托盘背景透明度档位：win20..win100
                if let Ok(pct) = id[3..].parse::<i32>() {
                    if OPACITY_LEVELS.iter().any(|l| (l * 100.0).round() as i32 == pct) {
                        app.state::<SharedState>().config.write().unwrap().opacity = pct as f64 / 100.0;
                        sync_all(app);
                    }
                }
            }
            id if id.starts_with("txt") => {
                // 托盘文字透明度档位：txt20..txt100
                if let Ok(pct) = id[3..].parse::<i32>() {
                    if OPACITY_LEVELS.iter().any(|l| (l * 100.0).round() as i32 == pct) {
                        app.state::<SharedState>().config.write().unwrap().text_opacity = pct as f64 / 100.0;
                        sync_all(app);
                    }
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let handle = app.handle().clone();
            let cfg = config::load(&handle);

            // 启动时应用悬浮窗几何/锁定态/可见性（记忆上次状态）
            if let Some(w) = handle.get_webview_window("overlay") {
                if let (Some(x), Some(y)) = (cfg.overlay_x, cfg.overlay_y) {
                    let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
                }
                if let (Some(wd), Some(ht)) = (cfg.overlay_w, cfg.overlay_h) {
                    let _ = w.set_size(tauri::PhysicalSize::new(wd, ht));
                }
                let _ = w.set_ignore_cursor_events(cfg.overlay_locked);
                if !cfg.overlay_visible {
                    let _ = w.hide();
                }
            }

            let shared = Arc::new(RwLock::new(cfg));
            let cache = Arc::new(Mutex::new(None));
            app.manage(SharedState { config: shared.clone(), status: cache.clone() });

            build_tray(app)?;

            thread::spawn(move || poll_loop(handle, shared, cache));
            Ok(())
        })
        .on_window_event(|window, event| {
            // 设置窗口点 X = 隐藏到托盘（退出走托盘菜单）
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            get_status,
            save_config,
            set_paused,
            scan_conversations,
            dump_qq_tree,
            set_overlay_interactive,
            save_overlay_geometry
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
