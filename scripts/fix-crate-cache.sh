#!/bin/bash
set -e
export CARGO_HOME="$HOME/Library/Caches/cargo-macrpa"
SRC="$CARGO_HOME/registry/src/rsproxy.cn-e3de039b2554c837"
CACHE="$CARGO_HOME/registry/cache/rsproxy.cn-e3de039b2554c837"

mkdir -p "$SRC"
cd "$SRC"
if [ ! -d static_vcruntime-3.0.0 ]; then
  tar -xzf "$CACHE/static_vcruntime-3.0.0.crate"
fi
touch "$SRC/static_vcruntime-3.0.0/.cargo-ok"
echo "prepared:"
ls "$SRC/static_vcruntime-3.0.0/"
