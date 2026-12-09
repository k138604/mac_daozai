#!/usr/bin/env bash
#  编译 macOS「正在播放」桥接动态库。
#
#  为什么是 dylib + 系统 perl：macOS 15.4 起 MediaRemote 只对带 Apple 平台签名的
#  进程返回真实数据；系统 /usr/bin/perl 带平台签名，加载本 dylib 即可读取正在播放
#  信息（Apple Music / Spotify / 网易云音乐 / Chrome / Safari 等）。
#
#  产物：target/<triple>/<profile>/libdaozai_nowplaying.dylib
#  （路径与 src/nowplaying_bridge.rs 的查找顺序一致）
set -euo pipefail

PROJECT_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$PROJECT_ROOT"

TRIPLE="${1:-aarch64-apple-darwin}"
PROFILE="${2:-release}"
OUT_DIR="target/$TRIPLE/$PROFILE"
OUT="$OUT_DIR/libdaozai_nowplaying.dylib"

command -v swiftc >/dev/null || { echo "需要 swiftc（安装 Xcode 命令行工具）" >&2; exit 1; }
mkdir -p "$OUT_DIR"
swiftc -O -emit-library tools/macos-nowplaying/lib.swift -o "$OUT"
echo "已生成：$OUT"

# 本地自检：用系统 perl 调用一次 query，确认桥接通了。
if command -v perl >/dev/null; then
  SCRIPT='use DynaLoader; my $h=DynaLoader::dl_load_file($ARGV[0]); exit 1 unless $h; my $s=DynaLoader::dl_find_symbol($h,"mr_query"); exit 1 unless $s; DynaLoader::dl_install_xsub("mr_call",$s); mr_call();'
  RESULT="$(DAOZAI_NOWPLAYING_DYLIB="$OUT" /usr/bin/perl -e "$SCRIPT" "$OUT" 2>/dev/null || true)"
  echo "自检输出：${RESULT:-<无正在播放或读取失败>}"
fi
