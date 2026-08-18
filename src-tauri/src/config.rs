use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

/// 应用配置（本地 JSON，不上传不联网）
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct AppConfig {
    /// 关注的群/好友关键词（与列表项名称做包含匹配）
    pub watchlist: Vec<String>,
    /// 消息卡片背景不透明度 0.0 ~ 1.0
    pub opacity: f64,
    /// 文字不透明度 0.0 ~ 1.0（独立于背景，默认 1.0 全不透明）
    pub text_opacity: f64,
    /// 悬浮窗字号（px，10~32）
    pub font_size: u32,
    /// 轮询间隔（毫秒），最低 500
    pub poll_interval_ms: u64,
    /// 悬浮窗最多显示的消息条数
    pub max_messages: usize,
    /// 悬浮窗是否可见
    pub overlay_visible: bool,
    /// 是否暂停监听
    pub paused: bool,
    /// 悬浮窗是否锁定（true=鼠标穿透，false=可拖动）
    pub overlay_locked: bool,
    /// 悬浮窗几何记忆（None=系统默认）
    pub overlay_x: Option<i32>,
    pub overlay_y: Option<i32>,
    pub overlay_w: Option<u32>,
    pub overlay_h: Option<u32>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            watchlist: vec![],
            opacity: 0.85,
            text_opacity: 1.0,
            font_size: 14,
            poll_interval_ms: 1000,
            max_messages: 20,
            overlay_visible: true,
            paused: false,
            overlay_locked: false,
            overlay_x: None,
            overlay_y: None,
            overlay_w: None,
            overlay_h: None,
        }
    }
}

fn config_path(app: &AppHandle) -> Result<PathBuf, String> {
    // app_config_dir = %APPDATA%/{identifier}，改用固定程序名目录 QWatcher（不含个人标识）
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let base = dir.parent().ok_or_else(|| "无法定位配置根目录".to_string())?;
    Ok(base.join("QWatcher").join("config.json"))
}

pub fn load(app: &AppHandle) -> AppConfig {
    let Ok(path) = config_path(app) else {
        return AppConfig::default();
    };
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(app: &AppHandle, cfg: &AppConfig) -> Result<(), String> {
    let path = config_path(app)?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let s = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    fs::write(path, s).map_err(|e| e.to_string())
}
