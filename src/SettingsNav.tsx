import Logo from "./Logo";
import { listenerState } from "./settingsModel";
import type { AppConfig, StatusSnapshot } from "./types";

const pages = [
  ["overview", "消息"],
  ["watch", "关注"],
  ["overlay", "悬浮窗"],
  ["settings", "设置"],
] as const;

export type PageId = (typeof pages)[number][0] | "shortcuts" | "diagnostics" | "about";

export function Chevron({ back = false }: { back?: boolean }) {
  return (
    <svg className="chevron" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
      <path d={back ? "m10 3-5 5 5 5" : "m6 3 5 5-5 5"} />
    </svg>
  );
}

type NavProps = {
  page: PageId;
  cfg: AppConfig;
  status: StatusSnapshot;
  select: (page: PageId) => void;
  onPause: () => void;
};

export function SettingsNav({ page, cfg, status, select, onPause }: NavProps) {
  const active = pages.some(([id]) => id === page) ? page : "settings";
  const state = listenerState(cfg, status);
  const action = cfg.paused ? "恢复监听" : "暂停监听";
  return (
    <header className="app-head">
      <div className="brand">
        <Logo size={24} />
        QWatcher
      </div>
      <nav aria-label="主导航">
        {pages.map(([id, label]) => (
          <button key={id} aria-current={active === id ? "page" : undefined} onClick={() => select(id)}>
            {label}
          </button>
        ))}
      </nav>
      <div className="listener">
        <button className="plain" onClick={() => select("settings")} title="查看通道状态">
          <span className={"status-dot " + state.variant} />
          {state.label}
        </button>
        {(cfg.notify_enabled || cfg.uia_enabled) && (
          <button className="icon-btn" onClick={onPause} title={action} aria-label={action}>
            <svg viewBox="0 0 20 20" width="16" height="16" fill="currentColor" aria-hidden="true">
              <path d={cfg.paused ? "M5 2.8v14.4L17 10z" : "M5 3h3v14H5zM12 3h3v14h-3z"} />
            </svg>
          </button>
        )}
      </div>
    </header>
  );
}
