# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

"""programs.py RATTLE FOLDER...: the `program_test`s that need no crate but the library's, a line each:

NAME ROOT STATUS OUTPUT ARGUMENTS
"""

import ast
import glob
import sys
from pathlib import Path

LIBRARY = {"//library/std", "//library/core", "//library/alloc"}
NOT_RUN = {"input", "variables", "signal", "ulimits", "loopback", "processor", "features", "edition"}

rattle = Path(sys.argv[1])
skipped = 0
for folder in sys.argv[2:]:
    for build in sorted(rattle.glob(f"{folder}/**/BUILD.bazel")):
        for node in ast.walk(ast.parse(build.read_text())):
            if not (isinstance(node, ast.Call) and getattr(node.func, "id", "") == "program_test"):
                continue
            try:
                it = {word.arg: ast.literal_eval(word.value) for word in node.keywords}
            except ValueError:
                skipped += 1
                continue
            here = build.parent
            root = next((r for r in [it.get("root"), "src/main.rt"] if r and (here / r).exists()), None)
            output = it.get("output")
            if root is None or NOT_RUN & it.keys() or not set(it.get("deps", [])) <= LIBRARY \
                    or output and not (here / output).exists():
                skipped += 1
                continue
            name = f"{here.relative_to(rattle)}/{it['name']}"
            print(name, (here / root).relative_to(rattle), it.get("status", 0),
                  (here / output).relative_to(rattle) if output else "/dev/null", *it.get("arguments", []), sep="\t")
print(f"{skipped} program_tests need more than that", file=sys.stderr)
