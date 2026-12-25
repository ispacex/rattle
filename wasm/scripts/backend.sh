#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# backend.sh CACHE: fetches the source of research-ag's backend at one commit, for review and for sandbox.sh,
# and lays out CACHE/box with it and the compiler of prebuilt.sh.
# It runs nothing of theirs.

set -euo pipefail
commit=3cf41481e72e7a3a014ec3e61270928420a95d13
c=$1
[ -d "$c/research-ag/.git" ] || git init -q "$c/research-ag"
[ "$(git -C "$c/research-ag" rev-parse HEAD 2>/dev/null)" = $commit ] || {
  git -C "$c/research-ag" fetch -q --depth 1 https://github.com/research-ag/rattle-wasm $commit
  git -C "$c/research-ag" checkout -qf FETCH_HEAD
}
[ "$(git -C "$c/research-ag" rev-parse HEAD)" = $commit ]
# Only their folder is new, so the rest is upstream's.
diff -rq --exclude=.git "$c/src/rattle" "$c/research-ag/rattle" | grep -v '^Only in .*/tools: wasm$' && exit 1

rm -rf "$c/box"
mkdir -p "$c/box/bin"
cp -r "$c/research-ag/rattle" "$c/box/rattle"
# Their release of the tool, which is a little older than the branch. To build it from the branch takes AnTT too.
sum=fef6b36d0380165a97a949bfd282a0c163be1cf8937f1838316ede32a3f37df6
mkdir -p "$c/mir_to_wasm"
[ -e "$c/mir_to_wasm/tgz" ] || curl -fsSL --max-filesize 4000000 -o "$c/mir_to_wasm/tgz" \
  https://github.com/research-ag/rattle-wasm/releases/download/rattle-build-3237c14/mir_to_wasm.tgz
echo "$sum  $c/mir_to_wasm/tgz" | sha256sum --check
tar -tvzf "$c/mir_to_wasm/tgz"
tool=$(tar -tzf "$c/mir_to_wasm/tgz" | grep -E '(^|/)mir_to_wasm$')
tar -xOzf "$c/mir_to_wasm/tgz" "$tool" > "$c/box/bin/mir_to_wasm"
chmod 555 "$c/box/bin/mir_to_wasm"
install -m 555 "$c/prebuilt/rattle" "$c/box/bin/rattle"
install -m 555 "$(readlink -f "$(command -v node)")" "$c/box/bin/node"
cp -r "$(dirname "$0")/.." "$c/box/wasm"
