import { useEffect, useRef, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import type { ReactNode } from "react";
import type { AppConfig, Conv, Msg, StatusEvt, StatusSnapshot } from "./types";

// ---- M2/P2-1 全局快捷键 ----

type ShortcutKey = "shortcut_toggle_overlay" | "shortcut_toggle_lock" | "shortcut_toggle_pause";

const SHORTCUT_ACTIONS: { key: ShortcutKey; label: string }[] = [
  { key: "shortcut_toggle_overlay", label: "显示/隐藏悬浮窗" },
  { key: "shortcut_toggle_lock", label: "锁定/解锁悬浮窗" },
  { key: "shortcut_toggle_pause", label: "暂停/恢复监听" },
];

const DEFAULT_SHORTCUTS: Record<ShortcutKey, string> = {
  shortcut_toggle_overlay: "Ctrl+Shift+Q",
  shortcut_toggle_lock: "Ctrl+Shift+L",
  shortcut_toggle_pause: "Ctrl+Shift+P",
};

/// 键位串 -> 显示文本："Ctrl+Shift+KeyQ" -> "Ctrl+Shift+Q"
function prettyCombo(s: string): string {
  if (!s.trim()) return "已停用";
  return s
    .split("+")
    .filter((t) => t.trim())
    .map((t) => {
      const l = t.toLowerCase();
      if (l === "control") return "Ctrl";
      if (l === "shift") return "Shift";
      if (l === "alt" || l === "option") return "Alt";
      if (l === "super" || l === "meta" || l === "command" || l === "cmd") return "Super";
      const key = /^key([a-z])$/.exec(l);
      if (key) return key[1].toUpperCase();
      const dig = /^digit(\d)$/.exec(l);
      if (dig) return dig[1];
      const num = /^numpad(\d)$/.exec(l);
      if (num) return "Num" + num[1];
      return t.toUpperCase();
    })
    .join("+");
}

/// 归一化组合键用于前端冲突比对（后端 apply_shortcuts 以插件解析为准）：
/// 单字母→keyX、单数字→digitN、修饰键长名→短名，token 排序消除顺序差异
function normCombo(s: string): string {
  return s
    .trim()
    .toLowerCase()
    .split("+")
    .map((t) => {
      t = t.trim();
      if (/^[a-z]$/.test(t)) return "key" + t;
      if (/^\d$/.test(t)) return "digit" + t;
      if (t === "control") return "ctrl";
      if (t === "option") return "alt";
      if (t === "command" || t === "cmd" || t === "meta" || t === "windows") return "super";
      return t;
    })
    .sort()
    .join("+");
}

/// 从键盘事件拼组合键串。e.code 天然是插件可解析格式（KeyQ/Digit1/F5/ArrowDown…）。
/// 必须带至少一个修饰键（纯字母/数字做全局热键会在打字时到处触发）；仅按修饰键视为未录完。
function comboFromEvent(e: React.KeyboardEvent): string | null {
  if (e.key === "Escape") return null;
  const mods: string[] = [];
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.shiftKey) mods.push("Shift");
  if (e.altKey) mods.push("Alt");
  if (e.metaKey) mods.push("Super");
  if (!mods.length) return null;
  const main = e.code;
  if (/^(Control|Shift|Alt|Meta)(Left|Right)$/.test(main)) return null;
  if (!main) return null;
  return `${mods.join("+")}+${main}`;
}

/// 状态圆点四态：正常绿 / 暂停橙 / 停用灰 / 故障红（v2.7：暂停独立为橙色警示态）。
/// paused 用 StatusEvt.paused 字段判断；停用走 detail 文案匹配（后端文案「…已在设置中停用」）
function lineVariant(s: StatusEvt | null): "ok" | "bad" | "warn" | "off" {
  if (!s) return "off";
  if (s.paused) return "warn";
  if (s.detail.includes("停用")) return "off";
  return s.ok ? "ok" : "bad";
}

/// 状态值 -> 概览统计卡的中文标签
function stateLabel(v: ReturnType<typeof lineVariant>): string {
  return v === "ok" ? "正常" : v === "warn" ? "已暂停" : v === "off" ? "已停用" : "异常";
}

// ---- v2.7 侧栏导航（概念稿多页结构） ----

type PageId =
  "overview" | "watch" | "appearance" | "overlay" | "shortcuts" | "launch" | "advanced" | "diagnostics" | "about";

/// 线性图标外壳（概念稿：2px 线宽、圆角风格、currentColor），尺寸由 .nav-item svg 控制
function NavIcon({ children }: { children: ReactNode }) {
  return (
    <svg
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      {children}
    </svg>
  );
}

const ICON_OVERVIEW = (
  <NavIcon>
    <rect x="3.5" y="3.5" width="7" height="7" rx="2" />
    <rect x="13.5" y="3.5" width="7" height="7" rx="2" />
    <rect x="3.5" y="13.5" width="7" height="7" rx="2" />
    <rect x="13.5" y="13.5" width="7" height="7" rx="2" />
  </NavIcon>
);

const ICON_WATCH = (
  <NavIcon>
    <path d="M4 6a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H10l-4.5 3.5V16H6a2 2 0 0 1-2-2z" />
  </NavIcon>
);

const ICON_APPEARANCE = (
  <NavIcon>
    <path d="M5 4v5M5 13v7M12 4v9M12 17v3M19 4v3M19 11v9" />
    <circle cx="5" cy="11" r="2" />
    <circle cx="12" cy="15" r="2" />
    <circle cx="19" cy="9" r="2" />
  </NavIcon>
);

/// v2.6 外观区控件：滑杆 + 可点击编辑的数值输入（取代原预设按钮阵列，用户决策「滑杆+数值」）。
/// 滑杆与数值框同单位同范围，任一侧改动走同一 onChange；实时生效依赖 commit 的 600ms 防抖。
function SliderField(props: {
  label: string;
  value: number;
  min: number;
  max: number;
  step: number;
  suffix?: string;
  onChange: (v: number) => void;
}) {
  const { label, value, min, max, step, suffix, onChange } = props;
  return (
    <div className="field">
      <span className="field-label">{label}</span>
      <input
        className="ctl-range"
        type="range"
        min={min}
        max={max}
        step={step}
        value={value}
        aria-label={label}
        onChange={(e) => onChange(Number(e.target.value))}
      />
      <span className="ctl-num-wrap">
        <input
          className="ctl-num"
          type="number"
          min={min}
          max={max}
          step={step}
          value={value}
          aria-label={`${label}（数值输入）`}
          onChange={(e) => {
            const n = Number(e.target.value);
            if (!Number.isNaN(n)) onChange(n);
          }}
        />
        {suffix && <span className="ctl-unit">{suffix}</span>}
      </span>
    </div>
  );
}

const ICON_OVERLAY = (
  <NavIcon>
    <rect x="3" y="4" width="18" height="14" rx="2" />
    <path d="M3 9h18" />
  </NavIcon>
);

const ICON_SHORTCUTS = (
  <NavIcon>
    <path d="M13 2 4 14h6l-1 8 9-12h-6l1-8z" />
  </NavIcon>
);

const ICON_LAUNCH = (
  <NavIcon>
    <path d="M12 3v8" />
    <path d="M6.3 6.5a8 8 0 1 0 11.4 0" />
  </NavIcon>
);

const ICON_ADVANCED = (
  <NavIcon>
    <circle cx="12" cy="12" r="3" />
    <path d="M12 2.8v2.6M12 18.6v2.6M2.8 12h2.6M18.6 12h2.6M5.5 5.5l1.8 1.8M16.7 16.7l1.8 1.8M18.5 5.5l-1.8 1.8M7.3 16.7l-1.8 1.8" />
  </NavIcon>
);

const ICON_DIAGNOSTICS = (
  <NavIcon>
    <path d="M3 12h4l2.5-6 4 12 2.5-6H21" />
  </NavIcon>
);

const ICON_ABOUT = (
  <NavIcon>
    <circle cx="12" cy="12" r="9" />
    <path d="M12 8h.01M12 11v5" />
  </NavIcon>
);

/// 纯数值行（无滑杆）：与 SliderField 共用 .field 栅格的标签列对齐
function NumField(props: {
  label: string;
  value: number;
  min: number;
  max: number;
  step?: number;
  suffix?: string;
  onChange: (v: number) => void;
}) {
  const { label, value, min, max, step, suffix, onChange } = props;
  return (
    <div className="field two">
      <span className="field-label">{label}</span>
      <span className="ctl-num-wrap">
        <input
          className="ctl-num"
          type="number"
          min={min}
          max={max}
          step={step}
          value={value}
          aria-label={label}
          onChange={(e) => {
            const n = Number(e.target.value);
            if (!Number.isNaN(n)) onChange(n);
          }}
        />
        {suffix && <span className="ctl-unit">{suffix}</span>}
      </span>
    </div>
  );
}

const NAV: { id: PageId; label: string; icon: ReactNode }[] = [
  { id: "overview", label: "概览", icon: ICON_OVERVIEW },
  { id: "watch", label: "消息设置", icon: ICON_WATCH },
  { id: "appearance", label: "外观设置", icon: ICON_APPEARANCE },
  { id: "overlay", label: "悬浮窗控制", icon: ICON_OVERLAY },
  { id: "shortcuts", label: "快捷键", icon: ICON_SHORTCUTS },
  { id: "launch", label: "启动", icon: ICON_LAUNCH },
  { id: "advanced", label: "高级设置", icon: ICON_ADVANCED },
  { id: "diagnostics", label: "诊断与调试", icon: ICON_DIAGNOSTICS },
  { id: "about", label: "关于", icon: ICON_ABOUT },
];

const PAGE_TITLES: Record<PageId, string> = {
  overview: "概览",
  watch: "消息设置",
  appearance: "外观设置",
  overlay: "悬浮窗控制",
  shortcuts: "快捷键",
  launch: "启动",
  advanced: "高级设置",
  diagnostics: "诊断与调试",
  about: "关于",
};

export default function Settings() {
  const [cfg, setCfg] = useState<AppConfig | null>(null);
  const [watchText, setWatchText] = useState("");
  const [status, setStatus] = useState<StatusSnapshot>({ uia: null, notify: null });
  const [convs, setConvs] = useState<Conv[] | null>(null);
  const [scanErr, setScanErr] = useState("");
  const [scanning, setScanning] = useState(false);
  const [dump, setDump] = useState("");
  const [warnings, setWarnings] = useState<string[]>([]);
  const [savedFlash, setSavedFlash] = useState(false);
  // M2：快捷键录制态 / 注册错误 / 自启状态
  const [recording, setRecording] = useState<ShortcutKey | null>(null);
  const [scHint, setScHint] = useState("");
  const [shortcutErr, setShortcutErr] = useState<string | null>(null);
  const [autostart, setAutostart] = useState(false);
  // P2-7：关注词近 24h 命中计数
  const [hits, setHits] = useState<Record<string, number>>({});
  // P2-10：诊断导出状态与结果路径
  const [exporting, setExporting] = useState(false);
  const [exportPath, setExportPath] = useState("");
  // 标题旁版本徽标（P3-6 版本治理的可视化）
  const [version, setVersion] = useState("");
  // v2.7 侧栏当前页 + 概览页最近消息预览（只读镜像，仅内存、最多 5 条）
  const [page, setPage] = useState<PageId>("overview");
  const [recent, setRecent] = useState<Msg[]>([]);
  const saveTimer = useRef<number | null>(null);
  // P3-8 收尾：回声抑制改为"与刚保存内容相同则忽略一次"，
  // 消除旧布尔标志在保存窗口期吞掉外部更新（托盘切换）的竞态
  const lastSavedJson = useRef<string | null>(null);

  useEffect(() => {
    getVersion()
      .then(setVersion)
      .catch(() => {});
    invoke<AppConfig>("get_config").then((c) => {
      setCfg(c);
      setWatchText(c.watchlist.join("\n"));
    });
    invoke<StatusSnapshot>("get_status").then((s) => {
      if (s.uia || s.notify) setStatus(s);
    });
    invoke<string[]>("get_startup_warnings").then(setWarnings);
    invoke<boolean>("get_autostart").then(setAutostart);
    invoke<string | null>("get_shortcut_error").then(setShortcutErr);
    // P2-7：命中计数每 30s 刷新，辅助调优关注词
    const loadHits = () =>
      invoke<[string, number][]>("get_watch_hits").then((list) => setHits(Object.fromEntries(list)));
    loadHits();
    const hitTimer = window.setInterval(loadHits, 30_000);
    const uS = listen<StatusEvt>("qq:status", (e) => setStatus((prev) => ({ ...prev, uia: e.payload })));
    const uN = listen<StatusEvt>("qq:notify-status", (e) => setStatus((prev) => ({ ...prev, notify: e.payload })));
    // v2.7 概览页：最近消息只读镜像（最多 5 条，仅内存不落盘）
    const uM = listen<Msg>("qq:new-message", (e) => setRecent((prev) => [e.payload, ...prev].slice(0, 5)));
    // v2.8 托盘面板「诊断与调试」直达对应页
    const uP = listen<string>("nav:page", (e) => setPage(e.payload as PageId));
    const u2 = listen<AppConfig>("config:updated", (e) => {
      // 自己刚保存触发的回声只忽略一次（比对后即清标记）
      if (lastSavedJson.current !== null && JSON.stringify(e.payload) === lastSavedJson.current) {
        lastSavedJson.current = null;
        return;
      }
      setCfg(e.payload);
      setWatchText(e.payload.watchlist.join("\n"));
    });
    return () => {
      window.clearInterval(hitTimer);
      uS.then((f) => f());
      uN.then((f) => f());
      uM.then((f) => f());
      uP.then((f) => f());
      u2.then((f) => f());
    };
  }, []);

  if (!cfg) return <div className="settings">加载中…</div>;

  /// 防抖自动保存：所有改动 600ms 后自动持久化并实时生效。
  /// 快捷键字段变化时后端会重新注册并更新错误信息，保存完拉取一次回显
  const commit = (next: AppConfig) => {
    setCfg(next);
    if (saveTimer.current) window.clearTimeout(saveTimer.current);
    saveTimer.current = window.setTimeout(async () => {
      lastSavedJson.current = JSON.stringify(next);
      await invoke("save_config", { config: next });
      invoke<string | null>("get_shortcut_error").then(setShortcutErr);
      setSavedFlash(true);
      setTimeout(() => setSavedFlash(false), 1200);
    }, 600);
  };

  const patch = (p: Partial<AppConfig>) => commit({ ...cfg, ...p });

  const patchWatch = (text: string) => {
    setWatchText(text);
    commit({
      ...cfg,
      watchlist: text
        .split("\n")
        .map((s) => s.trim())
        .filter(Boolean),
    });
  };

  const scan = async () => {
    setScanErr("");
    setScanning(true);
    try {
      setConvs(await invoke<Conv[]>("scan_conversations"));
    } catch (e) {
      setConvs(null);
      setScanErr(String(e));
    } finally {
      setScanning(false);
    }
  };

  const dumpTree = async () => {
    try {
      const s = await invoke<string>("dump_qq_tree", { maxDepth: 20, maxChildren: 60 });
      setDump(s.length > 40000 ? s.slice(0, 40000) + "\n…(已截断)" : s);
    } catch (e) {
      setDump("导出失败: " + String(e));
    }
  };

  // v2.7：诊断导出提取为具名函数（概览页快捷操作与诊断页共用）
  const exportDiagnostics = async () => {
    setExporting(true);
    try {
      const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
      const path = await invoke<string>("export_diagnostics", { stamp });
      setExportPath(path);
    } catch (e) {
      setExportPath("导出失败: " + String(e));
    } finally {
      setExporting(false);
    }
  };

  const addToWatch = (name: string) => {
    if (!name) return;
    const list = watchText
      .split("\n")
      .map((s) => s.trim())
      .filter(Boolean);
    if (!list.includes(name)) patchWatch([...list, name].join("\n"));
  };

  // P1-9：过短关注词极易误报，实时提示
  const hasShortKeyword = watchText.split("\n").some((s) => s.trim().length === 1);

  // P2-1：录制新快捷键（点击键位框进入录制态，Esc 或失焦取消）
  const recKeyDown = (key: ShortcutKey) => (e: React.KeyboardEvent) => {
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") {
      setRecording(null);
      return;
    }
    const combo = comboFromEvent(e);
    if (!combo) return;
    const clash = SHORTCUT_ACTIONS.some((a) => a.key !== key && normCombo(cfg[a.key]) === normCombo(combo));
    if (clash) {
      setScHint(`「${prettyCombo(combo)}」已绑定到其他动作，请换一个组合键。`);
      setRecording(null);
      return;
    }
    setScHint("");
    patch({ [key]: combo } as unknown as Partial<AppConfig>);
    setRecording(null);
  };

  return (
    <div className="settings">
      <aside className="side-nav">
        <div className="side-logo">
          <span className="logo-mark">Q</span>
          <span className="side-name">QWatcher</span>
          {version && <span className="ver-badge">v{version}</span>}
        </div>
        <nav className="nav-list">
          {NAV.map((n) => (
            <button key={n.id} className={"nav-item" + (page === n.id ? " active" : "")} onClick={() => setPage(n.id)}>
              {n.icon}
              {n.label}
            </button>
          ))}
        </nav>
        <div className="side-foot">
          <div className="side-run">
            <span className={"status-dot " + (cfg.paused ? "warn" : "ok")} />
            {cfg.paused ? "监听已暂停" : "监听运行中"}
          </div>
          <button className={cfg.paused ? "primary" : ""} onClick={() => invoke("set_paused", { paused: !cfg.paused })}>
            {cfg.paused ? "恢复监听" : "暂停监听"}
          </button>
        </div>
      </aside>
      <main className="content">
        <div className="content-inner">
          <h1 className="page-title">
            {PAGE_TITLES[page]}
            {savedFlash && <span className="saved-flash">✓ 已自动保存</span>}
          </h1>

          {warnings.length > 0 && (
            <section className="card">
              {warnings.map((w, i) => (
                <div className="error" key={i}>
                  {w}
                </div>
              ))}
              <button onClick={() => setWarnings([])}>知道了</button>
            </section>
          )}

          {page === "overview" && (
            <div className="stat-grid">
              <div className="stat-card">
                <div className="stat-label">
                  <span className={"status-dot " + lineVariant(status.notify)} />
                  通知通道
                </div>
                <div className="stat-value">{stateLabel(lineVariant(status.notify))}</div>
                <div className="stat-detail">{status.notify ? status.notify.detail : "初始化…"}</div>
              </div>
              <div className="stat-card">
                <div className="stat-label">
                  <span className={"status-dot " + lineVariant(status.uia)} />
                  会话列表通道
                </div>
                <div className="stat-value">{stateLabel(lineVariant(status.uia))}</div>
                <div className="stat-detail">{status.uia ? status.uia.detail : "初始化…"}</div>
              </div>
            </div>
          )}

          {page === "overview" && (
            <div className="stat-grid">
              <div className="stat-card">
                <div className="stat-label">已关注会话</div>
                <div className="stat-value">
                  {cfg.watchlist.length}
                  <span className="stat-detail">个会话</span>
                </div>
                <div className="stat-detail">命中计数见「消息设置」页标签</div>
              </div>
              <div className="stat-card">
                <div className="stat-label">悬浮窗状态</div>
                <div className="stat-value">
                  {cfg.overlay_visible ? (cfg.overlay_locked ? "已锁定·穿透" : "显示中") : "已隐藏"}
                </div>
                <div className="stat-detail">控制入口在「悬浮窗控制」页</div>
              </div>
            </div>
          )}

          {page === "watch" && (
            <section className="card">
              <h2>关注的会话</h2>
              <textarea
                value={watchText}
                onChange={(e) => patchWatch(e.target.value)}
                placeholder={
                  "每行一个群名/好友名关键词，可用 | 分隔别名（任一命中即提醒）：\n开黑小队|黑店\n下午场比赛群"
                }
                rows={5}
              />
              {hasShortKeyword && (
                <div className="error">存在仅 1 个字符的关注词，几乎必然误报其他会话，建议使用更长的关键词。</div>
              )}
              {Object.keys(hits).length > 0 && (
                <div className="row">
                  {Object.entries(hits).map(([k, v]) => (
                    <span className="hit-chip" key={k} title="近 24 小时命中次数">
                      {k} · {v}
                    </span>
                  ))}
                </div>
              )}
              <p className="hint">
                匹配只针对会话名称（英文不区分大小写），建议关键词不少于 2 个字符；标签为近 24h
                命中次数，用于判断关注词过宽或从未命中。
              </p>
              <div className="row">
                <button onClick={scan} disabled={scanning}>
                  {scanning ? "扫描中…" : "扫描当前会话列表"}
                </button>
              </div>
              {scanErr && <div className="error">{scanErr}</div>}
              {convs && (
                <div className="conv-list">
                  {convs.length === 0 && <div className="hint">未读到任何会话</div>}
                  {convs.map((c, i) => (
                    <div className="conv-item" key={`${c.chat_name}-${i}`} onClick={() => addToWatch(c.chat_name)}>
                      <span className="conv-name">{c.chat_name}</span>
                      <span className="conv-raw">
                        {c.sender ? `${c.sender}：` : ""}
                        {c.preview}
                      </span>
                      <button className="mini-btn">+ 关注</button>
                    </div>
                  ))}
                </div>
              )}
            </section>
          )}

          {page === "overview" && (
            <section className="card">
              <h2>最近消息</h2>
              {recent.length === 0 ? (
                <p className="hint">暂无新消息。命中关注词的消息会实时出现在这里与悬浮窗。</p>
              ) : (
                <div className="preview-list">
                  {recent.map((m, i) => (
                    <div className="preview-item" key={`${m.at}-${i}`}>
                      <div className="preview-head">
                        <span className="preview-chat">{m.chat}</span>
                        <span className="preview-time">
                          {new Date(m.at).toLocaleTimeString("zh-CN", { hour: "2-digit", minute: "2-digit" })}
                        </span>
                      </div>
                      <div className="preview-text">
                        {m.sender ? `${m.sender}：` : ""}
                        {m.text}
                      </div>
                    </div>
                  ))}
                </div>
              )}
              <p className="hint">仅保留最近 5 条用于快速确认，消息仅内存流转不落盘。</p>
            </section>
          )}

          {page === "overview" && (
            <section className="card">
              <h2>快捷操作</h2>
              <div className="row">
                <button onClick={() => invoke("set_paused", { paused: !cfg.paused })}>
                  {cfg.paused ? "恢复监听" : "暂停监听"}
                </button>
                <button onClick={() => emit("qq:clear")}>清空悬浮窗消息</button>
                <button disabled={exporting} onClick={exportDiagnostics}>
                  导出诊断
                </button>
                <button onClick={dumpTree}>导出 UI 树</button>
              </div>
              <p className="hint">常用操作收拢于此；导出内容不含消息正文。</p>
            </section>
          )}

          {page === "appearance" && (
            <section className="card">
              <h2>外观设置</h2>
              <SliderField
                label="背景不透明度"
                value={Math.round(cfg.opacity * 100)}
                min={0}
                max={100}
                step={5}
                suffix="%"
                onChange={(v) => patch({ opacity: Math.min(100, Math.max(0, v)) / 100 })}
              />
              <SliderField
                label="文字不透明度"
                value={Math.round(cfg.text_opacity * 100)}
                min={0}
                max={100}
                step={5}
                suffix="%"
                onChange={(v) => patch({ text_opacity: Math.min(100, Math.max(0, v)) / 100 })}
              />
              <SliderField
                label="字号"
                value={cfg.font_size}
                min={10}
                max={32}
                step={1}
                suffix="px"
                onChange={(v) => patch({ font_size: Math.min(32, Math.max(10, v)) })}
              />
              <NumField
                label="最多显示条数"
                value={cfg.max_messages}
                min={1}
                max={50}
                suffix="条"
                onChange={(v) => patch({ max_messages: Math.min(50, Math.max(1, Math.round(v))) })}
              />
            </section>
          )}

          {page === "overlay" && (
            <section className="card subtle">
              <h2>悬浮窗控制</h2>
              <NumField
                label="消息过期"
                value={cfg.auto_hide_seconds}
                min={0}
                max={300}
                suffix="秒"
                onChange={(v) => patch({ auto_hide_seconds: Math.min(300, Math.max(0, Math.round(v))) })}
              />
              <p className="hint">
                锁定状态下每条消息超过设定秒数后渐隐移除（各条独立计时）；0 = 永不过期；解锁状态永不移除。
              </p>
              <label className="check">
                <input
                  type="checkbox"
                  checked={cfg.performance_mode}
                  onChange={(e) => patch({ performance_mode: e.target.checked })}
                />
                性能模式（关闭毛玻璃效果，低配机 / 核显建议开启）
              </label>
              <label className="check">
                <input
                  type="checkbox"
                  checked={cfg.overlay_visible}
                  onChange={(e) => patch({ overlay_visible: e.target.checked })}
                />
                显示悬浮窗
              </label>
              <div className="row">
                <button
                  className={cfg.overlay_locked ? "primary" : ""}
                  onClick={() => invoke("set_overlay_interactive", { interactive: cfg.overlay_locked })}
                >
                  {cfg.overlay_locked ? "解锁悬浮窗（可拖动/调大小）" : "锁定悬浮窗（鼠标穿透）"}
                </button>
                <button onClick={() => invoke("reset_overlay_geometry")}>重置悬浮窗位置</button>
              </div>
              <p className="hint">
                当前{cfg.overlay_locked ? "已锁定，鼠标完全穿透" : "已解锁，可拖动顶栏移动、拖边缘调整大小"}
                ；位置大小自动记忆，跑出屏幕点「重置」找回。
              </p>
            </section>
          )}

          {page === "shortcuts" && (
            <section className="card subtle">
              <h2>全局快捷键</h2>
              {SHORTCUT_ACTIONS.map(({ key, label }) => (
                <div className="row shortcut-row" key={key}>
                  <span className="sc-label">{label}</span>
                  <code
                    className={"sc-combo" + (recording === key ? " recording" : "")}
                    tabIndex={0}
                    title={recording === key ? "按下新组合键（Esc 取消）" : "点击修改"}
                    onClick={() => setRecording(key)}
                    onKeyDown={recording === key ? recKeyDown(key) : undefined}
                    onBlur={() => setRecording(null)}
                  >
                    {recording === key ? "请按下新组合键…" : prettyCombo(cfg[key])}
                  </code>
                  <button
                    className="mini-btn ghost"
                    onClick={() =>
                      patch({ [key]: cfg[key] ? "" : DEFAULT_SHORTCUTS[key] } as unknown as Partial<AppConfig>)
                    }
                  >
                    {cfg[key] ? "停用" : "恢复默认键"}
                  </button>
                </div>
              ))}
              {scHint && <div className="error">{scHint}</div>}
              {shortcutErr && <div className="error">{shortcutErr}</div>}
              <p className="hint">
                点击键位框后按新组合键完成录制（需含 Ctrl/Shift/Alt/Super
                至少一个修饰键），游戏内触发不抢焦点；注册失败多为组合被占用。
              </p>
            </section>
          )}

          {page === "launch" && (
            <section className="card subtle">
              <h2>启动</h2>
              <label className="check">
                <input
                  type="checkbox"
                  checked={autostart}
                  onChange={async (e) => {
                    try {
                      setAutostart(await invoke<boolean>("toggle_autostart", { enabled: e.target.checked }));
                    } catch (err) {
                      setScHint(String(err));
                    }
                  }}
                />
                开机自动启动（静默进入托盘，不弹窗口）
              </label>
              <p className="hint">
                以当前程序路径写入注册表 Run 项；若安装路径含空格导致自启异常，请在「任务管理器 →
                启动应用」检查对应条目。
              </p>
            </section>
          )}

          {page === "advanced" && (
            <section className="card subtle">
              <h2>高级设置</h2>
              <NumField
                label="轮询间隔"
                value={cfg.poll_interval_ms}
                min={500}
                max={10000}
                step={500}
                suffix="毫秒"
                onChange={(v) => patch({ poll_interval_ms: Math.min(10000, Math.max(500, Math.round(v))) })}
              />
              <p className="hint">UIA 通道轮询毫秒数，QQ 未运行时自动退避降频；通知通道不受此值影响。</p>
              <label className="check">
                <input
                  type="checkbox"
                  checked={cfg.notify_enabled}
                  onChange={(e) => patch({ notify_enabled: e.target.checked })}
                />
                通知中心通道（主力：实时、含完整消息内容）
              </label>
              <label className="check">
                <input
                  type="checkbox"
                  checked={cfg.uia_enabled}
                  onChange={(e) => patch({ uia_enabled: e.target.checked })}
                />
                会话列表通道 UIA（覆盖"当前打开的会话"——它们不产生系统通知）
              </label>
              <p className="hint">
                建议两个通道都开启。UIA 依赖 QQ 无障碍接口，QQ
                版本更新后可能暂时失效；关闭某通道后状态卡圆点变灰，重新勾选即恢复。
              </p>
            </section>
          )}

          {page === "diagnostics" && (
            <section className="card subtle">
              <h2>诊断与调试</h2>
              <div className="row">
                <button disabled={exporting} onClick={exportDiagnostics}>
                  {exporting ? "导出中…" : "一键导出诊断信息"}
                </button>
                <button onClick={dumpTree}>导出 QQ 窗口 UI 树</button>
                {dump && <button onClick={() => navigator.clipboard?.writeText(dump)}>复制</button>}
              </div>
              {exportPath && <p className="hint">已生成并打开所在文件夹：{exportPath}（发给开发者前可自行查看内容）</p>}
              {dump && <textarea className="dump" value={dump} readOnly rows={12} />}
              <p className="hint">诊断文件含版本、配置摘要、通道状态、QQ 树摘要与日志尾部，不含消息正文。</p>
            </section>
          )}

          {page === "about" && (
            <section className="card">
              <div className="about-head">
                <span className="logo-mark">Q</span>
                <div>
                  <div className="about-name">QWatcher</div>
                  <div className="about-ver">v{version} · 双通道只读 QQ 消息悬浮提醒</div>
                </div>
              </div>
              <p className="hint">
                双通道只读获取 QQ 消息（系统通知 + UIA 无障碍接口），不注入、不
                Hook、不上传、不联网；数据仅在本地内存流转，不落盘（除配置与诊断导出）。
              </p>
              <p className="hint">关闭本窗口会最小化到托盘；彻底退出：右键托盘图标 → 退出。</p>
            </section>
          )}
        </div>
      </main>
    </div>
  );
}
