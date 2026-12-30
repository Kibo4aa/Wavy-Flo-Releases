#!/usr/bin/env python3
"""public/THIRD-PARTY.md: the libraries Wavy-Flo RS is built on, and the licence of each.

    python3 installer/third_party.py

Read from Cargo itself (`cargo metadata`, for Windows and for a Mac): what goes into the
program or builds it, not what its tests alone use. Run it again when Cargo.lock changes.
A licence that is not on the list below stops it: whether that one may go into a program
under the GPL is for somebody to look at first.
"""

import json
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "public", "THIRD-PARTY.md")
SYSTEMS = [("Windows", "x86_64-pc-windows-msvc"), ("Mac", "aarch64-apple-darwin")]
# What may be part of a program under the GPL, version 3 or later.
FINE = {
    "MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Zlib", "Unlicense", "0BSD", "BSL-1.0", "CC0-1.0",
    "Unicode-3.0", "Unicode-DFS-2016", "OFL-1.1", "Ubuntu-font-1.0", "GPL-2.0-only", "MIT-0",
}

HEAD = """# Third-party software

Wavy-Flo RS is built on the following work by others. Each part keeps its own licence;
all of them may be part of a program under the GNU General Public License, version 3.

## In the program and beside it

| Part | Used for | Licence |
|---|---|---|
| [Rust](https://www.rust-lang.org/)'s standard library | the whole program | MIT or Apache-2.0 |
| Ubuntu Light, Hack, Noto Emoji and emoji-icon-font, which come with [egui](https://github.com/emilk/egui) | the letters and signs of the window | Ubuntu font licence, MIT and Bitstream Vera, OFL-1.1, MIT |
| Microsoft Visual C++ runtime (`vcruntime140.dll`) | installed beside the program on Windows | Microsoft's redistributable terms |

FFmpeg does not come with Wavy-Flo. It is run as a program of its own when you choose one: see
[third_party/FFMPEG.md](third_party/FFMPEG.md).

The host for [OpenFX](https://openeffects.org/) plug-ins (`rust/wavy_ofx`) is written from the
OpenFX API, which is under the BSD-3-Clause licence, and holds none of its files.

## Libraries (Rust crates)

"""


def packages(target):
    """What goes into the program for `target`: every package its own ones ask for, but not for tests."""
    done = subprocess.run(
        ["cargo", "metadata", "--offline", "--locked", "--format-version", "1", "--filter-platform", target],
        cwd=os.path.join(ROOT, "rust"), stdout=subprocess.PIPE)
    if done.returncode:
        sys.exit("cargo metadata failed for " + target)
    told = json.loads(done.stdout.decode("utf-8"))
    by_id = {p["id"]: p for p in told["packages"]}
    nodes = {n["id"]: n for n in told["resolve"]["nodes"]}
    left, seen = list(told["workspace_members"]), set()
    while left:
        at = left.pop()
        if at in seen:
            continue
        seen.add(at)
        for d in nodes[at]["deps"]:
            if any(kind["kind"] != "dev" for kind in d["dep_kinds"]):
                left.append(d["pkg"])
    return [by_id[i] for i in seen if by_id[i]["source"]]


def main():
    found = {}
    for name, target in SYSTEMS:
        for p in packages(target):
            found.setdefault((p["name"], p["version"]), (p, []))[1].append(name)
    lines, odd = [], []
    for (name, version), (p, systems) in sorted(found.items(), key=lambda f: (f[0][0].lower(), f[0][1])):
        licence = (p["license"] or "").replace("/", " OR ")
        licence = re.sub(r"\s+", " ", licence)
        words = set(re.findall(r"[A-Za-z0-9.\-]+", licence)) - {"OR", "AND", "WITH", "LLVM-exception"}
        if not words or words - FINE:
            odd.append("%s %s: %s" % (name, version, licence or p["license_file"]))
        where = "both" if len(systems) == len(SYSTEMS) else systems[0]
        link = "[%s](%s)" % (name, p["repository"]) if p["repository"] else name
        lines.append("| %s | %s | %s | %s |" % (link, version, licence, where))
    if odd:
        sys.exit("Licences to look at first:\n  " + "\n  ".join(odd))
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    with open(OUT, "w", encoding="utf-8", newline="\n") as f:
        f.write(HEAD + "%d of them, from [crates.io](https://crates.io/), as `rust/Cargo.lock` lists them.\n\n" % len(lines))
        f.write("| Library | Version | Licence | In the program for |\n|---|---|---|---|\n" + "\n".join(lines) + "\n")
    print("%s: %d libraries" % (os.path.relpath(OUT, ROOT), len(lines)))


if __name__ == "__main__":
    main()
