# 岛仔 macOS 版 · 项目总览

> 状态：**已完成并发布**（v0.6.76，见 [Releases](https://github.com/k138604/mac_daozai/releases)）。M0–M4 已交付；采用 ad-hoc 签名，未做公证。
> 基线：`main` @ `8f8652d`（v0.6.75）；macOS 适配成果已合入 `main`。
> 整理日期：2026-12-08（2026-12-09 更新状态）
> 目标机器：Apple Silicon M 系列，`aarch64-apple-darwin`
>
> 本文档记录当年的移植方案与取舍；当前功能状态以 [功能矩阵](FEATURE_MATRIX.md) 和仓库 README 为准。

## 1. 这份文档解决什么

岛仔目前是纯 Windows 桌面工具：窗口外壳、托盘、媒体会话、通知监听、系统信息、蓝牙电量、更新安装都直接调用了 Windows API。界面与业务逻辑（egui 绘制、动效、日历/邮件/额度/天气等）本身大部分是跨平台的。

本次改造的目标是**在 M4 Mac 上交付一个能日常使用的岛仔**，而不是把 Windows 版 1:1 搬过去。原则是：

1. **能无损保留的先保留**：纯逻辑、网络请求、egui 界面、数据存储继续共用同一份代码。
2. **平台能力做适配层**：Windows 与 macOS 的差异收敛到 `platform` 模块，不让 `windows::` 调用散落在共享业务代码里。
3. **做不到的直接砍掉**：没有公开 API、需要私有 API、或体验明显不对的功能，首版明确不支持并写进清单，不放假开关、不做假数据。
4. **兼容优先于炫技**：Windows 的 DirectComposition、分层窗口、DX12 兜底等特效在 macOS 上不追求等价复刻。

## 2. 项目现状速览

| 项目 | 现状 |
| --- | --- |
| 语言 / 版本 | Rust 2021，crate 版本 0.6.75 |
| UI 框架 | eframe / egui 0.31（本地 vendor 补丁：WGL 上下文复用、岛体缩放、字体纹理、焦点） |
| 渲染 | 默认 OpenGL（glow），失败回退 wgpu + DX12 / Vulkan（Windows 专用） |
| 模块规模 | `src` 下约 160 个 Rust 文件；`app.rs` 约 29 万字节，`ui_tests.rs` 约 85 万字节 |
| 内置功能页 | 音乐、专注、饮水、置物架、待办、邮箱、AI 额度、日程、天气、系统性能、无线设备（11 页） |
| 插件 | QuickJS（`sdk-js`）、WASM（`sdk-wasm`）、GPU 材质（`sdk-material`，Windows 专用） |
| 凭据 | `keyring` 仅启用 `windows-native`，全部写 Windows 凭据管理器 |
| 数据目录 | 跟随 Windows 用户目录（无 macOS Application Support 路径） |
| 安装与更新 | Inno Setup 风格安装包 + PowerShell 自更新脚本 + 注册表自启动 |
| 平台目标 | 仅 x86_64 Windows；`.cargo/config.toml` 配置 MSVC 静态 CRT |

### Windows 依赖集中在哪里

按 `cfg(windows)` / `windows::` 出现次数排布（统计值，用于估工作量，不代表代码量）：

| 模块 | 次数 | 性质 |
| --- | ---: | --- |
| `main.rs` | 165 | 外壳装配、单实例、托盘、系统服务接线 |
| `smtc.rs` | 123 | Windows 媒体会话及播放器私有适配 |
| `system.rs` | 72 | 通知监听、音量、锁屏、全屏、文件对话框、拖出文件 |
| `wechat.rs` | 53 | 任务栏闪动检测、微信多开 |
| `native.rs` | 44 | 无边框窗口、命中穿透、DWM、截图排除 |
| `messenger/windows.rs` | 30 | 任务栏窗口枚举与唤起 |
| `app.rs` | 30 | 主界面中的平台分支 |
| `icons.rs` / `updates.rs` | 20 / 19 | 文件图标提取、安装更新 |
| `composition.rs` / `layered.rs` / `backdrop.rs` / `material/` | 19 / 18 / 19 / 19 | GPU 材质、分层窗口、毛玻璃取色 |
| `input.rs` / `clipboard.rs` / `tray.rs` / `bt.rs` / `performance.rs` | 17 / 16 / 11 / 12 / 13 | 键鼠钩子、剪贴板监听、托盘、蓝牙、性能采样 |

`lib.rs` 已用 `cfg(windows)` 隔离的模块：`backdrop`、`composition`、`layered`、`system`、`native`、`window_bounds`、`crop_front_buffer`、`wechat`、`tray`、`plugin_notice*`。这些是移植的第一批边界。

## 3. 目标平台与范围

### 明确支持

- **芯片**：Apple Silicon M4（目标三元组 `aarch64-apple-darwin`）。M1/M2/M3 同架构理论上可用，但不在首版验收范围。
- **系统**：macOS 14 Sonoma 及以上（刘海安全区 API 自 macOS 12 起可用，取 14 作为最低版本留出余量）。
- **发行形态**：`.app` 程序包 + `.dmg`，Developer ID 签名 + 公证；开发阶段允许 ad-hoc 签名本地运行。
- **语言**：与 Windows 版一致，中英双语走现有 `tr!` 宏。

### 明确不做

- Intel Mac（`x86_64-apple-darwin`）、iPad / iOS、Mac Catalyst。
- 与 Windows 版共享配置或凭据迁移（目录结构不同，首版各管各的）。
- 把 Windows 独有的私有/底层能力用私有 API 强行搬到 macOS。

## 4. 文档导航

| 文档 | 内容 |
| --- | --- |
| [改造交接记录](HANDOFF.md) | **接手必读**：全部改动脉络、难点根因、有意取舍、验证命令与后续 AI 开发指引 |
| [技术方案](TECHNICAL_PLAN.md) | 架构分层、平台抽象、依赖与窗口/媒体/托盘/构建方案、阶段计划、风险 |
| [功能矩阵](FEATURE_MATRIX.md) | 11 个内置页 + 系统能力 + 插件能力逐项取舍（保留 / 适配 / 降级 / 不支持） |
| [不支持功能清单](UNSUPPORTED.md) | 首版明确不做的完整清单，含原因、代码位置、用户替代与后续可能性 |
| [M0 原型说明](../../tools/macos-shell-proto/README.md) | 窗口层级 / 刘海定位原型的编译、交互与自动探针复现方式 |

## 5. 阶段划分（按验收门槛，不按时间）

| 阶段 | 产出 | 退出条件 |
| --- | --- | --- |
| M0 骨架 ✅ 已完成 | `tools/macos-shell-proto`：透明无边框置顶窗口、时钟、层级 / 穿透 / 对齐切换、自动探针 | 目标机编译通过；探针断言全通过；窗口实机位于顶部中央。刘海实体机型仍需复核 |
| M1 外壳 ✅ 已完成 | `src/macos_shell.rs` 接入顶部/底部停靠、悬停展开、菜单栏图标、单实例、LaunchAgent；原型 `tools/macos-shell-proto` 保留作回归探针 | 目标机实机验证：层级 24、顶部/底部定位、悬停展开、中文渲染、单实例唤起请求均通过；左右停靠与带刘海机型仍待复核 |
| M2 内容页 ✅ 已完成 | `src/platform_credentials.rs` 接入钥匙串，六处凭据统一；邮件 IMAP 收信与邮件整理在 macOS 启用，系统代理读取按平台适配；提示文案平台自适应 | `cargo check --target aarch64-apple-darwin --all-targets` 无错误；邮件 136 项、日历 126 项定向测试通过；左右侧停靠与带刘海机型待复核 |
| M3 受限能力 ✅ 已完成 | `macos_media.rs`（AppleScript 读 Music/Spotify）、`performance/macos.rs`（sysinfo 公开 API）、`macos_dialog.rs`（原生文件选择器） | 音乐 4 项、性能 3 项、对话框 3 项适配测试通过；温度/功耗/GPU 明细显示 `—`，无假入口。Windows 模块与依赖已清理，孤儿文件已删除 |
| M4 交付 | 签名、公证、DMG、崩溃与诊断、发布说明 | 在 M4 干净机器上从 DMG 安装后可直接使用；需 Developer ID 证书 |

每个阶段结束后只把可验收的提交合入 `test/acceptance`，与 Windows 版共用同一套分支流程；macOS 专属改动不得直接进入 `main`。

## 6. 验收口径

- **编译**：`cargo check --target aarch64-apple-darwin` 与 `cargo test --target aarch64-apple-darwin` 均无新增警告阻塞。
- **启动**：M4 Mac 冷启动 5 秒内显示岛体，菜单栏图标可退出应用。
- **外观**：刘海机型上岛体不压住摄像头区域；外接普通显示器上退化为顶部居中胶囊。
- **交互**：鼠标靠近展开、移开收起、滚轮翻页、点击复制链接；菜单栏与 Dock 不被意外遮挡。
- **隐私**：不申请辅助功能权限即可完成 M0–M2 全部功能；需要权限的能力（如全局划词）首版不提供。
- **稳定性**：连续运行 8 小时无内存持续增长；锁屏/休眠唤醒后岛体位置正确。

## 7. 约定

- 本文中的「不支持」一律指**首版 macOS 不支持**，不代表永久放弃，也不代表 Windows 版行为改变。
- 涉及 Apple 官方 API 能力的判断以 [Apple Developer 文档](https://developer.apple.com/cn/documentation/) 为准；私有 API（如 MediaRemote）不进入首版方案。
- Windows 版行为继续以根 [README](../../README.md) 与 [使用指南](../USAGE.md) 为准；本文只描述 macOS 差异。
