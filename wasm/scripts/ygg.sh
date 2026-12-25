#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# ygg.sh CACHE: fetches the source of mozabes/ygg-rattle-wasm (MIT) at one commit and lays out CACHE/ygg-box for
# sandbox.sh, with the compiler of prebuilt.sh, node and this repository's sources. It runs nothing of theirs,
# installs no packages, and leaves out the compiled programs among their tests.

set -euo pipefail
commit=4e50ba7c34d15c802cc1a7778440138b715a2aab
c=$1
[ -d "$c/ygg/.git" ] || git init -q "$c/ygg"
[ "$(git -C "$c/ygg" rev-parse -q --verify HEAD || true)" = $commit ] || {
  git -C "$c/ygg" fetch -q --depth 1 https://github.com/mozabes/ygg-rattle-wasm $commit
  git -C "$c/ygg" checkout -qf FETCH_HEAD
}
[ "$(git -C "$c/ygg" rev-parse HEAD)" = $commit ]
rm -rf "$c/ygg-box"
mkdir -p "$c/ygg-box/bin" "$c/ygg-box/ygg"
git -C "$c/ygg" archive $commit | tar -x -C "$c/ygg-box/ygg" --exclude='*.gz'
cp -r "$c/src/rattle" "$c/ygg-box/rattle"
# The prover's libraries, to which rattle/antt has links.
mkdir -p "$c/ygg-box/antt"
cp -rL "$c/src/antt/lib" "$c/src/antt/port" "$c/ygg-box/antt/"
# The prover's table of system calls, by upstream's own script.
(cd "$c/ygg-box/rattle" && X86_MODEL=$c/src/x86-model && export X86_MODEL && source bootstrap/steps.sh && mkdir -p build && write_call_table build/call-table/src)
install -D -m 555 "$c/prebuilt/rattle" "$c/ygg-box/rattle/build/rattle"
ln -s ../rattle/build/rattle "$c/ygg-box/bin/rattle"
install -m 555 "$(readlink -f "$(command -v node)")" "$c/ygg-box/bin/node"
cp -r "$(dirname "$0")/.." "$c/ygg-box/wasm"
