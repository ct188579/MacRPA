#!/usr/bin/env bash
# 本机打「可直接分发」的 macOS 安装包：Developer ID 签名 + 苹果公证 + staple + 校验。
#
# 和 scripts/sign-app.sh 的区别
# ---------------------------
#   sign-app.sh    给本机开发用的 .app 换稳定签名，解决 TCC 重复授权；可以 ad-hoc；
#   release-mac.sh 给对外发布的 .dmg 做 Developer ID 签名 + 公证，禁止 ad-hoc 兜底。
#
# 前置（一次性）
# -------------
#   1. 安装 Developer ID Application 证书（Apple Developer 会员才能签发）：
#        security find-identity -v -p codesigning
#   2. 配公证凭据，二选一：
#      a) Apple ID：APPLE_ID、APPLE_PASSWORD（App 专用密码）、APPLE_TEAM_ID
#      b) API Key：APPLE_API_KEY（Key ID）、APPLE_API_KEY_PATH（.p8 路径）、APPLE_API_ISSUER
#
# 用法
# ----
#   APPLE_SIGNING_IDENTITY="Developer ID Application: 你的名字 (TEAMID)" \
#   APPLE_ID="you@example.com" APPLE_PASSWORD="xxxx-xxxx-xxxx-xxxx" \
#   APPLE_TEAM_ID="TEAMID" \
#   npm run release:mac
#
# 产物在 target/aarch64-apple-darwin/release/bundle/ 下。

set -euo pipefail

cd "$(dirname "$0")/.."

# 1) 签名身份：必须是 Developer ID Application，缺失就直接停，不退回 ad-hoc
IDENTITY="${APPLE_SIGNING_IDENTITY:-}"
if [[ -z "$IDENTITY" ]]; then
  echo "未设置 APPLE_SIGNING_IDENTITY。" >&2
  echo "先安装 Developer ID Application 证书，再执行：" >&2
  echo "  security find-identity -v -p codesigning" >&2
  echo '  APPLE_SIGNING_IDENTITY="Developer ID Application: 你的名字 (TEAMID)" npm run release:mac' >&2
  exit 1
fi
if [[ "$IDENTITY" != Developer\ ID\ Application:* ]]; then
  echo "❌ 发布必须用 Developer ID Application 证书，当前身份：$IDENTITY" >&2
  exit 1
fi

# 2) 公证凭据：Apple ID 或 App Store Connect API Key
if [[ -n "${APPLE_API_KEY_PATH:-}" ]]; then
  : "${APPLE_API_KEY:?缺少 APPLE_API_KEY（App Store Connect 的 Key ID）}"
  : "${APPLE_API_ISSUER:?缺少 APPLE_API_ISSUER（Issuer ID）}"
  [[ -f "$APPLE_API_KEY_PATH" ]] || { echo "❌ 找不到 $APPLE_API_KEY_PATH" >&2; exit 1; }
  echo "公证方式：App Store Connect API Key"
else
  : "${APPLE_ID:?缺少 APPLE_ID（Apple 账号邮箱）}"
  : "${APPLE_PASSWORD:?缺少 APPLE_PASSWORD（App 专用密码，不是登录密码）}"
  : "${APPLE_TEAM_ID:?缺少 APPLE_TEAM_ID（开发者账号 Team ID）}"
  echo "公证方式：Apple ID + App 专用密码"
fi

# 3) updater 的 minisign 私钥：本地默认读 ~/.tauri/macrpa-updater.key（不打印内容）
if [[ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" && -f "$HOME/.tauri/macrpa-updater.key" ]]; then
  TAURI_SIGNING_PRIVATE_KEY="$(cat "$HOME/.tauri/macrpa-updater.key")"
  export TAURI_SIGNING_PRIVATE_KEY
fi
if [[ -z "${TAURI_SIGNING_PRIVATE_KEY:-}" ]]; then
  echo "⚠️  没有 TAURI_SIGNING_PRIVATE_KEY，热更新制品（.sig / latest.json）会缺失。"
fi

echo "签名身份：$IDENTITY"
npm run tauri:build -- --target aarch64-apple-darwin

BUNDLE="target/aarch64-apple-darwin/release/bundle"
APP="$BUNDLE/macos/MacRPA.app"
DMG="$(ls -t "$BUNDLE"/dmg/*.dmg | head -1)"

echo
echo "== 校验 .app =="
codesign --verify --deep --strict --verbose=2 "$APP"
codesign -dv --verbose=4 "$APP" 2>&1 | grep -E 'Authority|TeamIdentifier|Timestamp|Runtime'
spctl -a -vv -t exec "$APP"
xcrun stapler validate "$APP"

echo
echo "== 校验 .dmg =="
xcrun stapler validate "$DMG"
spctl -a -vv -t install "$DMG"

echo
echo "✅ 可分发：$DMG"
