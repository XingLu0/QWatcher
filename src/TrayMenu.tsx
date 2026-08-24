import { useEffect, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { AppConfig } from "./types";
import Logo from "./Logo";

/** 托盘面板状态：后端弹窗前推 tray:state；config:updated 广播兜底同步（打开期间设置页改动） */
interface TrayState {
  visible: boolean;
  paused: boolean;
}

/** 2px 圆角线性图标容器，与设置页侧栏同风格 */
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
  active,
  check,
  onClick,
}: {
  icon: ReactNode;
  label: string;
  active?: boolean;
  check?: boolean;
  onClick: () => void;
}) {
  return (
    <button className={"tm-item" + (active ? " active" : "")} onClick={onClick}>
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

/** 自定义托盘面板（v2.8，照概念稿 04 区块）：替代无法定制的 Win32 原生托盘菜单 */
export default function TrayMenu() {
  const [st, setSt] = useState<TrayState>({ visible: true, paused: false });

  useEffect(() => {
    const u1 = listen<TrayState>("tray:state", (e) => setSt(e.payload));
    const u2 = listen<AppConfig>("config:updated", (e) =>
      setSt({ visible: e.payload.overlay_visible, paused: e.payload.paused }),
    );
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

  const act = (action: string) => void invoke("tray_action", { action });

  return (
    <div className="tray-menu">
      <div className="tm-head">
        <Logo size={30} />
        <div className="tm-title">
          <strong>QWatcher</strong>
          <span className="tm-status">
            <span className={"status-dot " + (st.paused ? "warn" : "ok")} />
            {st.paused ? "已暂停" : "运行中 · 监听中"}
          </span>
        </div>
      </div>
      <div className="tm-list">
        <Item
          icon={<rect x="3" y="4" width="18" height="13" rx="2" />}
          label="显示悬浮窗"
          active={st.visible}
          check={st.visible}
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
          icon={<path d="M9 5v14M15 5v14" />}
          label="暂停监听"
          active={st.paused}
          check={st.paused}
          onClick={() => act("toggle-pause")}
        />
        <Item
          icon={
            <>
              <circle cx="12" cy="12" r="3" />
              <path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M19.1 4.9L17 7M7 17l-2.1 2.1" />
            </>
          }
          label="设置"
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
