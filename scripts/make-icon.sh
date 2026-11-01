#!/usr/bin/env bash
# 从一张正方形原图生成整套应用图标（macOS 为主）。
#
#   npm run icon:make -- path/to/your-icon.png              # 标准：裁边 + 824 内容 + 圆角 + 透明边距
#   npm run icon:make -- path/to/your-icon.png shadow       # 额外加 Apple 模板的投影
#   npm run icon:make -- path/to/your-icon.png flat         # 直角满版（仅调试用，Dock 里会很突兀）
#
# 为什么这里要自己裁圆角：macOS 是唯一不替开发者套遮罩的平台。给直角图标，系统
# 渲染出来还是直角；iOS / Android 则由系统加遮罩，所以那两套用圆角图其实会双圆角，
# 但这个项目只发 macOS，忽略不计。

set -euo pipefail

SRC="${1:-}"
MODE="${2:-}"

if [[ -z "$SRC" ]]; then
  echo "用法: bash scripts/make-icon.sh <正方形图片> [shadow|flat]" >&2
  exit 2
fi
if [[ ! -f "$SRC" ]]; then
  echo "找不到文件: $SRC" >&2
  exit 2
fi

cd "$(dirname "$0")/.."
ROOT="$(pwd)"
TMP="$(mktemp -d /tmp/macrpa-icon.XXXXXX)"
trap 'rm -rf "$TMP"' EXIT

FLAGS=()
case "$MODE" in
  shadow) FLAGS+=(--shadow) ;;
  flat)   FLAGS+=(--no-round) ;;
  "")     ;;
  *) echo "第二个参数只认 shadow 或 flat" >&2; exit 2 ;;
esac

# 1. 统一转 PNG，jpg / webp / heic 都能吃
cp "$SRC" "$TMP/src"
PNG="$TMP/src.png"
sips -s format png "$TMP/src" --out "$PNG" >/dev/null 2>&1 || {
  echo "转 PNG 失败，请确认这是一张图片文件" >&2
  exit 1
}

W="$(sips -g pixelWidth "$PNG" | awk '/pixelWidth/{print $2}')"
H="$(sips -g pixelHeight "$PNG" | awk '/pixelHeight/{print $2}')"
echo "原图: ${W}x${H}"

if [[ "$W" != "$H" ]]; then
  SIDE=$(( W < H ? W : H ))
  echo "原图不是正方形，按短边居中裁成 ${SIDE}x${SIDE}" >&2
  sips -c "$SIDE" "$SIDE" "$PNG" --out "$TMP/sq.png" >/dev/null
  PNG="$TMP/sq.png"
fi

if (( W < 1024 )); then
  echo "警告: 短边只有 ${W}px，放大到 1024 会发虚。图标最好用 1024x1024 或更大的原图。" >&2
fi

# 2. 加工成 1024 画布：内容 824 + 圆角 185.4 + 四周边距 100
FLAT="$TMP/flat-1024.png"
swift "$ROOT/scripts/mac-icon.swift" "$PNG" "$FLAT" 1024 0.8047 "${FLAGS[@]:-}"

# 3. 交给 tauri 生成 icns / ico / 各尺寸 png
npx tauri icon "$FLAT" -o src-tauri/icons

echo
echo "已写入 src-tauri/icons/"
echo "下一步: npm run tauri:build -- --bundles app && bash scripts/sign-app.sh"
