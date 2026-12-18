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
/// 每条消息独立成卡、不做连发聚合（用户决策：聚合会在分神时丢失同群其他消息）
export type Msg = { id: number; chat: string; sender: string; text: string; at: number };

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
export type StatusEvt = { channel: "uia" | "notify"; ok: boolean; waiting: boolean; detail: string };
export type StatusSnapshot = { uia: StatusEvt | null; notify: StatusEvt | null };

// 只有表单字段参与防抖，显隐、锁定、暂停与窗口位置都有独立的即时操作。
export type SettingsPatch = Partial<
  Omit<
    AppConfig,
    | "config_version"
    | "overlay_locked"
    | "overlay_visible"
    | "paused"
    | "overlay_x"
    | "overlay_y"
    | "overlay_w"
    | "overlay_h"
  >
>;
