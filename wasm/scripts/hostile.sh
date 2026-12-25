#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# Run it by sandbox.sh, on the box of ygg.sh, after ygg_snippets.sh: what sources can do to the compiler, and what
# plain Rattle does without its proofs.
set -uo pipefail
export RATTLE_HOME=/tree/rattle
rm -rf hostile; mkdir -p hostile; cd hostile
D='#![dialect(Rust)]'
echo "secret of the machine" > /tmp/secret
printf '%s\nfn main() { println!("{}", include_str!("/tmp/secret")); }\n' "$D" > include.rt
printf '%s\n#[path = "/tmp/secret"]\nmod secret;\nfn main() {}\n' "$D" > path.rt
printf '%s\nfn main() { println!("{:?}", option_env!("HOME")); }\n' "$D" > env.rt
printf '%s\nconst X: u64 = { let mut i = 0u64; loop { i = i.wrapping_add(1); if i == u64::MAX { break; } } i };\nfn main() { println!("{}", X); }\n' "$D" > constant.rt
printf '%s\nfn f<T: Copy>(n: u32, x: T) -> u32 { if n == 0 { 0 } else { f(n - 1, (x, x)) } }\nfn main() { println!("{}", f(3, 1u8)); }\n' "$D" > types.rt
printf '%s\nmacro_rules! m { ($($x:tt)*) => { m!($($x)* $($x)*) } }\nfn main() { m!(a b); }\n' "$D" > macros.rt
printf '%s\nstatic BIG: [u8; 1 << 30] = [1; 1 << 30];\nfn main() { println!("{}", BIG[5]); }\n' "$D" > data.rt
printf 'fn add(a: u32, b: u32) -> u32 { a + b }\nfn main() { println!("{}", add(std::hint::black_box(4294967295), 1)); }\n' > plain.rt
printf 'fn at(a: &[u32], i: usize) -> u32 { a[i] }\nfn main() { println!("{}", at(&[1, 2, 3], std::hint::black_box(1000))); }\n' > plain_index.rt
l=/tree/rattle/library
library=(core=$l/core/src/lib.rt os=$l/os/src/lib.rt,core access=$l/access/src/lib.rt,core,os heap=$l/heap/src/lib.rt,core,access,os
  global=$l/global/src/lib.rt,core alloc=$l/alloc/src/lib.rt,core,global std=$l/std/src/lib.rt,core,access,alloc,global,heap,os)
for it in include path env constant types macros data plain plain_index; do
  echo "== $it"
  /usr/bin/time -f "  %es, %M KB" timeout 20 node --max-old-space-size=1500 --experimental-strip-types --no-warnings ../ygg/src/cli.ts build $it.rt $it.wasm 2>&1 | cut -c 1-240 | head -8
  [ -f $it.wasm ] && node /tree/wasm/snippets/text.mjs /work/ygg/host/host.js $it.wasm < /dev/null 2>&1 | cut -c 1-300 | head -5
done
for it in plain plain_index; do
  rattle build --unproved --library-crates core,os,access,heap,global,alloc,std --crate-name $it --output $it "${library[@]}" $it=$it.rt,core,std 2> /dev/null
  echo "$it native:"; ./$it; echo "status $?"
done

echo "== the two of upstream's tests that failed, built natively, in this sandbox"
for it in std/tests/system/no_descriptors:no_descriptors:src/main.rt ../tests/library/net:options:options.rt; do
  IFS=: read -r folder name root <<< "$it"
  rattle build --unproved --library-crates core,os,access,heap,global,alloc,std --crate-name $name --output $name "${library[@]}" $name=$l/$folder/$root,core,std 2> /dev/null
  timeout 20 ./$name > $name.out 2> $name.err; echo "$name: native status $?"
  timeout 60 node --experimental-strip-types --no-warnings ../ygg/src/cli.ts run $l/$folder/$root > $name.wasm.out 2> $name.wasm.err; echo "$name: wasm status $?"
  expected=$(ls $l/$folder/$name.stdout $l/$folder/*.stdout $l/$folder/expected.txt 2> /dev/null | head -1); echo "expected in $expected"
  ulimit -n; echo "-- native beside what is expected"; diff $name.out "$expected" | head; head -c 600 $name.wasm.err; echo "-- wasm beside what is expected"; diff $name.wasm.out "$expected" | head
done
