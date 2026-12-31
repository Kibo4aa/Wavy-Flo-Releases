#!/usr/bin/env python3
"""Wavy-Flo RS's installer: an .msi made from the release build.

    sh rust/build.sh
    py -3.12 installer/make_msi.py

writes dist/Wavy-Flo-RS-<version>-x64.msi. Double-clicked, it installs
Wavy-Flo RS for the person running it, with no administrator needed (as
Wavy-Flo Setup does): in %LOCALAPPDATA%\\Programs\\Wavy-Flo RS, with a Start
menu shortcut; Settings > Apps takes it away again. Installed over an older
one -- or one of the same version built earlier -- it replaces it, going
straight to its progress (no page to press) and saying it is updated.
Wavy-Flo's own updater runs it out of sight (msiexec /qn).

Made with Python's own msilib, so nothing has to be installed first: Python
3.12 or older (3.13 took msilib away).

What goes in: Wavy-Flo-RS.exe and the C runtime it needs (vcruntime140.dll,
from Visual Studio's redistributable files, so it runs where the Visual C++
Redistributable is not installed), the effect packs (rust/target/release/
effects/*.wfx), what comes with the program (resources/shipped: Scripts,
extensions, the text effects, the licences of the work by others in it),
CREDITS.md and LICENSE.txt.

No FFmpeg, unless --ffmpeg names one. An FFmpeg handed to others goes with
its exact corresponding source beside it (tools/ffmpeg/INSTALL-MANIFEST.json,
and the C++'s RENDER-EXPORT.md), so the installer everyone gets carries none,
as Wavy-Flo's releases never did: Render's FFmpeg box takes an LGPL
ffmpeg.exe installed apart, and footage Windows cannot read goes through that
one too. --ffmpeg <folder> puts one in (tools/ffmpeg/bin) for this computer
only; publish_release.py refuses such an installer.

--zip makes the .zip for those who would rather install nothing, from the same
files (make_zip.py).
"""

import argparse
import glob
import os
import re
import shutil
import sys
import tempfile
import uuid
import warnings

with warnings.catch_warnings():
    warnings.simplefilter("ignore", DeprecationWarning)
    try:
        import msilib
        from msilib import Dialog, add_data, schema, sequence, text
    except ImportError:
        sys.exit("This needs Python 3.12 or older, which has msilib: py -3.12 installer/make_msi.py")

PRODUCT = "Wavy-Flo RS"
MANUFACTURER = "Keblackan"
# Never changes: how a newer installer knows the one it replaces.
UPGRADE_CODE = "{0ACF0F04-C1D1-4BFD-A498-510E3B6FC7C4}"
EXE = "Wavy-Flo-RS.exe"
# The FFmpeg the program runs: ffmpeg.exe and the libraries it loads.
FFMPEG_FILES = ["ffmpeg.exe", "avcodec-*.dll", "avdevice-*.dll", "avfilter-*.dll", "avformat-*.dll", "avutil-*.dll", "swresample-*.dll", "swscale-*.dll"]
# What the program writes beside itself, taken away with it.
WRITTEN = ["wavy-flo-log.txt", "wavy-flo-log-previous.txt", "script-self-test-run.txt"]

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
# Dialogs, in dialog units.
W, H = 370, 270
MODAL, MODELESS = 3, 1


def version_of():
    """The program's version, from rust/wavy_app/Cargo.toml."""
    with open(os.path.join(ROOT, "rust", "wavy_app", "Cargo.toml"), encoding="utf-8") as f:
        found = re.search(r'^version\s*=\s*"(\d+)\.(\d+)\.(\d+)"', f.read(), re.M)
    if not found:
        sys.exit("No version in rust/wavy_app/Cargo.toml")
    return ".".join(found.groups())


def newest_vcruntime():
    """vcruntime140.dll from the newest Visual Studio redistributable files."""
    found = []
    for base in {os.environ.get("ProgramFiles", r"C:\Program Files"), os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")}:
        found += glob.glob(os.path.join(base, "Microsoft Visual Studio", "*", "*", "VC", "Redist", "MSVC", "*", "x64", "Microsoft.VC14*.CRT", "vcruntime140.dll"))

    def version(path):
        parts = path.split(os.sep)
        at = [p.lower() for p in parts].index("msvc")
        return tuple(int(n) for n in re.findall(r"\d+", parts[at + 1]))

    return max(found, key=version) if found else None


def stage(args, into):
    """The program's folder as it is installed, laid out in `into`."""

    def put(source, relative):
        target = os.path.join(into, relative)
        os.makedirs(os.path.dirname(target), exist_ok=True)
        shutil.copy2(source, target)

    exe = os.path.join(args.program, EXE)
    if not os.path.isfile(exe):
        sys.exit(f"No {exe}: build first (sh rust/build.sh).")
    put(exe, EXE)
    packs = sorted(glob.glob(os.path.join(args.program, "effects", "*.wfx")))
    if not packs:
        sys.exit(f"No effect packs in {os.path.join(args.program, 'effects')}: build first (sh rust/build.sh).")
    for pack in packs:
        put(pack, os.path.join("effects", os.path.basename(pack)))
    for folder, _, files in os.walk(args.shipped):
        for name in files:
            source = os.path.join(folder, name)
            put(source, os.path.relpath(source, args.shipped))
    credits = os.path.join(ROOT, "CREDITS.md")
    if os.path.isfile(credits):
        put(credits, "CREDITS.md")
    put(os.path.join(ROOT, "LICENSE"), "LICENSE.txt")
    if args.vcruntime:
        put(args.vcruntime, "vcruntime140.dll")
    if args.ffmpeg:
        bin_folder = os.path.join(args.ffmpeg, "bin")
        for pattern in FFMPEG_FILES:
            hits = glob.glob(os.path.join(bin_folder, pattern))
            if not hits:
                sys.exit(f"No {pattern} in {bin_folder}")
            for hit in hits:
                put(hit, os.path.join("tools", "ffmpeg", "bin", os.path.basename(hit)))
        licence = os.path.join(args.ffmpeg, "LICENSE.txt")
        if os.path.isfile(licence):
            put(licence, os.path.join("tools", "ffmpeg", "LICENSE.txt"))


class Page(Dialog):
    """A page of the installer: a heading at the top, a line over its buttons."""

    def __init__(self, db, name, attributes, first, default, cancel):
        Dialog.__init__(self, db, name, 50, 50, W, H, attributes, "[ProductName] Setup", first, default, cancel)
        self.line("BottomLine", 0, H - 36, W, 0)

    def heading(self, words):
        self.text("Heading", 15, 12, W - 30, 24, 0x30003, r"{\WavyTitle}" + words)

    def words(self, name, y, height, words):
        return self.text(name, 15, y, W - 30, height, 0x30003, words)

    def button(self, name, x, label, next_control, enabled=True):
        return self.pushbutton(name, x, H - 27, 56, 17, 3 if enabled else 1, label, next_control)


def add_ui(db):
    """The installer's pages: Install, its progress, done; Repair or Remove
    when it is run again; and the ones Windows Installer asks for."""
    add_data(db, "TextStyle", [("WavyFont", "Segoe UI", 9, None, 0), ("WavyTitle", "Segoe UI", 12, None, 1)])
    # Run over an older one (OLDPRODUCTS, found at 200): no page to press,
    # straight to its progress, said as an update.
    add_data(db, "CustomAction", [
        ("UpdatingWords", 51, "Progress1", "Updating"),
        ("UpdatesWords", 51, "Progress2", "updates"),
        ("UpdatedWords", 51, "DoneText", f"{PRODUCT} is updated to [ProductVersion]."),
    ])
    add_data(db, "InstallUISequence", [
        ("UpdatingWords", "OLDPRODUCTS AND NOT Installed", 1221),
        ("UpdatesWords", "OLDPRODUCTS AND NOT Installed", 1222),
        ("UpdatedWords", "OLDPRODUCTS AND NOT Installed", 1223),
        ("InstallDlg", "NOT Installed AND NOT OLDPRODUCTS", 1230),
        ("MaintenanceTypeDlg", "Installed AND NOT RESUME AND NOT Preselected", 1250),
        ("ProgressDlg", None, 1280),
    ])
    add_data(db, "AdminUISequence", [("ProgressDlg", None, 1280)])
    add_data(db, "ActionText", text.ActionText)
    add_data(db, "UIText", text.UIText)
    add_data(db, "CheckBox", [("LAUNCHAPP", "1")])

    # Where it goes, and Install.
    page = Page(db, "InstallDlg", MODAL, "Install", "Install", "Cancel")
    page.heading("Install [ProductName] [ProductVersion]")
    page.words("Intro", 46, 30, "[ProductName] is installed for you alone, in a folder of your own: no administrator is needed.")
    page.words("Where", 84, 12, "It goes in:")
    page.text("Folder", 25, 98, W - 40, 26, 0x30003, "[INSTALLDIR]")
    page.words("After", 134, 30, "A shortcut goes in the Start menu. Settings > Apps takes it away again.")
    install = page.button("Install", 236, "&Install", "Cancel")
    install.event("SpawnWaitDialog", "WaitForCostingDlg", "CostingComplete = 1", 1)
    install.event("EndDialog", "Return", "OutOfDiskSpace <> 1", 2)
    page.button("Cancel", 304, "Cancel", "Install").event("SpawnDialog", "CancelDlg")

    # While it works.
    page = Page(db, "ProgressDlg", MODELESS, "Cancel", "Cancel", "Cancel")
    page.heading("[Progress1] [ProductName]")
    page.words("Wait", 46, 20, "Please wait while Setup [Progress2] [ProductName].")
    page.words("ActionText", 80, 14, "").mapping("ActionText", "Text")
    bar = page.control("ProgressBar", "ProgressBar", 15, 100, W - 30, 12, 65537, None, "Progress done", None, None)
    bar.mapping("SetProgress", "Progress")
    page.button("Back", 180, "< Back", "Next", enabled=False)
    page.button("Next", 236, "Next >", "Cancel", enabled=False)
    page.button("Cancel", 304, "Cancel", "Back").event("SpawnDialog", "CancelDlg")

    # Done: open it now, if it was just installed.
    page = Page(db, "ExitDialog", MODAL, "Finish", "Finish", "Finish")
    page.heading("Setup is done")
    page.words("Done", 46, 30, "[DoneText]")
    launch = page.checkbox("Launch", 15, 86, W - 30, 17, 3, "LAUNCHAPP", "Open [ProductName] now", "Finish")
    launch.condition("Hide", "Installed")
    finish = page.button("Finish", 304, "&Finish", "Launch")
    finish.event("DoAction", "LaunchApp", "LAUNCHAPP = 1 AND NOT Installed", 1)
    finish.event("EndDialog", "Return", "1", 2)

    page = Page(db, "UserExit", MODAL, "Finish", "Finish", "Finish")
    page.heading("Setup was stopped")
    page.words("Body", 46, 30, "Nothing on this computer was changed.")
    page.button("Finish", 304, "&Finish", None).event("EndDialog", "Exit")

    page = Page(db, "FatalError", MODAL, "Finish", "Finish", "Finish")
    page.heading("Setup could not finish")
    page.words("Body", 46, 40, "Something went wrong, and nothing on this computer was changed. Running the installer again may help.")
    page.button("Finish", 304, "&Finish", None).event("EndDialog", "Exit")

    # Run again once installed: Repair or Remove.
    page = Page(db, "MaintenanceTypeDlg", MODAL, "RepairRadioGroup", "Next", "Cancel")
    page.heading("[ProductName] is installed")
    page.words("Body", 46, 16, "Repair it, or remove it from this computer:")
    group = page.radiogroup("RepairRadioGroup", 25, 68, W - 50, 44, 3, "MaintenanceForm_Action", "", "Next")
    group.add("Repair", 0, 0, 250, 17, "&Repair [ProductName]")
    group.add("Remove", 0, 22, 250, 17, "Re&move [ProductName]")
    go = page.button("Next", 236, "&Next", "Cancel")
    repair, remove = 'MaintenanceForm_Action="Repair"', 'MaintenanceForm_Action="Remove"'
    go.event("[REINSTALL]", "ALL", repair, 5)
    go.event("[Progress1]", "Repairing", repair, 6)
    go.event("[Progress2]", "repairs", repair, 7)
    go.event("[DoneText]", f"{PRODUCT} has been repaired.", repair, 8)
    go.event("Reinstall", "ALL", repair, 9)
    go.event("[REMOVE]", "ALL", remove, 11)
    go.event("[Progress1]", "Removing", remove, 12)
    go.event("[Progress2]", "removes", remove, 13)
    go.event("[DoneText]", f"{PRODUCT} has been removed.", remove, 14)
    go.event("Remove", "ALL", remove, 15)
    go.event("EndDialog", "Return", "1", 20)
    page.button("Cancel", 304, "Cancel", "RepairRadioGroup").event("SpawnDialog", "CancelDlg")

    # Asked for by Windows Installer: files in use, an error, a cancel, a wait.
    page = Page(db, "FilesInUse", 19, "Retry", "Retry", "Retry")
    page.heading("Files in use")
    page.words("Text", 46, 26, "These programs use files Setup has to change. Close them and choose Retry, or Ignore to go on anyway.")
    page.control("List", "ListBox", 15, 78, W - 30, 120, 7, "FileInUseProcess", None, None, None)
    page.button("Exit", 180, "E&xit", "Ignore").event("EndDialog", "Exit")
    page.button("Ignore", 236, "&Ignore", "Retry").event("EndDialog", "Ignore")
    page.button("Retry", 304, "&Retry", "Exit").event("EndDialog", "Retry")

    error = Dialog(db, "ErrorDlg", 50, 10, 330, 101, 65543, "[ProductName] Setup", "ErrorText", None, None)
    error.text("ErrorText", 50, 9, 280, 48, 3, "")
    for name, x, label, event in [("N", 120, "No", "ErrorNo"), ("Y", 240, "Yes", "ErrorYes"), ("A", 0, "Abort", "ErrorAbort"),
                                  ("C", 42, "Cancel", "ErrorCancel"), ("I", 81, "Ignore", "ErrorIgnore"), ("O", 159, "OK", "ErrorOk"),
                                  ("R", 198, "Retry", "ErrorRetry")]:
        error.pushbutton(name, x, 72, 81, 21, 3, label, None).event("EndDialog", event)

    cancel = Dialog(db, "CancelDlg", 50, 10, 260, 85, MODAL, "[ProductName] Setup", "No", "No", "No")
    cancel.text("Text", 15, 15, 230, 30, 3, "Stop setting up [ProductName]?")
    cancel.pushbutton("Yes", 72, 57, 56, 17, 3, "&Yes", "No").event("EndDialog", "Exit")
    cancel.pushbutton("No", 132, 57, 56, 17, 3, "&No", "Yes").event("EndDialog", "Return")

    costing = Dialog(db, "WaitForCostingDlg", 50, 10, 260, 85, MODAL, "[ProductName] Setup", "Return", "Return", "Return")
    costing.text("Text", 15, 15, 230, 30, 3, "Please wait while Setup works out how much room it needs.")
    costing.pushbutton("Return", 102, 57, 56, 17, 3, "&Return", None).event("EndDialog", "Exit")


def build(stage_dir, out, version, icon):
    """The .msi of the program laid out in `stage_dir`; its file count."""
    product_code = "{%s}" % str(uuid.uuid4()).upper()
    db = msilib.init_database(out, schema, PRODUCT, product_code, version, MANUFACTURER)
    msilib.add_tables(db, sequence)
    summary = db.GetSummaryInformation(20)
    # Compressed, and installed with no administrator.
    summary.SetProperty(msilib.PID_WORDCOUNT, 2 | 8)
    summary.SetProperty(msilib.PID_KEYWORDS, "Installer")
    summary.SetProperty(msilib.PID_COMMENTS, f"{PRODUCT} {version}")
    summary.SetProperty(msilib.PID_APPNAME, "Wavy-Flo installer/make_msi.py")
    summary.Persist()

    add_data(db, "Property", [
        ("UpgradeCode", UPGRADE_CODE),
        ("ARPPRODUCTICON", "wavyflo.ico"),
        ("ARPNOMODIFY", "1"),
        ("SecureCustomProperties", "OLDPRODUCTS"),
        ("DefaultUIFont", "WavyFont"),
        ("ErrorDialog", "ErrorDlg"),
        ("Progress1", "Installing"),
        ("Progress2", "installs"),
        ("DoneText", f"{PRODUCT} is installed: you will find it in the Start menu."),
        ("MaintenanceForm_Action", "Repair"),
        ("LAUNCHAPP", "1"),
        # Quicker: no restore point, costing files alone, fewer progress words.
        ("MSIFASTINSTALL", "7"),
    ])
    add_data(db, "Icon", [("wavyflo.ico", msilib.Binary(icon))])

    cab = msilib.CAB("wavyflo")
    root = msilib.Directory(db, cab, None, stage_dir, "TARGETDIR", "SourceDir")
    local = msilib.Directory(db, cab, root, ".", "LocalAppDataFolder", ".")
    programs = msilib.Directory(db, cab, local, ".", "WavyPrograms", "Programs")
    home = msilib.Directory(db, cab, programs, ".", "INSTALLDIR", "WAVYFLRS|" + PRODUCT)
    add_data(db, "Directory", [("ProgramMenuFolder", "TARGETDIR", ".")])
    feature = msilib.Feature(db, "Complete", PRODUCT, f"{PRODUCT} and everything it comes with", 1, 1, directory="INSTALLDIR")
    feature.set_current()

    exe_key, count = None, 0
    todo = [(home, stage_dir)]
    while todo:
        folder, path = todo.pop()
        names = sorted(os.listdir(path))
        files = [n for n in names if os.path.isfile(os.path.join(path, n))]
        if files:
            # One component a folder; the program's own is kept by the program.
            folder.start_component(folder.logical, feature, 0, keyfile=EXE if folder is home else None)
            for name in files:
                key = folder.add_file(name)
                count += 1
                if folder is home and name == EXE:
                    exe_key = key
        for name in names:
            inside = os.path.join(path, name)
            if os.path.isdir(inside):
                todo.append((msilib.Directory(db, cab, folder, name, name, "%s|%s" % (folder.make_short(name), name)), inside))
    assert exe_key, "the program is in the folder"

    add_data(db, "Shortcut", [("WavyFloShortcut", "ProgramMenuFolder", "WAVYFLRS|" + PRODUCT, home.logical, "[#%s]" % exe_key, None,
                               "Motion graphics and music videos", None, "wavyflo.ico", 0, None, "INSTALLDIR")])
    add_data(db, "RemoveFile", [("Written%d" % i, home.logical, "%s|%s" % (home.make_short(name), name), "INSTALLDIR", 2) for i, name in enumerate(WRITTEN)])
    # An older one -- or one of this version built before -- is taken away first.
    add_data(db, "Upgrade", [(UPGRADE_CODE, None, version, None, 1 | 512, None, "OLDPRODUCTS")])
    add_data(db, "CustomAction", [("SetInstallLocation", 51, "ARPINSTALLLOCATION", "[INSTALLDIR]"), ("LaunchApp", 18 | 64 | 128, exe_key, None)])
    add_data(db, "InstallExecuteSequence", [("SetInstallLocation", None, 1010)])
    # Before anything is installed (the standard sequence has it after):
    # every build's components are new, so the old one must be gone first or
    # taking it away would take the new files with it.
    view = db.OpenView("UPDATE `InstallExecuteSequence` SET `Sequence` = 1450 WHERE `Action` = 'RemoveExistingProducts'")
    view.Execute(None)
    view.Close()
    add_ui(db)
    cab.commit(db)
    db.Commit()
    db.Close()
    return count, product_code


def main():
    parser = argparse.ArgumentParser(description="Makes the Wavy-Flo RS installer (.msi) from the release build.")
    parser.add_argument("--program", default=os.path.join(ROOT, "rust", "target", "release"), help="the release build's folder")
    parser.add_argument("--shipped", default=os.path.join(ROOT, "resources", "shipped"), help="what comes with the program")
    parser.add_argument("--ffmpeg", default=None, help="an LGPL FFmpeg's folder (bin, LICENSE.txt) to put in, for this computer only")
    parser.add_argument("--no-ffmpeg", action="store_true", help="leave FFmpeg out (as when --ffmpeg is not given)")
    parser.add_argument("--vcruntime", default=None, help="vcruntime140.dll to install beside the program")
    parser.add_argument("--no-vcruntime", action="store_true", help="leave the C runtime out")
    parser.add_argument("--zip", action="store_true", help="make the .zip with nothing to install too (make_zip.py)")
    parser.add_argument("--out", default=os.path.join(ROOT, "dist"), help="the folder the .msi is written to")
    args = parser.parse_args()
    if args.no_ffmpeg:
        args.ffmpeg = None
    elif args.ffmpeg and not os.path.isdir(os.path.join(args.ffmpeg, "bin")):
        sys.exit(f"No FFmpeg in {args.ffmpeg} (no bin folder).")
    if args.no_vcruntime:
        args.vcruntime = None
    else:
        args.vcruntime = args.vcruntime or newest_vcruntime()
        if not args.vcruntime:
            print("No vcruntime140.dll found: the installer goes without it (the Visual C++ Redistributable is then needed).")
    version = version_of()
    os.makedirs(args.out, exist_ok=True)
    out = os.path.join(args.out, f"Wavy-Flo-RS-{version}-x64.msi")
    with tempfile.TemporaryDirectory(prefix="wavy-msi-") as staged:
        stage(args, staged)
        count, product_code = build(staged, out, version, os.path.join(ROOT, "resources", "wavy-flo.ico"))
        if args.zip:
            sys.path.insert(0, HERE)
            import make_zip
            packed = os.path.join(args.out, make_zip.name_of(version))
            make_zip.write(staged, packed)
            print(f"{packed}: {os.path.getsize(packed) / (1024 * 1024):.1f} MB, nothing to install")
    size = os.path.getsize(out) / (1024 * 1024)
    print(f"{out}\n{PRODUCT} {version}: {count} files, {size:.1f} MB, product code {product_code}")
    if args.vcruntime:
        print(f"C runtime: {args.vcruntime}")
    if args.ffmpeg:
        print(f"FFmpeg: {args.ffmpeg} -- an installer for this computer, not for handing out without FFmpeg's source.")


if __name__ == "__main__":
    main()
