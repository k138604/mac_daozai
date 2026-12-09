#!/usr/bin/env bash
#  macOS（Apple Silicon）发布打包：从已编译的 release 二进制生成 .app 与 .dmg。
#
#  用法：
#     ./scripts/package-macos.sh
#  脚本会自行编译 release 主程序与正在播放桥接库，避免打包进旧二进制。
#
#  产物：dist/mac_daozai-v<version>-macos-arm64.dmg
#
#  说明：
#   - 不依赖第三方工具，只用系统自带的 sips / iconutil / hdiutil / codesign。
#   - 做 ad-hoc 签名（--sign -），避免未签名 app 在部分机器上被直接拦截；
#     若要正式分发仍需 Developer ID 签名与公证（notarization）。
set -euo pipefail

PROJECT_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$PROJECT_ROOT"

VERSION="$(grep -m1 '^version = ' Cargo.toml | sed -E 's/version = "([^"]+)".*/\1/')"
TARGET="aarch64-apple-darwin"
BIN="$PROJECT_ROOT/target/$TARGET/release/daozai"
APP_NAME="mac_daozai"
BUNDLE_ID="com.daozai.daozai"
DMG_NAME="mac_daozai-v${VERSION}-macos-arm64.dmg"
DIST="$PROJECT_ROOT/dist"
STAGING="$DIST/.macos-staging"
APP="$STAGING/$APP_NAME.app"

# ---- 0. 编译 release 主程序 ------------------------------------------------
# 必须在这里编译：只重编译桥接库会导致 Rust 侧改动（如封面解析）没进 dmg。
echo "编译 release 主程序..."
cargo build --release --bin daozai --target "$TARGET"
if [[ ! -x "$BIN" ]]; then
  echo "release 二进制生成失败：$BIN" >&2
  exit 1
fi

# 正在播放桥接库：macOS 15.4+ 读系统媒体信息必须走它（见 build-macos-nowplaying.sh）。
"$PROJECT_ROOT/scripts/build-macos-nowplaying.sh" "$TARGET" release
NOWPLAYING_DYLIB="$PROJECT_ROOT/target/$TARGET/release/libdaozai_nowplaying.dylib"
if [[ ! -f "$NOWPLAYING_DYLIB" ]]; then
  echo "正在播放桥接库生成失败：$NOWPLAYING_DYLIB" >&2
  exit 1
fi

rm -rf "$STAGING"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

# ---- 1. 生成 .icns ----------------------------------------------------------
# iconset 需要成对的 1x/2x 尺寸；用 sips 从 1024x1024 的 logo 缩放。
ICONSET="$STAGING/AppIcon.iconset"
mkdir -p "$ICONSET"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" assets/daozai-logo.png --out "$ICONSET/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  sips -z "$double" "$double" assets/daozai-logo.png --out "$ICONSET/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONSET" -o "$APP/Contents/Resources/AppIcon.icns"
rm -rf "$ICONSET"

# ---- 2. 写入 Info.plist -----------------------------------------------------
# CFBundleExecutable 必须与下面的二进制同名。
# LSUIElement=false：保留 Dock 图标，方便用户退出这个常驻挂件。
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$APP_NAME</string>
  <!-- 用户可见名保持「岛仔」，仅 .app 文件名用 mac_daozai -->
  <key>CFBundleDisplayName</key><string>岛仔</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleExecutable</key><string>daozai</string>
  <key>CFBundleIconFile</key><string>AppIcon.icns</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSUIElement</key><false/>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

# ---- 3. 放入二进制、桥接库与文档 -------------------------------------------
cp "$BIN" "$APP/Contents/MacOS/daozai"
chmod +x "$APP/Contents/MacOS/daozai"
# 正在播放桥接库：Rust 侧从 ../Resources 加载，必须由系统 perl 调用。
cp "$NOWPLAYING_DYLIB" "$APP/Contents/Resources/libdaozai_nowplaying.dylib"
cp LICENSE THIRD_PARTY_NOTICES.txt "$STAGING/"

# ---- 3.5 拖入安装入口 ------------------------------------------------------
# 在镜像根目录放一个指向 /Applications 的符号链接，挂载后显示为
# “Applications” 文件夹，用户可把 .app 拖进去完成安装（macOS dmg 常见做法）。
# 注意：符号链接必须等 staging 内容就绪后再建，hdiutil 会原样保留它。
ln -s /Applications "$STAGING/Applications"

# ---- 4. ad-hoc 签名 ---------------------------------------------------------
# 系统自带组件无需 entitlements；--force --deep 覆盖 bundle 内所有文件。
codesign --force --deep --sign - "$APP"

# ---- 5. 生成 dmg ------------------------------------------------------------
# UDZO = 压缩只读镜像；-srcfolder 会把 staging 里的内容平铺到镜像根目录。
mkdir -p "$DIST"
rm -f "$DIST/$DMG_NAME"
hdiutil create -volname "$APP_NAME" -srcfolder "$STAGING" -ov -format UDZO "$DIST/$DMG_NAME" >/dev/null

rm -rf "$STAGING"
RES="$DIST/$DMG_NAME"
echo "打包完成：$RES"
ls -lh "$RES"
