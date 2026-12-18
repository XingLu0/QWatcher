import { useState } from "react";
import type { AppConfig, SettingsPatch } from "./types";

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
      if (l === "control" || l === "ctrl") return "Ctrl";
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

export function ShortcutSettings({
  cfg,
  patch,
  shortcutErr,
}: {
  cfg: AppConfig;
  patch: (patch: SettingsPatch) => void;
  shortcutErr: string | null;
}) {
  const [recording, setRecording] = useState<ShortcutKey | null>(null);
  const [scHint, setScHint] = useState("");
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
    patch({ [key]: combo });
    setRecording(null);
  };

  return (
    <section>
      {SHORTCUT_ACTIONS.map(({ key, label }) => (
        <div className="shortcut-row" key={key}>
          <span className="sc-label">{label}</span>
          <button
            type="button"
            aria-label={`${label}，${prettyCombo(cfg[key])}`}
            aria-pressed={recording === key}
            className={"sc-combo" + (recording === key ? " recording" : "")}
            title={recording === key ? "按下新组合键（Esc 取消）" : "点击修改"}
            onClick={() => setRecording(key)}
            onKeyDown={recording === key ? recKeyDown(key) : undefined}
            onBlur={() => setRecording(null)}
          >
            {recording === key
              ? "请按下新组合键…"
              : cfg[key]
                ? prettyCombo(cfg[key])
                    .split("+")
                    .map((part, i) => <kbd key={i}>{part}</kbd>)
                : "已停用"}
          </button>
          <button className="plain" onClick={() => patch({ [key]: cfg[key] ? "" : DEFAULT_SHORTCUTS[key] })}>
            {cfg[key] ? "停用" : "恢复默认键"}
          </button>
        </div>
      ))}
      {scHint && <div className="error">{scHint}</div>}
      {shortcutErr && <div className="error">{shortcutErr}</div>}
      <p className="hint">点击键位后按下新组合键。至少包含 Ctrl、Shift、Alt 或 Super 中的一个，按 Esc 取消。</p>
    </section>
  );
}
