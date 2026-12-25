#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# Run it by sandbox.sh, on the box of backend.sh, after build_backend.sh. It compiles the snippets natively and to
# WebAssembly, runs both and compares, with the time and memory of each step.
set -uo pipefail
l=/tree/rattle/library w=/tree/rattle/tools/wasm s=/tree/wasm/snippets
crates=core,os,access,heap,global,alloc,std
declare -A below=([core]="" [os]=core [access]="core os" [heap]="core os access" [global]=core [alloc]="core global"
  [std]="core os access heap global alloc" [wasm_runtime]=core [ic0]=core [calculator]="core alloc"
  [canister]="core alloc heap calculator ic0")
t() { /usr/bin/time -f "$1: %es wall, %Us user, %Ss system, %M KB" "${@:2}"; }
# compile NAME ROOT STEP...
compile() {
  local options=() it
  for it in ${below[$1]-core os access heap global alloc std}; do
    options+=(--interface "lib/$it.interface" --codegen-interface "lib/$it.codegen-interface")
  done
  for it in "${@:3}"; do
    t "$1 $it" rattle "$it" --library-crates $crates --crate-name "$1" --output "lib/$1.$it" "${options[@]}" "$2" || return
  done
}
rm -rf lib out; mkdir -p lib out
echo "== the library, once"
for c in ${crates//,/ }; do compile $c $l/$c/src/lib.rt interface codegen-interface mir; done
compile wasm_runtime $w/runtime/pages.rt mir
compile ic0 $w/canisters/ic0.rt interface codegen-interface mir
du -shc lib | tail -1
library=() ; for c in ${crates//,/ }; do library+=(lib/$c.mir); done

echo "== one function"
from_source=()
for c in ${crates//,/ }; do d=${below[$c]}; from_source+=("$c=$l/$c/src/lib.rt${d:+,${d// /,}}"); done
t "one native, with the library from source" rattle build --unproved --library-crates $crates --crate-name one --output out/one "${from_source[@]}" one=$s/one.rt,core,std
compile one $s/one.rt mir
t "one mir_to_wasm" ./mir_to_wasm compile one out/one.wasm "${library[@]}" lib/wasm_runtime.mir lib/one.mir
t "one mir_to_wasm, plain" ./mir_to_wasm compile-plain one out/one.plain.wasm "${library[@]}" lib/wasm_runtime.mir lib/one.mir
out/one; echo "native gives $?"
for it in out/one.wasm out/one.plain.wasm; do
  node -e 'const m = new WebAssembly.Module(fs.readFileSync(process.argv[1])); console.log(process.argv[1], "gives", new WebAssembly.Instance(m).exports.main())' $it
done

echo "== about a hundred lines"
t "calculator native, with the library from source" rattle build --unproved --library-crates $crates --crate-name native --output out/native "${from_source[@]}" calculator=$s/calculator.rt,core,alloc native=$s/native.rt,core,std,calculator
compile calculator $s/calculator.rt interface codegen-interface mir
compile canister $s/canister.rt mir
t "canister mir_to_wasm" ./mir_to_wasm canister out/canister.wasm "${library[@]}" lib/wasm_runtime.mir lib/ic0.mir lib/calculator.mir lib/canister.mir
t "canister mir_to_wasm, plain" ./mir_to_wasm canister-plain out/canister.plain.wasm "${library[@]}" lib/wasm_runtime.mir lib/ic0.mir lib/calculator.mir lib/canister.mir
out/native < $s/input.txt > out/native.txt; echo "native ends with $?, $(wc -l < out/native.txt) lines, $(sort -u out/native.txt | wc -l) different"
for it in out/canister.wasm out/canister.plain.wasm; do
  t "run $it" node $s/canister.mjs $it < $s/input.txt > out/wasm.txt
  cmp out/native.txt out/wasm.txt && echo "$it prints the same"
done

echo "== a program that prints"
compile bank /tree/rattle/tests/first_programs/bank/src/main.rt mir
./mir_to_wasm compile bank out/bank.wasm "${library[@]}" lib/wasm_runtime.mir lib/bank.mir 2>&1 | cut -c 1-200 | sort | uniq -c | head -12
ls -la out
