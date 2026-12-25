#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# tree.sh CACHE COMMIT: fetches one commit of this repository into CACHE/src, for a build machine that got
# only this folder. COMMIT is a full sha, which git checks.

set -euo pipefail
[[ $2 =~ ^[0-9a-f]{40}$ ]] || { echo "error: not a full sha: $2" >&2; exit 1; }
mkdir -p "$1/src"
cd "$1/src"
[ -d .git ] || git init -q
[ "$(git rev-parse -q --verify HEAD || true)" != "$2" ] || { git status --short | head; exit 0; }
git fetch -q --depth 1 https://github.com/ispacex/rattle.git "$2"
git checkout -q --force "$2"
git log -1 --format='tree: %H'
