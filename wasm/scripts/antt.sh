#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# antt.sh TARGET_DIR: builds antt for wasm32-wasip1. Source tools.sh first. AnTT unwinds from panics, for which the
# standard library has to be built again, and the engine has to have WebAssembly's exceptions.

set -euo pipefail
here=$(realpath "$(dirname "$0")/..")
export CARGO_TARGET_DIR=$1
export CARGO_TARGET_WASM32_WASIP1_RUSTFLAGS="-C panic=unwind -C llvm-args=-wasm-use-legacy-eh=false -C link-arg=-zstack-size=$((256 << 20)) -C link-arg=--max-memory=4294967296"
cd "$here/../antt"
cp Cargo.lock "$1.lock"
cargo build --release -p antt --target wasm32-wasip1 -Z build-std=std,panic_unwind --message-format short "${@:2}" \
  --config "patch.crates-io.libc.path='$here/antt/libc'" \
  --config "patch.crates-io.mimalloc.path='$here/antt/mimalloc'"
cp "$1.lock" Cargo.lock
ls -la "$1/wasm32-wasip1/release/antt.wasm"
