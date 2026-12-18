//! 通知监听通道（主力）：STA 线程 UserNotificationListener（官方 API，实时读通知中心）。
//!
//! 关键实证（notify_probe_sta 探针）：
//! - RequestAccessAsync/GetNotificationsAsync 的完成回调走 STA 消息泵，
//!   MTA + thread-park 会永久挂起（此前误判为"无包标识应用被禁"）；
//!   STA + PeekMessage 泵则正常完成，且**无需 MSIX 打包**，本机已授权 Allowed。
//! - 通知按 Id 增量 diff（通知被清理/移除时 Id 消失，seen 集合随之收缩）。
//! - 依据 QQ 的 AUMID 过滤（兼容带前后缀的标识）；
//!   text 节点：第 1 个=群名，第 2 个="发送者：内容"全文。
//!
//! P0-2/P0-3（PRD v2.1）：初始化失败不再静默退出线程——改为指数退避重试并
//! 通过 report 回调上报健康状态；权限未授权按慢速重试，授权后自动恢复。
//! 门阀（暂停/通知通道停用，P0-3/P2-11）在本线程侧生效：期间照常维护 seen
//! 集合（保持"跳过存量"语义），但新通知直接丢弃，恢复后不补报。

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
};
use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::NotificationKinds;
use windows::UI::Notifications::UserNotification;
use windows_future::{AsyncStatus, IAsyncOperation};

/// 一条 QQ 通知（已解析）
pub struct NotifyItem {
    /// 群名/好友名（首个 text 节点）
    pub chat: String,
    /// "发送者：内容"全文（由主循环拆分为结构化 sender/text 后再推送前端）
    pub body: String,
    /// 通知产生时间，用于过滤暂停期间创建、恢复后才读到的通知。
    pub created_at: Option<i64>,
}

/// 状态上报回调：(ok, detail)。由 lib.rs 提供，负责缓存、去重 emit 与落盘日志。
pub type StatusReporter = Arc<dyn Fn(bool, String) + Send + Sync>;

/// 指数退避秒数：第 n 次 → min(2^n, 32)：1,2,4,8,16,32…
fn backoff_secs(attempt: u32) -> u64 {
    1u64 << attempt.min(5)
}

/// 启动监听线程。外层为自愈循环（NFR-2：禁止一失败就永久 return）：
/// run_session 因 COM 等致命原因返回后，按退避间隔整轮重建并持续上报状态。
/// `gate` = 暂停 || 通知通道停用（P0-3/P2-11）：true 期间照常维护 seen 集合
/// （保持"跳过存量"语义）但丢弃新通知，恢复后不补报。由配置写入路径 统一维护。
pub fn spawn(
    deliver: impl Fn(NotifyItem) + Send + 'static,
    interval_ms: u64,
    gate: Arc<AtomicBool>,
    report: StatusReporter,
) {
    thread::spawn(move || {
        let mut attempt: u32 = 0;
        loop {
            // SAFETY: COM API 调用，仅使用本线程初始化的 STA
            match unsafe { run_session(&deliver, &gate, &report, interval_ms) } {
                Ok(()) => {
                    log::info!("[notify] 监听会话正常结束");
                    return;
                }
                Err(reason) => {
                    attempt += 1;
                    let wait = backoff_secs(attempt);
                    report(
                        false,
                        format!("{reason}；{wait}s 后自动重试（第 {attempt} 次）"),
                    );
                    thread::sleep(Duration::from_secs(wait));
                }
            }
        }
    });
}

/// 单次监听会话：COM 初始化 → 申请权限（含授权等待）→ 监听循环。
/// 返回 Err 表示需整轮重建（COM 层失败）；监听期瞬时错误在内部消化不上抛。
unsafe fn run_session(
    deliver: &impl Fn(NotifyItem),
    gate: &Arc<AtomicBool>,
    report: &StatusReporter,
    interval_ms: u64,
) -> Result<(), String> {
    if CoInitializeEx(Some(std::ptr::null()), COINIT_APARTMENTTHREADED).is_err() {
        return Err("通知通道 COM(STA) 初始化失败".into());
    }

    // ---- 初始化阶段：指数退避重试，每次失败都上报（P0-2）----
    let listener = {
        let mut attempt: u32 = 0;
        loop {
            match UserNotificationListener::Current() {
                Ok(l) => break l,
                Err(e) => {
                    attempt += 1;
                    report(
                        false,
                        format!("通知通道初始化失败：Current（{e}），将自动重试"),
                    );
                    thread::sleep(Duration::from_secs(backoff_secs(attempt)));
                }
            }
        }
    };
    let op = loop {
        match listener.RequestAccessAsync() {
            Ok(o) => break o,
            Err(e) => {
                report(
                    false,
                    format!("通知通道初始化失败：RequestAccessAsync（{e}），将自动重试"),
                );
                thread::sleep(Duration::from_secs(backoff_secs(2)));
            }
        }
    };
    pump_until_done(&op);
    let allowed = op
        .GetResults()
        .map(|s| s == UserNotificationListenerAccessStatus::Allowed)
        .unwrap_or(false);
    if !allowed {
        report(
            false,
            "通知读取权限未授权。开启指引：Windows 设置 → 系统 → 通知 → 打开「允许应用访问通知」与 QWatcher 开关。已开启每 30 秒自动检测，授权后无需重启".to_string(),
        );
        // 权限类失败慢速重试直到授权（用户在系统设置操作期间保持自愈能力）
        loop {
            thread::sleep(Duration::from_secs(30));
            let Ok(op) = listener.RequestAccessAsync() else {
                continue;
            };
            pump_until_done(&op);
            if op
                .GetResults()
                .map(|s| s == UserNotificationListenerAccessStatus::Allowed)
                .unwrap_or(false)
            {
                break;
            }
        }
    }
    report(true, "通知通道已连接系统通知中心".into());

    // ---- 监听循环：瞬时失败连续计数并降级上报，成功即恢复 ----
    let mut seen: HashSet<u32> = HashSet::new();
    let mut first = true;
    let mut consecutive_err: u32 = 0;
    let mut degraded_reported = false;
    // P1-7：首次命中 QQ 时记录实际 AUMID（QQ 改版排查线索）
    let mut aumid_logged = false;

    loop {
        if !first || consecutive_err != 0 {
            thread::sleep(Duration::from_millis(interval_ms.max(500)));
        }
        // GetNotificationsAsync → 泵等待 → 取结果，任一步失败走降级计数
        let mut fetched = None;
        if let Ok(op) = listener.GetNotificationsAsync(NotificationKinds::Toast) {
            pump_until_done(&op);
            if let Ok(list) = op.GetResults() {
                if let Ok(n) = list.Size() {
                    fetched = Some((list, n));
                }
            }
        }
        let Some((list, n)) = fetched else {
            consecutive_err += 1;
            if consecutive_err >= 3 && !degraded_reported {
                degraded_reported = true;
                report(
                    false,
                    format!("通知读取连续失败 {consecutive_err} 次，通道降级中；若你在系统设置中关闭了权限请重新开启，恢复读取后将自动上报"),
                );
            }
            continue;
        };
        consecutive_err = 0;
        if degraded_reported {
            degraded_reported = false;
            report(true, "通知通道已恢复正常读取".into());
        }

        let mut cur: HashSet<u32> = HashSet::new();
        for i in 0..n {
            let Ok(un) = list.GetAt(i) else { continue };
            let Ok(id) = un.Id() else { continue };
            let is_new = !seen.contains(&id);
            cur.insert(id);
            // 首轮全量入 seen 不上报（跳过启动时通知中心里的存量通知）
            if first || !is_new {
                continue;
            }
            // 暂停/停用期间照常维护 seen，但直接丢弃——恢复后不补报（P0-3/P2-11）
            if gate.load(Ordering::Relaxed) {
                continue;
            }
            let aumid = un
                .AppInfo()
                .and_then(|a| a.AppUserModelId())
                .map(|s| s.to_string_lossy().to_string());
            // P1-7：模糊匹配 contains("qq")（QQNT 更新可能改 AUMID，精确等值太脆）
            let is_qq = aumid
                .as_deref()
                .map(|s| s.to_lowercase().contains("qq"))
                .unwrap_or(false);
            if !is_qq {
                continue;
            }
            if !aumid_logged {
                aumid_logged = true;
                log::debug!("[notify] 实际 AUMID: {}", aumid.unwrap_or_default());
            }
            if let Some((chat, body)) = parse_texts(&un) {
                // WinRT DateTime 从 1601 年起每 100ns 一单位，转换到 Unix 毫秒。
                let created_at = un
                    .CreationTime()
                    .ok()
                    .map(|t| t.UniversalTime / 10_000 - 11_644_473_600_000);
                deliver(NotifyItem {
                    chat,
                    body,
                    created_at,
                });
            }
        }
        seen = cur;
        first = false;
    }
}

/// 提取 toast 文本：返回 (群名, "发送者：内容")
unsafe fn parse_texts(un: &UserNotification) -> Option<(String, String)> {
    let notification = un.Notification().ok()?;
    let visual = notification.Visual().ok()?;
    let bindings = visual.Bindings().ok()?;
    let mut texts: Vec<String> = Vec::new();
    for b in bindings {
        let Ok(els) = b.GetTextElements() else {
            continue;
        };
        let Ok(it) = els.First() else { continue };
        while it.HasCurrent().unwrap_or(false) {
            if let Ok(t) = it.Current() {
                let s = t.Text().unwrap_or_default().to_string_lossy().to_string();
                if !s.is_empty() {
                    texts.push(s);
                }
            }
            if !it.MoveNext().unwrap_or(false) {
                break;
            }
        }
    }
    // P1-6 兼容 QQ 改版单节点合并格式："群名：内容"按首个全角冒号拆分；
    // 无冒号无法定位会话，宁可丢弃也不误报
    if texts.len() == 1 {
        let s = texts[0].trim();
        return match s.find('：') {
            Some(i) if i > 0 => {
                let chat = s[..i].trim().to_string();
                let body = s[i + '：'.len_utf8()..].trim().to_string();
                if chat.is_empty() || body.is_empty() {
                    None
                } else {
                    Some((chat, body))
                }
            }
            _ => None,
        };
    }
    if texts.len() < 2 {
        return None;
    }
    let chat = texts[0].trim().to_string();
    let body = texts[1].trim().to_string();
    if chat.is_empty() || body.is_empty() {
        return None;
    }
    Some((chat, body))
}

/// STA 消息泵：等异步操作完成（Pending 时泵线程消息驱动回调送达）
unsafe fn pump_until_done<T: windows::core::RuntimeType>(op: &IAsyncOperation<T>) {
    loop {
        match op.Status() {
            Ok(AsyncStatus::Started) => {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                thread::sleep(Duration::from_millis(30));
            }
            _ => return,
        }
    }
}
