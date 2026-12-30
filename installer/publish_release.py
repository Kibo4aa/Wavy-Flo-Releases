#!/usr/bin/env python3
"""Publishes a version of Wavy-Flo RS for its updater.

    py -3 installer/bump_version.py patch          # a new version...
    sh rust/build.sh                                 # ...built
    py -3.12 installer/publish_release.py --notes notes.md
    py -3.12 installer/publish_release.py --folder "D:/Wavy-Flo updates"

Wavy-Flo RS asks, as it opens and from Help > Check for Updates, whether a
newer version is out: by default the latest release of
Kibo4aa/Wavy-Flo-Releases, or whatever Help > Update Address names. Its
Update panel shows the notes, downloads the .msi, checks it arrived whole
(SHA-256), and closes; the .msi installs over it and Wavy-Flo opens again.

A GitHub release: the .msi made from the release build (make_msi.py), the .zip
of the same files with nothing to install (make_zip.py), and what --with names
beside them (the Mac's .dmg), tagged v<version>, titled "Wavy-Flo RS
<version>", its notes ending in the .msi's SHA-256. The releases repository must
be there already (it is public, so it is made by hand, never here), hold the
version's source (publish_source.py --push), and the version newer than its
latest.

It is published as a version to try, which nobody is offered, unless --latest
says otherwise. Then it is offered to everybody who asks there, and the C++
program (0.43.1 and before) asks there too: it takes the .zip, unpacks it over
itself and opens its Wavy-Flo.exe again, which then is this program
(make_zip.py). It cannot install a .msi: it would close, and nothing would
follow. So no release here goes without the .zip. Versions of this one up to
0.57.0 ask Kibo4aa/Wavy-Flo-RS-Releases: --repo puts it there as well, the .zip
too, for a copy unpacked from one is updated from the next.

A folder: the .msi copied there with versions.json beside it, which lists
every version put there; Help > Update Address can name the folder (a
network drive, or a place to try an update before publishing it).

The version is the program's own (rust/wavy_app/Cargo.toml, raised with
bump_version.py), and the build must carry it: one built before the version
was raised is not published. --dry-run says what would be done, and does none
of it.

The installer published carries no FFmpeg (make_msi.py without --ffmpeg), and
one that does is refused: an FFmpeg goes out only with its exact
corresponding source beside it (tools/ffmpeg/INSTALL-MANIFEST.json).
"""

import argparse
import fnmatch
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, HERE)
import make_msi  # noqa: E402  (beside this file)
import make_zip  # noqa: E402

REPO = "Kibo4aa/Wavy-Flo-Releases"


def version_key(version):
    return tuple(int(n) for n in re.findall(r"\d+", version))


def sha256_of(path):
    digest = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def gh():
    """GitHub's command line, where it is."""
    found = shutil.which("gh")
    if found:
        return found
    usual = r"C:\Program Files\GitHub CLI\gh.exe"
    if os.path.isfile(usual):
        return usual
    sys.exit("GitHub CLI (gh) is not installed: https://cli.github.com, then gh auth login.")


def check_built(version, program):
    """The release build is there and carries `version`."""
    exe = os.path.join(program, make_msi.EXE)
    if not os.path.isfile(exe):
        sys.exit(f"No {exe}: build first (sh rust/build.sh).")
    with open(exe, "rb") as f:
        if version.encode() not in f.read():
            sys.exit(f"{exe} does not carry version {version}: build it after raising the version (sh rust/build.sh).")


def carries_ffmpeg(msi):
    """Whether FFmpeg is in the .msi (make_msi.py --ffmpeg): an installer for
    its maker's computer, not one to publish."""
    db = make_msi.msilib.OpenDatabase(msi, make_msi.msilib.MSIDBOPEN_READONLY)
    view = db.OpenView("SELECT `FileName` FROM `File`")
    view.Execute(None)
    try:
        while True:
            record = view.Fetch()
            if record is None:
                return False
            name = record.GetString(1).split("|")[-1].lower()
            if any(fnmatch.fnmatch(name, pattern.lower()) for pattern in make_msi.FFMPEG_FILES):
                return True
    finally:
        view.Close()
        del db


def make_installer(args, version):
    """The .msi of this version, without FFmpeg, and the .zip of the same files: made now from the
    release build, or the ones already made after it."""
    out = os.path.join(ROOT, "dist")
    msi = os.path.join(out, f"Wavy-Flo-RS-{version}-x64.msi")
    packed = os.path.join(out, make_zip.name_of(version))
    exe = os.path.join(args.program, make_msi.EXE)
    if args.reuse_msi and all(os.path.isfile(f) and os.path.getmtime(f) >= os.path.getmtime(exe) for f in (msi, packed)) and not carries_ffmpeg(msi):
        return msi, packed
    if args.dry_run:
        print(f"Would make {msi} and {packed} (installer/make_msi.py --no-ffmpeg --zip).")
        return msi, packed
    made = subprocess.run([sys.executable, os.path.join(HERE, "make_msi.py"), "--program", args.program, "--no-ffmpeg", "--zip", "--out", out])
    if made.returncode != 0 or not os.path.isfile(msi) or not os.path.isfile(packed):
        sys.exit("The installer could not be made.")
    return msi, packed


def notes_of(args, version):
    if args.notes:
        with open(args.notes, encoding="utf-8") as f:
            return f.read().strip()
    return args.notes_text.strip() if args.notes_text else f"Wavy-Flo RS {version}."


def publish_folder(folder, version, msi, notes, sha, dry_run):
    """The .msi copied into `folder` and listed in its versions.json."""
    name = os.path.basename(msi)
    listed_path = os.path.join(folder, "versions.json")
    listed = {"versions": []}
    if os.path.isfile(listed_path):
        with open(listed_path, encoding="utf-8") as f:
            listed = json.load(f)
    versions = [v for v in listed.get("versions", []) if v.get("version") != version]
    versions.append({"version": version, "url": name, "sha256": sha, "size": os.path.getsize(msi) if os.path.isfile(msi) else 0, "notes": notes})
    versions.sort(key=lambda v: version_key(v.get("version", "0")))
    if dry_run:
        print(f"Would copy {msi} to {folder} and list {version} in {listed_path}.")
        return
    os.makedirs(folder, exist_ok=True)
    shutil.copy2(msi, os.path.join(folder, name))
    with open(listed_path, "w", encoding="utf-8") as f:
        json.dump({"versions": versions}, f, indent=2, ensure_ascii=False)
        f.write("\n")
    print(f"{version} put in {folder}. Help > Update Address: {folder}")


def publish_github(repo, version, files, notes, sha, latest_too, dry_run):
    """A release of `repo` tagged v<version> carrying the .msi, the .zip and what goes with them:
    one to try, or with `latest_too` the one everybody is offered."""
    command = gh()
    tag = f"v{version}"
    if subprocess.run([command, "repo", "view", repo, "--json", "name"], capture_output=True).returncode != 0:
        sys.exit(
            f"The releases repository {repo} is not there (or this account cannot see it). It is public, so it is made\n"
            f"by hand, once, with a first commit for the tags to stand on:\n"
            f"gh repo create {repo} --public --add-readme --description \"Wavy-Flo RS downloads and updates\""
        )
    if subprocess.run([command, "release", "view", tag, "--repo", repo], capture_output=True).returncode == 0:
        sys.exit(f"{tag} is already published in {repo}: raise the version first (installer/bump_version.py).")
    latest = subprocess.run([command, "release", "view", "--repo", repo, "--json", "tagName", "--jq", ".tagName"], capture_output=True, text=True)
    if latest.returncode == 0 and latest.stdout.strip() and version_key(latest.stdout.strip()) >= version_key(version):
        sys.exit(f"{repo} already has {latest.stdout.strip()}, not older than {version}: raise the version first.")
    with tempfile.NamedTemporaryFile("w", suffix=".md", delete=False, encoding="utf-8") as f:
        f.write(f"{notes}\n\n---\nSHA-256: {sha}\n")
        notes_file = f.name
    offered = ["--latest"] if latest_too else ["--prerelease", "--latest=false"]
    create = [command, "release", "create", tag, *files, "--repo", repo, "--title", f"Wavy-Flo RS {version}", "--notes-file", notes_file, *offered]
    if dry_run:
        print("Would run: " + " ".join(f'"{a}"' if " " in a else a for a in create))
        os.unlink(notes_file)
        return
    done = subprocess.run(create)
    os.unlink(notes_file)
    if done.returncode != 0:
        sys.exit("Publishing failed.")
    print(f"Published: https://github.com/{repo}/releases/tag/{tag}")


def main():
    parser = argparse.ArgumentParser(description="Publishes a version of Wavy-Flo RS for its updater.")
    parser.add_argument("--notes", help="a Markdown file of what is new")
    parser.add_argument("--notes-text", help="what is new, written here")
    parser.add_argument("--repo", default=REPO, help=f"the releases repository (default {REPO})")
    parser.add_argument("--with", dest="beside", action="append", default=[], metavar="FILE", help="a file published beside them: the Mac's .dmg (may be given again)")
    parser.add_argument("--latest", action="store_true", help="offer it to everybody whose Wavy-Flo looks for updates there, not as a version to try")
    parser.add_argument("--folder", help="put it in this folder (versions.json) instead of a GitHub release")
    parser.add_argument("--program", default=os.path.join(ROOT, "rust", "target", "release"), help="the release build's folder")
    parser.add_argument("--reuse-msi", action="store_true", help="the .msi and .zip in dist, if made after the build, instead of making them again")
    parser.add_argument("--dry-run", action="store_true", help="say what would be done, and do none of it")
    args = parser.parse_args()
    missing = [f for f in args.beside if not os.path.isfile(f)]
    if missing:
        sys.exit("Not there: " + ", ".join(missing))
    version = make_msi.version_of()
    check_built(version, args.program)
    msi, packed = make_installer(args, version)
    if not args.dry_run and carries_ffmpeg(msi):
        sys.exit(f"{msi} has FFmpeg in it, and FFmpeg goes out only with its source: make it without --ffmpeg.")
    sha = sha256_of(msi) if os.path.isfile(msi) else "(made when it is run)"
    notes = notes_of(args, version)
    if args.folder:
        publish_folder(args.folder, version, msi, notes, sha, args.dry_run)
    else:
        publish_github(args.repo, version, [msi, packed] + args.beside, notes, sha, args.latest, args.dry_run)


if __name__ == "__main__":
    main()
