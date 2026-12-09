# 岛仔 macOS 适配 · 改造交接记录

> 面向后续接手的人与 AI：本文记录本次移植**做了什么、为什么这样做、遇到什么坑、哪些取舍有意保留**。
> 配套：[项目总览](README.md) · [技术方案](TECHNICAL_PLAN.md) · [功能矩阵](FEATURE_MATRIX.md) · [不支持清单](UNSUPPORTED.md)
> 成果版本：v0.6.76（首个 macOS 正式包）；代码在 `main`，上游基线为 `8f8652d`（v0.6.75，Windows 版）。
> 记录时间：2026-12-08 ~ 2026-12-09。

---

## 1. 一句话概览

把纯 Windows 的 Rust + eframe/egui 桌面挂件「岛仔」，借助 AI 适配到 **macOS Apple Silicon（aarch64-apple-darwin）**：保留共享 UI 与业务逻辑，替换系统外壳（窗口、光标、托盘、凭据、媒体、系统信息、文件对话框），砍掉无法移植或代价过高的功能，最终以 dmg 分发。全程在 macOS 本机实机验收，Windows 侧只保留不参与编译的死分支，未做交叉验证。

---

## 2. 改动脉络（按阶段）

| 阶段 | 提交 | 主要内容 |
| --- | --- | --- |
| 文档规划 | `f2907c4` | 移植范围、技术方案、功能矩阵、不支持清单 |
| M0 外壳原型 | `293aa1b` | 独立原型验证窗口层级/透明/圆角/刘海避让/渲染 |
| M1 能力验证 | `1245c6f`、`851ae11`、`55fd257` | 中文字体、菜单栏图标、单实例、LaunchAgent、渲染兜底、停靠交互，并接入主工程 |
| M2 凭据与服务 | `978e7ec`、`1433e09` | 系统钥匙串、邮件 IMAP 服务启用、系统代理读取、字体回归修复 |
| M3 适配与清理 | `4ec87e2`、`1a84f98`、`a7ee722` | 音乐/系统信息/文件对话框 macOS 实现；删除 Windows 代码与孤儿文件（保留死分支） |
| 交互修复 | `a30eeba` | 悬停/拖动/尺寸/多桌面、横扫翻页、剪贴板监听 |
| 打包 | `c1a33c4` | `scripts/package-macos.sh`，dmg 生成 + Applications 安装入口 |
| 系统媒体 | `709c580`、`cb79071`、`e2d0049`、`9208f0a`、`0f2027a`、`1feddb4` | 系统「正在播放」桥接、优先级、进度、控制、封面、性能页裁剪、打包自动重编译 |
| 体验修复 | `e4927de`、`b45cd59` | 中途打开进度补偿；全屏置顶、隐藏 Dock、WorkBuddy 登录 |
| 发布与文档 | `06e8708`、`9ae156b`、`9106ef4`、`3a8a80b` | 上传 GitHub、README/截图/使用与贡献文档 macOS 化 |

当前仓库：https://github.com/k138604/mac_daozai ，Release：https://github.com/k138604/mac_daozai/releases/tag/v0.6.76

---

## 3. 关键技术改动与难点

### 3.1 窗口外壳（`src/macos_shell.rs`）

- 用 AppKit（`objc2-app-kit`）自建外壳：窗口层级、刘海安全区避让、顶部/底部停靠、展开/收起、点击穿透（`ignoresMouseEvents`）、菜单栏图标（`tray-icon` 的 `NSStatusItem`）、单实例文件锁、LaunchAgent 自启、全局光标位置。
- **坐标系坑（最易复发）**：`NSEvent::mouseLocation()` 是 **AppKit 左下原点**（屏幕顶部 y≈屏高），而 egui 命中区和窗口定位是**左上原点**（顶部 y≈0）。`desktop_cursor()` 必须按屏高翻转：`y = frame.origin.y + frame.size.height - point.y`。曾误判为不翻转，导致「鼠标移到岛上没反应、移到底部才触发」，务必保留翻转。
- 注意 `CGWarpMouseCursorPosition`（合成鼠标/截图脚本用）是**左上原点**，与 NSEvent 相反——混用会再次踩坑。
- macOS 逻辑点 ≠ 物理像素，不要再除以 `pixels_per_point`（Windows 的老逻辑在 macOS 上会让 cursor 变成负数、永不命中）。
- **层级**：`with_always_on_top()` 实际只设到 layer=3（floating），压不住菜单栏；必须显式 `setLevel(24/25)`，全屏置顶时用更高层级。
- **全屏置顶（实测结论：当前架构不支持）**：macOS 15+ 仅靠旧的 `FullScreenAuxiliary`，窗口会在其他 App 的全屏 Space 被系统隐藏；补上 `CanJoinAllApplications`（与 `Auxiliary`/`Primary` **互斥，只能选一个**）后，当前组合是 `CanJoinAllSpaces | Stationary | IgnoresCycle | FullScreenAuxiliary | CanJoinAllApplications`。打开「全屏时显示岛仔」时窗口层级确实抬到 1001，但窗口在 Chrome 全屏 Space 里 `onscreen=false`，截图也看不到。关闭「隐藏 Dock 图标」、让浏览器重新进入全屏均无效。Apple 官方答复：覆盖其他 App 的全屏 Space 需要 accessory 激活策略 + `NSPanel` 的 `.nonactivatingPanel` 风格 + 足够高的层级；当前 winit 创建的是普通 `NSWindow`。曾尝试给现有窗口补面板风格和持续前置，实测无效，已全部回退。后续要支持需把主岛窗口改成 `NSPanel`，属于较大改造。
- **隐藏 Dock**：`NSApplication::setActivationPolicy(.accessory)` 运行时切换；切换前先读 `activationPolicy()`，避免对相同策略重复调用返回 false 刷警告；切换后 `makeKeyAndOrderFront` + `activate` 保证窗口在前。

### 3.2 中文字体

- egui 默认字体无中文字形。加载 `/System/Library/Fonts/Supplemental/Arial Unicode.ttf`（约 22 MB 真 TTF）作为 Proportional/Monospace 后备。
- 必须在 `theme::build_fonts()` 里注册；早期在 eframe 回调里注册会被 `App::new` 的 `load_fonts()` 覆盖，设置页仍是方框。
- 字体选择影响布局断言：Arial Unicode 的省略号墨迹下伸与雅黑不同，macOS 下居中断言改用 galley 排版起点 `t.pos.y`；Hiragino Sans GB 会引入中文/数字混排 3pt 偏移，已弃用。

### 3.3 凭据与数据目录（`src/platform_credentials.rs`）

- 生产走 `keyring`（macOS `apple-native` = 钥匙串，Windows = 凭据管理器），`cfg(test)` 走进程内共享 HashMap。
- 不要用 keyring 官方 mock：它没有跨 `Entry` 持久性，`save → load` 会失败。
- `Cargo.toml` 中 keyring 的 apple-native / windows-native feature 必须分平台 target 段写，Cargo 按 target 分别解析，不会合并。
- 数据目录：`~/Library/Application Support/Daozai`（`model::config_dir()`）；支持 `DAOZAI_DATA_DIR` 覆盖。早期回退会在工作目录生成 `Daozai/`，已修。
- WorkBuddy 登录会话从 `gemini::protect`（macOS 是 stub 返回 Err）改为 `platform_credentials`，并兼容旧 DPAPI 文件读取。

### 3.4 系统媒体（`tools/macos-nowplaying/lib.swift` + `src/nowplaying_bridge.rs` + `src/macos_media.rs`）

这是最复杂、坑最多的一块，后续改动务必先读这三处现有实现。

- **MediaRemote 访问限制**：macOS 15.4+ 普通第三方进程读 MediaRemote 只拿到空字典。可行方案是用**系统签名的 `/usr/bin/perl` + DynaLoader 加载 Swift dylib**（自编译独立二进制读不到）。桥接定位顺序：环境变量 → app `Contents/Resources` → target 目录；带 400ms 缓存避免每帧起进程。
- **能力**：读取标题/歌手/专辑/封面/时长/播放位置/状态；控制播放暂停、上一首/下一首、跳转封面来自 `ArtworkData`（NSData/JPEG，实测 12–16 KB），转 base64 传给 Rust 解码，按字节缓存复用同一 `Arc` 避免每帧重传纹理。
- **进度补偿（关键）**：MediaRemote 的 `ElapsedTime` 是**静态快照**——Electron/浏览器只在切歌/暂停/恢复时更新，播放期间一直停旧值（实测长期 0.00697）。必须用 `Timestamp`（快照采样时刻）和 `rate` 还原：`position = ElapsedTime + (now - Timestamp) * rate`，仅在 `rate>0` 且时间差在 (0, 86400) 时补偿，再按 duration 收口。暂停时 `rate=0`，直接用应用上报的准确位置。
- **命令码（MediaRemote.h）**：Toggle=2、Next=4、Prev=5、SeekToPlaybackPosition=24。早期用 5/6/7/10 是错的（实为上一首/随机/循环/后退）。Swift 控制函数必须把结果 `print` 到 stdout，Rust 才能解析 1/0。Electron 的 completion Bool 不可靠，以「命令已发出」为准。
- **来源优先级**：收集系统桥接 + AppleScript（Music/Spotify）全部候选，按「播放中音乐 > 暂停音乐 > 播放视频 > 其他」排序；音乐优先于视频。
- **已知边界**：不向系统上报的播放器（如 Folia）读不到，其本机接口（歌词 32109 / Stage API 32107）本次有意不接；切歌瞬间封面可能短暂空白。

### 3.5 蓝牙、剪贴板、横扫翻页、系统信息

- **蓝牙**（`src/bt/macos.rs`）：`system_profiler SPBluetoothDataType -json` 列已连接设备；`ioreg -r -c IOHIDDevice -l` 取 `BatteryPercent`，按 `BD_ADDR`（去分隔符）匹配、设备名兜底。ioreg 文本每行有 `|`/空格/`  ` 树形前缀，`trim()` 去不掉，要用 `trim_start_matches(|c| c.is_whitespace() || matches!(c,'|'|'`'))`。2.4G 接收器不支持。
- **剪贴板**：NSPasteboard `changeCount` 轮询；macOS 很多 App 复制带尾随 `\n\n`，`read_text()` 和 `History::from_json()` 都要 `trim()`，否则历史多空行。
- **横扫翻页**：winit 0.30 在 macOS 没有独立 swipe 事件，横扫走 `scrollWheel` 的 `scrollingDeltaX` → egui `raw_scroll_delta.x`。`page_scroll_axis()` 取横纵绝对值较大者作翻页轴；横扫时跳过纵向列表拦截。用户明确要求**不限制「一次手势只翻一页」**，勿再加手势锁。
- **系统性能**（`src/performance/macos.rs`）：`sysinfo` 采 CPU/内存/磁盘/网络；macOS 无公开的显卡、CPU 温度/功耗读数，性能页按 `SUPPORTED_MASK` 过滤，**隐藏显卡相关指标**。Gauges/Dashboard 常驻固定三环样式有意保留，避免破坏布局与测试。
- 系统代理：`scutil --proxy` 解析 HTTPSEnable/HTTPProxy/HTTPSPort，无新增依赖。

### 3.6 打包与发布（`scripts/package-macos.sh`）

- 流程：生成 iconset/icns → 组装 `.app`（CFBundleName=`mac_daozai`、显示名「岛仔」）→ ad-hoc 签名 → hdiutil 生成 dmg，并 `ln -s /Applications` 提供拖装入口；桥接 dylib 放 `Contents/Resources/`（不是 MacOS 目录）。
- **血泪教训**：脚本早期只重编译 dylib、不重编译 Rust 主程序，导致封面等改动从未进 dmg。现已改为打包前自动 `cargo build --release --bin daozai --target aarch64-apple-darwin`。**改了 Rust 代码后打包，务必确认主程序被重新编译。**
- 验证 dmg：先清理 `/Volumes` 残留卷避免误判；`codesign --verify --deep --strict`；直接执行 dmg 内 dylib 看 JSON 输出（不要靠 `strings`，Swift 字符串会被优化且本机 `strings` 有 flush 报错）。
- 签名：ad-hoc，未公证；首次打开需用户在「系统设置 → 隐私与安全性」允许。无 Developer ID 证书。

---

## 4. 有意保留的取舍（不要当 bug 反复修）

| 取舍 | 原因 |
| --- | --- |
| `cfg(windows)` 死分支保留在 `main.rs`/`app.rs` | 用户明确要求；交错处强行脚本删除会误删 macOS 逻辑。约 220 处，macOS 不编译，不影响产物。 |
| 左右侧停靠、截图录屏隐藏、插件集市、微信/QQ 提醒 | Apple 无公开 API 或成本过高，见 [不支持清单](UNSUPPORTED.md)。设置入口已隐藏，不提供假开关。 |
| 歌词「未找到匹配歌词」 | Electron 上报假 duration=60，网易云真实时长约 280s，被时长容差过滤。用户明确要求保持现状。 |
| 不接 Folia 本机接口 | 用户选择只改优先级、不接私有协议。 |
| 应用内自动更新 | macOS 不可用（`AUTO_UPDATE_AVAILABLE = cfg!(all(windows, ...))`），用手动下载 dmg 代替。 |
| Gauges/Dashboard 固定三环 | 保持布局与测试稳定。 |
| 历史 Windows 文档/CHANGELOG 旧条目 | 作为上游历史保留，已在顶部加说明。 |

---

## 5. 给后续 AI 的操作指引

### 5.1 环境与验证命令

```bash
# 目标：Apple Silicon，Rust stable
rustup default stable-aarch64-apple-darwin

# 日常编译/测试
cargo check --target aarch64-apple-darwin --bin daozai
cargo test --target aarch64-apple-darwin --lib -- --test-threads=1

# 媒体桥接（改 Swift 后必须重编译，否则跑的是旧库）
./scripts/build-macos-nowplaying.sh

# 打包（自动重编译主程序 + 桥接库）
./scripts/package-macos.sh
```

- 测试基线约 **1299 通过 / 0 失败**（串行更稳；并行全量时 `music_volume::stuck_audio_driver...` 偶发 2 秒超时，单独跑通过，属既有脆弱性）。
- `mail_manage_ui::failed_server_operation` 曾因加载用户真实配置导致失败，测试内需显式打开 `visible_pages[MAIL_PAGE]` 隔离配置。

### 5.2 实机验收技巧

- 启动前确认没有残留实例：`lsof "$HOME/Library/Application Support/Daozai/instance.lock"`。进程秒退多为单实例锁被持有，不是崩溃。
- 菜单栏/accessory 模式进程 `ps`/`apps` 可能列不出，用 `lsof` 或 CGWindowList 查。
- 截图岛仔：`screencapture -x -l <windowid> -o`（透明背景、纯窗口），窗口 ID 用 CGWindowListCopyWindowInfo 查 owner「岛仔」、layer=1001。`screencapture -R` 用逻辑坐标（如 2560×1440），不是物理像素。
- 合成鼠标位置：`CGWarpMouseCursorPosition` 左上原点；移顶部 y≈6 展开、移底部 y≈1200 收起。

### 5.3 继续开发时的重要约束

1. **先读再改**：改媒体先读 `lib.swift` + `nowplaying_bridge.rs` + `macos_media.rs`；改窗口先读 `macos_shell.rs` 的坐标/层级注释。
2. **保留死分支**：不要批量删除 `cfg(windows)`；如确需清理，人工逐处核对。
3. **平台门控**：新增平台相关测试/指标时同步加 `#[cfg]` 或 `SUPPORTED_MASK`，否则 macOS 测试会因显卡/Windows 假设失败。
4. **打包必重编译**：任何 Rust 改动后都要确认 dmg 内主程序更新（对比时间/哈希或直接跑功能）。
5. **尊重用户偏好**：歌词保持现状、横扫不限制、Folia 不接私有接口、配置值不擅自改（如 `show_on_fullscreen` 曾为用户主动关闭）。

### 5.4 已知未决项（接手时可继续）

- Developer ID 证书与公证（当前 ad-hoc 签名）。
- 带刘海 MacBook Pro 的实机复核（本机为无刘海 M4 Mac mini + 5K 外接屏）。
- `main.rs`/`app.rs` 中的 `cfg(windows)` 死分支（用户选择保留）。
- 其他 App 原生全屏 Space 中岛仔不可见是已知限制（见 3.1 节实测结论）；要支持需把主窗口改为 `NSPanel`，本次未做。
- 播放中途/切歌瞬间的进度与封面短暂空窗。

---

## 6. 相关提交速查

完整提交链见 `git log --oneline`；关键修复的「现象 → 根因 → 修复」细节记录在 `.workbuddy/memory/2026-12-08.md` 与 `2026-12-09.md`（本地工作日志，未入库）。本文是从中提炼的对外版本。
