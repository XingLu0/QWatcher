import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

type AppConfig = {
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

type Msg = { chat: string; preview: string; at: number };

const CHAT_COLORS = ["#8ab4f8", "#f28b82", "#fdd663", "#81c995", "#c58af9", "#78d9ec", "#fcad70", "#f5a3c7"];

/// 群名 -> 稳定彩色（同一群始终同色）
function chatColor(name: string): string {
  let h = 0;
  for (const c of name) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return CHAT_COLORS[h % CHAT_COLORS.length];
}

/// 从原始聚合文本提取发送者与正文："群名, 张三: 你好" -> sender=张三
function parseMsg(chat: string, raw: string): { sender: string | null; text: string } {
  let rest = raw;
  if (rest.startsWith(chat)) {
    rest = rest.slice(chat.length).replace(/^[,，]\s*/, "");
  }
  const m = rest.match(/^([^:：]{1,20})[:：]\s*([\s\S]*)$/);
  if (m && !/^\d+$/.test(m[1])) return { sender: m[1], text: m[2] };
  return { sender: null, text: rest };
}

export default function Overlay() {
  const [msgs, setMsgs] = useState<Msg[]>([]);
  const [max, setMax] = useState(20);
  const [opacity, setOpacity] = useState(0.85);
  const [textOpacity, setTextOpacity] = useState(1);
  const [fontSize, setFontSize] = useState(14);
  const [locked, setLocked] = useState(false);
  const maxRef = useRef(20);

  useEffect(() => {
    invoke<AppConfig>("get_config").then((c) => {
      setMax(c.max_messages);
      setOpacity(c.opacity);
      setTextOpacity(c.text_opacity);
      setFontSize(c.font_size);
      setLocked(c.overlay_locked);
      maxRef.current = c.max_messages;
    });
    const u1 = listen<Msg>("qq:new-message", (e) => {
      setMsgs((prev) => [e.payload, ...prev].slice(0, maxRef.current));
    });
    // 配置实时生效：透明度/字号/条数/锁定态随保存即时更新
    const u2 = listen<AppConfig>("config:updated", (e) => {
      setMax(e.payload.max_messages);
      setOpacity(e.payload.opacity);
      setTextOpacity(e.payload.text_opacity);
      setFontSize(e.payload.font_size);
      setLocked(e.payload.overlay_locked);
      maxRef.current = e.payload.max_messages;
    });
    return () => {
      u1.then((f) => f());
      u2.then((f) => f());
    };
  }, []);

  const lock = () => invoke("set_overlay_interactive", { interactive: false });
  const clear = () => setMsgs([]);

  return (
    <div
      className="overlay"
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
        {msgs.length === 0 && <div className="overlay-empty">等待新消息…</div>}
        {msgs.map((m, i) => {
          const { sender, text } = parseMsg(m.chat, m.preview);
          return (
            <div className="msg-card" key={`${m.at}-${i}`}>
              <div className="msg-head">
                <span className="msg-chat" style={{ color: chatColor(m.chat) }}>
                  {m.chat}
                </span>
                <span className="msg-time">
                  {new Date(m.at).toLocaleTimeString("zh-CN", { hour: "2-digit", minute: "2-digit" })}
                </span>
              </div>
              <div className="msg-body">
                {sender && <span className="msg-sender">{sender}: </span>}
                <span className="msg-text">{text}</span>
              </div>
            </div>
          );
        })}
      </div>
      {msgs.length > 0 && (
        <div className="overlay-count">
          {msgs.length} / {max}
        </div>
      )}
    </div>
  );
}
