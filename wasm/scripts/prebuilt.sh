#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# prebuilt.sh CACHE: fetches a compiler that someone else built from upstream's 3237c14, which we have not
# reproduced, and lays out CACHE/box, the tree that sandbox.sh shows it. Run it nowhere else.

set -euo pipefail
sum=f33002fbf311d44a0c1d4df229dbcbed5bdb06e401a992fb12f615fdc35747e0
url=https://github.com/burkestar/rattle-docker/releases/download/rattle-3237c14/rattle
mkdir -p "$1/prebuilt"
[ -e "$1/prebuilt/rattle" ] || {
  curl -fsSL --max-filesize 120000000 -o "$1/prebuilt/rattle.new" "$url"
  echo "$sum  $1/prebuilt/rattle.new" | sha256sum --check --status || { echo "a wrong hash" >&2; rm "$1/prebuilt/rattle.new"; exit 1; }
  mv "$1/prebuilt/rattle.new" "$1/prebuilt/rattle"
}
echo "$sum  $1/prebuilt/rattle" | sha256sum --check
rm -rf "$1/box"
mkdir -p "$1/box/bin"
cp -r "$1/src/rattle" "$1/box/rattle"
install -m 555 "$1/prebuilt/rattle" "$1/box/bin/rattle"
