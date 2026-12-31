#!/usr/bin/env python3
"""The libraries Wavy-Flo RS is built on, and the licence of each: public/THIRD-PARTY.md lists
them on the page, and resources/shipped/THIRD-PARTY.txt, which comes with the program, has the
licences' own words and who holds the rights, as most of them ask.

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
TEXTS = os.path.join(ROOT, "resources", "shipped", "THIRD-PARTY.txt")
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


TEXTS_HEAD = """THE WORK OF OTHERS IN WAVY-FLO RS

Wavy-Flo RS is free software under the GNU General Public License, version 3 or later
(LICENSE.txt). Its source: https://github.com/Kibo4aa/Wavy-Flo-Releases

It is built on what is listed here. Each part keeps its own licence, whose words follow
it. Where its author leaves a choice of licences, the one given here is the one it is
used under.

On Windows, vcruntime140.dll is Microsoft's, under its terms for redistributable files.
"""

MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""
# A licence's file, by its name.
NAMED = re.compile(r"(?i)^(licen[sc]e|copying|copyright|notice|unlicense)")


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


def one_line(text):
    return re.sub(r"\s+", " ", text).strip()


def words_of(p):
    """The licences a package goes by, each in its own words: the files it has of them. The MIT
    licence alone where that is one of a choice; that one with its authors' names where it brings
    no file; None for one that says Apache-2.0 and brings no file."""
    folder = os.path.dirname(p["manifest_path"])
    names = sorted(n for n in os.listdir(folder) if NAMED.match(n) and os.path.isfile(os.path.join(folder, n)))
    words = []
    for name in names:
        with open(os.path.join(folder, name), encoding="utf-8", errors="replace") as f:
            words.append(f.read().replace("\r\n", "\n").strip("\n"))
    licence = p["license"] or ""
    if "MIT" in licence and " AND " not in licence:
        mit = [w for w in words if one_line(MIT)[:52] in one_line(w)]
        if mit:
            return mit
        if not words:
            return ["Copyright (c) %s\n\n%s" % (", ".join(p["authors"]) or "the authors of " + p["name"], MIT)]
    return words or None


def texts(found):
    """THIRD-PARTY.txt: every licence once, under the names of all that go by it."""
    parts, order, apache = {}, [], []

    def put(words, name):
        key = one_line(words)
        if key not in parts:
            parts[key] = (words, [])
            order.append(key)
        parts[key][1].append(name)

    fonts = None
    for (name, version), (p, _) in sorted(found.items(), key=lambda f: (f[0][0].lower(), f[0][1])):
        if name == "epaint_default_fonts":
            fonts = os.path.join(os.path.dirname(p["manifest_path"]), "fonts")
        for words in words_of(p) or [None]:
            if words is None:
                apache.append("%s %s" % (name, version))
            else:
                put(words, "%s %s" % (name, version))
    put("Copyright (c) The Rust Project Contributors\n\n" + MIT, "Rust's standard library")
    # The letters of the window: a font's own words lie beside it.
    for font, words in (("Ubuntu Light", "UFL.txt"), ("Hack", "Hack-Regular.txt"), ("Noto Emoji", "OFL.txt"), ("emoji-icon-font", "emoji-icon-font-mit-license.txt"), ("egui-icons", "egui-icons.txt")):
        with open(os.path.join(fonts, words), encoding="utf-8", errors="replace") as f:
            put(f.read().replace("\r\n", "\n").strip("\n"), "the font " + font)
    # Those that only name the Apache License go under its own words, which others bring.
    whole = [k for k in order if "Apache License Version 2.0, January 2004" in k and "END OF TERMS AND CONDITIONS" in k]
    if apache:
        parts[max(whole, key=lambda k: len(parts[k][1]))][1].extend(apache)
    line = "=" * 80
    out = [TEXTS_HEAD]
    for key in order:
        words, names = parts[key]
        listed, row = [], ""
        for name in names:
            if row and len(row) + len(name) + 2 > 80:
                listed.append(row + ",")
                row = name
            else:
                row = row + ", " + name if row else name
        out.append("\n%s\n%s\n%s\n\n%s\n" % (line, "\n".join(listed + [row]), line, "\n".join(w.rstrip() for w in words.split("\n"))))
    with open(TEXTS, "w", encoding="utf-8", newline="\n") as f:
        f.write("".join(out))
    print("%s: %d licences, %d KB" % (os.path.relpath(TEXTS, ROOT), len(order), os.path.getsize(TEXTS) // 1000))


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
    texts(found)


if __name__ == "__main__":
    main()
