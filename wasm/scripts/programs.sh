#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# programs.sh COMPILER RATTLE OUT [FILTER]: compiles Rattle's own test programs to WebAssembly, and compares
# what they print and their status with what the tests expect, which no compiler here has written.
# COMPILER is `rattle`, or stage 1 of the bootstrap. OUT keeps the MIR, by the source's hash.

set -uo pipefail
here=$(realpath "$(dirname "$0")/..")
export compiler=$(realpath "$1") rattle=$(realpath "$2") out=$(realpath -m "$3") here
export emitter=${EMITTER:?the program rattle-wasm} timeout=${TIMEOUT:-120}
mkdir -p "$out/library"

export crates=core,os,access,heap,global,alloc,std
declare -A below=([core]="" [os]=core [access]="core os" [heap]="core os" [global]=core [alloc]="core global"
  [std]="core os access heap global alloc")
for crate in ${crates//,/ }; do
  own=$out/library/$crate
  options=()
  for it in ${below[$crate]}; do
    options+=(--interface "$out/library/$it.interface" --codegen-interface "$out/library/$it.codegen-interface")
  done
  for step in interface codegen-interface mir; do
    [ -s "$own.$step" ] || (cd "$rattle" && /usr/bin/time -f "$crate $step %es %MKB" "$compiler" $step --library-crates $crates \
      --crate-name $crate --output "$own.$step" "${options[@]}" library/$crate/src/lib.rt) || exit
  done
done

one() {
  IFS=$'\t' read -r name root status output arguments <<< "$1"
  own=$out/programs/${name//\//.}
  mkdir -p "$out/programs"
  options=()
  for it in ${crates//,/ }; do
    options+=(--interface "$out/library/$it.interface" --codegen-interface "$out/library/$it.codegen-interface")
  done
  if [ ! -s "$own.mir" ]; then
    (cd "$rattle" && "$compiler" mir --library-crates $crates --crate-name program --output "$own.mir" \
      "${options[@]}" "$root") > "$own.compiling" 2>&1 || { echo "uncompiled $name"; return; }
  fi
  "$emitter" --main program --output "$own.wasm" "$out"/library/{core,os,access,heap,global,alloc,std}.mir "$own.mir" \
    > "$own.emitting" 2>&1 || { echo "unemitted $name $(grep -m1 -E 'panicked|error|^[a-z]' -A1 "$own.emitting" | tr '\n' ' ' | cut -c 1-200)"; return; }
  rm -rf "$own.scratch"; mkdir "$own.scratch"
  IFS=$'\t' read -ra words <<< "${arguments:-$own.scratch}"
  (cd "$rattle" && timeout "$timeout" node --stack-size=3900 "$here/run.mjs" "$own.wasm" "${words[@]}" \
    < /dev/null > "$own.printed" 2> "$own.stderr")
  got=$?
  # A program that panics or overflows dies of a signal, which the host has none of.
  case $status in 132|133) status=134 ;; esac
  why=$(grep -hm1 -E "aborted|Error|missing" "$own.stderr" | cut -c 1-160)
  if [ $got != "$status" ]; then echo "status $got $name $why $(grep -m1 missing "$own.emitting")"
  elif ! cmp -s "$rattle/${output#/dev/null}" "$own.printed" && ! { [ "$output" = /dev/null ] && [ ! -s "$own.printed" ]; }; then echo "output $name"
  else echo "passed $name"; fi
}
export -f one
python3 "$here/scripts/programs.py" "$rattle" tests | grep -E "${4:-.}" |
  xargs -d '\n' -P "${JOBS:-2}" -I{} bash -c 'one "$1"' _ {} > "$out/results"
sort "$out/results" | grep -v ^passed
cut -d ' ' -f 1 "$out/results" | sort | uniq -c
