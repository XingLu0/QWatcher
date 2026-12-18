use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};

/// 当前配置结构版本。v2：M2 新增快捷键/淡出/通道开关等字段。
/// 全部字段 serde(default)，旧版配置文件读取时缺失字段自动补默认值，
/// 无需迁移逻辑——版本号仅作标记（NFR-3：任何升级不得静默丢弃用户配置）。
pub const CONFIG_VERSION: u32 = 2;

/// 应用配置（本地 JSON，不上传不联网）
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct AppConfig {
    /// 配置结构版本
    pub config_version: u32,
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
    // ---- M2 新增 ----
    /// 显示/隐藏悬浮窗全局快捷键（"Ctrl+Shift+Q"；空串=禁用）
    pub shortcut_toggle_overlay: String,
    /// 锁定/解锁悬浮窗快捷键（"Ctrl+Shift+L"；空串=禁用）
    pub shortcut_toggle_lock: String,
    /// 暂停/恢复监听快捷键（"Ctrl+Shift+P"；空串=禁用）
    pub shortcut_toggle_pause: String,
    /// 消息自动淡出秒数；0 = 永不淡出（FR-2）
    pub auto_hide_seconds: u32,
    /// 通知中心通道开关（P2-11）
    pub notify_enabled: bool,
    /// UIA 会话列表通道开关（P2-11）
    pub uia_enabled: bool,
    /// 性能模式：关闭毛玻璃 backdrop-filter（P2-12，低配机/核显建议开启）
    pub performance_mode: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            config_version: CONFIG_VERSION,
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
            shortcut_toggle_overlay: "Ctrl+Shift+Q".into(),
            shortcut_toggle_lock: "Ctrl+Shift+L".into(),
            shortcut_toggle_pause: "Ctrl+Shift+P".into(),
            auto_hide_seconds: 15,
            notify_enabled: true,
            uia_enabled: true,
            performance_mode: false,
        }
    }
}

/// 设置页仅提交实际修改的字段。几何、锁定和暂停由专门的窗口命令维护，
/// 不能被 600ms 前的表单快照回写。未知字段直接报错，便于发现两端定义漂移。
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct SettingsPatch {
    watchlist: Option<Vec<String>>,
    opacity: Option<f64>,
    text_opacity: Option<f64>,
    font_size: Option<u32>,
    poll_interval_ms: Option<u64>,
    max_messages: Option<usize>,
    overlay_visible: Option<bool>,
    shortcut_toggle_overlay: Option<String>,
    shortcut_toggle_lock: Option<String>,
    shortcut_toggle_pause: Option<String>,
    auto_hide_seconds: Option<u32>,
    notify_enabled: Option<bool>,
    uia_enabled: Option<bool>,
    performance_mode: Option<bool>,
}

impl AppConfig {
    pub fn apply(&mut self, patch: SettingsPatch) {
        macro_rules! assign {
            ($($field:ident),+ $(,)?) => {
                $(if let Some(value) = patch.$field {
                    self.$field = value;
                })+
            };
        }
        assign!(
            watchlist,
            opacity,
            text_opacity,
            font_size,
            poll_interval_ms,
            max_messages,
            overlay_visible,
            shortcut_toggle_overlay,
            shortcut_toggle_lock,
            shortcut_toggle_pause,
            auto_hide_seconds,
            notify_enabled,
            uia_enabled,
            performance_mode,
        );
        self.normalize();
    }

    fn normalize(&mut self) {
        self.opacity = self.opacity.clamp(0.0, 1.0);
        self.text_opacity = self.text_opacity.clamp(0.0, 1.0);
        self.font_size = self.font_size.clamp(10, 32);
        self.poll_interval_ms = self.poll_interval_ms.clamp(500, 10_000);
        self.max_messages = self.max_messages.clamp(1, 50);
        self.auto_hide_seconds = self.auto_hide_seconds.min(300);
    }
}

/// QWatcher 本地数据根目录（%APPDATA%/QWatcher）：
/// 配置、诊断导出等落盘文件统一放这里（NFR-1 白名单）
pub fn data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    // app_config_dir = %APPDATA%/{identifier}，改用固定程序名目录 QWatcher（不含个人标识）
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let base = dir
        .parent()
        .ok_or_else(|| "无法定位配置根目录".to_string())?;
    Ok(base.join("QWatcher"))
}

fn config_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(data_dir(app)?.join("config.json"))
}

fn backup_path(path: &Path) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    path.with_extension(format!("json.bak-{ts}"))
}

/// 读取配置。文件不存在（首次运行）静默返回默认值；
/// 解析失败视为损坏：备份坏文件为 config.json.bak-<时间戳> 并返回警告文本，
/// 由调用方展示给用户——绝不静默丢弃用户的关注列表。
pub fn load_with_warning(app: &AppHandle) -> (AppConfig, Option<String>) {
    let Ok(path) = config_path(app) else {
        return (AppConfig::default(), None);
    };
    let Ok(s) = fs::read_to_string(&path) else {
        // 无文件 = 首次运行，属正常路径
        return (AppConfig::default(), None);
    };
    match serde_json::from_str::<AppConfig>(&s) {
        Ok(mut cfg) => {
            cfg.normalize();
            (cfg, None)
        }
        Err(e) => {
            let bak = backup_path(&path);
            let note = match fs::copy(&path, &bak) {
                Ok(_) => format!("，坏文件已备份为 {}", bak.display()),
                Err(_) => "，坏文件备份失败".to_string(),
            };
            (
                AppConfig::default(),
                Some(format!(
                    "配置文件已损坏（{e}）{note}，本次启动使用默认设置，原关注列表可在备份文件中找回。路径：{}",
                    path.display()
                )),
            )
        }
    }
}

/// 原子写入：先写临时文件再 rename 替换，避免进程被杀/断电留下半截 JSON。
pub fn save(app: &AppHandle, cfg: &AppConfig) -> Result<(), String> {
    let path = config_path(app)?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let s = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, s).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_preserves_tray_and_window_changes() {
        let mut cfg = AppConfig {
            paused: true,
            overlay_locked: true,
            overlay_visible: false,
            overlay_x: Some(-450),
            ..Default::default()
        };
        cfg.apply(serde_json::from_str(r#"{"opacity":0.4,"watchlist":["开黑"]}"#).unwrap());
        assert_eq!(cfg.opacity, 0.4);
        assert_eq!(cfg.watchlist, ["开黑"]);
        assert!(cfg.paused && cfg.overlay_locked && !cfg.overlay_visible);
        assert_eq!(cfg.overlay_x, Some(-450));
        assert!(serde_json::from_str::<SettingsPatch>(r#"{"paused":false}"#).is_err());
    }

    #[test]
    fn old_config_gets_defaults_and_bounds() {
        let mut cfg: AppConfig = serde_json::from_str(
            r#"{"max_messages":0,"font_size":100,"poll_interval_ms":1,"auto_hide_seconds":999,"text_opacity":-0.1}"#,
        ).unwrap();
        cfg.normalize();
        assert_eq!((cfg.max_messages, cfg.font_size), (1, 32));
        assert_eq!((cfg.poll_interval_ms, cfg.auto_hide_seconds), (500, 300));
        assert_eq!(cfg.text_opacity, 0.0);
        assert_eq!(cfg.opacity, 0.85);
    }
}
