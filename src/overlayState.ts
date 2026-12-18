import type { AppConfig, Msg } from "./types";

export const FADE_MS = 450;

export type OverlayState = {
  config: AppConfig | null;
  messages: Msg[];
  now: number;
};

type Change =
  { type: "message"; message: Msg } | { type: "config"; config: AppConfig } | { type: "clear" } | { type: "tick" };

export function lifetime(config: AppConfig | null) {
  return config?.overlay_locked ? config.auto_hide_seconds * 1000 : 0;
}

// 过期和上限在同一处处理。缩小上限或重新锁定时马上丢弃旧卡，避免解锁后重新出现。
export function reduceOverlay(state: OverlayState, action: Change & { now: number }): OverlayState {
  const config = action.type === "config" ? action.config : state.config;
  let messages = action.type === "clear" ? [] : state.messages;
  if (action.type === "message") messages = [action.message, ...messages];
  const ttl = lifetime(config);
  if (ttl) messages = messages.filter((m) => m.at + ttl > action.now);
  const limit = config?.max_messages ?? 50;
  if (messages.length > limit) messages = messages.slice(0, limit);
  return { config, messages, now: action.now };
}

// 仅在最近一张卡开始淡出或到期时唤醒。新消息不推迟旧卡的截止时间。
export function nextBoundary({ messages, config, now }: OverlayState): number | null {
  const ttl = lifetime(config);
  if (!ttl || !messages.length) return null;
  let next = Infinity;
  for (const { at } of messages) {
    const end = at + ttl;
    next = Math.min(next, end - FADE_MS > now ? end - FADE_MS : end);
  }
  return next;
}
