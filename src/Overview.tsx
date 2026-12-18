import { useEffect, useState } from "react";
import { emit, listen } from "@tauri-apps/api/event";
import { chatColor, messageTime } from "./MessageCard";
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
            <li className="preview-item" key={m.id}>
              <span className="monogram" aria-hidden="true" style={{ color: chatColor(m.chat) }}>
                <span>{Array.from(m.chat.trim())[0]}</span>
              </span>
              <div className="preview-copy">
                <div className="preview-head">
                  <strong title={m.chat}>{m.chat}</strong>
                  <time dateTime={new Date(m.at).toISOString()}>{messageTime(m.at)}</time>
                </div>
                <div className="preview-text" title={m.text}>
                  {m.sender && m.sender + "："}
                  {m.text}
                </div>
              </div>
            </li>
          ))}
        </ol>
      ) : (
        <div className="empty-recent">
          {disabled ? (
            <>
              <p>两个监听通道均已停用</p>
              <button onClick={openSettings}>管理通道</button>
            </>
          ) : !cfg.watchlist.length ? (
            <>
              <p>添加群或好友，接收你关心的消息</p>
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
