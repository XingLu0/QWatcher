<h1 align="center"><img src="icons/app-icon.svg" width="36" height="36" align="absmiddle" alt="" /> QWatcher</h1>

QWatcher 在游戏上方显示你关注的 QQ 群和好友消息。锁定悬浮窗后，鼠标可以直接穿过，消息到期自动隐藏。

[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11-0078d6)](https://github.com/XingLu0/QWatcher)
[![Rust](https://img.shields.io/badge/Rust-stable-dea584)](https://www.rust-lang.org/)
[![Tauri](https://img.shields.io/badge/Tauri-2-24c8db)](https://tauri.app/)
![React](https://img.shields.io/badge/React-19-61dafb)
[![CI](https://github.com/XingLu0/QWatcher/actions/workflows/ci.yml/badge.svg)](https://github.com/XingLu0/QWatcher/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-MIT-blue)](#license)

## 下载 v0.6.0

适用于 Windows 10 / 11 x64。升级前请在托盘菜单中退出正在运行的 QWatcher。

| 下载 | 使用方式 |
|---|---|
| [Windows 安装包](https://github.com/XingLu0/QWatcher/releases/download/QWatcher-v0.6.0/QWatcher_0.6.0_x64-setup.exe) | 运行安装向导，适合长期使用 |
| [免安装版](https://github.com/XingLu0/QWatcher/releases/download/QWatcher-v0.6.0/qwatcher.exe) | 将单个 EXE 保存到固定目录，双击运行 |

两个版本共用 `%APPDATA%\QWatcher\config.json`。首次运行需要 Microsoft Edge WebView2 运行时。

[更新说明](https://github.com/XingLu0/QWatcher/releases/tag/QWatcher-v0.6.0) · [SHA-256 校验值](https://github.com/XingLu0/QWatcher/releases/download/QWatcher-v0.6.0/SHA256SUMS.txt) · [全部版本](https://github.com/XingLu0/QWatcher/releases)

QWatcher 通过 Windows 系统通知和无障碍接口（UI Automation）只读获取消息，不注入 QQ 进程、不 Hook、不上传聊天内容。

## 运行展示

以下截图来自 `master` 开发版，使用示例会话和消息。当前下载的 [v0.6.0](https://github.com/XingLu0/QWatcher/tree/QWatcher-v0.6.0#运行展示) 尚未包含长消息展开和昼夜背景切换。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="screenshots/messages-dark.png" />
  <img src="screenshots/messages-light.png" width="800" alt="消息页显示最近五条提醒、监听状态和悬浮窗开关" />
</picture>

[浅色界面](screenshots/messages-light.png) · [深色界面](screenshots/messages-dark.png) · [展开长消息](screenshots/messages-expanded.png) · [关注列表](screenshots/watchlist.png)

调整悬浮窗的字号和透明度时，可以切换白天或夜间背景，查看消息在不同明暗环境下的可读性。背景只用于预览。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="screenshots/appearance-dark.png" />
  <img src="screenshots/appearance.png" width="800" alt="悬浮窗设置与消息预览并排显示" />
</picture>

[白天预览](screenshots/appearance.png) · [夜间预览](screenshots/appearance-dark.png) · [窄窗口布局](screenshots/appearance-narrow.png)

| 悬浮窗（解锁时） | 托盘菜单 |
|:---:|:---:|
| <img src="screenshots/overlay.png" width="300" alt="解锁后可拖动、清空和重新锁定悬浮窗" /> | <picture><source media="(prefers-color-scheme: dark)" srcset="screenshots/tray-dark.png" /><img src="screenshots/tray.png" width="186" alt="托盘菜单和监听状态" /></picture> |

## 特性

- **双通道取消息**：Windows 通知通道拿全文，无障碍通道补齐"当前打开的会话不发通知"的场景，互相兜底
- **不抢焦点**：悬浮窗可设鼠标穿透，游戏里始终不被打断
- **按条过期**：每条消息独立计时渐隐，看完自动消失，不堆积
- **独立调度**：系统通知到达后直接处理。会话列表读取较慢或 QQ 退出时的轮询退避不会延迟系统通知
- **外观预览**。在「悬浮窗」页调整字号、背景和文字不透明度时，可以直接查看示例消息
- **全局快捷键**：游戏内一键隐藏/锁定/暂停，改键不抢焦点
- **开机自启、单实例、托盘常驻**：后台待命，随叫随到
- **跟随系统明暗模式**。主窗口和托盘随 Windows 切换配色，悬浮窗始终使用深色背景

## 使用

请先打开 Windows 版 QQ（NTQQ），在 QQ 设置中将消息通知选为「Windows 通知」。

1. 启动 QWatcher 后，点「添加关注」或进入「关注」页。选择「从 QQ 添加」，搜索并点击会话即可关注。也可以点「编辑」手动输入，每行一个关注词，支持 `主词|别名`，不区分英文大小写，每个词至少两个字符。
2. 「消息」页显示本次运行中最近五条提醒。右上角可以暂停或恢复监听，底部可以显示、隐藏和锁定悬浮窗。点「清空」会同时清空此页和悬浮窗。
3. 在「悬浮窗」页调整字号、背景、文字和自动隐藏时间。解锁时可以拖动顶栏定位，拖动边缘调整大小。点「锁定并穿透」后只显示消息，鼠标可以穿过悬浮窗，位置和大小会自动记住。
4. 在「设置」页检查两个监听通道、调整轮询间隔，或管理自启、快捷键和诊断工具。表单在停止编辑约 600 毫秒后自动保存。保存失败时可点击「重试保存」，暂停、锁定和显隐立即生效。

「关注」页统计本次运行中近 24 小时内通过去重的提醒。反复扫描相同会话、初次建立基线和另一通道的重复上报都不会增加次数。

### 全局快捷键

| 默认快捷键 | 动作 |
|---|---|
| `Ctrl+Shift+Q` | 显示 / 隐藏悬浮窗 |
| `Ctrl+Shift+L` | 锁定 / 解锁悬浮窗 |
| `Ctrl+Shift+P` | 暂停 / 恢复监听 |

在「设置 → 快捷键」中可以录制新组合键或停用快捷键。解锁后可以滚动查看消息，点击卡片或用键盘聚焦后按 Enter、空格复制正文。

### 托盘面板

左键或右键点击托盘图标，可切换悬浮窗显隐、清空消息、暂停监听、打开主窗口、进入诊断页或退出应用。

## 它是怎么工作的

```
QQ NT (Electron/Chromium)
 ├─ 通道1 系统通知（主力）：UserNotificationListener 监听通知中心增量，
 │    取到群名 + “发送者：内容”全文（独立 STA 线程）
 └─ 通道2 无障碍列表（补充）：“当前打开的会话”不产生系统通知，
      由 UI Automation 轮询补充，读取会话列表文本
        ↓
   按会话名匹配关注词，按会话、发送者和内容去重
   同通道 10 秒，跨通道 600 秒
        ↓
   推送给 React 悬浮窗渲染卡片
```

**隐私说明**  消息在本机内存中处理，不上传、不联网。配置写入 `%APPDATA%\QWatcher\config.json`，运行日志不记录聊天正文。手动导出的诊断摘要只包含应用版本、配置统计、通道状态等信息，不附加原始日志、窗口标题或消息内容。

在「诊断与调试」里单独查看 QQ 窗口 UI 树时，界面可能展示会话名、昵称和消息正文。离开该页面会清除预览。分享原始内容前请先检查并遮盖私人信息。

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
| 全局快捷键 | 在「设置 → 快捷键」中修改 | 见上表 |
| 开机自启 | 启用后静默进入托盘 | 关 |

## 开发与构建

在 Windows 上使用 Node.js 22.12+、Rust 稳定版和 Tauri 2 构建环境。前端测试由 Node 内置测试运行器执行。

```bash
npm ci
npm run tauri dev      # 开发模式（热重载）
npm run tauri build    # 出安装包，在 src-tauri/target/release/bundle/
npm run icons          # 修改 icons/app-icon.svg 后重新生成原生图标
npm run lint           # ESLint
npm test               # 前端消息过期、保存队列与通道状态测试
cargo test             # Rust 单测（src-tauri 下）
```

主窗口、托盘菜单和浏览器标签直接使用 [图标源文件](icons/app-icon.svg)。系统托盘、程序和安装包使用由它生成的 `src-tauri/icons/icon.ico`。修改图标时请同时提交源文件和生成的资源。

CI（`.github/workflows/ci.yml`）会在 Windows 上检查图标是否同步，并运行 `fmt --check`、`clippy -D warnings`、`cargo test`、`eslint`、`npm test` 和前端构建。

## 已知限制

- 无障碍通道读取的是会话列表里每条的最后一条，长消息只显示开头（通知通道为全文）
- "99+" 未读只能解析成 99，超出的条数拿不到
- QQ 更新可能改变无障碍树或通知格式，导致某条通道暂时失效。可先在「诊断与调试」中导出摘要，必要时在本机查看 QQ 窗口 UI 树
- 全屏独占模式的游戏可能盖住置顶窗，想一直看到就用无边框窗口化

## 反馈

遇到问题，可以在「设置 → 诊断与调试」中点击**导出摘要**。检查生成的 `diagnostics-*.txt` 后，将它和复现步骤一起提交到 GitHub Issues。

## License

[MIT](LICENSE)
