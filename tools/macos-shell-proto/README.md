# 岛仔 macOS 外壳 · M0 原型

一个独立的最小工程，只验证三件事，不进入正式产品：

1. 透明无边框窗口能否置顶到菜单栏层级；
2. `NSScreen.safeAreaInsets.top` 能否用于把岛体对齐刘海下沿；
3. 窗口层级与鼠标穿透能否在运行时切换。

## 编译与运行

```bash
cd tools/macos-shell-proto
cargo build --target aarch64-apple-darwin
./target/aarch64-apple-darwin/debug/macos-shell-proto
```

交互按键：`L` 切层级（floating 3 → mainMenu 24 → statusBar 25 → veryHigh 100）、`P` 切鼠标穿透、`S` 切顶部对齐方式、`Q` 或点「退出」关闭。

## 自动探针

```bash
M0_FAKE_SAFE_TOP=47 ./target/aarch64-apple-darwin/debug/macos-shell-proto --probe
```

`--probe` 启动后逐项读回原生状态并打印断言结果，结尾输出 `PROBE_OK` 或 `PROBE_FAIL`，然后自动退出。

- `M0_FAKE_SAFE_TOP`：注入假的安全区高度（点）。本机是无刘海的 Mac mini，靠这个变量验证定位算法；有刘海的机器不设置即可读真实值。

## 2026-12-08 实测结果

| 项目 | 结果 |
| --- | --- |
| `with_always_on_top()` 的初始层级 | 24（`NSMainMenuWindowLevel`） |
| 层级 3 / 24 / 25 / 100 | 设置后读回全部一致 |
| 鼠标穿透开关 | 读回 true / false 正确 |
| 透明 / 无阴影 | `isOpaque=false`，`hasShadow=false` |
| 注入 47 pt 安全区后顶部对齐 | 窗口 y 由 1358 变为 1311，正好上移 47 pt |
| 320×82 pt 窗口的 Retina 截图 | 640×164 px |

两个已知限制：

- 命令行程序需要显式 `NSApp.activate()` 窗口才上屏；正式版打包成 `.app` 后不再需要。
- egui 默认字体没有中文字形，界面里的中文会显示成方框。正式版必须自行注册中文字体。

详细结论见 [docs/macos-port/TECHNICAL_PLAN.md](../../docs/macos-port/TECHNICAL_PLAN.md) 的「M0 实测记录」。
