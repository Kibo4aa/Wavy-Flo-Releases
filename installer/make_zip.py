#!/usr/bin/env python3
"""Wavy-Flo RS for Windows with nothing to install: a .zip to unpack and open.

    py -3.12 installer/make_msi.py --zip       # beside the .msi, from the same files
    python3 installer/make_zip.py --program "<a folder with the program>"

writes dist/Wavy-Flo-RS-<version>-win64.zip: one folder, Wavy-Flo RS, holding
all the .msi installs, file for file, and the licence. --program is a folder
laid out that way: one the .msi installed, or what make_msi.py lays out.

The program in it is called Wavy-Flo.exe (the .msi's is Wavy-Flo-RS.exe). A
copy unpacked from a .zip is updated from the next one, unpacked over its
folder, and then opened again under the name it had. The C++ program, which is
Wavy-Flo.exe, does just the same (source/src/updater.cpp in the branch cpp of
Kibo4aa/Wavy-Flo-Releases), so this .zip updates that one too. The name must
never change: a copy would go on opening the program it had before.

Every file is dated the moment the .zip is made. Both updaters copy with
robocopy, which leaves out a file as large and as old as the one that is there:
given one date in every version, an effect pack no larger than the last would
stay the last one.
"""

import argparse
import fnmatch
import os
import re
import sys
import time
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FOLDER = "Wavy-Flo RS"
EXE = "Wavy-Flo.exe"
INSTALLED_EXE = "Wavy-Flo-RS.exe"
# What the program writes beside itself, which is nobody else's.
WRITTEN = ["wavy-flo-log*", "crash-report*", "script-self-test-run.txt"]


def name_of(version):
    return f"Wavy-Flo-RS-{version}-win64.zip"


def files_of(program):
    """{its place in the folder: the file} of all that goes in."""
    found = {}
    for folder, _, names in os.walk(program):
        for name in names:
            path = os.path.join(folder, name)
            place = os.path.relpath(path, program).replace(os.sep, "/")
            if any(fnmatch.fnmatch(name.lower(), pattern) for pattern in WRITTEN):
                continue
            if place.lower().startswith("tools/ffmpeg/"):
                sys.exit(f"{program} has FFmpeg in it, and FFmpeg goes out only with its source: make it without --ffmpeg.")
            found[EXE if place == INSTALLED_EXE else place] = path
    if EXE not in found or not any(place.startswith("effects/") for place in found):
        sys.exit(f"No {INSTALLED_EXE} with its effects in {program}.")
    found["LICENSE.txt"] = os.path.join(ROOT, "LICENSE")
    return found


def write(program, out):
    """The .zip of the program laid out in `program`; its file count."""
    found, now = files_of(program), time.localtime()[:6]
    with zipfile.ZipFile(out, "w") as z:
        for place in sorted(found):
            entry = zipfile.ZipInfo(f"{FOLDER}/{place}", now)
            entry.external_attr = 0o644 << 16
            with open(found[place], "rb") as f:
                z.writestr(entry, f.read(), zipfile.ZIP_DEFLATED, 9)
    with zipfile.ZipFile(out) as z:
        if z.testzip():
            sys.exit(f"{out} did not come out whole.")
    return len(found)


def main():
    parser = argparse.ArgumentParser(description="Makes the .zip of Wavy-Flo RS for Windows, with nothing to install.")
    parser.add_argument("--program", required=True, help="a folder with the program as the .msi installs it")
    parser.add_argument("--version", help="its version (default: rust/wavy_app/Cargo.toml's)")
    parser.add_argument("--out", default=os.path.join(ROOT, "dist"), help="the folder the .zip is written to")
    args = parser.parse_args()
    if not args.version:
        with open(os.path.join(ROOT, "rust", "wavy_app", "Cargo.toml"), encoding="utf-8") as f:
            args.version = re.search(r'^version\s*=\s*"(\d+\.\d+\.\d+)"', f.read(), re.M).group(1)
    os.makedirs(args.out, exist_ok=True)
    out = os.path.join(args.out, name_of(args.version))
    count = write(args.program, out)
    print(f"{out}\n{FOLDER} {args.version}: {count} files, {os.path.getsize(out) / (1024 * 1024):.1f} MB, nothing to install")


if __name__ == "__main__":
    main()
