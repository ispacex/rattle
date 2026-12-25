#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# Run it by sandbox.sh, on the box of backend.sh. It builds mir_to_wasm, without proofs.
set -euo pipefail
cd /tree/rattle
mapfile -t crates < <(python3 -I /tree/wasm/scripts/crates.py /tree/rattle //tools/wasm:mir_to_wasm)
echo "${#crates[@]} crates"
/usr/bin/time -f "mir_to_wasm: %es wall, %Us user, %M KB" rattle build --unproved --threads "${JOBS:-2}" \
  --library-crates core,os,access,heap,global,alloc,std --crate-name mir_to_wasm --output /work/mir_to_wasm "${crates[@]}"
ls -la /work/mir_to_wasm; sha256sum /work/mir_to_wasm
