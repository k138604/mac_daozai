# 岛仔 macOS 版 · 首版不支持功能清单

> 配套：[项目总览](README.md) · [技术方案](TECHNICAL_PLAN.md) · [功能矩阵](FEATURE_MATRIX.md)
> 基线：`main` @ `8f8652d`（v0.6.75）；macOS 实现在 `feat/macos-shell-m1` 分支；本文整理于 2026-12-09

## 使用说明

- 这里的「不支持」指**首版 macOS 不提供**，不改变 Windows 版行为。
- 原因分为四类：

| 类型 | 含义 |
| --- | --- |
| **无公开 API** | macOS 没有对应公开接口，或 Apple 明确表示没有 |
| **需私有 API** | 有社区做法但依赖私有框架/接口，系统升级即可能失效 |
| **依赖 Windows 生态** | 依赖 Windows 专有协议、注册表、命令行或独立 EXE 组件 |
| **首版范围外** | 理论可行，但为控制首版复杂度先不做 |

- 原则：**不在设置里保留点了没反应的开关**。相关设置在 macOS 构建中隐藏或置灰并说明原因。
- 每条都给出代码位置，便于改造时逐项关闭或迁移。

## 1. 系统交互与窗口

| 功能 | 原因 | 代码位置 | 用户替代 | 后续可能性 |
| --- | --- | --- | --- | --- |
| 在截图和录屏中隐藏岛仔 | **无公开 API**。Apple 开发者论坛明确答复目前没有阻止窗口被截屏的公开接口；`NSWindow.sharingType = .none` 是遗留值，ScreenCaptureKit 下不可靠 | `native.rs`（`set_capture_exclusion`）、`app.rs`（`exclude_from_capture`） | 截图前手动退出岛仔，或用截图工具按窗口排除 | 等 Apple 提供公开接口 |
| 左侧 / 右侧停靠与边缘贴入展开 | **首版范围外**。macOS 无任务栏，边缘触发需全局鼠标钩子与辅助功能权限 | `model::Dock`、`native.rs`、`input.rs` | 用顶部 / 底部停靠 | 后续可基于 `CGEventTap` 单独评估 |
| 按前台窗口自动收成贴边细线 | **首版范围外**。Windows 靠枚举窗口与 DWM；macOS 全屏空间/窗口遮挡判断不可靠 | `avoidance.rs`、`native.rs::browser_at_top` | 手动收起或调低岛体透明度 | 后续可用 AX 窗口信息评估 |
| 顶栏自动避让与「保持在菜单栏上方」双模式 | **首版范围外**。依赖 Windows 任务栏高度/自动隐藏语义 | `app.rs::avoid_top_bar`、`native.rs::keep_above_top_bar` | 固定一种顶部定位策略 | 视 M0 实测结果决定是否保留一个简化开关 |
| 全屏游戏保护 / 全屏自动隐藏 | **首版范围外**。macOS 全屏 Space 检测无稳定公开 API | `system.rs::fullscreen`、`app.rs` | 手动退出岛仔 | 可结合前台 App 切换做粗略版 |
| 大写锁定 / 输入语言 HUD | **无可靠公开 API**。macOS 输入法与修饰键状态的公开读取不统一 | `input.rs`、`model.rs::input_language_hud` | 系统菜单栏输入法指示器 | 后续按具体机型/系统版本评估 |
| 系统音量、电源、网络变化的岛上提示（原样） | **首版范围外**。事件源不同，先保留电池和网络的基础版本 | `system.rs` | 系统自带的提示中心 | M3 逐步补回 |

## 2. 通知与消息提醒

| 功能 | 原因 | 代码位置 | 用户替代 | 后续可能性 |
| --- | --- | --- | --- | --- |
| 微信未读提醒（含多开分账号） | **无公开 API**。macOS 不允许第三方读取其它 App 的通知；Windows 版依赖任务栏闪动检测 | `wechat.rs`、`messenger/`、`main.rs::confirm_messenger_open` | 微信自身的角标 / 通知中心 | 除非微信提供官方接口，否则不做 |
| 企业微信 / 飞书 / 钉钉未读提醒 | 同上，依赖任务栏闪动 | `system.rs` 通知过滤、`messenger.rs` | 各客户端自身通知 | 同微信 |
| QQ 通知（含「只连接 QQ」模式） | 同上，且依赖 Windows 系统通知设置 | `messenger/qq.rs`、`model.rs::qq_only` | QQ 自身通知 | 同上 |
| 读取通知正文与「按需显示通知正文」 | **无公开 API** | `system.rs::Notifications`、`model.rs::notification_preview` | 不提供 | 无 |
| 点未读图标唤起对应消息窗口并切到前台 | **首版范围外**。Windows 版靠 PID/HWND 匹配；macOS 需用 bundle id / AX，且没有未读源 | `messenger/windows.rs`、`main.rs` | 手动切到对应 App | 若未来恢复提醒再做 |
| 微信缩在托盘时「一键唤起微信」 | **依赖 Windows 生态**。macOS 无任务栏托盘语义 | `model.rs::wechat_tray_open`、`wechat.rs` | Dock 点击 | 无 |
| Windows 系统 Toast 通知（岛仔自己发的那条） | **首版范围外**。改 `UNUserNotificationCenter` 即可恢复，但通知行为与权限模型不同 | `system.rs`、`updates.rs` | 岛内提醒 | M1/M2 可恢复 |

## 3. 音乐与播放器

| 功能 | 原因 | 代码位置 | 用户替代 | 后续可能性 |
| --- | --- | --- | --- | --- |
| Windows 媒体会话（SMTC）全局读取 | **依赖 Windows 生态**。macOS 没有对等的公开全局「正在播放」读取 API | `smtc.rs` | AppleScript 读取 Music.app / Spotify | 若 Apple 开放公开接口再评估 |
| 通过 MediaRemote 私有框架读取任意播放器 | **需私有 API**。系统升级即可能失效 | 社区做法（如 `nowplaying-cli`） | 不支持 | 不进入本工程 |
| 网易云音乐 / QQ 音乐 / 酷狗 / 汽水 / 波点私有适配 | **依赖 Windows 生态**。依赖会话 ID、进程名、本地日志与 SWC 协议 | `netease_playback.rs`、`netease_timeline.rs`、`kugou_control.rs`、`kugou_metadata.rs`、`bodian.rs`、`kuwo.rs`、`music_compat.rs` | 用各播放器自带的 Now Playing / 菜单栏控制 | 需各厂商提供 macOS 脚本接口 |
| 精确播放进度、拖动进度条 | **无公开 API** | `player_seek.rs`、`smtc.rs` | 在播放器里拖动 | 仅对支持 AppleScript `player position` 的播放器做有限适配 |
| 单个播放器的音量与静音（音量混合器） | **无公开 API**。macOS CoreAudio 提供的是输出设备音量 | `music_volume.rs`、`system.rs::set_volume` | 岛内改为系统输出音量；细粒度音量在系统设置里调 | 无 |
| 按歌曲 ID 精确匹配歌词 | **首版范围外**。歌曲 ID 来自上述播放器私有适配 | `lyrics.rs` | 通用标题/歌手搜索 | 若播放器提供脚本字段可补回 |
| 播放位置校准 / 歌词毫秒级提前量 | **降级**。AppleScript 时间精度低 | `lyrics.rs`、`model.rs::lyric_delay_ms` | 手动调整歌词延迟设置 | 有限优化 |

## 4. 蓝牙与无线设备

| 功能 | 原因 | 代码位置 | 用户替代 | 后续可能性 |
| --- | --- | --- | --- | --- |
| 蓝牙设备电量百分比与低电量提醒 | **无稳定公开 API**。macOS 未在公开框架中提供通用 HID 设备电量读取 | `bt/`、`bluetooth_ui.rs`、`app.rs` | 系统菜单栏/ headphones 自带提示 | 逐个机型评估 IOKit 可行性，不作为首版承诺 |
| 2.4G USB 接收器连接状态与电量 | **依赖 Windows 生态**。需 WinUSB 绑定 USB 接口和厂商 HID 协议 | `bt/usb_battery_protocols/`、`vendor/halo-battery` | 接收器厂商工具 | 无 |
| 无线设备兼容包与设备上报 | **依赖 Windows 生态**。安装的是 Windows x64 `daozai-halo.exe` | `docs/plugins/sdk-v1-design.md`（wireless 部分）、`bt/compat.rs` | 不提供 | 无 |
| 蓝牙设备常驻环与按电量排序 | **降级**。没有电量数据则排序失去意义 | `bluetooth_ui.rs`、`app.rs` | 只显示连接状态 | 电量能力恢复后再开 |

## 5. 系统信息与视觉效果

| 功能 | 原因 | 代码位置 | 用户替代 | 后续可能性 |
| --- | --- | --- | --- | --- |
| CPU 温度 / 功耗 | **无稳定公开 API**，需读 SMC 或私有接口 | `performance/windows/cpu_native.rs`、`cpu_temperature.rs` | 第三方硬件监控工具 | 不读私有接口 |
| GPU 占用 / 显存 / 温度 / 功耗 | **无稳定公开 API** | `performance/windows/`、`performance_ui.rs` | 活动监视器 / 第三方工具 | 同上 |
| 屏幕底色采样的真实毛玻璃 | **首版范围外**。Windows 按屏幕像素采样，macOS 需用系统材质近似 | `backdrop.rs`、`glass.rs` | 系统材质近似效果 | M1 视觉验收后决定 |
| GPU 材质插件 / DirectComposition | **依赖 Windows 生态**。DirectX 12 + WGSL + 屏幕底片权限 | `material/`、`composition.rs`、`layered.rs`、`native_capture.rs`、`crop_front_buffer.rs` | 普通 JS 皮肤插件 | 不移植 Windows 材质格式 |
| Direct3D 12 / Vulkan 兼容渲染兜底 | **依赖 Windows 生态**。macOS 用 glow，失败回退 wgpu Metal | `graphics.rs`、`renderer.rs`、`tests/dx12_surface_memory.rs` | 不需要 | 无 |
| Windows 文件图标提取 | **依赖 Windows 生态**（`SHGetFileInfo`） | `icons.rs`、`resources.rs` | 用 `NSWorkspace` 图标接口适配 | 属于适配项，不算完全砍掉 |

## 6. 安装、更新与本地服务

| 功能 | 原因 | 代码位置 | 用户替代 | 后续可能性 |
| --- | --- | --- | --- | --- |
| EXE / MSI 安装包与静默安装 | **依赖 Windows 生态** | `installer/`、`tests/native_installer.ps1`、`tests/update_installer.ps1` | `.app` + DMG 手动拖入 | 首版不做自动替换运行中的 `.app` |
| PowerShell / CMD 自动更新与重启 | **依赖 Windows 生态**，且会破坏 macOS 签名 | `updates.rs`、`scripts/` | 应用内提示打开发布页手动下载 | 后续可评估 Sparkle |
| 夸克网盘备用下载入口 | **首版范围外** | `updates.rs` | 发布页链接 | 视分发渠道决定 |
| 注册表自启动与「被 Windows 禁用」状态 | **依赖 Windows 生态** | `tray.rs::set_autostart_for` | LaunchAgent plist | 已适配，不算功能缺失 |
| Windows 凭据管理器 | **依赖 Windows 生态** | `mail.rs`、`calendar.rs`、`api_quota.rs`、`qweather.rs` 等 | Keychain（已适配） | 已适配 |
| Windows 事件日志诊断 | **依赖 Windows 生态** | `diagnostics.rs` | 纯日志文件打包 | 已适配 |
| Gmail「使用 Windows 手动代理」 | **依赖 Windows 生态** | `mail_proxy.rs` | 在系统/浏览器层设置代理 | 无 |
| `.cmd` 插件试用脚本 | **依赖 Windows 生态** | `spike/试用本地插件.cmd`、`spike/cargo-serial.ps1` | shell 脚本或 GUI 安装 | M4 阶段补 shell 版 |

## 7. 插件 SDK 能力

| 能力 | 原因 | 代码位置 | 用户替代 | 后续可能性 |
| --- | --- | --- | --- | --- |
| `appearance.material` GPU 材质包 | Windows DirectComposition 专有 | `spike/examples/liquid-glass/`、`material/` | 普通 JS 皮肤 | 不移植 |
| `device.use` 摄像头/麦克风占用列表 | 无公开的全局占用来源 | `spike/capabilities.rs`、宿主设备占用实现 | 不提供 | 无 |
| `input.state` 大写锁定/输入法状态 | 同系统 HUD | 同上 | 不提供 | 无 |
| `selection.read` 全局划词 | 需辅助功能权限 + 跨 App UI 自动化，首版不申请高权限 | 同上 | 复制后从剪贴板历史找回 | 后续单独立项 |
| `codex.tasks` Windows 桌面共享会话 | Windows 会话语义不适用 | `spike/codex_tasks.rs`、`docs/plugins/codex-tasks.md` | 只保留 Hook 连接模式 | 视 Codex macOS 支持情况 |
| `wireless.receivers` 兼容包 | 依赖 WinUSB 采集组件 | `docs/plugins/sdk-v1-design.md` | 不提供 | 无 |
| `apps.launch` 启动 EXE / `.lnk` | 平台格式不同，改为 `.app` / bundle id | `spike/plugin_apps.rs` | 启动 macOS 应用 | 已适配 |
| 插件本机回环动作提交（Windows 文案与路径） | **首版范围外**，能力本身可用但授权文案需重写 | `docs/plugins/sdk-v1-design.md` | 用 HTTPS 授权方式 | M3 适配 |

## 8. 验收时如何核对

1. 用 `cargo check --target aarch64-apple-darwin` 确认上述模块都以 `cfg` 正确关闭，没有残留 Windows 符号。
2. 在设置页逐页走查：清单中列出的开关**不出现**，或出现时明确标注「macOS 不支持」。
3. 对「降级」项核对界面文案与真实行为一致，例如音量条写「系统音量」而不是「播放器音量」。
4. 用 [README 验收口径](README.md#6-验收口径) 的最后一条确认：不需要辅助功能权限即可完成首版全部功能。
