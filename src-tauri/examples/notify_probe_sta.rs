//! 探针8：STA + 消息泵方式调用 UserNotificationListener（验证教程说法：
//! RequestAccessAsync 需要 UI 线程/消息循环；此前 MTA+thread-park 挂起可能是线程模型问题而非打包标识问题）。
//! 运行：cargo run --offline --example notify_probe_sta

use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, PeekMessageW, TranslateMessage, MSG, PM_NOREMOVE,
};
use windows::UI::Notifications::Management::UserNotificationListener;
use windows::UI::Notifications::NotificationKinds;
use windows_future::{AsyncStatus, IAsyncOperation};

fn main() {
    unsafe {
        let hr = CoInitializeEx(Some(std::ptr::null()), COINIT_APARTMENTTHREADED);
        eprintln!("[sta] CoInitializeEx: {hr:?}");

        // 超时自杀
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(15));
            eprintln!("[sta] TIMEOUT 15s");
            std::process::exit(2);
        });

        let listener = match UserNotificationListener::Current() {
            Ok(l) => {
                eprintln!("[sta] Current ok");
                l
            }
            Err(e) => {
                eprintln!("[sta] Current 失败: {e}");
                CoUninitialize();
                return;
            }
        };

        eprintln!("[sta] RequestAccessAsync（STA+消息泵等待完成）...");
        let op = match listener.RequestAccessAsync() {
            Ok(o) => o,
            Err(e) => {
                eprintln!("[sta] RequestAccessAsync 调用失败: {e}");
                CoUninitialize();
                return;
            }
        };
        pump_until_done(&op);
        eprintln!("[sta] RequestAccess 状态: {:?}", op.Status());
        match op.GetResults() {
            Ok(s) => eprintln!("[sta] 访问状态: {s:?}"),
            Err(e) => eprintln!("[sta] RequestAccess 结果: {e}"),
        }

        eprintln!("[sta] GetNotificationsAsync...");
        let notif_op = match listener.GetNotificationsAsync(NotificationKinds::Toast) {
            Ok(o) => o,
            Err(e) => {
                eprintln!("[sta] GetNotificationsAsync 调用失败: {e}");
                CoUninitialize();
                return;
            }
        };
        pump_until_done(&notif_op);
        eprintln!("[sta] GetNotifications 状态: {:?}", notif_op.Status());

        match notif_op.GetResults() {
            Ok(list) => {
                let n = list.Size().unwrap_or(0);
                eprintln!("[sta] 通知数: {n}");
                for i in 0..n {
                    if let Ok(un) = list.GetAt(i) {
                        let app = un
                            .AppInfo()
                            .and_then(|a| a.AppUserModelId())
                            .unwrap_or_default()
                            .to_string_lossy();
                        print!("[sta] #{} app={} ", un.Id().unwrap_or(0), app);
                        if let Ok(notification) = un.Notification() {
                            if let Ok(visual) = notification.Visual() {
                                if let Ok(bindings) = visual.Bindings() {
                                    for b in bindings {
                                        if let Ok(texts) = b.GetTextElements() {
                                            if let Ok(it) = texts.First() {
                                                while it.HasCurrent().unwrap_or(false) {
                                                    if let Ok(t) = it.Current() {
                                                        print!(
                                                            "{} | ",
                                                            t.Text().unwrap_or_default()
                                                        );
                                                    }
                                                    let _ = it.MoveNext();
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        eprintln!();
                    }
                }
            }
            Err(e) => eprintln!("[sta] GetNotifications 结果: {e}"),
        }

        CoUninitialize();
    }
}

/// STA 消息泵：轮询异步操作状态，Pending 时泵线程消息驱动完成回调
unsafe fn pump_until_done<T: windows::core::RuntimeType>(op: &IAsyncOperation<T>) {
    loop {
        match op.Status() {
            Ok(AsyncStatus::Started) => {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE).as_bool() {
                    let mut m = MSG::default();
                    if GetMessageW(&mut m, None, 0, 0).as_bool() {
                        let _ = TranslateMessage(&m);
                        DispatchMessageW(&m);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            _ => return,
        }
    }
}
