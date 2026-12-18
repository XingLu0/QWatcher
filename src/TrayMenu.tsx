import { useEffect, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { AppConfig } from "./types";
import Logo from "./Logo";
import { listenerState } from "./settingsModel";
import { useChannelStatus } from "./useChannelStatus";

/** 托盘面板状态：后端弹窗前推 tray:state；config:updated 广播兜底同步（打开期间设置页改动） */
type TrayState = Pick<AppConfig, "overlay_visible" | "paused" | "notify_enabled" | "uia_enabled">;

/** 托盘命令图标 */
function TmIcon({ children }: { children: ReactNode }) {
  return (
    <svg
      className="tm-icon"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden
    >
      {children}
    </svg>
  );
}

/** 菜单项行：图标 + 文案 +（可勾选态的右侧对勾） */
function Item({
  icon,
  label,
  check,
  onClick,
}: {
  icon: ReactNode;
  label: string;
  check?: boolean;
  onClick: () => void;
}) {
  return (
    <button className="tm-item" aria-pressed={check} onClick={onClick}>
      <TmIcon>{icon}</TmIcon>
      <span className="tm-label">{label}</span>
      {check && (
        <svg
          className="tm-check"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth={2.4}
          strokeLinecap="round"
          strokeLinejoin="round"
          aria-hidden
        >
          <path d="M5 12l5 5 9-11" />
        </svg>
      )}
    </button>
  );
}

/** 自定义托盘面板 */
export default function TrayMenu() {
  const [st, setSt] = useState<TrayState>({
    overlay_visible: true,
    paused: false,
    notify_enabled: true,
    uia_enabled: true,
  });
  const status = useChannelStatus();
  const state = listenerState(st, status);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    const u1 = listen<TrayState>("tray:state", (e) => {
      setFailed(false);
      setSt(e.payload);
    });
    const u2 = listen<AppConfig>("config:updated", (e) => setSt(e.payload));
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") void invoke("tray_action", { action: "dismiss" });
    };
    window.addEventListener("keydown", onKey);
    return () => {
      u1.then((f) => f());
      u2.then((f) => f());
      window.removeEventListener("keydown", onKey);
    };
  }, []);

  const act = (action: string) => void invoke("tray_action", { action }).catch(() => setFailed(true));

  return (
    <div className="tray-menu">
      <div className="tm-head">
        <Logo size={24} />
        <div className="tm-title">
          <strong>QWatcher</strong>
          <span className="tm-status">
            <span className={"status-dot " + (failed ? "bad" : state.variant)} />
            {failed ? "操作失败，请重试" : state.label}
          </span>
        </div>
      </div>
      <div className="tm-list">
        <Item
          icon={<rect x="3" y="4" width="18" height="13" rx="2" />}
          label="显示悬浮窗"
          check={st.overlay_visible}
          onClick={() => act("toggle-overlay")}
        />
        <Item
          icon={
            <>
              <path d="M3 6h18" />
              <path d="M8 6V4h8v2" />
              <path d="M6 6l1 14h10l1-14" />
            </>
          }
          label="清空消息"
          onClick={() => act("clear")}
        />
        <Item
          icon={st.paused ? <path d="m6 4 13 8-13 8z" /> : <path d="M9 5v14M15 5v14" />}
          label={st.paused ? "恢复监听" : "暂停监听"}
          onClick={() => act("toggle-pause")}
        />
        <Item
          icon={
            <>
              <rect x="3" y="4" width="18" height="16" rx="2" />
              <path d="M3 9h18M6 6.5h.1M9 6.5h.1" />
            </>
          }
          label="打开主窗口"
          onClick={() => act("open-settings")}
        />
        <Item icon={<path d="M3 12h4l3-8 4 16 3-8h4" />} label="诊断与调试" onClick={() => act("open-diagnostics")} />
        <div className="tm-sep" />
        <Item
          icon={
            <>
              <path d="M12 3v9" />
              <path d="M18.4 6.6a9 9 0 1 1-12.8 0" />
            </>
          }
          label="退出"
          onClick={() => act("quit")}
        />
      </div>
    </div>
  );
}
