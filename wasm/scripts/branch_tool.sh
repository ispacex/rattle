#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# branch_tool.sh CACHE ANTT WORK: after backend.sh, builds mir_to_wasm from research-ag's branch in the sandbox, and
# puts it in the box in place of their release. ANTT is our own build: upstream has it write one of the crates.

set -euo pipefail
c=$1
own=$c/box/rattle/build/compiler/backend/abi/tables/listings/src
mkdir -p "$own"
{
  cat "$c/src/rattle/compiler/backend/abi/tables/listings/line.rt"
  (cd "$c/src/rattle" && "$2" nf --whole --no-cache compiler/backend/abi/tables/assembly/src/Print.antt text) | tr -d '"'
} > "$own/lib.rt"
wc "$own/lib.rt"
"$(dirname "$0")/sandbox.sh" "$c/box" "$3" bash /tree/wasm/scripts/build_backend.sh
install -m 555 "$3/mir_to_wasm" "$c/box/bin/mir_to_wasm"
