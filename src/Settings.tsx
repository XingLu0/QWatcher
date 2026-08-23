import { useEffect, useRef, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { AppConfig, Conv, StatusEvt, StatusSnapshot } from "./types";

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

/// 状态行三态：正常绿点 / 故障红点 / 停用或暂停灰点（v2.6 降噪：不再整块铺底色）。
/// paused 用 StatusEvt.paused 字段判断；停用走 detail 文案匹配（后端文案「…已在设置中停用」）
function lineVariant(s: StatusEvt | null): "ok" | "bad" | "off" {
  if (!s) return "off";
  if (s.paused || s.detail.includes("停用")) return "off";
  return s.ok ? "ok" : "bad";
}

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
      <h1>
        QWatcher
        {version && <span className="ver-badge">v{version}</span>}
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

      <section className="card">
        <h2>状态</h2>
        <div className={"status-line " + lineVariant(status.notify)}>
          <span className="status-dot" />
          <span className="status-name">通知通道</span>
          <span className="status-detail">{status.notify ? status.notify.detail : "初始化…"}</span>
        </div>
        <div className={"status-line " + lineVariant(status.uia)}>
          <span className="status-dot" />
          <span className="status-name">会话列表通道</span>
          <span className="status-detail">{status.uia ? status.uia.detail : "初始化…"}</span>
        </div>
        <div className="row">
          <button className={cfg.paused ? "primary" : ""} onClick={() => invoke("set_paused", { paused: !cfg.paused })}>
            {cfg.paused ? "恢复监听" : "暂停监听"}
          </button>
        </div>
        <p className="hint">双通道只读获取 QQ 消息，数据仅在本地内存流转，不上传不落盘。关闭本窗口会最小化到托盘。</p>
      </section>

      <section className="card">
        <h2>关注的会话</h2>
        <textarea
          value={watchText}
          onChange={(e) => patchWatch(e.target.value)}
          placeholder={"每行一个群名/好友名关键词，可用 | 分隔别名（任一命中即提醒）：\n开黑小队|黑店\n下午场比赛群"}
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

      <section className="card">
        <h2>外观与行为</h2>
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
        <NumField
          label="轮询间隔"
          value={cfg.poll_interval_ms}
          min={500}
          max={10000}
          step={500}
          suffix="毫秒"
          onChange={(v) => patch({ poll_interval_ms: Math.min(10000, Math.max(500, Math.round(v))) })}
        />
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
      </section>

      <section className="card subtle">
        <h2>悬浮窗控制</h2>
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
              onClick={() => patch({ [key]: cfg[key] ? "" : DEFAULT_SHORTCUTS[key] } as unknown as Partial<AppConfig>)}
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
          以当前程序路径写入注册表 Run 项；若安装路径含空格导致自启异常，请在「任务管理器 → 启动应用」检查对应条目。
        </p>
      </section>

      <section className="card subtle">
        <h2>消息通道</h2>
        <label className="check">
          <input
            type="checkbox"
            checked={cfg.notify_enabled}
            onChange={(e) => patch({ notify_enabled: e.target.checked })}
          />
          通知中心通道（主力：实时、含完整消息内容）
        </label>
        <label className="check">
          <input type="checkbox" checked={cfg.uia_enabled} onChange={(e) => patch({ uia_enabled: e.target.checked })} />
          会话列表通道 UIA（覆盖"当前打开的会话"——它们不产生系统通知）
        </label>
        <p className="hint">
          建议两个通道都开启。UIA 依赖 QQ 无障碍接口，QQ
          版本更新后可能暂时失效；关闭某通道后状态卡圆点变灰，重新勾选即恢复。
        </p>
      </section>

      <section className="card subtle">
        <h2>诊断与调试</h2>
        <div className="row">
          <button
            disabled={exporting}
            onClick={async () => {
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
            }}
          >
            {exporting ? "导出中…" : "一键导出诊断信息"}
          </button>
          <button onClick={dumpTree}>导出 QQ 窗口 UI 树</button>
          {dump && <button onClick={() => navigator.clipboard?.writeText(dump)}>复制</button>}
        </div>
        {exportPath && <p className="hint">已生成并打开所在文件夹：{exportPath}（发给开发者前可自行查看内容）</p>}
        {dump && <textarea className="dump" value={dump} readOnly rows={12} />}
        <p className="hint">诊断文件含版本、配置摘要、通道状态、QQ 树摘要与日志尾部，不含消息正文。</p>
      </section>
    </div>
  );
}
