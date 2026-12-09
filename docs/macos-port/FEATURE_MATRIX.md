# 岛仔 macOS 版 · 功能矩阵与取舍

> 配套：[项目总览](README.md) · [技术方案](TECHNICAL_PLAN.md) · [不支持清单](UNSUPPORTED.md)
> 基线：`main` @ `8f8652d`（v0.6.75）。macOS 适配已完成并合入 `main`，以 v0.6.76 发布；表中标记 ✅ 的项为移植过程中已补上的能力。

## 标记含义

| 标记 | 含义 |
| --- | --- |
| **保留** | 共享代码基本不动，或只需换平台实现，功能等价 |
| **适配** | 功能保留但实现路径不同，交互或数据精度有可见差异 |
| **降级** | 只保留核心体验，部分子功能砍掉 |
| **不支持** | 首版关闭，设置中不提供假开关；详见[不支持清单](UNSUPPORTED.md) |

## 1. 外观、窗口与交互

| 功能 | Windows 现状 | macOS 首版 | 处理说明 | 主要模块 |
| --- | --- | --- | --- | --- |
| 刘海 / 胶囊两种形态 | 刘海形与胶囊形 | **适配** | 刘海形态按 `NSScreen.safeAreaInsets` 避让摄像头；无刘海屏退化为胶囊 | `bar_layout.rs`, `display_layout.rs` |
| 五款皮肤 | 经典黑、奶油、毛玻璃浅/深、悬浮云 | **保留** | 纯 egui 绘制；毛玻璃在 macOS 需重新取色验收 | `theme.rs`, `glass.rs`, `skin_paint.rs` |
| 四边停靠 | 上/下/左/右 | **降级 ✅ 顶部/底部已集成** | 顶部与底部已接入 `macos_shell.rs`；左右侧停靠首版关闭（需全局鼠标钩子） | `model::Dock`, `macos_shell.rs` |
| 岛体大小 80%–140%、位置拖动 | 支持 | **适配 ✅ 已修复** | macOS 已接入主窗口缩放与沿边位置偏移；`NSEvent` 坐标按实测左上角口径换算，悬停/拖动命中恢复 | `macos_shell.rs`, `main.rs` |
| 鼠标靠近展开、移开收起 | 支持 | **适配** | AppKit 命中区域与 `ignoresMouseEvents` 重做 | `native.rs`, `input.rs` |
| 滚轮翻页、页面箭头 | 支持 | **保留** | 纯 egui 交互 | `app.rs`, `pages.rs` |
| 多屏与自动避让 | 跟随主屏 / 指定屏，窗口遮挡时收成细线 | **降级** | 指定屏保留；基于前台窗口的自动避让首版关闭 | `avoidance.rs`, `display_layout.rs` |
| OLED 像素偏移 | 默认关闭，沿边缓慢移动 | **降级** | 代码可保留，但 M4 内置屏非 OLED，默认不展示该设置 | `oled_shift.rs` |
| 极简模式、12/24 小时制、功能页排序 | 支持 | **保留** | 设置结构与 UI 通用 | `model.rs`, `app.rs` |
| 宠物眨眼/打盹/喝水/唱歌 | 支持 | **保留** | 纯动画 | `pet.rs`, `pet_expressions.rs`, `anim.rs` |
| 「截图和录屏中隐藏岛仔」 | Windows 10 2004+ 支持 | **不支持** | Apple 明确无公开 API；`NSWindow.sharingType` 在 ScreenCaptureKit 下不可靠 | `native.rs`, `app.rs` |
| 毛玻璃系统模糊取色 | 采样屏幕底色 | **降级** | 改用系统材质/近似模糊，不追求像素等价 | `backdrop.rs`, `glass.rs` |
| GPU 材质插件（液态玻璃） | DirectComposition + WGSL | **不支持** | Windows 专有图形栈 | `material/`, `composition.rs`, `layered.rs` |
| 兼容渲染（DX12 / Vulkan 兜底） | OpenGL 失败时自动切换 | **不支持** | macOS 用 glow，失败再试 wgpu Metal；无 DX12/Vulkan 逻辑 | `graphics.rs`, `renderer.rs` |

## 2. 内置功能页（11 页）

### 音乐与歌词

| 功能 | macOS 首版 | 处理说明 | 主要模块 |
| --- | --- | --- | --- |
| 正在播放：标题、歌手、专辑、封面 | **适配 ✅ 已接入** | 经 Swift 桥接读 MediaRemote，覆盖 Music、Spotify、网易云音乐及上报信息的浏览器标签页；封面随曲目显示 | `macos_media.rs`, `nowplaying_bridge.rs` |
| 播放/暂停/上一首/下一首 | **适配 ✅ 已接入** | MediaRemote 媒体命令下发 | `tools/macos-nowplaying/lib.swift` |
| 音量调节 | **降级** | 改为系统输出音量，不再控制单个播放器 | `music_volume.rs`, `system.rs` |
| 进度显示与跳转 | **适配 ✅ 已接入** | 用系统播放时间戳补偿静态快照，还原实时进度；支持跳转到指定秒数 | `macos_media.rs`, `smtc.rs` |
| 网易云 / QQ 音乐 / 酷狗 / 汽水 / 波点私有适配 | **不支持** | 依赖 Windows 会话、进程和日志 | `netease_*`, `kugou_*`, `bodian.rs`, `kuwo.rs` |
| 展开歌词与收起单行歌词 | **保留** | 歌词搜索、滚动和样式是纯逻辑 | `lyrics.rs`, `lyrics_style.rs` |
| 按歌曲 ID 精确匹配歌词 | **降级** | 保留通用搜索，歌曲 ID 来源在各播放器私有适配中 | `lyrics.rs` |
| 播放位置校准 / 歌词提前量 | **降级** | AppleScript 时间精度较低，时间轴误差更大 | `lyrics.rs`, `model.rs` |

### 专注、饮水与待办

| 功能 | macOS 首版 | 处理说明 | 主要模块 |
| --- | --- | --- | --- |
| 番茄专注与休息计时 | **保留** | 纯逻辑 | `app.rs`, `extras.rs` |
| 饮水目标/间隔/时段与撤销 | **保留** | 纯逻辑 | `app.rs`, `extras.rs` |
| 久坐提醒与午休免打扰 | **保留** | 纯逻辑 | `app.rs`, `extras.rs` |
| 待办、每周重复、下一次恢复 | **保留** | 纯逻辑 | `extras.rs` |
| 岛上提醒 + 系统通知 | **适配** | 岛内提醒保留；系统通知改 `UNUserNotificationCenter`，关机/睡眠期间仍不补发 | `notification_*` |

### 置物架与剪贴板

| 功能 | macOS 首版 | 处理说明 | 主要模块 |
| --- | --- | --- | --- |
| 拖入文件、打开、定位、拖出 | **适配** | 拖入走 winit；拖出改 NSPasteboard 拖放 | `app.rs`, `system.rs` |
| 最近 30 条文字、固定、置顶 | **保留** | 历史逻辑不变 | `clipboard.rs` |
| 剪贴板变化监听 | **适配** | `AddClipboardFormatListener` → `NSPasteboard.changeCount` 轮询 | `clipboard.rs` |
| 敏感内容自动跳过 | **降级** | Windows 特有标记读不到，改用本地启发式 | `clipboard.rs` |

### 邮箱

| 功能 | macOS 首版 | 处理说明 | 主要模块 |
| --- | --- | --- | --- |
| 多邮箱 IMAP 收信、正文、已读/回收站 | **保留** | 协议层通用 | `mail.rs`, `mail_fetch.rs`, `mail_manage.rs` |
| QQ / 163 / 126 / 腾讯企业邮 / iCloud / Gmail / 自定义 IMAP | **保留** | 账号配置保留 | `mail.rs` |
| 验证码识别、高亮、自动隐藏 | **保留** | 纯逻辑 | `otp.rs`, `mail.rs` |
| 验证码避让时横幅弹出 | **降级** | 依赖窗口避让逻辑，避让首版关闭 | `app.rs` |
| 凭据存储 | **适配 ✅ 已实现** | 统一走 `platform_credentials`，Windows 凭据管理器 → macOS 钥匙串 | `platform_credentials.rs`, `mail.rs` |
| Gmail「使用 Windows 手动代理」 | **不支持** | Windows 系统代理专有 | `mail_proxy.rs` |

### AI 额度

| 功能 | macOS 首版 | 处理说明 | 主要模块 |
| --- | --- | --- | --- |
| API Key / Cookie / 浏览器授权类服务 | **保留** | 网络请求与凭据抽象通用 | `api_quota.rs`, `deepseek_quota.rs`, `grok_quota.rs` 等 |
| 额度账号命名、配色、常驻显示 | **保留** | 纯 UI | `quota.rs`, `quota_ui.rs` |
| Claude 桌面版本地缓存读取 | **适配** | 按 macOS 客户端缓存路径重做，或让用户手动接状态栏 | `claude_usage_cache.rs` |
| Kiro 本地登录缓存 | **适配** | 按 macOS 缓存路径重做；无缓存则显示未连接 | `kiro_quota.rs` |
| Gemini Chrome 144+ 原生授权连接 | **适配** | Chrome 在 macOS 的调试端口与授权流程需单独验收 | `gemini_quota.rs` |
| 中转站 / CC Switch 提取脚本 | **保留** | 纯 HTTP + 脚本 | `relay_quota.rs`, `relay_script.rs` |

### 日程

| 功能 | macOS 首版 | 处理说明 | 主要模块 |
| --- | --- | --- | --- |
| 本机日程、月历、时间线、重复与全天 | **保留** | 纯逻辑 | `calendar.rs`, `calendar_ui.rs` |
| 农历与节气 | **保留** | 纯逻辑 | `lunar_calendar.rs` |
| 飞书 / 钉钉 / 企业微信 / iCloud / CalDAV / Exchange ActiveSync | **适配** | CalDAV 与 .ics 优先；各厂商专有发现逻辑需逐个验收 | `calendar.rs` |
| 邮件邀请合并 | **保留** | 依赖邮箱模块，已保留 | `mail.rs` |
| 凭据存储 | **适配 ✅ 已实现** | `platform_credentials` → macOS 钥匙串 | `calendar.rs` |

### 天气

| 功能 | macOS 首版 | 处理说明 | 主要模块 |
| --- | --- | --- | --- |
| Open-Meteo 实况与七日预报、缓存 | **保留** | 纯网络 + 本地缓存 | `weather.rs`, `weather_ui.rs` |
| 自动定位、城市搜索、多城市 | **保留** | 网络定位逻辑通用 | `weather.rs` |
| 和风天气自备 Key | **适配 ✅ 已实现** | Key 存 `platform_credentials` → 钥匙串；配置文案按平台自适应 | `qweather.rs`, `locale.rs` |
| 常驻天气图标与温度 | **保留** | 纯 UI | `bar_layout.rs` |

### 系统性能

| 功能 | macOS 首版 | 处理说明 | 主要模块 |
| --- | --- | --- | --- |
| CPU / 内存 / 网络 / 磁盘 | **适配** | 公开系统接口实现 | `performance.rs`, `performance/windows/` → `performance/macos/` |
| 常驻指标与实时网速 | **适配** | 同上 | `performance_ui.rs` |
| 电池百分比 | **适配** | IOKit 电源信息 | `system.rs` |
| GPU 占用、显存、温度、功耗 | **不支持** | 无稳定公开 API | `performance/windows/` |
| CPU 温度 / 功耗 | **不支持** | 同上 | `performance/windows/cpu_*` |

### 无线设备

| 功能 | macOS 首版 | 处理说明 | 主要模块 |
| --- | --- | --- | --- |
| 蓝牙设备列表与连接状态 | **降级 ✅ 已接入** | `system_profiler SPBluetoothDataType -json` 只读列出已连接设备；电量与 2.4G 仍不支持 | `bt/macos.rs` |
| 蓝牙电量与低电量提醒 | **不支持** | 无稳定公开的通用电量读取路径 | `bt/`, `bluetooth_ui.rs` |
| 2.4G USB 接收器与兼容包 | **不支持** | 依赖 WinUSB + `daozai-halo.exe` | `bt/usb_battery_protocols/`, `vendor/halo-battery` |
| 常驻设备环、自定义常驻 | **降级** | 无电量数据时只显示连接状态 | `app.rs`, `bluetooth_ui.rs` |

### 其它系统提示

| 功能 | macOS 首版 | 处理说明 | 主要模块 |
| --- | --- | --- | --- |
| 网络变化、电源插拔提示 | **适配** | 系统事件源替换 | `system.rs` |
| 屏幕锁定检测 | **适配** | `NSWorkspace` 会话通知 | `system.rs` |
| 空闲时长 | **适配** | `CGEventSource.secondsSinceLastEvent` | `system.rs` |
| 大写锁定 / 输入语言 HUD | **不支持** | 无可靠公开统一接口，首版关闭 | `input.rs` |
| 全屏隐藏 / 游戏保护 | **降级** | 前台 App 切换可用；全屏空间检测首版关闭 | `system.rs`, `avoidance.rs` |

## 3. 系统级能力

| 能力 | macOS 首版 | 处理说明 | 主要模块 |
| --- | --- | --- | --- |
| 菜单栏图标与右键菜单 | **适配 ✅ 已集成** | `NSStatusItem` + `tray-icon`，菜单含设置 / 开机启动 / 退出 | `macos_shell.rs` |
| 开机自启 | **适配 ✅ 已集成** | LaunchAgent plist 替代注册表，设置页开关可安装 / 卸载 | `macos_shell.rs`, `main.rs` |
| 单实例与唤起已有窗口 | **适配 ✅ 已集成** | 文件锁 + `activate.request` 激活请求（首个实例读取后打开对应页面） | `macos_shell.rs`, `main.rs` |
| 文件/文件夹选择对话框 | **适配** | `NSOpenPanel`（`rfd`） | `system.rs` |
| 应用内检查更新 | **降级** | 提示打开发布页手动下载 DMG，不做自动替换 | `updates.rs` |
| 诊断收集 | **适配** | 移除 Windows 事件日志/PowerShell，保留日志与配置文件打包 | `diagnostics.rs`, `diagnostics_tool.rs` |
| 中英双语 | **保留** | `tr!` 宏通用 | `locale.rs` |
| 录制器（无窗口 RGBA 帧流） | **保留** | 软件光栅化，不依赖 Win32 | `bin/daozai-record`, `record` feature |

## 4. 插件能力

| 能力 / 插件 | macOS 首版 | 处理说明 |
| --- | --- | --- |
| QuickJS 插件、状态页、画布、卡片、日历标注 | **保留** | 运行环境纯 Rust |
| WASM 插件 | **保留** | `wasmi`，与架构无关 |
| 定时刷新、私有存储、通知、浏览器打开 | **保留** | 宿主能力通用 |
| HTTPS / loopback 数据源授权 | **保留** | 凭据存 Keychain |
| `quota.read`（读取已有额度快照） | **保留** | 只读快照 |
| `apps.launch` | **适配** | `.app` / bundle id 替代 EXE / 快捷方式 |
| `file.drop` | **适配** | 保留文本拖入与另存，路径规则按 macOS 调整 |
| `appearance.skin` / `.icon` / `.pet` / `.font` / `.lyrics` | **保留** | 资源包格式不变 |
| `appearance.material`（GPU 材质） | **不支持** | 依赖 DirectComposition / DX12 |
| `device.use`（摄像头/麦克风占用） | **不支持** | 无公开的全局占用来源 |
| `input.state`（大写锁定/输入法/按键状态） | **不支持** | 同系统 HUD |
| `selection.read`（全局划词） | **不支持** | 需辅助功能权限 + UI 自动化，首版不做 |
| `codex.tasks` Windows 桌面共享会话 | **不支持** | Windows 会话语义不适用于 macOS |
| `wireless.receivers` 兼容包 | **不支持** | 依赖 WinUSB 采集组件 |
| 通过 `.cmd` / PowerShell 安装与试用插件 | **不支持** | 改为 shell 脚本或 GUI 安装 |

## 5. 一句话总结

- **直接能用**：待办/饮水/专注、置物架文字历史、邮箱、额度、日程、天气、歌词显示、插件脚本、所有视觉动画。
- **换个实现也能用**：窗口与刘海定位、菜单栏图标、自启动、单实例、音乐基础控制、系统性能基础指标、凭据存储、文件对话框。
- **首版没有**：其它 App 的通知与未读、任务栏相关能力、播放器私有协议、精确播放进度、截图录屏隐藏、蓝牙/2.4G 电量、GPU 温度功耗、Windows 图形特效与更新安装方式。
