#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# Run it by sandbox.sh, on the box of backend.sh, after snippets.sh: two of research-ag's own programs, with core only.
set -uo pipefail
p=/tree/rattle/tools/wasm
t() { /usr/bin/time -f "$1: %es wall, %Us user, %M KB" "${@:2}"; }
for it in collatz; do
  { echo '#![dialect(Rust)]'; cat $p/tests/programs/$it.rt; } > $it.rt
  t "$it mir" rattle mir --library-crates core --crate-name $it --output lib/$it.mir --interface lib/core.interface --codegen-interface lib/core.codegen-interface $it.rt
  for how in compile compile-plain; do
    t "$it $how" mir_to_wasm $how $it out/$it.$how.wasm lib/core.mir lib/$it.mir && ls -l out/$it.$how.wasm &&
      node -e 'const m = new WebAssembly.Module(fs.readFileSync(process.argv[1])); console.log("gives", new WebAssembly.Instance(m).exports.main(), WebAssembly.Module.imports(m))' out/$it.$how.wasm
  done
done
t "their canister sorts" rattle mir --library-crates core,os,access,heap,global,alloc,std --crate-name sorts --output lib/sorts.mir $(for c in core os access heap global alloc std ic0; do echo --interface lib/$c.interface --codegen-interface lib/$c.codegen-interface; done) $p/canisters/sorts.rt
t "sorts canister" mir_to_wasm canister out/sorts.wasm lib/{core,os,access,heap,global,alloc,std,wasm_runtime,ic0,sorts}.mir && ls -l out/sorts.wasm
node -e 'const m = new WebAssembly.Module(fs.readFileSync("out/sorts.wasm")); console.log(WebAssembly.Module.imports(m), WebAssembly.Module.exports(m))'
