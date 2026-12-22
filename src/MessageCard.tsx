import { memo, useEffect, useRef, useState, type CSSProperties } from "react";
import type { AppConfig, Msg } from "./types";

// 只用群名颜色区分来源，消息本身保持高对比度。
const CHAT_COLORS = ["#a78bfa", "#7dd3fc", "#86efac", "#fda4af", "#fcd34d", "#f9a8d4", "#93c5fd", "#d8b4fe"];

/// 群名 -> 稳定彩色（同一群始终同色）
export function chatColor(name: string): string {
  let h = 0;
  for (const c of name) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return CHAT_COLORS[h % CHAT_COLORS.length];
}

// 提醒、最近消息、关注列表用相同的会话颜色，不读取 QQ 头像。
export function ChatMark({ name }: { name: string }) {
  const first = name.trim()[Symbol.iterator]().next().value;
  return (
    <span className="monogram" aria-hidden="true" style={{ color: chatColor(name) }}>
      <span>{first ?? "?"}</span>
    </span>
  );
}

const clock = new Intl.DateTimeFormat("zh-CN", { hour: "2-digit", minute: "2-digit" });
export function messageTime(at: number) {
  return clock.format(at);
}

export function messageStyle(config: AppConfig): CSSProperties {
  return {
    "--opacity": config.opacity,
    "--text-opacity": config.text_opacity,
    "--font-size": `${config.font_size}px`,
  } as CSSProperties;
}

type Props = { message: Msg; interactive?: boolean; expiring?: boolean };

export const MessageCard = memo(function MessageCard({ message, interactive, expiring }: Props) {
  const [feedback, setFeedback] = useState("");
  const timer = useRef<number | undefined>(undefined);
  useEffect(() => () => window.clearTimeout(timer.current), []);

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(message.text);
      setFeedback("已复制");
    } catch {
      setFeedback("复制失败");
    }
    window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => setFeedback(""), 1200);
  };

  return (
    <div
      className={"msg-card" + (expiring ? " expiring" : "") + (interactive ? " clickable" : "")}
      style={{ "--chat-color": chatColor(message.chat) } as CSSProperties}
      title={interactive ? "点击复制消息内容" : undefined}
      role={interactive ? "button" : undefined}
      tabIndex={interactive ? 0 : undefined}
      onClick={interactive ? copy : undefined}
      onKeyDown={
        interactive
          ? (e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                void copy();
              }
            }
          : undefined
      }
    >
      <div className="msg-head">
        <span className="msg-chat">{message.chat}</span>
        <span className="msg-time">
          {messageTime(message.at)}
          {feedback && (
            <span className="copied-flash" role="status">
              {feedback}
            </span>
          )}
        </span>
      </div>
      <div className="msg-body">
        {message.sender && <span className="msg-sender">{message.sender}：</span>}
        <span className="msg-text">{message.text}</span>
      </div>
    </div>
  );
});
