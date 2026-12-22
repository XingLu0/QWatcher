import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import Logo from "./Logo";
import { OverlaySettings } from "./OverlaySettings";
import { NumberField } from "./NumberField";
import { SettingsNav, Chevron, type PageId } from "./SettingsNav";
import { Overview, useRecentMessages } from "./Overview";
import { WatchSettings } from "./WatchSettings";
import { ShortcutSettings } from "./ShortcutSettings";
import { Diagnostics } from "./Diagnostics";
import { useSettings } from "./useSettings";
import { useChannelStatus } from "./useChannelStatus";
import { channelState } from "./settingsModel";

export default function Settings() {
  const { cfg, loadError, patch, saveState, saveError, retry, shortcutErr, action, actionError, setActionError } =
    useSettings();
  const [page, setPage] = useState<PageId>("overview");
  const [version, setVersion] = useState("");
  const [autostart, setAutostart] = useState(false);
  const [warnings, setWarnings] = useState<string[]>([]);
  const recent = useRecentMessages();
  const status = useChannelStatus();

  useEffect(() => {
    void getVersion().then(setVersion);
    void invoke<string[]>("get_startup_warnings").then(setWarnings);
    void invoke<boolean>("get_autostart").then(setAutostart);
    const nav = listen<string>("nav:page", ({ payload }) => {
      if (payload === "diagnostics" || payload === "watch") setPage(payload);
    });
    return () => {
      void nav.then((f) => f());
    };
  }, []);

  const previous = useRef<PageId>(page);
  const content = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    const from = previous.current;
    previous.current = page;
    if (from === page) return;
    const main = content.current;
    if (page === "settings") main?.querySelector<HTMLButtonElement>(`[data-subpage="${from}"]`)?.focus();
    else main?.querySelector<HTMLButtonElement>(".subpage button")?.focus();
  }, [page]);

  if (!cfg)
    return (
      <div className="settings loading">
        {loadError ? (
          <div role="alert">
            无法读取设置。{loadError} <button onClick={() => location.reload()}>重试</button>
          </div>
        ) : (
          "正在读取设置…"
        )}
      </div>
    );

  const toggleVisible = () => action("save_config", { patch: { overlay_visible: !cfg.overlay_visible } });
  const toggleLock = () => action("set_overlay_interactive", { interactive: cfg.overlay_locked, focus: false });
  const channels = [
    { key: "notify_enabled", label: "系统通知", state: channelState(cfg.notify_enabled, cfg.paused, status.notify) },
    { key: "uia_enabled", label: "会话列表", state: channelState(cfg.uia_enabled, cfg.paused, status.uia) },
  ] as const;
  const subpages = { shortcuts: "快捷键", diagnostics: "诊断与调试", about: "关于" };
  const subpage = page === "shortcuts" || page === "diagnostics" || page === "about" ? subpages[page] : null;
  const showControls = page === "overview" || page === "overlay";
  const saveNote = (
    <div className="save-note" role="status">
      {saveState === "saved" ? "已自动保存" : saveState === "saving" ? "正在保存…" : ""}
    </div>
  );

  return (
    <div className="settings">
      <SettingsNav
        page={page}
        cfg={cfg}
        status={status}
        select={setPage}
        onPause={() => action("set_paused", { paused: !cfg.paused })}
      />
      <main
        className="content"
        ref={content}
        key={page}
        onKeyDown={(e) => {
          if (subpage && e.key === "Escape" && !e.defaultPrevented) setPage("settings");
        }}
      >
        <div className="content-inner">
          {saveState === "failed" && (
            <section className="warning" role="alert">
              <div>设置尚未保存，已保留你的修改。{saveError}</div>
              <button onClick={retry}>重试保存</button>
            </section>
          )}
          {(warnings.length > 0 || actionError) && (
            <section className="warning" role="alert">
              <div>
                {[...warnings, actionError].filter(Boolean).map((w, i) => (
                  <p key={i}>{w}</p>
                ))}
              </div>
              <button
                onClick={() => {
                  setWarnings([]);
                  setActionError("");
                }}
              >
                知道了
              </button>
            </section>
          )}

          {subpage && (
            <div className="section-head subpage">
              <button className="icon-btn" onClick={() => setPage("settings")} aria-label="返回设置" title="返回设置">
                <Chevron back />
              </button>
              <h1>{subpage}</h1>
            </div>
          )}
          {page === "overview" && (
            <Overview
              cfg={cfg}
              recent={recent}
              openWatch={() => setPage("watch")}
              openSettings={() => setPage("settings")}
            />
          )}
          {page === "watch" && <WatchSettings entries={cfg.watchlist} patch={patch} />}
          {page === "overlay" && (
            <OverlaySettings cfg={cfg} patch={patch} reset={() => action("reset_overlay_geometry")} />
          )}
          {page === "settings" && (
            <>
              <section>
                <div className="section-head">
                  <h1>监听通道</h1>
                </div>
                {channels.map(({ key, label, state }) => (
                  <label className="setting-row" key={key}>
                    <span className="channel-name">
                      {label}
                      {state.variant === "bad" && <span className="error">{state.detail}</span>}
                    </span>
                    <span className="health" title={state.detail}>
                      <span className={"status-dot " + state.variant} />
                      {state.label}
                    </span>
                    <input
                      type="checkbox"
                      aria-label={label}
                      checked={cfg[key]}
                      onChange={(e) => patch({ [key]: e.target.checked }, true)}
                    />
                  </label>
                ))}
                <NumberField
                  label="会话轮询间隔"
                  value={cfg.poll_interval_ms}
                  min={500}
                  max={10000}
                  step={500}
                  suffix="毫秒"
                  onChange={(v) => patch({ poll_interval_ms: v })}
                />
              </section>
              <section>
                <h2>通用</h2>
                <label className="setting-row">
                  <span>
                    开机自启 <small>静默进入托盘</small>
                  </span>
                  <input
                    type="checkbox"
                    checked={autostart}
                    onChange={async (e) => {
                      try {
                        setActionError("");
                        setAutostart(await invoke<boolean>("toggle_autostart", { enabled: e.target.checked }));
                      } catch (err) {
                        setActionError(String(err));
                      }
                    }}
                  />
                </label>
                <button className="setting-row" data-subpage="shortcuts" onClick={() => setPage("shortcuts")}>
                  <span>快捷键{shortcutErr && <small className="error">部分未生效</small>}</span>
                  <Chevron />
                </button>
                <button className="setting-row" data-subpage="diagnostics" onClick={() => setPage("diagnostics")}>
                  诊断与调试
                  <Chevron />
                </button>
                <button className="setting-row" data-subpage="about" onClick={() => setPage("about")}>
                  <span>关于 QWatcher {version && <small>v{version}</small>}</span>
                  <Chevron />
                </button>
              </section>
            </>
          )}
          {page === "shortcuts" && <ShortcutSettings cfg={cfg} patch={patch} shortcutErr={shortcutErr} />}
          {page === "diagnostics" && <Diagnostics />}
          {page === "about" && (
            <section>
              <div className="brand">
                <Logo size={30} /> QWatcher {version && <small>v{version}</small>}
              </div>
              <p>通过 Windows 通知和无障碍接口，只读获取你关注的 QQ 消息。</p>
              <p>消息仅在内存中处理。配置、运行日志和手动导出的诊断摘要保存在本机。</p>
              <p>关闭窗口后应用会在托盘运行。点击托盘图标，选择「退出」即可完全关闭。</p>
            </section>
          )}
        </div>
      </main>
      {showControls && (
        <footer className="overlay-controls">
          <div className="control-inner">
            <label title={cfg.shortcut_toggle_overlay}>
              显示悬浮窗
              <input type="checkbox" checked={cfg.overlay_visible} onChange={toggleVisible} />
            </label>
            <label title="锁定后鼠标可以穿过悬浮窗，解锁后可拖动或调整大小">
              锁定穿透
              <input type="checkbox" checked={cfg.overlay_locked} onChange={toggleLock} />
            </label>
            {page === "overlay" && saveNote}
            {page === "overview" && cfg.watchlist.length > 0 && (
              <button className="plain" onClick={() => setPage("watch")}>
                <span>已关注 {cfg.watchlist.length} 项</span> <Chevron />
              </button>
            )}
          </div>
        </footer>
      )}
      {page !== "overlay" && saveNote}
    </div>
  );
}
