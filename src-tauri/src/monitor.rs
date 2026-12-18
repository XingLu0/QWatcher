//! 通知和会话列表独立调度。慢速 UIA 查询或 QQ 未启动时的退避不会阻塞通知。
//! 配置变化可以唤醒 UIA 线程，暂停或停用时不枚举进程，也不定时唤醒。

use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};
use uiautomation::UIAutomation;

use crate::{notify_listener, now_millis, uia, Channel, SharedState, StatusEvent};

/// 指数退避毫秒：第 n 次 → min(2^n * 1s, 30s)
fn backoff_ms(attempt: u32) -> u64 {
    (1000u64 << attempt.min(5)).min(30_000)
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
                let name = &entry.szExeFile;
                if name[6] == 0
                    && name
                        .iter()
                        .zip(b"qq.exe")
                        .all(|(&w, &b)| w <= 127 && (w as u8).eq_ignore_ascii_case(&b))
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

// 缓存真实通道健康状况。暂停和停用由界面根据当前配置覆盖显示，恢复时保留原故障。
enum Health {
    Ready,
    Waiting,
    Error,
}

fn report(app: &AppHandle, channel: Channel, health: Health, detail: String) {
    let state = app.state::<SharedState>();
    let (cache, event) = match channel {
        Channel::Uia => (&state.status_uia, "qq:status"),
        Channel::Notify => (&state.status_notify, "qq:notify-status"),
    };
    let ok = !matches!(health, Health::Error);
    let status = StatusEvent {
        waiting: matches!(health, Health::Waiting),
        channel,
        ok,
        detail,
    };
    {
        let mut last = cache.lock().unwrap();
        if last.as_ref() == Some(&status) {
            return;
        }
        *last = Some(status.clone());
    }
    if ok {
        log::info!("[{event}] {}", status.detail);
    } else {
        log::warn!("[{event}] {}", status.detail);
    }
    let _ = app.emit(event, status);
}

pub fn start(app: AppHandle, wake: Receiver<()>) {
    let gate = app.state::<SharedState>().notify_gate.clone();
    let health = app.clone();
    let delivery = app.clone();
    notify_listener::spawn(
        move |notification| {
            let msg = delivery
                .state::<SharedState>()
                .inbox
                .lock()
                .unwrap()
                .notification(notification, now_millis());
            if let Some(msg) = msg {
                let _ = delivery.emit("qq:new-message", msg);
            }
        },
        800,
        gate,
        Arc::new(move |ok, detail| {
            report(
                &health,
                Channel::Notify,
                if ok { Health::Ready } else { Health::Error },
                detail,
            )
        }),
    );
    thread::spawn(move || poll_uia(app, wake));
}

fn poll_uia(app: AppHandle, wake: Receiver<()>) {
    let state = app.state::<SharedState>();
    let mut reader = uia::ConversationReader::new();
    let mut uia = None;
    let mut attempts = 0;
    let mut misses: u32 = 0;
    let mut wait_ms = 0;
    loop {
        if wait_ms > 0 {
            match wake.recv_timeout(Duration::from_millis(wait_ms)) {
                Ok(()) => misses = 0,
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        let (active, interval, empty, generation) = {
            let cfg = state.config.read().unwrap();
            (
                cfg.uia_enabled && !cfg.paused,
                cfg.poll_interval_ms,
                cfg.watchlist.is_empty(),
                state.inbox.lock().unwrap().generation(),
            )
        };
        if !active {
            reader = uia::ConversationReader::new();
            if wake.recv().is_err() {
                return;
            }
            wait_ms = 0;
            continue;
        }
        if !qq_running() {
            misses = misses.saturating_add(1);
            wait_ms = backoff_poll(interval, misses);
            report(
                &app,
                Channel::Uia,
                Health::Waiting,
                "未检测到 QQ，已降低检查频率".into(),
            );
            continue;
        }
        misses = 0;
        wait_ms = interval;
        if uia.is_none() {
            match UIAutomation::new() {
                Ok(instance) => {
                    uia = Some(instance);
                    attempts = 0;
                }
                Err(e) => {
                    attempts += 1;
                    wait_ms = backoff_ms(attempts);
                    report(
                        &app,
                        Channel::Uia,
                        Health::Error,
                        format!("UIA 初始化失败，第 {attempts} 次重试中（{e}）"),
                    );
                    continue;
                }
            }
        }
        let Some(automation) = uia.as_ref() else {
            continue;
        };
        match reader.read(automation) {
            Ok(items) => {
                let detail = if empty {
                    "已连接 QQ，关注列表为空"
                } else {
                    "已连接 QQ，正在监听"
                };
                report(&app, Channel::Uia, Health::Ready, detail.into());
                let messages =
                    state
                        .inbox
                        .lock()
                        .unwrap()
                        .snapshot(generation, items, now_millis());
                for msg in messages {
                    let _ = app.emit("qq:new-message", msg);
                }
            }
            Err(e) => {
                // 暂时不可见时保留基线，恢复后仍能比较期间发生的变化。
                report(
                    &app,
                    Channel::Uia,
                    Health::Error,
                    format!("{e}（窗口可见后自动重试）"),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
