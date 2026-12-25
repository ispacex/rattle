#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# Run it by sandbox.sh, on the box of ygg.sh: compiles the snippets with ygg-rattle-wasm, runs them beside native
# builds, and says what each step takes.
set -uo pipefail
export RATTLE_HOME=/tree/rattle
s=/tree/wasm/snippets
rm -rf ygg out; cp -r /tree/ygg ygg; chmod -R u+w ygg; mkdir -p out
ygg() { node --experimental-strip-types --no-warnings ygg/src/cli.ts "$@"; }
t() { /usr/bin/time -f "  $1: %es wall, %Us user, %Ss system, %M KB" "${@:2}"; }
build=(node --experimental-strip-types --no-warnings ygg/src/cli.ts build)
text() { node $s/text.mjs /work/ygg/host/host.js "$@"; }
node --version

echo "== cold: the library's MIR too"
t "one, cold" "${build[@]}" $s/one.rt out/one.wasm
ls -l ygg/build; du -sh ygg/build
echo "== with the library's MIR"
t "one" "${build[@]}" $s/one.rt out/one.wasm
t "report" "${build[@]}" $s/report.rt out/report.wasm
t "report, no names" "${build[@]}" --no-names $s/report.rt out/report.small.wasm
t "report again" "${build[@]}" $s/report.rt out/report.again.wasm
cmp out/report.wasm out/report.again.wasm && echo "the same bytes again"
t "calculator" "${build[@]}" --with calculator=$s/calculator.rt $s/native.rt out/calculator.wasm
t "ends" "${build[@]}" --no-threads $s/ends.rt out/ends.wasm
t "ends, threads as it likes" "${build[@]}" $s/ends.rt out/ends.threads.wasm
options=(--library-crates core,os,access,heap,global,alloc,std)
for it in core os access heap global alloc std; do options+=(--interface ygg/build/$it.interface --codegen-interface ygg/build/$it.codegen-interface); done
for it in one report; do t "$it, rattle's step alone" rattle mir "${options[@]}" --crate-name $it --output out/$it.mir $s/$it.rt; done
echo "== in one process"
t "warm" node --experimental-strip-types --no-warnings $s/warm.mjs /work/ygg $s/one.rt $s/report.rt
ls -l out; gzip -k9 out/*.wasm; ls -l out/*.gz
echo "== imports"
for it in one report calculator ends ends.threads; do
  node -e 'const m = new WebAssembly.Module(fs.readFileSync(process.argv[1])); console.log(process.argv[1], JSON.stringify(WebAssembly.Module.imports(m).map((it) => `${it.module}.${it.name}:${it.kind}`)), JSON.stringify(WebAssembly.Module.exports(m).map((it) => it.name)))' out/$it.wasm
done

echo "== native"
l=/tree/rattle/library
library=(core=$l/core/src/lib.rt os=$l/os/src/lib.rt,core access=$l/access/src/lib.rt,core,os heap=$l/heap/src/lib.rt,core,access,os
  global=$l/global/src/lib.rt,core alloc=$l/alloc/src/lib.rt,core,global std=$l/std/src/lib.rt,core,access,alloc,global,heap,os)
native() { t "$1 native" rattle build --unproved --library-crates core,os,access,heap,global,alloc,std --crate-name "$1" --output "out/$1" "${library[@]}" "${@:2}"; }
native one one=$s/one.rt,core,std
native report report=$s/report.rt,core,std
native ends ends=$s/ends.rt,core,std
native native calculator=$s/calculator.rt,core,alloc native=$s/native.rt,core,std,calculator
ls -l out/one out/report out/native

echo "== the same output"
same() { # NAME NATIVE WASM INPUT
  "$2" < "$4" > out/a.txt 2> out/a.err; local status=$?
  text "$3" < "$4" > out/b.txt 2> out/b.err
  cmp out/a.txt out/b.txt && echo "$1: native status $status, $(wc -l < out/a.txt) lines the same, wasm $(tail -1 out/b.err)"
  diff out/a.err <(sed '$d' out/b.err) > /dev/null && echo "$1: the same on standard error" || { head -3 out/a.err; echo "beside"; head -3 out/b.err; }
}
same one out/one out/one.wasm /dev/null
same report out/report out/report.wasm $s/report.txt
same calculator out/native out/calculator.wasm $s/input.txt
echo "a 1 x" > bad.txt; same "report, bad input" out/report out/report.wasm bad.txt
echo "nan nan inf -inf 5e-324 1.7976931348623157e308" > nan.txt; same "report, odd floats" out/report out/report.wasm nan.txt
head -5 out/b.txt

echo "== ends: 256 MiB, 2 s, 1 MiB of output; native with 1 GiB and 5 s"
for it in overflow division index unwrap panic exit endless flood memory hoard recursion file network thread; do
  echo "-- $it"
  (ulimit -v 1048576; echo $it | timeout 5 out/ends 2>&1 | head -c 400 | head -4; echo "   native ends with ${PIPESTATUS[1]}")
  echo $it | text out/ends.wasm > out/e.txt 2> out/e.err
  echo "   wasm: $(wc -c < out/e.txt) bytes, $(head -c 300 out/e.txt | head -3 | tr '\n' '~') $(tail -c 600 out/e.err | tail -4 | tr '\n' '~')"
done
echo "== disk"
du -shL /tree/rattle/build/rattle /tree/rattle/library /tree/bin/node ygg/src ygg/host ygg/runtime ygg/build
for l in core os access heap global alloc std; do du -scL /tree/rattle/library/$l/src | tail -1; done
