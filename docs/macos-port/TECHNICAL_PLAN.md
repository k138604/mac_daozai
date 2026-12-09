# 岛仔 macOS 版 · 技术方案

> 配套：[项目总览](README.md) · [功能矩阵](FEATURE_MATRIX.md) · [不支持清单](UNSUPPORTED.md)
> 基线：`main` @ `8f8652d`（v0.6.75）

## 1. 总体思路

现状是「一份共享 UI + 一层 Windows 外壳」：

```text
src/app.rs / pages.rs / extras.rs / calendar / mail / quota / weather / lyrics ...
        ↑ 纯 egui 绘制 + 网络/本地逻辑，绝大多数可跨平台
src/main.rs（Shell）—— 把平台服务接到 App 上
        ↑ 目前 165 处 cfg(windows)，是最大的改造点
src/native.rs / system.rs / tray.rs / smtc.rs / wechat.rs / bt.rs
        ↑ 直接调 Win32 / WinRT / DWM / Windows 通知 / 注册表
```

改造后保持这个形状，只把「外壳」换成 macOS 实现：

```text
共享层（不变或小幅调整）
  app / pages / extras / calendar / mail / quota / weather / lyrics / anim / shape / theme / plugin SDK
        │
平台抽象层（新增 src/platform/）
  Window · Media · SystemInfo · Tray · Clipboard · Keyring · Autostart · Launcher · Diagnostics
        │
平台实现
  src/platform/windows/   把现有 native/system/tray/smtc 实现挪进来
  src/platform/macos/     AppKit / CoreFoundation / AppleScript / IOKit / Keychain
```

要点：

- **自顶向下切接口，不自底向上堆补丁**。先定义 App 需要的服务类型，再分别实现两个平台。
- **Windows 代码先原样搬迁到 `platform/windows/`，保证 Windows 版不被改坏**；macOS 实现独立演进。
- 共享模块里残留的 `cfg(windows)` 逐个评估：能抽象成平台能力的抽象，不能的直接标为 macOS 关闭。

## 2. 平台抽象层设计

建议新增 `src/platform/mod.rs`，按能力域拆模块。类型尽量用共享层已经有的 `model::Settings`、`model::Dock` 等，避免为 macOS 另造一套设置结构。

| 能力 | 建议接口（示意） | Windows 实现来源 | macOS 首版实现 |
| --- | --- | --- | --- |
| 窗口 | `Window::new`, `place(dock, display, scale, offset)`, `set_hit_region`, `set_mouse_passthrough`, `set_always_on_top`, `request_repaint` | `native.rs`, `window_bounds.rs`, `display_layout.rs` | winit 窗口 + AppKit 桥 |
| 显示信息 | `connected() -> Vec<Display>`, `selected(id)`, `safe_area(display)` | `display_layout.rs` | `NSScreen.screens`、`frame` / `visibleFrame` / `safeAreaInsets` |
| 媒体 | `MediaPoller::poll() -> NowPlaying`, `ControlWorker::play/seek/next` | `smtc.rs` 及播放器私有适配 | AppleScript 按 App 轮询 + 控制；详见 §5 |
| 系统信息 | `Snapshot { battery, network, lock, ... }`, `observe()` | `system.rs` | IOPMPowerSource / `sysctl` / `host_statistics` / `NSWorkspace` 前台通知 |
| 托盘 | `Tray::new`, `set_icon`, `on_event`, `single_instance`, `activate_existing` | `tray.rs` | `NSStatusItem`（`tray-icon` crate） |
| 自启动 | `autostart_status`, `set_autostart` | 注册表 `Run` 项 | `~/Library/LaunchAgents/com.daozai.island.plist` |
| 剪贴板 | `watch(on_change)`, `read_text`, `write_text`, `drag_file` | `clipboard.rs`, `system.rs` | `NSPasteboard` 变更计数轮询（见 §6） |
| 凭据 | 统一走 `keyring::Entry`，只调整 feature | `windows-native` | `apple-native` |
| 文件选择 | `pick_files`, `pick_folder` | `system.rs` | `rfd` crate（NSOpenPanel） |
| 诊断 | `startup`, `report`, `collect_diagnostics` | `diagnostics.rs`（事件日志等） | 日志文件 + `sysdiagnose` 无关的纯文件收集 |

迁移顺序建议：

1. 先迁 `native` / `tray` / `display_layout` 的**接口**，让 `main.rs` 不再直接出现 `windows::`。
2. 再迁 `system`（先只保留 macOS 能实现的字段，其余类型保留但值为 `None`）。
3. 最后迁 `smtc` 与各播放器适配，因为它牵涉最多私有协议。

`main.rs` 的 `Shell` 结构体中现有约 20 个 `#[cfg(windows)]` 字段（`native`、`tray`、`bt_rx`、`system_state`、`incoming`、`backdrop`、`renderer_watch` 等）。改造时把它们改为 `Option<platform::Xxx>` 并且**在两个平台都保留字段**，只在构造时给不同的实现；这样 `update()` 里的分支从「有无此字段」变成「服务是否可用」，逻辑更干净。

## 3. 依赖调整

### Cargo.toml

```toml
[target.'cfg(windows)'.dependencies]
# 现状基本保持：windows 0.58、windows-sys 0.61、keyring windows-native、
# clipboard-win、wgpu dx12、imap/native-tls、halo-battery 等

[target.'cfg(target_os = "macos")'.dependencies]
objc2                      # Objective-C 运行时绑定
objc2-app-kit              # NSWindow / NSScreen / NSStatusItem
objc2-foundation           # Foundation 类型
tray-icon                  # NSStatusItem 菜单
rfd                        # NSOpenPanel / NSSavePanel
keyring = { version = "3", features = ["apple-native"] }
sysinfo                    # CPU / 内存 / 进程 / 网络，先做基线
libc
```

上述依赖只列 crate 与用途，**不在此固定版本号**；实施时以 `Cargo.lock` 解析结果与 crates.io 当前稳定版为准，并把最终版本写回本文件。

注意几点：

- ~~`keyring` 只在 Windows 依赖段~~ **M2 已实现**：公共依赖声明 `keyring`，macOS 段开 `apple-native`、Windows 段开 `windows-native`。Cargo 按 target 分别解析，feature 不会跨平台合并。Windows 行为不变。
- `imap` / `imap-proto` 已 vendor 且是纯 Rust，M2 已移出 Windows-only 段，与 macOS 共用同一份实现；`ureq` 的 `native-tls` 在 macOS 走 Security.framework，Windows 走 Schannel，保留现状即可。
- `wgpu` 在 macOS 需要 `metal` 后端；`sdk-material` feature 目前强制启用 Windows DirectX/DXGI feature，**在 macOS 构建时不要启用**，GPU 材质插件首版不支持。
- `vendor/eframe`、`vendor/egui`、`vendor/egui-winit`、`vendor/wgpu-hal` 是带补丁的本地副本。补丁集中在 WGL、DirectComposition、DX12 和缩放；需要在 macOS 构建时确认这些 `cfg(windows)` 代码不被误编译，并复核 `vendor/eframe/src/lib.rs` 里「只缩放主窗口」的补丁是否影响 macOS 下的设置/邮件窗口。

### 构建目标

```bash
cargo build --release --target aarch64-apple-darwin --bin daozai
cargo test   --target aarch64-apple-darwin
```

`.cargo/config.toml` 现有 `[target.x86_64-pc-windows-msvc] rustflags = ["-C", "target-feature=+crt-static"]`，对 macOS 目标无影响，不需要删除。`build.rs` 已在非 Windows 目标提前返回，不会去找 `rc.exe`；macOS 的图标改为 `.icns` 资源由打包脚本写入 `.app/Contents/Resources`。

## 4. 窗口、刘海与停靠

### 窗口创建

共享的 `ViewportBuilder` 配置基本可沿用：

```rust
.with_decorations(false)
.with_transparent(true)
.with_active(false)
.with_resizable(false)
.with_taskbar(false)
.with_always_on_top()
.with_visible(false)
```

差异与风险：

- ~~winit 的 `AlwaysOnTop` 是否压住菜单栏需在 M4 上实测。~~ **M0 已实测并修正**：`with_always_on_top()` 在 macOS 上把 `NSWindow.level` 设为 **3**（`NSFloatingWindowLevel`，只高于普通窗口）。早前记录成 24 是因为探针在原型自己 `setLevel(24)` 之后才读数，属于测量错误。要让岛体与菜单栏同级或更高，必须显式调用 AppKit `setLevel(24/25/100)`；是否压住菜单栏、全屏 App 之上的表现仍需在带刘海机型复核。
- `with_taskbar(false)` 在 macOS 不产生 Dock 图标隐藏效果；是否出现在 Dock 由 `LSUIElement` 或运行时 `NSApp.setActivationPolicy(.accessory)` 决定。首版建议设为 accessory，仅通过菜单栏图标管理。
- 无边框窗口在 macOS 默认仍可能参与「窗口切换」和 Mission Control，需要用 `NSWindow.collectionBehavior` 调整；这属于实测项。
- `with_transparent(true)` + `clear_color` 透明可保留，但 macOS 的窗口圆角/阴影与 Windows 不同，皮肤绘制需做视觉验收。

### M0 实测记录（2026-12-08，M4 Mac mini + 外接 5K）

原型在 `tools/macos-shell-proto`，用真实的 eframe 0.31 + objc2-app-kit 在目标机编译运行；`--probe` 模式可无界面复现下列断言，源码与复现命令见[原型说明](../../tools/macos-shell-proto/README.md)。

| 验证项 | 结果 |
| --- | --- |
| 编译 | `cargo build --target aarch64-apple-darwin` 通过，无警告 |
| winit 置顶 | `with_always_on_top()` 的初始 `NSWindow.level` 实测为 **3**（floating）；显式设置 3 / 24 / 25 / 100 后读回一致 |
| 透明与形状 | `isOpaque=false`、`hasShadow=false`，渲染为顶部居中圆角胶囊；320×82 pt 在 Retina 下截图为 640×164 px |
| 鼠标穿透 | `setIgnoresMouseEvents` 开/关读回分别为 true / false |
| 定位算法 | 本机无刘海、真实 `safeAreaInsets.top=0`；注入 `M0_FAKE_SAFE_TOP=47` 后，对齐安全区的窗口 y 由 1358 变为 1311，恰好上移 47 pt |
| 上屏 | 窗口出现在主屏顶部中央，`CGWindowList` 读到 layer=24，全屏截图确认可见 |

三个新增结论：

1. **命令行二进制要显式激活一次**，窗口才会真正上屏（原型调用 `NSApp.activate()`）；打包成 `.app` 后交给 `LSUIElement` / accessory 策略，M1 再验证。
2. **egui 默认字体不含中文字形**，原型中的中文全部显示为方框。正式版必须注册中文字体（系统 PingFang 或随包 Noto Sans SC），列为 M1 阻塞项。
3. **本机是 Mac mini M4 + 5K 外接屏，没有物理刘海**，因此摄像头遮挡仍需在带刘海的 MacBook Pro 上复核；全屏 App 之上后续实测确认普通 `NSWindow` 不可见，需 `NSPanel` 改造（见 [HANDOFF.md](HANDOFF.md)）。截图链路上 `CGWindowListCreateImage` 在 macOS 15 已废弃，改用 `screencapture -l <window-id>` 或 ScreenCaptureKit。

### M1 外壳能力实测（2026-12-08，同一台 M4）

原型仍在 `tools/macos-shell-proto`，`--probe` 已扩展到 M1 能力；下列结论全部来自目标机实跑。

| 能力 | 实测结果 | 正式版决策 |
| --- | --- | --- |
| 中文字体 | 加载 `/System/Library/Fonts/Supplemental/Arial Unicode.ttf`（22 MB 真 TTF）作为 Proportional / Monospace 后备字体，截图确认中文正常显示，不再是方框 | 采用「系统字体优先 + 随包 Noto Sans SC 子集兜底」；不能在 egui 初始化后再注册，否则字形已缓存 |
| 菜单栏图标 | `tray-icon` 0.28 在 macOS 上成功创建 `NSStatusItem`，菜单含「打开设置 / 退出」，事件可从 `MenuEvent::receiver()` 每帧读取 | 正式版沿用；必须在事件循环启动后创建，并保持 `TrayIcon` 实例存活 |
| 单实例 | 数据目录下 `instance.lock` 用 `fs2::try_lock_exclusive` 抢占；第一个实例持锁时，第二个实例的探针读到 `locked=false` 并报错 | 正式版要在拿锁失败时**直接退出并唤起已有窗口**，原型目前只打印警告 |
| 数据目录 | `dirs::data_dir()` 在 macOS 解析为 `~/Library/Application Support/`，附加应用标识后路径正确 | 正式版用 `Daozai` 作为目录名，不迁移 Windows 配置 |
| 开机自启 | 生成了 482 字节的 LaunchAgent plist，含 Label、ProgramArguments、RunAtLoad、KeepAlive | 探针**只生成不安装**；落点是 `~/Library/LaunchAgents/<id>.plist`，实际启用需用户确认后调用 `launchctl bootstrap`，关闭用 `bootout` |

三个限制：

1. 本机菜单栏不在截图链路里，托盘图标只做了程序级验证（`TRAY_READY true`），视觉位置仍需在日常桌面会话里确认。
2. 原型固定 82 pt 高度时底部「退出」按钮被裁掉一点，正式版按内容自适应高度。
3. **停靠交互尚未接入主工程**：顶部/底部停靠与鼠标展开/收起目前只在原型验证，主程序里的窗口定位仍沿用旧逻辑。

### M1 集成进展（同日）

- 主工程 `cargo check --target aarch64-apple-darwin --lib --bin daozai` 已通过。修了两处 macOS 编译缺口：`Env.network` / `Env.volume` 在没有 `system` 模块时给 `None`，不显示假数据；一个依赖 Windows 登录模块的测试加了 `#[cfg(windows)]`。
- `graphics::launch_compatible` 在 macOS 改用 `wgpu::Backends::METAL`，Windows 的 DX12/Vulkan 路径保持不变；`cargo test --target aarch64-apple-darwin --bin daozai graphics::tests` 11 项通过，DX12 专属断言已限定 Windows。
- 中文字体最初在 eframe 创建回调里注册，但随后 `App::new` 调用 `theme::load_fonts()` 覆盖了字体表，设置页仍是方框；最终把 macOS 的中文字体候选并入 `theme::build_fonts()`，实机截图确认设置页与岛体的中文都正常显示。
- 修正 `model::config_dir()` 的 macOS 回退：原先 `APPDATA` 缺失时回退到当前目录，会在工作目录生成 `Daozai/`；现改为 `~/Library/Application Support/Daozai`，`DAOZAI_DATA_DIR` 环境变量仍优先。
- 集成时修正了 M0 的层级测量错误：winit 的 `with_always_on_top()` 实际给的是 **3**（floating），不是 24；要压住菜单栏仍需显式 `setLevel(24/25)`。
- 剩余：macOS 系统信息实现与带刘海机型复核。

### M1 集成实测（同日，主工程）

新增 `src/macos_shell.rs` 作为 macOS 专用适配层，`Shell` 只在 macOS 目标持有它；Windows 的 `native.rs` / `tray.rs` 路径完全不变。

| 集成项 | 实现 | 实测结果 |
| --- | --- | --- |
| 窗口层级 | 绑定原生窗口后显式 `setLevel(NSMainMenuWindowLevel)` | `CGWindowList` 读到 layer=24，确认压住菜单栏 |
| 顶部停靠 | `NSScreen.frame` + `safeAreaInsets.top`，岛体中心对齐屏幕中心 | 注入 47 pt 假安全区后窗口 Y=47；未注入时 Y=0 |
| 底部停靠 | `NSScreen.visibleFrame.origin.y + 6 pt` | 窗口 Y=1032（窗口高 402），岛体贴屏幕底部 |
| 悬停展开 | 恢复 macOS `desktop_cursor()`；按原生坐标直接相减，不再除以 `pixels_per_point` | 光标移到岛体后 `open=true`，中文面板完整展开；此前误除 ppp 导致坐标变成 (-320,-12)，永远不命中 |
| 点击穿透 | 按 `FrameOut.hit` 动态切换 `NSWindow.ignoresMouseEvents` | 透明画布空白区不吞点击，岛体命中区内可交互 |
| 菜单栏图标 | `tray-icon` 创建 `NSStatusItem`，菜单含「打开设置 / 开机启动 / 退出」 | 程序级验证通过；本机截图链路不采集菜单栏，视觉位置待日常会话确认 |
| 单实例 | `fs2` 文件锁 + `activate.request` 激活请求 | 第二个进程退出码 0，未新增进程，请求被第一实例读取并清除 |
| 开机自启 | 设置页开关写 LaunchAgent plist，并调用 `launchctl load/unload` | 单元测试覆盖 plist 转义与状态；未在本机实际安装 plist |
| 本地时间 | 非 Windows 分支改用 `chrono::Local`，不再按 UNIX 秒取模 | 截图时间 00:07 与本机时间一致，修复此前 UTC 差 8 小时的问题 |

`DAOZAI_MAC_DEBUG=1` 可逐帧输出命中区、光标、窗口原点和展开状态，`M0_FAKE_SAFE_TOP` 可在无刘海机型注入安全区高度复现避让算法。这两个环境变量只用于诊断，不影响正常启动。

### M2 凭据与内容页实测（2026-12-09，M4 Mac mini）

M2 目标是让依赖凭据的内容页（邮箱、日历、AI 额度、天气）在 macOS 上真正可用，而不是保留点了没反应的假入口。

| 项目 | 改动 | 验证结果 |
| --- | --- | --- |
| 凭据后端 | 新增 `src/platform_credentials.rs`，生产走 keyring，测试走进程内共享内存表 | 六处业务模块统一接入；`cargo check --lib --bin daozai` 通过 |
| macOS 钥匙串 | `keyring` 按 target 声明：macOS `apple-native`、Windows `windows-native` | 邮箱凭据测试在 macOS 目标通过，实际写入未报错 |
| 测试隔离 | 凭据封装在 `cfg(test)` 下用内存表，避免无头环境 `Operation not permitted` | 全量串行 `cargo test --target aarch64-apple-darwin --lib -- --test-threads=1`：1287 通过 / 0 失败（邮件服务启用后较此前 +38） |
| 提示文案 | `locale::credential_store()` 按语言和系统返回凭据库名称 | 设置页不再出现「Windows 凭据管理器」误导文案 |
| 字体断言 | 设置页对齐测试在 macOS 用 galley 排版起点比较；Windows 仍用字形视觉边界 | 修正了我此前引入的跨平台回归；基线（改动前）该用例在 macOS 通过 |
| 邮件服务 | `mail.rs` 的 `net` / `service`、`mail_fetch.rs`、`mail_proxy.rs`、`mail_manage.rs` 的条件编译从 `cfg(windows)` 改为 `cfg(any(windows, target_os="macos"))`；其余平台保留空实现 | 邮件定向测试 136 项通过，含 IDLE 收信与冷却期新邮件用例；邮箱页不再是假入口 |
| 系统代理 | `quota::system_proxy()` 在 macOS 用 `scutil --proxy` 读取 HTTP/HTTPS 代理；Gmail 代理开关文案按平台区分 | 代理路由既有测试在 macOS 目标通过，不再出现「Windows 代理」误导提示 |

`cargo test --lib` 并行模式下 `music_volume::tests::stuck_audio_driver_does_not_block_song_sampling` 偶发超时：该用例向全局工作线程提交 10 秒占位任务并只等 2 秒，测试并发时会与其他用例争抢线程。单跑与串行全量均稳定，属于既有的测试时序脆弱性，非本次改动引入。

### M3 受限能力与 Windows 代码清理（2026-12-09）

| 项目 | 改动 | 验证结果 |
| --- | --- | --- |
| 音乐 | 新增 `src/macos_media.rs`，AppleScript 读 Music.app / Spotify 的曲名、歌手、专辑、时长、位置、状态；播放/暂停/上下曲/跳转；音量条改控系统输出音量 | 4 项解析单测通过；`smtc.rs` 的 `query`/`control`/`seek` 非 Windows 分支接入 |
| 系统信息 | 新增 `src/performance/macos.rs`，`sysinfo` 采 CPU（含逐核）、内存、网络、磁盘、进程排行；温度/功耗/显存/GPU 明细保持 None | 3 项采样单测通过；UI 对 `None` 显示 `—`，与不支持清单一致 |
| 文件对话框 | 新增 `src/macos_dialog.rs`，AppleScript StandardAdditions `choose file/folder`；`main.rs` 用平台别名共用三处入口（日历导入、置物架加文件、额度 JSON） | 3 项单测通过；取消对话框按「未选文件」处理 |
| Windows 代码清理 | 条件编译从 685 处降到 362 处：删除 45 个文件中约 3540 行 Windows 专用代码；删除 28 个孤儿模块文件、`material/`、`performance/windows/`、Windows-only 的 `daozai-codex-adapter` 二进制；Cargo.toml 移除整个 `cfg(windows)` 依赖段与 `sdk-material` feature，Cargo.lock 减少 316 行 | macOS all-targets 编译通过；串行全量测试从 1297 降为 1285（删除 12 个 Windows 专用测试），0 失败 |
| 遗留死分支 | `main.rs`(184)、`app.rs`(73) 等文件仍有约 362 处 `cfg(windows)`：macOS 构建永不编译这些分支，不影响运行与产物体积，保留以避免误删交错的 macOS 逻辑 | 已与用户确认保留 |

### 刘海定位

- 用 `NSScreen.safeAreaInsets.top` 判断刘海区域；Apple 文档说明该值反映摄像头遮挡区域，macOS 12+ 可用。
- 顶部停靠：有刘海时以摄像头区域为视觉中心，窗口内容避开 `safeAreaInsets`；无刘海或外接普通屏时退化为顶部居中胶囊。
- 坐标换算：NSScreen 的 `frame` / `visibleFrame` 原点在左下角，winit 上报的窗口坐标是左上角系，必须集中在一个 `display_layout::macos` 模块里转换，禁止散落算术。
- Retina：`backingScaleFactor` 通常为 2；现有 `island_size` 百分比与 `egui_pixels_per_point` 逻辑需要重新标定，避免字体和岛体大小翻倍。
- 多屏：沿用「跟随主屏 / 指定显示器」设置项，用 `NSScreen.displayID` 或 `localizedName` 做稳定标识（与 Windows 的 display id 分开存储）。

### 四边停靠取舍

Windows 版四边停靠依赖任务栏自动隐藏、鼠标从屏幕边缘贴入展开。macOS 没有任务栏，Dock 默认在底部且可隐藏，左右侧边展开依赖 `CGEventTap` 全局鼠标钩子（需辅助功能权限）。首版建议：

- 保留：**顶部、底部**停靠（顶部为刘海形态，底部在 Dock 之上）。
- 首版关闭：**左侧、右侧**停靠；设置项显示为不可用并注明原因，而不是留一个点了没反应的开关。

## 5. 媒体与控制

Windows 版 `smtc.rs` 走 `GlobalSystemMediaTransportControlsSessionManager`，并对网易云、QQ 音乐、酷狗、汽水、波点做了进程/日志级私有适配（约 116 KB 代码）。

macOS 没有对等的公开「全局正在播放」读取 API：

- `MPNowPlayingInfoCenter` 是给**自己 App 播放的媒体**写入信息用的，不是读取其它 App 的通用接口。
- 社区工具（如 `nowplaying-cli`）使用私有 `MediaRemote` 框架，系统升级即可能失效，不进入首版。
- AppleScript / JXA 可以按具体 App 读取曲目信息：Music、Spotify 等提供脚本字典；网易云等部分播放器不提供。

首版方案：

1. 新增 `platform::macos::media::AppleScriptMedia`，按 bundle id / App 名匹配，轮询当前曲目标题、歌手、专辑、播放状态和时长，默认 1–2 秒一次，播放时才高频采样。
2. 支持范围：**Apple Music（Music.app）、Spotify**，以及任何实现了标准 AppleScript 字典的播放器。其它播放器不显示为「已连接」。
3. 控制：播放/暂停/上一首/下一首走 AppleScript `play`/`pause`/`next track`/`previous track`；**精确进度拖动与秒级进度回显首版不支持**。
4. 歌词：沿用现有歌词搜索与展示逻辑，但「按歌曲 ID 找词」「按播放器日志校准时间轴」等 Windows 适配不迁移；时间轴误差比 Windows 版大，需在 UI 上如实呈现。
5. 播放器音量：macOS 无公开的「单个 App 音量」控制 API，岛上音量条首版改为**系统输出音量**（CoreAudio），并明确标注。

## 6. 系统能力与外围服务

### 通知与消息提醒

Windows 版通过任务栏闪动检测微信/QQ/企业微信/飞书/钉钉，并读取部分系统通知正文。macOS 没有公开的系统级通知监听接口，Apple 开发者论坛也确认无法合法地拦截其它 App 的通知；辅助功能 API 只能观察指定 App 的 AX 元素，不能等价替代且需要高权限。

首版处理：**整块关闭**微信/QQ/企业微信/飞书/钉钉未读提醒与「读取通知正文」相关设置，见[不支持清单](UNSUPPORTED.md)。岛仔自己产生的提醒可以走 `UNUserNotificationCenter`，但那只是「自己发通知」，不是替代。

### 系统性能

| 指标 | 首版 | 依据 |
| --- | --- | --- |
| CPU 占用、内存、网络上下行、磁盘读写 | 适配 | `sysinfo` / `host_statistics` 等公开接口 |
| 电池百分比与充电状态 | 适配 | IOKit 电源信息 |
| CPU/GPU 温度、功耗、显存占用 | 不支持 | 无稳定公开 API，不读 SMC 私有接口 |

性能页保留，但是把不支持的指标从可选列表里移除，避免显示 `--` 造成误解。

### 蓝牙与无线设备

Windows 版依赖 WinRT Bluetooth、HID 报告解析和独立的 `daozai-halo.exe`（WinUSB 采集 2.4G 接收器电量）。首版：

- 蓝牙设备连接状态：可尝试 IOKit / CoreBluetooth 的公开能力，作为 M3 可选项。
- **电量百分比、低电量提醒、2.4G 接收器兼容包首版不支持**；无线设备页在无可用数据时隐藏或显示明确的空态。

### 剪贴板

Windows 版用 `AddClipboardFormatListener` 做事件监听，还会读取 Windows 特有的「敏感内容不记录」标记。macOS 改用 `NSPasteboard.changeCount` 轮询（200–500 ms，仅在模块开启时运行），保留文字历史、固定与去重逻辑。敏感内容过滤：Windows 特有标记无法读取，首版用本地启发式（空内容、超长文本跳过），并在设置里说明差异。

### 托盘 / 单实例 / 自启动 / 更新

| 项 | Windows | macOS |
| --- | --- | --- |
| 托盘 | Shell_NotifyIcon + 自绘菜单 | `NSStatusItem` + `tray-icon`，菜单项保持「打开设置 / 检查更新 / 退出」；`tray-icon` 在 macOS 要求主线程创建并运行事件循环，需在 `main.rs` 里对接 |
| 单实例 | 命名互斥体 + 唤起已有窗口 | 用户目录文件锁（M1 已验证）+ `NSWorkspace` 唤起已有 App（未做） |
| 自启动 | 注册表 `Run` | `~/Library/LaunchAgents/com.daozai.island.plist`，用 `launchctl bootstrap/bootout` |
| 更新 | 下载 EXE/MSI + PowerShell 静默安装 | 首版**只提示前往发布页手动下载 DMG**；不做自动替换运行中的 `.app`，避免签名/公证失效 |

### 凭据与数据目录（M2 已实现）

- 凭据统一经 `src/platform_credentials.rs` 薄封装：生产环境用 `keyring::Entry`（Windows 凭据管理器 / macOS 钥匙串），测试环境换成进程内共享内存表。这样单元测试不依赖无头机器上的钥匙串权限，同时保留 save→load→delete 语义。
- 邮箱、日历、API 额度、DeepSeek、Grok、和风天气六处凭据已全部走该封装，键名与服务名保持与 Windows 版一致，便于后续按需迁移。
- 用户可见文案改为平台自适应：`locale::credential_store()` 按当前语言和系统返回「系统钥匙串 / the system Keychain」或「Windows 凭据管理器 / Windows Credential Manager」。
- `keyring` 的 mock 后端没有跨 `Entry` 持久性，不适合验证 save→load；因此采用自己的内存表而非官方 mock。
- 数据目录改为 `~/Library/Application Support/Daozai/`；日志放 `~/Library/Logs/Daozai/`。首版不自动迁移 Windows 配置。

## 7. 插件体系

- **保留**：QuickJS 插件、WASM 插件、状态页、画布、额度来源、定时刷新、私有存储、`browser.open`、HTTPS 数据源授权。这些逻辑与平台无关。
- **适配**：`apps.launch` 改为启动 `.app` / bundle id（不再接受 EXE/快捷方式）；凭据仍由 `keyring` 管理。
- **不支持**：`appearance.material`（DirectComposition/WGSL GPU 材质）、`device.use`、`input.state`、`selection.read`、`codex.tasks`、`wireless.receivers`，以及依赖 WinUSB 的无线设备兼容包。插件清单校验时对 macOS 构建返回明确的能力不支持提示，不让用户装了以后没反应。

## 8. 打包、签名与分发

1. `cargo build --release --target aarch64-apple-darwin`。
2. 打包脚本生成 `Daozai.app/Contents/{MacOS,Resources,Info.plist}`，写入 `LSUIElement=1`、`CFBundleIdentifier`、`CFBundleVersion`，`Resources` 放 `.icns` 与资源文件。
3. 开发/验收：`codesign --force --deep --sign - Daozai.app`（ad-hoc），本机 `--no-quarantine` 运行。
4. 发布：需要 Apple Developer Program 的 **Developer ID Application** 证书；开启 Hardened Runtime，签名并加安全时间戳，打包 DMG 后提交公证（notarization）， staple 票据。Apple 文档明确要求公证使用 Developer ID 签名且启用 Hardened Runtime。
5. 首版不进 Mac App Store（沙盒会阻断大部分系统交互能力）。

风险：如果暂时没有 Developer ID，DMG 下载用户会遇到 Gatekeeper 拦截，只能手动放行；这会影响发布节奏，需要提前决策。

## 9. 测试策略

- **单元测试**：`cargo test --target aarch64-apple-darwin`。现有 `ui_tests.rs` 体量很大，其中 Windows 断言要用 `#[cfg(windows)]` 包住；macOS 侧新增平台模块的纯逻辑测试（刘海位置换算、AppleScript 输出解析、LaunchAgent plist 生成、keyring key 命名）。
- **回归录制**：`daozai-record`（`record` feature，软件光栅化输出 RGBA）不依赖真实窗口，可作为 macOS 与 Windows 的界面快照对比手段。
- **手工验收**：按 [README 的验收口径](README.md#6-验收口径) 在 M4 真机逐项打勾；重点覆盖刘海/外接屏切换、锁屏唤醒、Retina 缩放、菜单栏遮挡、长跑内存。
- **Windows 回归**：每次平台抽象层改动都要在 Windows 上 `cargo check --target x86_64-pc-windows-msvc` 并跑既有测试，防止搬迁时破坏原版。

## 10. 风险与待决问题

| 风险 / 问题 | 影响 | 建议 |
| --- | --- | --- |
| winit `AlwaysOnTop` 是否足以覆盖菜单栏与全屏 | 决定「灵动岛」观感是否成立 | M0 第一周用最小原型实测，必要时上 AppKit `NSWindow.level` |
| 刘海机型窗口能否安全落在摄像头区域 | 外观与合规 | 用 `safeAreaInsets` 避让，不绘制到摄像头遮挡区 |
| 缺少 Developer ID 证书 | 无法顺畅分发 | 提前确认账号；否则首版只提供源码/自签说明 |
| `vendor/eframe` 等本地补丁在 macOS 下的行为 | 缩放与焦点异常 | 先跑 `cargo check --target aarch64-apple-darwin`，再逐项复核补丁的 `cfg(windows)` 边界 |
| AppleScript 轮询的耗电与隐私提示 | 音乐页可用性 | 只在音乐页开启时轮询，降低频率；首次使用给出说明 |
| `ui_tests.rs` 中 Windows 假设较多 | 测试无法通过 | 用 cfg 拆分，不重写共享 UI 测试 |
| M4 上 Rosetta / x86 插件兼容 | 插件市场 | 首版只支持原生 arm64；WASM/JS 插件天然跨架构 |

## 11. 参考资料

- Apple：[NSWindow.level](https://developer.apple.com/documentation/appkit/nswindow/level)、[NSScreen.safeAreaInsets](https://developer.apple.com/documentation/appkit/nsscreen/safeareainsets)、[MPNowPlayingInfoCenter](https://developer.apple.com/documentation/mediaplayer/mpnowplayinginfocenter)
- Apple：[分发前对 macOS 软件进行公证](https://developer.apple.com/cn/documentation/security/notarizing-macos-software-before-distribution)
- Apple 开发者论坛：[当前没有公开 API 阻止窗口被截屏](https://developer.apple.com/forums/thread/792152)、[无法拦截其它 App 的系统通知](https://developer.apple.com/forums/)
- crates.io：[keyring 3.4.0 平台 feature](https://docs.rs/crate/keyring/3.4.0)、[tray-icon](https://docs.rs/crate/tray-icon/^0.11)
