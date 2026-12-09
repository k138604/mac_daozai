# 岛仔 macOS 外壳 · M0 / M1 原型

一个独立的最小工程，验证 macOS 正式版要用的外壳能力，本身不进入正式产品。

- **M0**：透明无边框窗口、置顶层级、刘海定位、鼠标穿透。
- **M1**：中文字体、菜单栏图标、单实例、数据目录、开机自启配置、顶部/底部停靠与悬停展开。

这些能力已完成验证并接入主工程的 `src/macos_shell.rs`；本工程保留为可重复执行的探针与对照实现。正式版的实现差异见 `docs/macos-port/TECHNICAL_PLAN.md` 的「M1 集成实测」。

## 编译与运行

```bash
cd tools/macos-shell-proto
cargo build --target aarch64-apple-darwin
./target/aarch64-apple-darwin/debug/macos-shell-proto
```

交互按键：`L` 切层级（floating 3 → mainMenu 24 → statusBar 25 → veryHigh 100）、`P` 切鼠标穿透、`S` 切顶部对齐方式、`D` 切顶部/底部停靠、鼠标移入展开移出收起、`Q`、窗口按钮或菜单栏「退出」关闭。

`M1_RENDERER=glow|wgpu` 可强制渲染后端；默认先 glow，失败自动退到 wgpu + Metal。

## 自动探针

```bash
M0_FAKE_SAFE_TOP=47 ./target/aarch64-apple-darwin/debug/macos-shell-proto --probe
```

`--probe` 启动后逐项读回原生状态并打印断言结果，结尾输出 `PROBE_OK` 或 `PROBE_FAIL`，然后自动退出。

- `M0_FAKE_SAFE_TOP`：注入假的安全区高度（点）。本机是无刘海的 Mac mini，靠这个变量验证定位算法；有刘海的机器不设置即可读真实值。
- 探针只**生成** LaunchAgent plist 内容并打印，不写 `~/Library/LaunchAgents`，不会改动用户的自启动配置。
- 单实例锁会在 `~/Library/Application Support/com.daozai.macos.proto/instance.lock` 创建锁文件；进程退出后锁自动释放。

## 实测结果（2026-12-08，M4 Mac mini + 外接 5K）

### M0

| 项目 | 结果 |
| --- | --- |
| `with_always_on_top()` 的初始层级 | 3（`NSFloatingWindowLevel`，只高于普通窗口；早前误记为 24，原因是探针在原型设完 24 后才读） |
| 层级 3 / 24 / 25 / 100 | 设置后读回全部一致 |
| 鼠标穿透开关 | 读回 true / false 正确 |
| 透明 / 无阴影 | `isOpaque=false`，`hasShadow=false` |
| 注入 47 pt 安全区后顶部对齐 | 窗口 y 由 1358 变为 1311，正好上移 47 pt |
| 320×82 pt 窗口的 Retina 截图 | 640×164 px |

### M1

| 项目 | 结果 |
| --- | --- |
| 中文字体 | 加载系统自带 `Arial Unicode.ttf` 后，截图确认中文正常显示 |
| 菜单栏图标 | `tray-icon` 0.28 成功创建，菜单含「打开设置 / 退出」 |
| 单实例 | 第一个实例持锁时，第二个实例的探针读到 `locked=false` 并报 `PROBE_FAIL` |
| 数据目录 | `~/Library/Application Support/com.daozai.macos.proto` |
| LaunchAgent | 生成 482 字节 plist，含 Label / ProgramArguments / RunAtLoad / KeepAlive |
| 渲染兜底 | glow 与 wgpu(Metal) 后端探针均 `PROBE_OK`；默认先试 glow，失败退 wgpu |
| 顶部/底部停靠 | 顶部收起 y=1311（注入 47pt 刘海）、展开 y=1183；底部 y=6，高度 82→210 向上展开 |

## 已知限制

- 命令行程序需要显式 `NSApp.activate()` 窗口才上屏；正式版打包成 `.app` 后不再需要。
- 本机菜单栏不进截图链路，托盘图标只做了程序级验证，视觉位置需在日常桌面会话确认。
- 固定 82 pt 高度时底部「退出」按钮略被裁切，正式版按内容自适应。
- 第二个实例目前只打印警告，不自动退出、不唤起已有窗口；正式版需要补齐。
- 本机无物理刘海，摄像头遮挡需在带刘海的 MacBook Pro 复核；全屏 App 之上已实测：普通 `NSWindow` 无法进入其他 App 的原生全屏 Space，需 `NSPanel` 改造，详见[交接记录](../../docs/macos-port/HANDOFF.md)。

详细结论见 [docs/macos-port/TECHNICAL_PLAN.md](../../docs/macos-port/TECHNICAL_PLAN.md) 的「M0 实测记录」和「M1 外壳能力实测」。
