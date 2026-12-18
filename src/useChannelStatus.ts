import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { StatusEvt, StatusSnapshot } from "./types";

// 在设置窗口生命周期内订阅一次，避免切换页面时反复重置状态。
export function useChannelStatus() {
  const [status, setStatus] = useState<StatusSnapshot>({ uia: null, notify: null });
  useEffect(() => {
    let live = true;
    const update = ({ payload }: { payload: StatusEvt }) =>
      setStatus((prev) => ({ ...prev, [payload.channel]: payload }));
    const subscriptions = [listen<StatusEvt>("qq:status", update), listen<StatusEvt>("qq:notify-status", update)];
    void Promise.all(subscriptions)
      .then(() => invoke<StatusSnapshot>("get_status"))
      .then((snapshot) => {
        if (live) setStatus((prev) => ({ uia: prev.uia ?? snapshot.uia, notify: prev.notify ?? snapshot.notify }));
      });
    return () => {
      live = false;
      for (const sub of subscriptions) void sub.then((f) => f());
    };
  }, []);

  return status;
}
