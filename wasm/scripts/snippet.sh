#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# Run it by sandbox.sh. It compiles the library without proofs, and then a program against it.
set -euo pipefail
crates=core,os,access,heap,global,alloc,std
l=/tree/rattle/library
declare -A below=([core]="" [os]=,core [access]=,core,os [heap]=,core,os [global]=,core [alloc]=,core,global
  [std]=,core,os,access,heap,global,alloc)
from_source=() built=()
for c in ${crates//,/ }; do
  from_source+=("$c=$l/$c/src/lib.rt${below[$c]}")
done
time=(/usr/bin/time -f "%es wall, %Us user, %Ss system, %M KB")
build=(rattle build --unproved --library-crates $crates)

mkdir -p cold
echo "== with the library from source"
"${time[@]}" "${build[@]}" --crate-name bank --output cold/bank "${from_source[@]}" bank=/tree/rattle/tests/first_programs/bank/src/main.rt,core,std
ls -la cold | head -60
cold/bank > bank.out; cmp bank.out /tree/rattle/tests/first_programs/bank/expected.txt && echo "bank prints what it should"
