#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# Run it by sandbox.sh, on the box of ygg.sh: proves the snippet `search`, by ygg's src/prove.ts.
set -uo pipefail
export RATTLE_HOME=/tree/rattle
[ -d ygg ] || { cp -r /tree/ygg ygg; chmod -R u+w ygg; }
rm -rf ygg/build/proofs
prove() { /usr/bin/time -f "$1: %es wall, %Us user, %Ss system, %M KB" node --experimental-strip-types --no-warnings ygg/src/prove.ts "${@:2}"; }
prove "the logic and core's contracts, once"
prove "search" /tree/wasm/snippets/search
prove "search again" /tree/wasm/snippets/search
cp -r /tree/wasm/snippets/search wrong; chmod -R u+w wrong; sed -i 's/return Some(i);/return Some(0);/' wrong/src/lib.rt
echo "== a wrong one has to fail"; mkdir -p w && rm -rf w/search && mv wrong w/search
prove "wrong" /work/w/search 2>&1 | cut -c 1-200 | tail -15
du -sh ygg/build/proofs
