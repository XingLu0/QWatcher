import type { AppConfig, SettingsPatch, StatusEvt } from "./types";

export function watchEntries(text: string) {
  return [
    ...new Set(
      text
        .split("\n")
        .map((s) => s.trim())
        .filter(Boolean),
    ),
  ];
}

export function invalidKeywords(text: string) {
  return watchEntries(text).some((line) => {
    const aliases = line
      .split("|")
      .map((word) => word.trim())
      .filter(Boolean);
    return !aliases.length || aliases.some((word) => Array.from(word).length < 2);
  });
}

export function channelState(enabled: boolean, paused: boolean, status: StatusEvt | null) {
  if (!enabled) return { variant: "off", label: "已停用", detail: "可在设置中启用" };
  if (paused) return { variant: "warn", label: "已暂停", detail: "恢复后只接收新消息" };
  if (!status) return { variant: "off", label: "连接中", detail: "正在初始化通道…" };
  if (status.waiting) return { variant: "warn", label: "等待 QQ", detail: status.detail };
  if (!status.ok) return { variant: "bad", label: "异常", detail: status.detail };
  return { variant: "ok", label: "正常", detail: status.detail };
}

// 顶栏和托盘共用总状态。停用的通道不影响其余通道，部分故障也必须可见。
export function listenerState(
  cfg: Pick<AppConfig, "paused" | "notify_enabled" | "uia_enabled">,
  status: { notify: StatusEvt | null; uia: StatusEvt | null },
) {
  const active = [...(cfg.notify_enabled ? [status.notify] : []), ...(cfg.uia_enabled ? [status.uia] : [])];
  if (!active.length) return { variant: "off", label: "通道已停用" };
  if (cfg.paused) return { variant: "warn", label: "已暂停" };
  const ready = active.some((s) => s?.ok && !s.waiting);
  if (active.some((s) => s && !s.ok)) {
    return { variant: "bad", label: ready ? "部分异常" : "通道异常" };
  }
  if (ready) return { variant: "ok", label: "监听中" };
  if (active.some((s) => s?.waiting)) return { variant: "warn", label: "等待 QQ" };
  return { variant: "off", label: "连接中" };
}

// 保存过程中收到了新编辑或外部广播时，始终让更新的本地草稿优先。
// 分开记录两批字段，写盘失败仍能带着原来的改动重试。
export class PendingSettings {
  private editing: SettingsPatch = {};
  private sending: SettingsPatch | null = null;

  edit(patch: SettingsPatch) {
    this.editing = { ...this.editing, ...patch };
  }

  merge(snapshot: AppConfig): AppConfig {
    return { ...snapshot, ...this.sending, ...this.editing };
  }

  get pending() {
    return Object.keys(this.editing).length > 0;
  }

  begin() {
    if (this.sending || !this.pending) return null;
    this.sending = this.editing;
    this.editing = {};
    return this.sending;
  }

  finish(ok: boolean) {
    if (!ok) this.editing = { ...this.sending, ...this.editing };
    this.sending = null;
  }
}
