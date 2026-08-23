/// 共享类型定义（P3-4）：此前 AppConfig 在 Overlay/Settings 各维护一份易漂移，
/// 收敛到单一来源；后端 AppConfig（src-tauri/src/config.rs）为权威定义。

export type AppConfig = {
  config_version: number;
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
  // M2 新增
  shortcut_toggle_overlay: string;
  shortcut_toggle_lock: string;
  shortcut_toggle_pause: string;
  auto_hide_seconds: number;
  notify_enabled: boolean;
  uia_enabled: boolean;
  performance_mode: boolean;
};

/// 一条消息卡片（P3-9：后端直接给结构化 sender/text，前端不再二次解析）。
/// count 为前端专属字段：同会话连发折叠后的聚合条数（P2-8），后端不下发
export type Msg = { chat: string; sender: string; text: string; at: number; count?: number };

/// 设置页扫描到的会话项（P3-4 补 unread 可选字段）
export type Conv = {
  chat_name: string;
  sender: string;
  preview: string;
  time: string;
  raw_name: string;
  unread?: number;
};

/// P0-2 分通道健康状态（通知通道 / UIA 通道各一行）
export type StatusEvt = { channel: "uia" | "notify"; ok: boolean; detail: string; paused: boolean };
export type StatusSnapshot = { uia: StatusEvt | null; notify: StatusEvt | null };
