//! 通知监听通道（主力）：STA 线程 UserNotificationListener（官方 API，实时读通知中心）。
//!
//! 关键实证（notify_probe_sta 探针）：
//! - RequestAccessAsync/GetNotificationsAsync 的完成回调走 STA 消息泵，
//!   MTA + thread-park 会永久挂起（此前误判为"无包标识应用被禁"）；
//!   STA + PeekMessage 泵则正常完成，且**无需 MSIX 打包**，本机已授权 Allowed。
//! - 通知按 Id 增量 diff（通知被清理/移除时 Id 消失，seen 集合随之收缩）。
//! - QQ 通知的 AUMID 恰为 "QQ"，用 AppInfo().AppUserModelId() 精确过滤；
//!   text 节点：第 1 个=群名，第 2 个="发送者：内容"全文。

use std::collections::HashSet;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use windows::UI::Notifications::NotificationKinds;
use windows::UI::Notifications::UserNotification;
use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
};
use windows_future::{AsyncStatus, IAsyncOperation};

/// 一条 QQ 通知（已解析）
pub struct NotifyItem {
    /// 群名/好友名（首个 text 节点）
    pub chat: String,
    /// "发送者：内容"（第二个 text 节点）
    pub body: String,
}

/// 启动监听线程。新通知通过 tx 发给主轮询循环（由主循环统一去重+emit）。
pub fn spawn(tx: Sender<NotifyItem>, interval_ms: u64) {
    thread::spawn(move || {
        unsafe {
            if CoInitializeEx(Some(std::ptr::null()), COINIT_APARTMENTTHREADED).is_err() {
                eprintln!("[listener] STA 初始化失败");
                return;
            }
            let listener = match UserNotificationListener::Current() {
                Ok(l) => l,
                Err(e) => {
                    eprintln!("[listener] Current 失败: {e}");
                    return;
                }
            };
            let op = match listener.RequestAccessAsync() {
                Ok(o) => o,
                Err(e) => {
                    eprintln!("[listener] RequestAccessAsync 失败: {e}");
                    return;
                }
            };
            pump_until_done(&op);
            let allowed = op
                .GetResults()
                .map(|s| s == UserNotificationListenerAccessStatus::Allowed)
                .unwrap_or(false);
            if !allowed {
                eprintln!("[listener] 通知读取权限未授权（设置 → 系统 → 通知）");
                return;
            }
            eprintln!("[listener] 已授权，开始监听通知");

            let mut seen: HashSet<u32> = HashSet::new();
            let mut first = true;
            loop {
                thread::sleep(Duration::from_millis(interval_ms.max(500)));
                let Ok(op) = listener.GetNotificationsAsync(NotificationKinds::Toast) else {
                    continue;
                };
                pump_until_done(&op);
                let Ok(list) = op.GetResults() else { continue };
                let Ok(n) = list.Size() else { continue };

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
                    let is_qq = un
                        .AppInfo()
                        .and_then(|a| a.AppUserModelId())
                        .map(|s| s.to_string_lossy() == "QQ")
                        .unwrap_or(false);
                    if !is_qq {
                        continue;
                    }
                    if let Some((chat, body)) = parse_texts(&un) {
                        let _ = tx.send(NotifyItem { chat, body });
                    }
                }
                seen = cur;
                first = false;
            }
        }
    });
}

/// 提取 toast 文本：返回 (群名, "发送者：内容")
unsafe fn parse_texts(un: &UserNotification) -> Option<(String, String)> {
    let notification = un.Notification().ok()?;
    let visual = notification.Visual().ok()?;
    let bindings = visual.Bindings().ok()?;
    let mut texts: Vec<String> = Vec::new();
    for b in bindings {
        let Ok(els) = b.GetTextElements() else { continue };
        let Ok(it) = els.First() else { continue };
        while it.HasCurrent().unwrap_or(false) {
            if let Ok(t) = it.Current() {
                let s = t.Text().unwrap_or_default().to_string_lossy().to_string();
                if !s.is_empty() {
                    texts.push(s);
                }
            }
            let _ = it.MoveNext();
        }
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
