#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

# ygg_programs.sh [PART]: run it by sandbox.sh, on the box of ygg.sh. ygg's own runner over the test programs of
# this repository, which compares status and output with what upstream expects. Then the failures, built natively.
set -uo pipefail
export RATTLE_HOME=/tree/rattle
rm -rf ygg; cp -r /tree/ygg ygg; chmod -R u+w ygg; mkdir -p ygg/build
/usr/bin/time -f "programs: %es wall, %Us user, %M KB" node --experimental-strip-types --no-warnings ygg/test/rattle-programs.ts "$@"
cut -c 1-300 ygg/build/failures.md | head -150
