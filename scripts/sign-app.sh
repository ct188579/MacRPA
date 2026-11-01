#!/usr/bin/env bash
# 给打包出来的 MacRPA.app 补一次**稳定**的签名，让权限授权不再每次重打包就失效。
#
# 为什么必须这么做
# ---------------
# `tauri build` 产出的 .app 是链接器打的 ad-hoc 签名，而 ad-hoc 的
# designated requirement 就是二进制自身的 CDHash —— 每次重新编译都会变。
# macOS 的 TCC（辅助功能 / 屏幕录制 / 自动化）按这条记录放行，于是：
#   系统设置里 MacRPA 的开关还亮着，新构建自己检测却是"未授权"。
# 换成固定的签名身份（哪怕只是钥匙串里自签的证书）之后，TCC 认的是证书，
# 重新打包也不用再授权一次。
#
# 用法
# ----
#   scripts/sign-app.sh                       # 自动挑身份，挑不到退回 ad-hoc
#   MACRPA_SIGN_ID="MacRPA Dev" scripts/sign-app.sh
#   scripts/sign-app.sh path/to/MacRPA.app
#
# 想自签一张证书：钥匙串访问 → 证书助理 → 创建证书 →
#   名称随意（如 MacRPA Dev）、证书类型「代码签名」、自签名。
#
# 退出码：0 成功（含 ad-hoc 兜底）；1 签名/校验失败。

set -euo pipefail

cd "$(dirname "$0")/.."

APP="${1:-target/release/bundle/macos/MacRPA.app}"
ENTITLEMENTS="src-tauri/entitlements.plist"

if [[ ! -d "$APP" ]]; then
  echo "找不到 $APP —— 先跑 npm run tauri:build" >&2
  exit 1
fi

# 1) 选身份：显式指定 > 钥匙串里第一张可用的代码签名证书 > ad-hoc
IDENTITY="${MACRPA_SIGN_ID:-}"
if [[ -z "$IDENTITY" ]]; then
  IDENTITY="$(
    security find-identity -v -p codesigning 2>/dev/null \
      | sed -n 's/.*"\(.*\)"/\1/p' \
      | grep -Ei 'developer id application|apple development|macrpa|code signing' \
      | head -1 || true
  )"
fi

if [[ -n "$IDENTITY" ]]; then
  echo "签名身份：$IDENTITY"
  SIGN_ARGS=(--force --deep --options runtime --sign "$IDENTITY")
  [[ -f "$ENTITLEMENTS" ]] && SIGN_ARGS+=(--entitlements "$ENTITLEMENTS")
else
  echo "签名身份：（没有可用证书，退回 ad-hoc）"
  echo "  ⚠️  ad-hoc 的指纹每次重新打包都会变，系统里的旧授权会失效。"
  echo "     想彻底解决：钥匙串访问 → 证书助理 → 创建证书 → 类型选「代码签名」，"
  echo "     然后用 MACRPA_SIGN_ID=\"证书名\" 再跑一次本脚本。"
  SIGN_ARGS=(--force --deep --sign -)
  [[ -f "$ENTITLEMENTS" ]] && SIGN_ARGS+=(--entitlements "$ENTITLEMENTS")
fi

codesign "${SIGN_ARGS[@]}" "$APP"
codesign --verify --deep --strict "$APP"

# 2) 把指纹打出来：和系统设置里那条记录对不上时，这个值就是证据
CDHASH="$(codesign -dv --verbose=4 "$APP" 2>&1 | sed -n 's/^CDHash=//p' | head -1)"
echo "校验通过 · CDHash=${CDHASH:0:12}"

BUNDLE_ID="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$APP/Contents/Info.plist" 2>/dev/null || echo com.macrpa.app)"
if [[ "${SIGN_ARGS[*]}" == *"--sign -"* ]]; then
  echo
  echo "ad-hoc 签名下，如果系统设置里授权过还是显示未授权："
  echo "  tccutil reset Accessibility $BUNDLE_ID"
  echo "  tccutil reset ScreenCapture $BUNDLE_ID"
  echo "  tccutil reset AppleEvents $BUNDLE_ID"
  echo "然后重开 App，在「概览 → 权限排查」里点「重置并重新授权」。"
fi
