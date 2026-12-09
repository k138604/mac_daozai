# 参与开发

欢迎反馈兼容性问题、修复 bug 或完善使用说明。提交较大的功能前，先开 Issue 说明具体场景与预期行为。

本项目是借助 AI 从上游 Windows 版适配而来的 **macOS Apple Silicon** 版本；移植取舍见 [功能矩阵](docs/macos-port/FEATURE_MATRIX.md) 与 [不支持清单](docs/macos-port/UNSUPPORTED.md)。上游 Windows 特有的功能（插件集市、微信／QQ 提醒、私有播放器适配等）不在本版范围。

## 本地开发

需要 macOS Apple Silicon（arm64）与 Rust stable：

```bash
rustup default stable-aarch64-apple-darwin
cargo build --bin daozai --target aarch64-apple-darwin
cargo test --target aarch64-apple-darwin --lib
```

macOS 系统正在播放的曲目信息通过 Swift 桥接库读取（系统 perl 加载 MediaRemote）。开发与打包前需先编译它：

```bash
./scripts/build-macos-nowplaying.sh
```

为开发实例指定独立目录，避免覆盖日常使用数据：

```bash
DAOZAI_DATA_DIR="$TMPDIR/daozai-development" cargo run --bin daozai --target aarch64-apple-darwin
```

常规测试使用合成数据。带 `#[ignore]` 的真实账号测试或截图导出测试须按需要显式运行；不要在公共 CI 中连接私人账号。

## 打包

```bash
./scripts/package-macos.sh
```

脚本会自动重编译主程序与媒体桥接库，产物为 `dist/mac_daozai-v<版本号>-macos-arm64.dmg`。打包采用 ad-hoc 签名，未做公证。

## 代码导航

| 目录／文件 | 内容 |
| --- | --- |
| `src/main.rs` | 启动、单实例与事件循环 |
| `src/macos_shell.rs` | macOS 原生窗口：刘海避让、停靠位置、全屏置顶、隐藏 Dock、鼠标命中 |
| `src/nowplaying_bridge.rs`、`tools/macos-nowplaying/lib.swift` | 系统正在播放信息桥接（封面、进度、控制） |
| `src/macos_media.rs`、`src/smtc.rs` | 媒体来源选择、播放状态与进度推进 |
| `src/app.rs`、`src/pages.rs` | 状态与主界面 |
| `src/calendar.rs`、`src/calendar_ui.rs` | CalDAV、重复日程、月历与列表 |
| `src/mail.rs`、`src/mail_reader.rs` | IMAP、MIME、验证码与邮件阅读 |
| `src/quota*.rs` 及 provider 模块 | AI 额度与连接 |
| `src/performance.rs`、`src/system.rs` | CPU／内存／磁盘／网络指标（macOS 无公开的显卡与 CPU 温度／功耗读数） |
| `src/ui_tests.rs` | 无窗口交互与布局回归测试 |
| `src/bin/daozai-record` | 合成数据演示与软件渲染器（需 `record` feature） |
| `vendor/` | 少量必要的上游补丁，见[依赖说明](docs/DEPENDENCIES.md) |
| `scripts/` | macOS 构建与打包脚本；其余 `.ps1` 为上游 Windows 遗留 |

## 提交要求

修 bug 时提供能复现的测试；界面变更附不含私人信息的截图。保持改动聚焦，不把个人配置、授权码、Cookie、编译产物或真实账号数据提交到仓库。

源码贡献按仓库 MIT 许可提交；第三方素材须同时提交准确的来源与许可声明。不要修改或移除 vendored 依赖的原始版权声明。
