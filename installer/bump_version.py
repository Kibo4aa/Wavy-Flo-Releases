#!/usr/bin/env python3
"""Raises Wavy-Flo RS's version: the one the program says it is, the
installer carries and the updater compares (rust/wavy_app/Cargo.toml).

    py -3 installer/bump_version.py patch     # 0.51.0 -> 0.51.1
    py -3 installer/bump_version.py minor     # 0.51.1 -> 0.52.0
    py -3 installer/bump_version.py major     # 0.52.0 -> 1.0.0
    py -3 installer/bump_version.py 1.2.3     # as written, if higher

Build after it (sh rust/build.sh): the version is built into the program,
and installer/publish_release.py will not publish a build without it.
"""

import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CARGO = os.path.join(ROOT, "rust", "wavy_app", "Cargo.toml")
# The same program's package for an iPad: it says there which version it is.
IPAD = os.path.join(ROOT, "rust", "wavy_touch", "Cargo.toml")
# What Windows Installer can tell apart: major and minor to 255, the third to 65535.
MOST = (255, 255, 65535)


def raised(now, how):
    """The version after `now` as `how` says; exits when it cannot be."""
    major, minor, patch = now
    if how == "patch":
        new = (major, minor, patch + 1)
    elif how == "minor":
        new = (major, minor + 1, 0)
    elif how == "major":
        new = (major + 1, 0, 0)
    elif re.fullmatch(r"\d+\.\d+\.\d+", how):
        new = tuple(int(n) for n in how.split("."))
        if new <= now:
            sys.exit(f"{how} is not above {'.'.join(map(str, now))}.")
    else:
        sys.exit(__doc__)
    if any(n > most for n, most in zip(new, MOST)):
        sys.exit(f"{'.'.join(map(str, new))} is more than an installer can carry (at most 255.255.65535).")
    return new


def written(path):
    """A package's own words, and where its version stands in them."""
    with open(path, encoding="utf-8", newline="") as f:
        text = f.read()
    found = re.search(r'^version\s*=\s*"(\d+)\.(\d+)\.(\d+)"', text, re.M)
    if not found:
        sys.exit(f"No version in {path}")
    return text, found


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    text, found = written(CARGO)
    now = tuple(int(n) for n in found.groups())
    new = raised(now, sys.argv[1])
    for path in (CARGO, IPAD):
        text, found = written(path)
        text = text[:found.start(1)] + ".".join(map(str, new)) + text[found.end(3):]
        with open(path, "w", encoding="utf-8", newline="") as f:
            f.write(text)
    print(f"Wavy-Flo RS {'.'.join(map(str, now))} -> {'.'.join(map(str, new))}. Build it now: sh rust/build.sh")


if __name__ == "__main__":
    main()
