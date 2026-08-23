import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { AppConfig, Msg } from "./types";

const CHAT_COLORS = ["#8ab4f8", "#f28b82", "#fdd663", "#81c995", "#c58af9", "#78d9ec", "#fcad70", "#f5a3c7"];

/// 群名 -> 稳定彩色（同一群始终同色）
function chatColor(name: string): string {
  let h = 0;
  for (const c of name) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return CHAT_COLORS[h % CHAT_COLORS.length];
}

export default function Overlay() {
  const [msgs, setMsgs] = useState<Msg[]>([]);
  const [max, setMax] = useState(20);
  const [opacity, setOpacity] = useState(0.85);
  const [textOpacity, setTextOpacity] = useState(1);
  const [fontSize, setFontSize] = useState(14);
  const [locked, setLocked] = useState(false);
  const [autoHide, setAutoHide] = useState(15);
  const [perfMode, setPerfMode] = useState(false);
  const [watchEmpty, setWatchEmpty] = useState(false);
  // 逐条过期的时钟基准（400ms tick 驱动渐隐判定）
  const [nowTick, setNowTick] = useState(Date.now());
  // P2-8 点击复制反馈：记录刚复制卡片的 key，短暂展示「已复制」
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const maxRef = useRef(20);

  useEffect(() => {
    invoke<AppConfig>("get_config").then((c) => {
      setMax(c.max_messages);
      setOpacity(c.opacity);
      setTextOpacity(c.text_opacity);
      setFontSize(c.font_size);
      setLocked(c.overlay_locked);
      setAutoHide(c.auto_hide_seconds);
      setPerfMode(c.performance_mode);
      setWatchEmpty(c.watchlist.length === 0);
      maxRef.current = c.max_messages;
    });
    const u1 = listen<Msg>("qq:new-message", (e) => {
      setMsgs((prev) => {
        const head = prev[0];
        // P2-8 连发折叠：与栈顶同一会话且间隔 <60s 时合并为一条，
        // 计数 +1、刷新为最新预览（at 重置 = 过期计时同步刷新）
        if (head && head.chat === e.payload.chat && e.payload.at - head.at < 60_000) {
          const merged: Msg = { ...e.payload, count: (head.count ?? 1) + 1 };
          return [merged, ...prev.slice(1)].slice(0, maxRef.current);
        }
        return [{ ...e.payload, count: 1 }, ...prev].slice(0, maxRef.current);
      });
    });
    // 配置实时生效：透明度/字号/条数/锁定态随保存即时更新
    const u2 = listen<AppConfig>("config:updated", (e) => {
      setMax(e.payload.max_messages);
      setOpacity(e.payload.opacity);
      setTextOpacity(e.payload.text_opacity);
      setFontSize(e.payload.font_size);
      setLocked(e.payload.overlay_locked);
      setAutoHide(e.payload.auto_hide_seconds);
      setPerfMode(e.payload.performance_mode);
      setWatchEmpty(e.payload.watchlist.length === 0);
      maxRef.current = e.payload.max_messages;
    });
    // P2-8：托盘「清空消息」
    const u3 = listen("qq:clear", () => setMsgs([]));
    return () => {
      u1.then((f) => f());
      u2.then((f) => f());
      u3.then((f) => f());
    };
  }, []);

  // FR-2（v2.3 逐条过期）：锁定态下每条消息显示超过 auto_hide_seconds 后
  // 渐隐并从 state 移除——移除即可被 GC，数组另有 max_messages 上限，无累积
  // 占用；解锁态永不清理（正在交互阅读）。400ms tick 仅在锁定且有消息时运行；
  // 无过期时返回原引用避免无谓重渲染。auto_hide_seconds=0 表示永不。
  useEffect(() => {
    if (!locked || autoHide <= 0 || msgs.length === 0) {
      return;
    }
    const t = window.setInterval(() => {
      const cutoff = Date.now() - autoHide * 1000;
      setMsgs((prev) =>
        prev.some((m) => m.at < cutoff) ? prev.filter((m) => m.at >= cutoff) : prev
      );
      setNowTick(Date.now());
    }, 400);
    return () => window.clearInterval(t);
  }, [locked, autoHide, msgs]);

  const lock = () => invoke("set_overlay_interactive", { interactive: false });
  const clear = () => setMsgs([]);

  // P2-8：解锁态点击卡片复制正文（锁定态鼠标穿透收不到点击，无需判断也安全）
  const copyCard = (key: string, text: string) => {
    navigator.clipboard
      ?.writeText(text)
      .then(() => {
        setCopiedKey(key);
        window.setTimeout(() => setCopiedKey((k) => (k === key ? null : k)), 900);
      })
      .catch(() => {});
  };

  // 渲染侧派生可见列表：state 清理是 400ms 粒度，这里再滤一次保证到期卡片
  // 不闪现；剩余寿命 < 450ms 的加 .expiring 触发 CSS 渐隐（与过渡时长对应）
  const ttlMs = autoHide * 1000;
  const expiringOn = locked && autoHide > 0;
  const visible = expiringOn ? msgs.filter((m) => nowTick - m.at < ttlMs) : msgs;

  return (
    <div
      className={"overlay" + (perfMode ? " perf" : "")}
      style={{
        ["--opacity" as string]: opacity,
        ["--text-opacity" as string]: textOpacity,
        ["--font-size" as string]: `${fontSize}px`,
      }}
    >
      {!locked && (
        <div className="overlay-bar" data-tauri-drag-region>
          <span className="bar-title" data-tauri-drag-region>
            拖动移动 · 边缘调整大小
          </span>
          <div className="bar-actions">
            <button className="bar-btn" onClick={clear}>
              清空
            </button>
            <button className="bar-btn primary" onClick={lock}>
              锁定并穿透
            </button>
          </div>
        </div>
      )}
      <div className="overlay-list">
        {visible.length === 0 &&
          (watchEmpty ? (
            // P2-9 首次引导：未配置关注词时给三步上手指引
            <div className="overlay-guide">
              <div className="guide-title">三步开始使用</div>
              <div className="guide-step">1. 打开设置窗口</div>
              <div className="guide-step">2. 点「扫描当前会话列表」</div>
              <div className="guide-step">3. 对想盯的会话点「+ 关注」</div>
              {locked ? (
                <div className="guide-hint">当前已锁定：右键托盘图标 → 显示设置</div>
              ) : (
                <button className="bar-btn primary" onClick={() => invoke("show_main_window")}>
                  打开设置
                </button>
              )}
            </div>
          ) : (
            <div className="overlay-empty">等待新消息…</div>
          ))}
        {visible.map((m, i) => {
          const key = `${m.at}-${i}`;
          return (
            <div
              className={
                "msg-card" +
                (expiringOn && ttlMs - (nowTick - m.at) < 450 ? " expiring" : "") +
                (!locked ? " clickable" : "")
              }
              key={key}
              title={!locked ? "点击复制消息内容" : undefined}
              onClick={!locked ? () => copyCard(key, m.text) : undefined}
            >
              <div className="msg-head">
                <span className="msg-chat" style={{ color: chatColor(m.chat) }}>
                  {m.chat}
                  {(m.count ?? 1) > 1 && <span className="msg-count">×{m.count}</span>}
                </span>
                <span className="msg-time">
                  {new Date(m.at).toLocaleTimeString("zh-CN", { hour: "2-digit", minute: "2-digit" })}
                  {copiedKey === key && <span className="copied-flash">已复制</span>}
                </span>
              </div>
              <div className="msg-body">
                {m.sender && <span className="msg-sender">{m.sender}: </span>}
                <span className="msg-text">{m.text}</span>
              </div>
            </div>
          );
        })}
      </div>
      {visible.length > 0 && (
        <div className="overlay-count">
          {visible.length} / {max}
        </div>
      )}
    </div>
  );
}
