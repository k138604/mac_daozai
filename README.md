<div align="center">

<img src="assets/daozai-logo.png" width="112" alt="岛仔" />

# 岛仔 · Daozai（macOS 适配版）

**一座小岛，装下桌面日常。**

[![最新版本](https://img.shields.io/github/v/release/k138604/mac_daozai?color=7955b8&label=最新版本)](https://github.com/k138604/mac_daozai/releases/latest)
[![macOS](https://img.shields.io/badge/macOS-Apple%20Silicon-1d4ed8)](#安装)
[![开源许可](https://img.shields.io/badge/License-MIT-3cbf91)](LICENSE)
[![Rust 与 egui](https://img.shields.io/badge/Rust-egui-8b6ca8)](#从源码构建)

**[下载 macOS 版](https://github.com/k138604/mac_daozai/releases/latest)** · [更新记录](CHANGELOG.md) · [反馈问题](https://github.com/k138604/mac_daozai/issues)

</div>

> [!IMPORTANT]
> **本版本是借助 AI 从原 Windows 版修改而来的 macOS 适配版**，并非原作者官方发布，也不代表与原项目有任何官方关联。
> 上游原版：[Renly1994/xiaotang-daozai](https://github.com/Renly1994/xiaotang-daozai)。
> 功能与兼容性以本仓库说明为准；移植取舍详见 [功能矩阵](docs/macos-port/FEATURE_MATRIX.md) 与 [不支持清单](docs/macos-port/UNSUPPORTED.md)。

岛仔是一款桌面信息挂件：平时收起在屏幕边缘，鼠标靠近就展开，切歌、看日程、复制验证码、记一条待办都能顺手完成。本项目把它适配到 **macOS Apple Silicon（M 系列）**，用 Rust 和 egui 构建，不依赖 Electron。

如果你准备继续改造这个版本，或者要把后续开发交给 AI 接手，请先阅读 [macOS 适配改造交接记录](docs/macos-port/HANDOFF.md)。文档按阶段整理了本次移植的主要改动、遇到的问题、有意保留的取舍，以及后续开发时需要注意的技术细节。

## 效果预览

<div align="center">

**收起**：贴靠屏幕顶部，常驻显示时间、天气、网络与系统状态

<img src="docs/images/mac-collapsed.png" width="640" alt="岛仔收起状态" />

<br><br>

**展开**：鼠标移到顶部即展开，左右滑动切换功能页（图为系统性能页）

<img src="docs/images/mac-expanded.png" width="420" alt="岛仔展开状态" />

</div>

## 安装

从 [最新 Release](https://github.com/k138604/mac_daozai/releases/latest) 下载 `mac_daozai-v版本号-macos-arm64.dmg`，双击挂载后把 `mac_daozai.app` 拖入 Applications 即可。

这是 ad-hoc 签名的开发版。首次打开若被 Gatekeeper 拦截，请在「系统设置 → 隐私与安全性」中允许，或用右键「打开」。程序需要辅助功能以外的常规权限即可运行，不需要管理员权限。

**系统要求**：macOS Apple Silicon（arm64）。

## 主要功能

- **音乐与视频**：读取系统「正在播放」的标题、歌手、专辑、封面与进度，支持播放／暂停、切歌与跳转；浏览器视频同样会显示，音乐来源优先。展开歌词、收起后的单行歌词与吉祥物唱歌只跟随音乐。
- **日程、待办与专注**：月历与时间线、农历节气、重复待办、番茄专注、饮水与久坐提醒。
- **邮箱与验证码**：多邮箱 IMAP 收信、正文阅读、验证码识别与一键复制；凭据保存在系统钥匙串。
- **AI 额度**：在一个面板里查看多家 AI 服务的订阅额度、积分与 API 余额，常用账号可常驻岛上。
- **天气**：Open-Meteo 实况与七日预报、自动定位、多城市，数据缓存在本机。
- **系统性能**：CPU、内存、磁盘、网络指标与常驻显示（macOS 不提供显卡、CPU 温度／功耗的公开读取接口）。
- **无线设备**：列出已连接的蓝牙设备与连接状态（电量百分比依赖设备上报，macOS 无通用公开接口）。
- **文件置物架与剪贴板**：临时收纳文件、找回最近复制的文字并固定常用内容。
- **外观与位置**：刘海／胶囊两种形态、多款皮肤、顶部／底部停靠、大小与位置可调、多屏显示、功能页开关与排序、隐藏 Dock 图标，以及「全屏时显示岛仔」开关。
- **岛仔吉祥物**：会眨眼、打盹、喝水，也会跟着音乐唱歌。

> **已知限制**：「全屏时显示岛仔」会抬高窗口层级，但当前主窗口基于 winit 的普通 `NSWindow`，无法浮在其他 App 的原生全屏 Space 之上。Apple 要求这类覆盖层使用 `NSPanel` 与非激活面板策略；本项目暂未做这项改造，实测结论见[交接记录](docs/macos-port/HANDOFF.md)。

macOS 版明确不支持的功能（如微信／QQ 未读提醒、插件集市、Windows 私有播放器适配、截图录屏隐藏、左右侧边停靠等）见 [不支持清单](docs/macos-port/UNSUPPORTED.md)。

## 从源码构建

需要 Rust stable 与 Apple Silicon 环境：

```bash
rustup default stable-aarch64-apple-darwin
cargo build --release --bin daozai --target aarch64-apple-darwin
cargo test --target aarch64-apple-darwin --lib
```

打包 dmg（脚本会自动编译主程序与媒体桥接库）：

```bash
./scripts/package-macos.sh
```

产物在 `dist/mac_daozai-v<版本号>-macos-arm64.dmg`。项目结构与贡献方式见 [开发指南](CONTRIBUTING.md)。

## 开源与致谢

岛仔原创代码采用 [MIT License](LICENSE)。Rust 依赖、vendored 代码、第三方图标及品牌标识沿用各自的许可或权利声明；MIT 不授予服务商标使用权，也不代表官方合作或认证。详见 [第三方声明](THIRD_PARTY_NOTICES.txt) 和 [依赖说明](docs/DEPENDENCIES.md)。

本项目基于 [Renly1994/xiaotang-daozai](https://github.com/Renly1994/xiaotang-daozai) 修改，感谢原作者与社区，以及 egui／eframe、Rust 社区。
