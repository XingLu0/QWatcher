import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type AppConfig = {
  watchlist: string[];
  opacity: number;
  text_opacity: number;
  font_size: number;
  poll_interval_ms: number;
  max_messages: number;
  overlay_visible: boolean;
  paused: boolean;
  overlay_locked: boolean;
  overlay_x: number | null;
  overlay_y: number | null;
  overlay_w: number | null;
  overlay_h: number | null;
};

type Conv = { chat_name: string; sender: string; preview: string; time: string; raw_name: string };
type Status = { ok: boolean; detail: string; paused: boolean };

const OPACITY_PRESETS = [0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1];
const FONT_PRESETS = [12, 14, 16, 18, 24];

export default function Settings() {
  const [cfg, setCfg] = useState<AppConfig | null>(null);
  const [watchText, setWatchText] = useState("");
  const [status, setStatus] = useState<Status | null>(null);
  const [convs, setConvs] = useState<Conv[] | null>(null);
  const [scanErr, setScanErr] = useState("");
  const [dump, setDump] = useState("");
  const [savedFlash, setSavedFlash] = useState(false);
  const saveTimer = useRef<number | null>(null);
  const suppressEvent = useRef(false);

  useEffect(() => {
    invoke<AppConfig>("get_config").then((c) => {
      setCfg(c);
      setWatchText(c.watchlist.join("\n"));
    });
    invoke<Status | null>("get_status").then((s) => s && setStatus(s));
    const u1 = listen<Status>("qq:status", (e) => setStatus(e.payload));
    const u2 = listen<AppConfig>("config:updated", (e) => {
      // 忽略自己刚保存触发的回声，避免打断输入
      if (suppressEvent.current) return;
      setCfg(e.payload);
      setWatchText(e.payload.watchlist.join("\n"));
    });
    return () => {
      u1.then((f) => f());
      u2.then((f) => f());
    };
  }, []);

  if (!cfg) return <div className="settings">加载中…</div>;

  /// 防抖自动保存：所有改动 600ms 后自动持久化并实时生效
  const commit = (next: AppConfig) => {
    setCfg(next);
    if (saveTimer.current) window.clearTimeout(saveTimer.current);
    saveTimer.current = window.setTimeout(async () => {
      suppressEvent.current = true;
      await invoke("save_config", { config: next });
      suppressEvent.current = false;
      setSavedFlash(true);
      setTimeout(() => setSavedFlash(false), 1200);
    }, 600);
  };

  const patch = (p: Partial<AppConfig>) => commit({ ...cfg, ...p });

  const patchWatch = (text: string) => {
    setWatchText(text);
    commit({
      ...cfg,
      watchlist: text.split("\n").map((s) => s.trim()).filter(Boolean),
    });
  };

  const scan = async () => {
    setScanErr("");
    try {
      setConvs(await invoke<Conv[]>("scan_conversations"));
    } catch (e) {
      setConvs(null);
      setScanErr(String(e));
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
    const list = watchText.split("\n").map((s) => s.trim()).filter(Boolean);
    if (!list.includes(name)) patchWatch([...list, name].join("\n"));
  };

  return (
    <div className="settings">
      <h1>
        QWatcher
        {savedFlash && <span className="saved-flash">✓ 已自动保存</span>}
      </h1>

      <section className="card">
        <h2>状态</h2>
        <div className={status?.ok ? "status ok" : status ? "status bad" : "status"}>
          {status ? status.detail : "正在初始化…"}
        </div>
        <div className="row">
          <button className={cfg.paused ? "primary" : ""} onClick={() => invoke("set_paused", { paused: !cfg.paused })}>
            {cfg.paused ? "恢复监听" : "暂停监听"}
          </button>
        </div>
        <p className="hint">
          原理：通过系统无障碍接口(UIA)读取 QQ 会话列表，数据仅在本地内存中流转，不保存不上传。
          关闭本窗口将最小化到托盘，右键托盘图标可退出。
        </p>
      </section>

      <section className="card">
        <h2>关注的会话</h2>
        <textarea
          value={watchText}
          onChange={(e) => patchWatch(e.target.value)}
          placeholder={"每行一个群名/好友名关键词，例如：\n开黑小队\n下午场比赛群"}
          rows={5}
        />
        <div className="row">
          <button onClick={scan}>扫描当前会话列表</button>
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
        <label>
          背景不透明度：{Math.round(cfg.opacity * 100)}%
          <input
            type="range"
            min={0}
            max={1}
            step={0.05}
            value={cfg.opacity}
            onChange={(e) => patch({ opacity: Number(e.target.value) })}
          />
        </label>
        <div className="row presets">
          {OPACITY_PRESETS.map((p) => (
            <button
              key={`win-${p}`}
              className={Math.abs(cfg.opacity - p) < 0.001 ? "mini-btn active" : "mini-btn"}
              onClick={() => patch({ opacity: p })}
            >
              {p * 100}%
            </button>
          ))}
        </div>
        <label>
          文字不透明度：{Math.round(cfg.text_opacity * 100)}%
          <input
            type="range"
            min={0}
            max={1}
            step={0.05}
            value={cfg.text_opacity}
            onChange={(e) => patch({ text_opacity: Number(e.target.value) })}
          />
        </label>
        <div className="row presets">
          {OPACITY_PRESETS.map((p) => (
            <button
              key={`txt-${p}`}
              className={Math.abs(cfg.text_opacity - p) < 0.001 ? "mini-btn active" : "mini-btn"}
              onClick={() => patch({ text_opacity: p })}
            >
              {p * 100}%
            </button>
          ))}
        </div>
        <label>
          字号：{cfg.font_size}px
          <input
            type="range"
            min={10}
            max={32}
            step={1}
            value={cfg.font_size}
            onChange={(e) => patch({ font_size: Math.min(32, Math.max(10, Number(e.target.value) || 14)) })}
          />
        </label>
        <div className="row presets">
          {FONT_PRESETS.map((f) => (
            <button
              key={`font-${f}`}
              className={cfg.font_size === f ? "mini-btn active" : "mini-btn"}
              onClick={() => patch({ font_size: f })}
            >
              {f}
            </button>
          ))}
        </div>
        <label>
          最多显示条数：
          <input
            type="number"
            min={1}
            max={50}
            value={cfg.max_messages}
            onChange={(e) => patch({ max_messages: Number(e.target.value) || 1 })}
          />
        </label>
        <label>
          轮询间隔(毫秒)：
          <input
            type="number"
            min={500}
            step={500}
            value={cfg.poll_interval_ms}
            onChange={(e) => patch({ poll_interval_ms: Math.max(500, Number(e.target.value) || 2000) })}
          />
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

      <section className="card">
        <h2>悬浮窗控制</h2>
        <div className="row">
          <button
            className={cfg.overlay_locked ? "primary" : ""}
            onClick={() => invoke("set_overlay_interactive", { interactive: cfg.overlay_locked })}
          >
            {cfg.overlay_locked ? "解锁悬浮窗（可拖动/调大小）" : "锁定悬浮窗（鼠标穿透）"}
          </button>
        </div>
        <p className="hint">
          当前状态：{cfg.overlay_locked ? "已锁定，鼠标完全穿透，不影响游戏" : "已解锁，可拖动顶栏移动、拖边缘调整大小"}
          。锁定时自动记住位置与大小，下次启动保持。
        </p>
      </section>

      <section className="card">
        <h2>调试：无障碍树</h2>
        <div className="row">
          <button onClick={dumpTree}>导出 QQ 窗口 UI 树</button>
          {dump && <button onClick={() => navigator.clipboard?.writeText(dump)}>复制</button>}
        </div>
        {dump && <textarea className="dump" value={dump} readOnly rows={12} />}
        <p className="hint">用于排查 QQ 版本更新导致读取失败的问题。</p>
      </section>
    </div>
  );
}
