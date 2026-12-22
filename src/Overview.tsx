import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { emit, listen } from "@tauri-apps/api/event";
import { ChatMark, messageTime } from "./MessageCard";
import type { AppConfig, Msg } from "./types";

// 主窗口只在内存中保留最近 5 条，切换页面不丢失。
export function useRecentMessages() {
  const [recent, setRecent] = useState<Msg[]>([]);
  useEffect(() => {
    const incoming = listen<Msg>("qq:new-message", (e) => setRecent((prev) => [e.payload, ...prev].slice(0, 5)));
    const clear = listen("qq:clear", () => setRecent([]));
    return () => {
      void incoming.then((f) => f());
      void clear.then((f) => f());
    };
  }, []);
  return recent;
}

function RecentMessage({ message }: { message: Msg }) {
  const [open, setOpen] = useState(false);
  const [clipped, setClipped] = useState(false);
  const name = useRef<HTMLElement>(null);
  const body = useRef<HTMLDivElement>(null);
  // 只给放不下的行增加操作。展开时维持按钮和焦点，收起后再按当前宽度判断。
  useLayoutEffect(() => {
    const title = name.current,
      text = body.current;
    if (open || !title || !text) return;
    // 按整行可用宽度判断，避免按钮自身占位使本来放得下的文本一直被折叠。
    const row = text.parentElement!;
    const measure = () =>
      setClipped(
        /[\r\n]/.test(message.text) || title.scrollWidth > title.clientWidth || text.scrollWidth > row.clientWidth,
      );
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(title);
    observer.observe(text);
    return () => observer.disconnect();
  }, [open, message]);

  const action = open ? "收起消息" : "展开消息";
  return (
    <li className={"preview-item" + (open ? " expanded" : "")}>
      <ChatMark name={message.chat} />
      <div className="preview-copy">
        <div className="preview-head">
          <strong ref={name}>{message.chat}</strong>
          <time dateTime={new Date(message.at).toISOString()}>{messageTime(message.at)}</time>
        </div>
        <div className="preview-text" ref={body} id={`message-${message.id}`}>
          {message.sender && <span className="preview-sender">{message.sender}：</span>}
          {message.text}
        </div>
        {clipped && (
          <button
            className="disclosure"
            aria-label={`${action}，${message.chat}`}
            aria-expanded={open}
            aria-controls={`message-${message.id}`}
            title={action}
            onClick={() => setOpen(!open)}
            onKeyDown={(e) => {
              if (e.key === "Escape") setOpen(false);
            }}
          >
            <svg width="16" height="16" className="line-icon" viewBox="0 0 16 16" aria-hidden="true">
              <path d="m4 6 4 4 4-4" />
            </svg>
          </button>
        )}
      </div>
    </li>
  );
}

type Props = {
  cfg: AppConfig;
  recent: Msg[];
  openWatch: () => void;
  openSettings: () => void;
};

export function Overview({ cfg, recent, openWatch, openSettings }: Props) {
  const disabled = !cfg.uia_enabled && !cfg.notify_enabled;
  return (
    <section className="inbox">
      <div className="section-head">
        <h1 title="仅保留本次运行的最近 5 条消息">最近消息</h1>
        {recent.length > 0 && (
          <button className="plain" title="同时清空悬浮窗和本页消息" onClick={() => emit("qq:clear")}>
            <svg className="line-icon" viewBox="0 0 20 20" width="16" height="16" aria-hidden="true">
              <path d="M3 5h14M8 5V3h4v2M5 5l1 12h8l1-12M8.5 8.5v5M11.5 8.5v5" />
            </svg>
            清空
          </button>
        )}
      </div>
      {recent.length > 0 ? (
        <ol className="preview-list">
          {recent.map((m) => (
            <RecentMessage message={m} key={m.id} />
          ))}
        </ol>
      ) : (
        <div className="empty-recent">
          <svg className="empty-symbol line-icon" width="48" height="48" viewBox="0 0 48 48" aria-hidden="true">
            <path d="M6 14a8 8 0 0 1 8-8h20a8 8 0 0 1 8 8v13a8 8 0 0 1-8 8H22l-9 7v-7a8 8 0 0 1-7-8z" />
            <path strokeWidth="3.5" d="M16 21h.1M24 21h.1M32 21h.1" />
          </svg>
          {disabled ? (
            <>
              <p>两个监听通道均已停用</p>
              <button onClick={openSettings}>管理通道</button>
            </>
          ) : !cfg.watchlist.length ? (
            <>
              <p>添加群或好友，接收消息提醒</p>
              <button className="primary" onClick={openWatch}>
                添加关注
              </button>
            </>
          ) : (
            <p>{cfg.paused ? "监听已暂停" : "暂无新消息"}</p>
          )}
        </div>
      )}
    </section>
  );
}
