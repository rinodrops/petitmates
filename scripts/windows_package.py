"""Stage and verify the Windows binaries before creating a release ZIP."""

import argparse
import json
from pathlib import Path
import shutil
import subprocess
from zipfile import ZIP_DEFLATED, ZipFile

MACHINE = {"x86_64": 0x8664, "arm64": 0xAA64}
LOADER = "WebView2Loader.dll"
BINARIES = {"petitmates.exe": "Petit Mates.exe", "settings.exe": "Settings.exe"}


def verify_machine(path, arch):
    with path.open("rb") as binary:
        binary.seek(0x3C)
        binary.seek(int.from_bytes(binary.read(4), "little"))
        header = binary.read(6)
    if header != b"PE\0\0" + MACHINE[arch].to_bytes(2, "little"):
        raise SystemExit(f"Expected a Windows {arch} executable: {path}")


def stage(source, folder, arch):
    folder.mkdir(parents=True, exist_ok=True)
    for name, dest in BINARIES.items():
        verify_machine(source / name, arch)
        shutil.copyfile(source / name, folder / dest)
    # webview2-com-sys links its loader statically with MSVC and dynamically with GNU.
    if arch == "x86_64":
        packages = json.loads(subprocess.check_output(
            ["cargo", "metadata", "--locked", "--format-version", "1"]
        ))["packages"]
        webview = next(p for p in packages if p["name"] == "webview2-com-sys")
        loader = Path(webview["manifest_path"]).parent / "x64" / LOADER
        verify_machine(loader, arch)
        shutil.copyfile(loader, folder / LOADER)


def package(folder, output, arch):
    files = list(BINARIES.values())
    if arch == "x86_64":
        files.append(LOADER)
    for name in files:
        verify_machine(folder / name, arch)
    with ZipFile(output, "w", compression=ZIP_DEFLATED) as archive:
        for name in files:
            archive.write(folder / name, name)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["stage", "zip"])
    parser.add_argument("arch", choices=MACHINE)
    parser.add_argument("path", type=Path)
    args = parser.parse_args()
    directory = Path("dist") / f"windows-{args.arch}"
    if args.action == "stage":
        stage(args.path, directory, args.arch)
        print(f"Windows build: {directory}")
    else:
        package(directory, args.path, args.arch)
        print(f"Package: {args.path}")
