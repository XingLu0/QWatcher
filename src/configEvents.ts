import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { AppConfig } from "./types";

// 先订阅再读快照。若请求期间收到更新，快照就失去优先权。
export function subscribeConfig(onConfig: (cfg: AppConfig) => void, onError: (error: string) => void) {
  let live = true;
  let updated = false;
  const subscription = listen<AppConfig>("config:updated", ({ payload }) => {
    updated = true;
    if (live) onConfig(payload);
  });
  subscription
    .then(() => invoke<AppConfig>("get_config"))
    .then((cfg) => {
      if (live && !updated) onConfig(cfg);
    })
    .catch((err) => {
      if (live) onError(String(err));
    });
  return () => {
    live = false;
    void subscription.then((unlisten) => unlisten()).catch(() => {});
  };
}
