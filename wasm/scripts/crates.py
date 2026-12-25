# SPDX-License-Identifier: Apache-2.0
# Added in the ispacex/rattle fork; not part of the upstream release.

"""crates.py RATTLE LABEL: a Bazel crate and all those below it as `rattle build` takes them, NAME=ROOT,DEPENDENCY..

It reads the BUILD files, so that a build needs no Bazel. ROOT is relative to RATTLE.
"""

import ast
import sys
from pathlib import Path

rattle, top = Path(sys.argv[1]), sys.argv[2]


def value(node, names):
    if isinstance(node, ast.Name):
        return names.get(node.id)
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.Add):
        a, b = value(node.left, names), value(node.right, names)
        return a + b if a is not None and b is not None else a or b
    try:
        return ast.literal_eval(node)
    except ValueError:
        return None


def rule(label):
    folder, _, name = label.removeprefix("//").partition(":")
    name = name or folder.split("/")[-1]
    tree = ast.parse((rattle / folder / "BUILD.bazel").read_text())
    names = {}
    for it in tree.body:
        if isinstance(it, ast.Assign):
            names[it.targets[0].id] = value(it.value, names)
        if isinstance(it, ast.Expr) and isinstance(it.value, ast.Call):
            words = {word.arg: value(word.value, names) for word in it.value.keywords}
            if words.get("name") == name:
                return folder, name, words
    sys.exit(f"no rule {label}")


seen = {}


def visit(label):
    if label in seen:
        return
    folder, name, words = rule(label)
    seen[label] = None
    below = [] if label == "//library/core" else ["//library/core"]
    for it in words.get("deps") or []:
        if it.startswith(":"):
            it = f"//{folder}{it}"
        below.append(it)
    for it in below:
        visit(it)
    roots = [words["root"]] if words.get("root") else ["src/lib.rt", "src/main.rt"]
    root = next((f"{at}{folder}/{r}" for r in roots for at in ["", "build/"] if (rattle / at / folder / r).exists()), None)
    del seen[label]
    seen[label] = (name, root, [rule(it)[1] for it in dict.fromkeys(below)])


visit(top)
for label, (name, root, below) in seen.items():
    if root is None:
        print(f"{label} has no source: it is generated", file=sys.stderr)
    print(",".join([f"{name}={root}", *below]))
