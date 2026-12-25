#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# sandbox.sh TREE WORK COMMAND...: runs a program that we haven't built. It sees the system's programs and TREE,
# read-only at /tree, and may only write to WORK, at /work, where it starts. It has no network, home or variables.

set -euo pipefail
tree=$(realpath "$1") work=$(realpath "$2")
libraries=()
for it in /lib /lib32 /lib64 /libx32; do
  if [ -L "$it" ]; then libraries+=(--symlink "$(readlink "$it")" "$it")
  elif [ -d "$it" ]; then libraries+=(--ro-bind "$it" "$it"); fi
done
[ -L /bin ] && bin=(--symlink "$(readlink /bin)" /bin) || bin=(--ro-bind /bin /bin)
exec bwrap --unshare-all --die-with-parent --new-session --clearenv \
  --setenv PATH /tree/bin:/usr/bin:/bin --setenv LC_ALL C --setenv HOME /work \
  --ro-bind /usr /usr "${libraries[@]}" "${bin[@]}" --proc /proc --dev /dev --tmpfs /tmp \
  --ro-bind "$tree" /tree --bind "$work" /work --chdir /work "${@:3}"
