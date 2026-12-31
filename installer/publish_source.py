#!/usr/bin/env python3
"""Puts the source of Wavy-Flo RS where everybody can read it: Kibo4aa/Wavy-Flo-Releases.

    python3 installer/publish_source.py            what would be published, and nothing done
    python3 installer/publish_source.py --push     published, as one commit on its main
    python3 installer/publish_source.py --page --message "What is new on it" --push
                                                   the page alone, and what makes the packages
                                                   (public/, installer/): between two releases
                                                   the program's source stays the last one's
    python3 installer/publish_source.py --build --push
                                                   the same source and what makes and tries the
                                                   Windows packages on a computer of GitHub's
                                                   (BUILD), on a branch rilis-<version> there,
                                                   where that costs nothing; main stays as it is

The day's work is in a private repository, whose history and notes stay there. What is
published is the tree of one commit (HEAD, or --ref): the files PUBLIC names and no others,
with what lies in public/ laid over them (the page people see, the pictures on it, how to
help). A file nobody put on the list stays private, so a new note cannot slip out with a
release; and every file on it is looked through first (PRIVATE): one that holds a secret,
or something of the owner's own computers, stops it.

Nothing here is checked out, reset or moved: the commit is made from trees alone, in an
index of its own, on top of the public main, and never pushed over it by force. Somebody's
pull request merged there since the last time stops it too, so that publishing never
undoes it: bring the change in here first (git diff <the last one> FETCH_HEAD | git apply),
then run it with --take-over.
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
REPO = "Kibo4aa/Wavy-Flo-Releases"
MARK = "Wavy-Flo-RS-Source:"

# What is published. A name ending in / is a folder and all that is in it.
PUBLIC = [
    ".gitattributes", ".gitignore", "ALL-RUST.md", "CREDITS.md", "LICENSE",
    "installer/", "resources/", "rust/", "third_party/",
    "tools/compare_frames.py", "tools/make_everyday_projects.py", "tools/make_heavy_projects.py", "tools/pngdiff.py",
    "tools/rakit-mac.sh", "tools/tanpa-nama.sh",
]
# What a branch rilis-<version> holds besides (--build): GitHub's Windows computer makes the .msi and the .zip by it, and
# tries them. It releases nothing; the branch is taken away again when the version is out.
BUILD = [
    ".github/workflows/windows.yml", "tools/uji-preview/efek.py", "tools/uji-windows/adegan.py", "tools/uji-windows/banding.py", "tools/uji-windows/efek.json",
    "tools/uji-windows/jendela.ps1", "tools/uji-windows/pasang.ps1", "tools/uji-windows/zip.sh",
    "tools/uji-windows/bersama.ps1", "tools/uji-windows/perbarui.ps1", "tools/uji-windows/warna.ps1",
]
# What lies in this folder is laid over that, by the same names.
OVER = "public/"

# What must not be in any of it. (Written so that this file does not hold what it looks for.)
PRIVATE = [
    ("an address reports go to", rb"(?:discord(?:app)?\.com/api/web" + rb"hooks/|hooks\.sl" + rb"ack\.com/)\w"),
    ("a GitHub token", rb"\b(?:gh[pousr]_[A-Za-z0-9]{20,}|github_" + rb"pat_[A-Za-z0-9_]{20,})"),
    ("a key", rb"\bAK" + rb"IA[0-9A-Z]{16}\b|\bAI" + rb"za[0-9A-Za-z_\-]{30,}|\b(?:sk|pk|rk)[-_](?:live|ant|proj)[-_][A-Za-z0-9_\-]{10,}"),
    ("a private key", rb"-----BEGIN [A-Z ]*PRIVATE" + rb" KEY"),
    ("an Apple team", rb"DEVELOPMENT_TEAM\s*=\s*[A-Z0-9]{10}\b"),
    ("a device's number", rb"\b0000[0-9A-F]{4}-[0-9A-F]{16}\b"),
    ("an e-mail address", rb"[A-Za-z0-9._%+\-]+@(?:gmail|yahoo|outlook|hotmail|icloud|proton(?:mail)?)\.[a-z]{2,}"),
    ("a folder of the owner's", rb"(?i)[A-Z]:[/\\]{1,2}(?:buat plug|bikin apa)|/Volumes/Mac" + rb" Ext"),
]
# Others' own words on what is theirs (third_party.py), which go as they are, their addresses too.
NOTICES = "resources/shipped/THIRD-PARTY.txt"


def git(*args, given=None, index=None, check=True):
    """git's answer, in this repository."""
    env = dict(os.environ)
    if index:
        env["GIT_INDEX_FILE"] = index
    done = subprocess.run(["git", "-C", ROOT] + list(args), input=given, stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
    if done.returncode and check:
        sys.exit("git %s failed: %s" % (args[0], done.stderr.decode("utf-8", "replace").strip()))
    return done.stdout


def line(*args, **kw):
    return git(*args, **kw).decode("utf-8", "replace").strip()


def gh():
    """GitHub's command line, where it is."""
    for at in (shutil.which("gh"), os.path.expanduser("~/.local/bin/gh"), r"C:\Program Files\GitHub CLI\gh.exe"):
        if at and os.path.isfile(at):
            return at
    sys.exit("GitHub CLI (gh) is not installed: https://cli.github.com, then gh auth login.")


def remote(*args):
    """git with GitHub's own sign-in."""
    asks = '!"%s" auth git-credential' % gh().replace("\\", "/")
    return line("-c", "http.postBuffer=52428800", "-c", "credential.helper=", "-c", "credential.helper=" + asks, *args)


def files_in(ref):
    """{path: (mode, blob)} of every file of `ref`."""
    files = {}
    for entry in git("ls-tree", "-r", "-z", ref).split(b"\0")[:-1]:
        told, path = entry.split(b"\t", 1)
        mode, kind, blob = told.decode().split(" ")
        if kind != "blob":
            sys.exit("%s is not a file" % path.decode("utf-8"))
        files[path.decode("utf-8")] = (mode, blob)
    return files


def version_in(ref):
    return re.search(r'^version\s*=\s*"([0-9.]+)"', line("show", ref + ":rust/wavy_app/Cargo.toml"), re.M).group(1)


def tree_of(ref, build=False):
    """{path: (mode, blob)} of all that is published of `ref`; with `build`, of what makes the packages too."""
    here, over = {}, {}
    listed = PUBLIC + (BUILD if build else [])
    for path, (mode, blob) in files_in(ref).items():
        if path.startswith(OVER):
            over[path[len(OVER):]] = (mode, blob)
        elif any(path == p or (p.endswith("/") and path.startswith(p)) for p in listed):
            here[path] = (mode, blob)
    for p in listed:
        if not any(path == p or path.startswith(p) for path in here):
            sys.exit("%s is on the list of what is published, and %s has no such file" % (p, ref))
    if "README.md" not in over:
        sys.exit("%s has no %sREADME.md" % (ref, OVER))
    here.update(over)
    return here


def look_through(files):
    """Every file read, and what must not be in it."""
    rules = [(what, re.compile(rule)) for what, rule in PRIVATE]
    found, size = [], 0
    asked = "".join(blob + "\n" for _, blob in files.values()).encode()
    told, at = git("cat-file", "--batch", given=asked), 0
    for path in files:
        end = told.index(b"\n", at)
        length = int(told[at:end].split(b" ")[2])
        text = told[end + 1:end + 1 + length]
        at, size = end + 1 + length + 1, size + length
        for what, rule in rules:
            if path == NOTICES and what == "an e-mail address":
                continue
            for m in rule.finditer(text):
                found.append("%s:%d holds %s" % (path, text.count(b"\n", 0, m.start()) + 1, what))
    return found, size


def main():
    asked = argparse.ArgumentParser(description="Publishes the source of Wavy-Flo RS.")
    asked.add_argument("--ref", default="HEAD", help="the commit whose tree is published (default HEAD)")
    asked.add_argument("--repo", default=REPO, help="where to (default %s)" % REPO)
    asked.add_argument("--message", help="what the commit says after its first line (with --page: all it says)")
    asked.add_argument("--page", action="store_true", help="only the page and what makes the packages: the program's source stays as it was published last")
    asked.add_argument("--build", action="store_true", help="onto a branch rilis-<version>, with what makes and tries the Windows packages there")
    asked.add_argument("--take-over", action="store_true", help="what was changed there since the last time has been brought in here")
    asked.add_argument("--push", action="store_true", help="publish it; without this it is only looked through")
    asked.add_argument("--out", help="write the files into this empty folder instead, to build and try them")
    args = asked.parse_args()
    if args.page and not args.message:
        sys.exit("--page wants a --message: what is new on the page.")
    if args.page and args.build:
        sys.exit("--page and --build are two things.")

    commit = line("rev-parse", "--verify", args.ref + "^{commit}")
    version = version_in(commit)
    files = tree_of(commit, args.build)
    found, size = look_through(files)
    kept = len(files_in(commit)) - len(files)
    print("Wavy-Flo RS %s, %s: %d files, %.1f MB; %d stay private" % (version, commit[:7], len(files), size / 1e6, kept))
    if found:
        sys.exit("Not published:\n  " + "\n  ".join(found[:40]))
    if args.out:
        if os.path.isdir(args.out) and os.listdir(args.out):
            sys.exit(args.out + " is not empty")
        for path, (mode, blob) in files.items():
            to = os.path.join(args.out, path)
            os.makedirs(os.path.dirname(to), exist_ok=True)
            with open(to, "wb") as f:
                f.write(git("cat-file", "blob", blob))
            if mode == "100755":
                os.chmod(to, 0o755)
        print("written to " + args.out)
        return

    # Where the public repository stands, and what was put there last.
    url = "https://github.com/%s.git" % args.repo
    remote("fetch", "-q", "--no-tags", url, "main")
    there = line("rev-parse", "FETCH_HEAD")
    last = line("log", "-1", "--grep=^" + MARK, "--format=%H", there)
    if not last:
        # The first time: what was there (the C++ program's page and source) must be on a branch of its own.
        cpp = remote("ls-remote", url, "refs/heads/cpp").split("\t")[0]
        if cpp != there:
            sys.exit("What is on %s's main is not kept on a branch cpp yet: make that first." % args.repo)
    elif last != there and line("rev-parse", last + "^{tree}") != line("rev-parse", there + "^{tree}") and not args.take_over:
        sys.exit("%s was changed after the last time (%s): bring that in here first\n"
                 "(git diff %s %s | git apply), then run again with --take-over." % (args.repo, last[:7], last[:7], there[:7]))
    if args.page:
        if not last:
            sys.exit("%s has no source of Wavy-Flo RS yet: publish that first." % args.repo)
        page = {path[len(OVER):] for path in files_in(commit) if path.startswith(OVER)}
        ours = lambda path: path in page or path.startswith("installer/")
        files = {**{p: f for p, f in files_in(there).items() if not ours(p)}, **{p: f for p, f in files.items() if ours(p)}}
        version = version_in(there)

    onto, branch = there, "refs/heads/main"
    if args.build:
        branch = "refs/heads/rilis-" + version
        begun = remote("ls-remote", url, branch).split("\t")[0]
        if begun:
            remote("fetch", "-q", "--no-tags", url, branch)
            onto = begun

    with tempfile.TemporaryDirectory(prefix="wavy-flo-source-") as work:
        index = os.path.join(work, "index")
        entries = "".join("%s %s\t%s\0" % (mode, blob, path) for path, (mode, blob) in files.items()).encode("utf-8")
        git("update-index", "-z", "--index-info", given=entries, index=index)
        tree = line("write-tree", index=index)
    if tree == line("rev-parse", onto + "^{tree}"):
        print("%s already holds this source." % args.repo)
        return
    print(git("diff", "--shortstat", onto, tree).decode().strip())
    if not args.push:
        print("Nothing is published yet: --push does it.")
        return

    # In the owner's name, by the address GitHub gives an account to sign with.
    who = json.loads(subprocess.run([gh(), "api", "user"], stdout=subprocess.PIPE, check=True).stdout.decode("utf-8"))
    name, mail = who["login"], "%d+%s@users.noreply.github.com" % (who["id"], who["login"])
    words = (args.message or "Under the GNU General Public License, version 3 or later.").strip()
    said = "%s%s\n\n%s %s\n" % ("" if args.page else "Source of Wavy-Flo RS %s\n\n" % version, words, MARK, version)
    if args.build:
        said = "Wavy-Flo RS %s, to be built and tried on Windows\n" % version
    made = line("-c", "user.name=" + name, "-c", "user.email=" + mail, "commit-tree", tree, "-p", onto, "-F", "-", given=said.encode("utf-8"))
    remote("push", "-q", url, made + ":" + branch)
    if args.build:
        print("being built: https://github.com/%s/actions (branch %s)" % (args.repo, branch[len("refs/heads/"):]))
        return
    print("published: https://github.com/%s/commit/%s" % (args.repo, made))


if __name__ == "__main__":
    main()
