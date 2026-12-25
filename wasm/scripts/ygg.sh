#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# ygg.sh CACHE: lays out CACHE/ygg-box for sandbox.sh from wasm/ygg (our copy of mozabes/ygg-rattle-wasm, see
# wasm/YGG.md), with the compiler of prebuilt.sh, node and this repository's sources. It runs nothing of theirs
# and installs no packages.

set -euo pipefail
c=$1
here=$(cd "$(dirname "$0")/.." && pwd)
rm -rf "$c/ygg-box"
mkdir -p "$c/ygg-box/bin" "$c/ygg-box/ygg"
cp -r "$here/ygg/." "$c/ygg-box/ygg/"
cp -r "$c/src/rattle" "$c/ygg-box/rattle"
# The prover's libraries, to which rattle/antt has links.
mkdir -p "$c/ygg-box/antt"
cp -rL "$c/src/antt/lib" "$c/src/antt/port" "$c/ygg-box/antt/"
# The prover's table of system calls, by upstream's own script.
(cd "$c/ygg-box/rattle" && X86_MODEL=$c/src/x86-model && export X86_MODEL && source bootstrap/steps.sh && mkdir -p build && write_call_table build/call-table/src)
install -D -m 555 "$c/prebuilt/rattle" "$c/ygg-box/rattle/build/rattle"
ln -s ../rattle/build/rattle "$c/ygg-box/bin/rattle"
install -m 555 "$(readlink -f "$(command -v node)")" "$c/ygg-box/bin/node"
cp -r "$here" "$c/ygg-box/wasm"
