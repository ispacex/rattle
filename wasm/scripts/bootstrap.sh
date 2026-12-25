#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# bootstrap.sh CACHE [PHASE]: rattle/bootstrap.sh, but one that can stop and go on.
#
# The sources are copied to CACHE/tree, since antt's cache and the stage-1 work folder hold absolute paths.
# Every compiler step leaves a mark when it is done, so a run that was cut off repeats at most one step
# per core. PHASE is where to stop: antt, names, stage1, stage2, stage3, stage4 or stage5 (the default).
#
# JOBS and JOB_MEMORY (GiB) bound stage 1; JOBS also bounds the crates that are compiled at once later.

set -euo pipefail

cache=$1 phase=${2:-stage5}
here=$(realpath "$(dirname "$0")/../..")
export JOBS=${JOBS:-$(nproc)}
mkdir -p "$cache"
cache=$(realpath "$cache")
exec 9> "$cache/lock"
flock -n 9 || { echo "error: another run uses $cache" >&2; exit 1; }

# Only the parts that the bootstrap reads. A change in them starts it anew.
sources=(antt rattle x86-model)
sum=$(cd "$here" && find "${sources[@]}" -path rattle/build -prune -o -type f -print0 | sort -z | xargs -0 sha256sum | sha256sum | cut -d' ' -f1)
if [ "$(cat "$cache/sum" 2> /dev/null)" != "$sum" ]; then
  echo "new sources: $sum"
  rm -rf "$cache/tree" "$cache/marks"
  mkdir -p "$cache/tree"
  for it in "${sources[@]}"; do cp -a "$here/$it" "$cache/tree/"; done
  # The only change: a place to stop between two parts of stage 1, which need very different machines.
  sed -i 's|^# MIR, in batches of items\.$|[ "${STOP_AFTER:-}" != names ] \|\| { echo "stopped after names" >\&2; exit 75; }\n&|' \
    "$cache/tree/rattle/reference/stage0/stage0.sh"
  grep -q 'stopped after names' "$cache/tree/rattle/reference/stage0/stage0.sh"
  echo "$sum" > "$cache/sum"
fi
marks=$cache/marks
mkdir -p "$marks"
cd "$cache/tree/rattle"
mkdir -p build/stage{1..5}
source bootstrap/steps.sh
export ANTT_CACHE_DIR=$PWD/build/stage1/antt-cache

say() { echo "$(date -u +%FT%TZ) $*"; }

# once NAME COMMAND...: runs it unless it has finished before, and notes how long it took.
once() {
  local name=$1 start=$SECONDS
  shift
  [ ! -e "$marks/$name" ] || { say "$name: done before"; return 0; }
  say "$name: starts"
  "$@"
  echo "$((SECONDS - start)) s" > "$marks/$name"
  say "$name: $((SECONDS - start)) s"
}
stop_at() { [ "$phase" != "$1" ] || { say "stops after $1"; exit 0; }; }

# As in steps.sh, but a step that has finished isn't repeated.
eval "plain_$(declare -f step)"
step() {
  local mark
  mark=$marks/$(basename "$2").$(name "$3").$4
  [ ! -e "$mark" ] || return 0
  plain_step "$@"
  touch "$mark"
}
eval "plain_$(declare -f link)"
link() {
  [ ! -e "$marks/$(basename "$2").$3.linked" ] || return 0
  rm -f "$marks/$(basename "$2").$3.link"
  plain_link "$@"
  touch "$marks/$(basename "$2").$3.linked"
}

# As in steps.sh, but with at most JOBS crates in the background.
compile() {
  local crate job jobs=()
  for crate in $(crates "$3"); do
    echo "  $(name "$crate")"
    while [ "$(jobs -rp | wc -l)" -ge "$JOBS" ]; do sleep 0.2; done
    source_step "$1" "$2" "$crate" "${4:-object}" &
    jobs+=($!)
    source_step "$1" "$2" "$crate" interface &
    source_step "$1" "$2" "$crate" codegen-interface
    wait $!
  done
  for job in "${jobs[@]}"; do wait "$job"; done
}
nproc() { echo "$JOBS"; }

prepare() { generate_sources; bootstrap/mounts/generate.sh; }

once antt build_antt
once sources prepare
stop_at antt

names() {
  local code=0
  STOP_AFTER=names compile_with_antt build/stage1/bootstrap || code=$?
  [ $code = 75 ] || { echo "error: the names of stage 1 ended with $code" >&2; return 1; }
}
once names names
stop_at names
once stage1 compile_with_antt build/stage1/bootstrap
stop_at stage1

stage2() {
  compile_with_prover build/stage1/bootstrap build/stage2
  build_image
  link build/stage1/bootstrap build/stage2 rattle --image $image
}
once stage2 stage2
stop_at stage2

stage3() {
  optimize build/stage2/rattle build/stage3
  link build/stage2/rattle build/stage3 rattle --image $image
}
once stage3 stage3
stop_at stage3

optimized() {
  optimize "build/stage$(($1 - 1))/rattle" "build/stage$1" -O3 --profile compiler/cli/rattle/profile.txt
  link "build/stage$(($1 - 1))/rattle" "build/stage$1" rattle --image $image
}
once stage4 optimized 4
stop_at stage4
once stage5 optimized 5
diff --recursive --brief build/stage4 build/stage5
install build/stage5/rattle build/rattle
sha256sum build/rattle
