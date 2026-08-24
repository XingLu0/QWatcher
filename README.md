<h1 style="text-align: center;">
QWatcher
</h1>


QWatcher是一个置顶、半透明的悬浮窗，只显示你关注的群和好友的动态，其余一概不打扰。

[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11-0078d6)](https://github.com/XingLu0/QWatcher)
[![Rust](https://img.shields.io/badge/Rust-1.75%2B-dea584)](https://www.rust-lang.org/)
[![Tauri](https://img.shields.io/badge/Tauri-2-24c8db)](https://tauri.app/)
![React](https://img.shields.io/badge/React-19-61dafb)
[![CI](https://github.com/XingLu0/QWatcher/actions/workflows/ci.yml/badge.svg)](https://github.com/XingLu0/QWatcher/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-MIT-blue)](#license)

QWatcher 通过 Windows 系统通知和无障碍接口（UI Automation）**只读**地拿到 QQ 的新消息，用悬浮窗展示给你。且不注入进程、不 Hook、不联网。

---

## 运行展示

<p style="text-align: center; font-weight: bold;">
设置页 · 概览
</p>

<img src="screenshots/preview-settings.png" width="720" alt="设置页截图" />

| 设置页 | 悬浮窗 | 托盘面板 |
|:---:|:---:|:---:|
| <img src="screenshots/preview-settings.png" width="720" alt="设置页截图" /> | <img src="screenshots/preview-overlay.png" width="300" alt="悬浮窗截图" /> | <img src="screenshots/preview-tray.png" width="180" alt="托盘面板截图" /> |

## 特性

- **双通道取消息**：Windows 通知通道拿全文，无障碍通道补齐"当前打开的会话不发通知"的场景，互相兜底
- **不抢焦点**：悬浮窗可设鼠标穿透，游戏里始终不被打断
- **按条过期**：每条消息独立计时渐隐，看完自动消失，不堆积
- **低占用**：QQ 在后台时开销很低，QQ 关闭时自动降低轮询频率
- **全局快捷键**：游戏内一键隐藏/锁定/暂停，改键不抢焦点
- **开机自启、单实例、托盘常驻**：后台待命，随叫随到
- **深色紫罗兰主题**：区别于游戏界面，专注但不刺眼

## 使用

**前提**：Windows 10/11，已安装 QQ（Nyaa/PC 版 NTQQ），并在 QQ 设置里把消息通知选为「Windows 通知」。

1. 启动 QWatcher，会打开设置窗口和一个悬浮窗（首次可拖动）
2. 在设置页「消息设置」里点**扫描当前会话**，把想关注的群/好友加进来（支持 `主词|别名`，可不区分大小写）
3. 拖动悬浮窗顶栏定位、拖边缘调大小，点**锁定并穿透**后鼠标完全穿透，位置和大小会自动记住
4. 所有改动即时生效并自动保存，不用手动点保存

### 全局快捷键

| 默认快捷键 | 动作 |
|---|---|
| `Ctrl+Shift+Q` | 显示 / 隐藏悬浮窗 |
| `Ctrl+Shift+L` | 锁定 / 解锁悬浮窗 |
| `Ctrl+Shift+P` | 暂停 / 恢复监听 |

默认键位可在设置页录制修改或停用。解锁状态下点击消息卡片可复制全文。

### 托盘面板

点击托盘图标（左键右键均可）弹出面板：显示悬浮窗、清空消息、暂停监听、打开设置、诊断与调试、退出。

## 它是怎么工作的

```
QQ NT (Electron/Chromium)
 ├─ 通道1 系统通知（主力）：UserNotificationListener 监听通知中心增量，
 │    取到群名 + “发送者：内容”全文（独立 STA 线程）
 └─ 通道2 无障碍列表（补充）：“当前打开的会话”不产生系统通知，
      由 UI Automation 轮询补充，读取会话列表文本
        ↓
   内容哈希去重（同通道 10s / 跨通道 600s 双窗口，防双报/防回声）
   + 关注白名单过滤
        ↓
   推送给 React 悬浮窗渲染卡片
```

**隐私说明**：只读会话语列表文本（群名、时间、发送者、预览）以及 QQ 发出的通知内容，不碰聊天记录、联系人、文件；数据只在内存里做判断和展示，不上传、不联网。本地只落盘三样：配置文件（`%APPDATA%\QWatcher\config.json`，原子写入、损坏自动备份）、诊断日志（不含消息正文）、手动触发的诊断导出。

> 技术备注：`uiautomation` 在 MTA 线程初始化 COM，而 Tauri 主线程是 WebView2 的 STA，直接调用会报 `RPC_E_CHANGED_MODE`，所以所有无障碍调用都放在独立线程里跑。

## 配置

| 项 | 说明 | 默认 |
|---|---|---|
| 关注列表 | 会话名/关键词，支持 `主词\|别名`，不区分大小写 | 空 |
| 背景 / 文字不透明度 | 卡片毛玻璃背景和文字可分别调，0–100% | 85% / 100% |
| 字号 | 消息区整体缩放，10–32px | 14px |
| 最多显示条数 | 悬浮窗内消息上限 | 20 |
| 消息过期 | 每条独立计时渐隐，0 = 永不（仅锁定态生效） | 15s |
| 轮询间隔 | 无障碍通道轮询毫秒（通知通道不依赖它） | 1000ms |
| 性能模式 | 关掉毛玻璃，低配机/核显建议开 | 关 |
| 通道开关 | 通知通道 / 无障碍通道可独立停用 | 开 / 开 |
| 快捷键 / 自启 | 见上表；自启默认静默进托盘 | 停用 |

## 开发与构建

```bash
npm install
npm run tauri dev      # 开发模式（热重载）
npm run tauri build    # 出安装包，在 src-tauri/target/release/bundle/
npm run lint           # ESLint
cargo test             # Rust 单测（src-tauri 下）
```

CI（`.github/workflows/ci.yml`）会在 Windows 上跑 `fmt --check` + `clippy -D warnings` + `cargo test` + `eslint` + 前端构建。

## 已知限制

- 无障碍通道读取的是会话列表里每条的最后一条，长消息只显示开头（通知通道为全文）
- "99+" 未读只能解析成 99，超出的条数拿不到
- QQ 更新可能改变无障碍树或通知格式，导致某条通道暂时失效。设置页有「导出 QQ 窗口 UI 树」和「一键导出诊断信息」，用于快速定位和适配
- 全屏独占模式的游戏可能盖住置顶窗，想一直看到就用无边框窗口化

## 反馈

遇到问题，先在设置页 →「诊断与调试」里**一键导出诊断信息**，把生成的 `diagnostics-*.txt` 连同问题描述一起发出来，能大幅缩短排查时间。也可以在 GitHub Issues 提交。

## License

[MIT](LICENSE)