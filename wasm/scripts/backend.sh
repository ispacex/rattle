#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# backend.sh CACHE ANTT: fetches the source of research-ag's backend at one commit, for review and for sandbox.sh,
# and lays out CACHE/box with it, the compiler of prebuilt.sh and the crate that upstream's build has AnTT write.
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
own=$c/box/rattle/build/compiler/backend/abi/tables/listings/src
mkdir -p "$own"
{
  cat "$c/src/rattle/compiler/backend/abi/tables/listings/line.rt"
  (cd "$c/src/rattle" && "$2" nf --whole --no-cache compiler/backend/abi/tables/assembly/src/Print.antt text) | tr -d '"'
} > "$own/lib.rt"
wc "$own/lib.rt"
install -m 555 "$c/prebuilt/rattle" "$c/box/bin/rattle"
install -m 555 "$(readlink -f "$(command -v node)")" "$c/box/bin/node"
cp -r "$(dirname "$0")/.." "$c/box/wasm"
