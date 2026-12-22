#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""How much of Buzón's code still comes from the imported client.

Counts, per folder, the Rust and CSS lines that git blame still attributes to
the two import commits. Lines moved or copied between files keep their origin
(-M -C), so moving old code does not count as rewriting it. See docs/REWRITE.md.
"""

import collections
import pathlib
import subprocess

IMPORTS = ("2133540", "64355ab")
ROOT = pathlib.Path(__file__).resolve().parent.parent


def git(*args):
    return subprocess.check_output(
        ["git", "-C", str(ROOT), *args], text=True, errors="replace"
    )


def main():
    total, imported = collections.Counter(), collections.Counter()
    for path in git("ls-files", "src", "crates", "build.rs").split():
        if not path.endswith((".rs", ".css")):
            continue
        parts = path.split("/")
        area = "/".join(parts[:2]) if len(parts) > 2 else path
        commit = ""
        for line in git("blame", "--line-porcelain", "-w", "-M", "-C", "--", path).split("\n"):
            head = line.split(" ", 1)[0]
            if len(head) == 40:
                commit = head
            elif line.startswith("\t"):
                total[area] += 1
                imported[area] += commit.startswith(IMPORTS)
    for area, lines in total.most_common():
        print(f"{area:28} {lines:7} lines  {100 * imported[area] / lines:5.1f}% imported")
    everything, old = sum(total.values()), sum(imported.values())
    print(f"{'total':28} {everything:7} lines  {100 * old / everything:5.1f}% imported ({old})")


if __name__ == "__main__":
    main()
