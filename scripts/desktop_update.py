"""Build architecture-specific update artifacts for a stable desktop release."""
import base64
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET
from zipfile import ZipFile

DIST = Path("dist")
ORIGIN = "https://github.com/rinodrops/petitmates/releases"
SPARKLE = "http://www.andymatuschak.org/xml-namespaces/sparkle"
TOOLS = DIST / "toolchain" / "Sparkle-2.10.1"
SPARKLE_HASH = "1a856d2a9edb8e628de88121d7be04cf0e2167f8641650b78fca00b14244cf27"


def run(*args, **opts):
    subprocess.run(args, check=True, **opts)


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1048576), b""):
            h.update(chunk)
    return h.hexdigest()


def public_key():
    key = os.environ["PM_UPDATE_PUBLIC_KEY"].strip()
    if len(base64.b64decode(key, validate=True)) != 32:
        raise ValueError("Expected a 32-byte public key")
    return key


def bundle(target, app):
    if not os.environ.get("PM_UPDATE_PUBLIC_KEY"):
        return
    key = public_key()
    if not (TOOLS / "bin/sign_update").exists():
        TOOLS.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=TOOLS.parent) as tmp:
            archive = Path(tmp) / "Sparkle.tar.xz"
            run("curl", "-fsSL", "--retry", "3", "-o", archive,
                "https://github.com/sparkle-project/Sparkle/releases/download/2.10.1/Sparkle-2.10.1.tar.xz")
            if digest(archive) != SPARKLE_HASH:
                raise ValueError("Unexpected Sparkle archive")
            unpacked = Path(tmp) / "sparkle"
            unpacked.mkdir()
            run("tar", "-xf", archive, "-C", unpacked)
            unpacked.rename(TOOLS)
    contents = app / "Contents"
    framework = contents / "Frameworks/Sparkle.framework"
    framework.parent.mkdir(exist_ok=True)
    run("ditto", TOOLS / "Sparkle.framework", framework)
    plugin = contents / "PlugIns/Update.bundle/Contents"
    (plugin / "MacOS").mkdir(parents=True, exist_ok=True)
    arch = target.removeprefix("darwin-")
    run("swiftc", "-O", "-target", f"{arch}-apple-macos13.0", "-F", TOOLS,
        "-framework", "Sparkle", "-emit-library", "-Xlinker", "-rpath", "-Xlinker",
        "@executable_path/../Frameworks", "assets/darwin/Update.swift", "-o", plugin / "MacOS/Update")
    (plugin / "Info.plist").write_bytes(plistlib.dumps(dict(
        CFBundleExecutable="Update", CFBundleIdentifier="jp.emotiongraphics.petitmates.update",
        CFBundlePackageType="BNDL", CFBundleVersion="1", NSPrincipalClass="PMUpdate")))
    info = contents / "Info.plist"
    values = plistlib.loads(info.read_bytes())
    values.update(SUFeedURL=f"{ORIGIN}/latest/download/appcast-{target}.xml", SUPublicEDKey=key,
                  SUEnableAutomaticChecks=False, SUAllowsAutomaticUpdates=False,
                  SUAutomaticallyUpdate=False, SURequireSignedFeed=True, SUVerifyUpdateBeforeExtraction=True)
    info.write_bytes(plistlib.dumps(values))
    run("codesign", "--force", "--sign", "-", plugin.parent)


def sign_app(app):
    public_key()
    cert = os.environ["APPLE_DEVELOPER_CERTIFICATE_NAME"]
    contents = app / "Contents"
    framework = contents / "Frameworks/Sparkle.framework"
    current = framework / "Versions/Current"
    for path in [*sorted((current / "XPCServices").glob("*.xpc")), current / "Autoupdate",
                 current / "Updater.app", framework, contents / "PlugIns/Update.bundle",
                 contents / "MacOS/settings"]:
        run("codesign", "--force", "--options", "runtime", "--timestamp",
            "--preserve-metadata=entitlements", "--sign", cert, path)
    run("codesign", "--force", "--options", "runtime", "--timestamp", "--entitlements",
        "assets/darwin/entitlements.plist", "--sign", cert, app)
    run("codesign", "--verify", "--strict", "--deep", app)


def windows(target, version):
    arch = target.removeprefix("windows-")
    channel = "win-arm64" if arch == "arm64" else "win-x64"
    with tempfile.TemporaryDirectory(dir=DIST) as tmp:
        packed = Path(tmp) / "packed"
        source = Path(tmp) / "source"
        source.mkdir()
        binaries = ["Petit Mates.exe", "Settings.exe"]
        if arch == "x86_64":
            binaries.append("WebView2Loader.dll")
        for name in binaries:
            shutil.copyfile(DIST / target / name, source / name)
        run("vpk", *([] if os.name == "nt" else ["[win]"]), "pack",
            "--packId", "PetitMates", "--packTitle", "Petit Mates", "--packVersion", version,
            "--packDir", source, "--mainExe", "Petit Mates.exe", "--channel", channel,
            "--runtime", channel, "--noInst", "--delta", "None", "--outputDir", packed)
        archive = packed / f"PetitMates-{channel}-Portable.zip"
        with ZipFile(archive) as z:
            required = {".portable", "Petit Mates.exe", "Update.exe", "current/sq.version",
                        "current/Petit Mates.exe", "current/Settings.exe"}
            if not required.issubset(z.namelist()):
                raise ValueError("Incomplete portable package")
            for name in binaries:
                if hashlib.sha256(z.read("current/" + name)).hexdigest() != digest(DIST / target / name):
                    raise ValueError(f"Wrong packaged binary: {name}")
        full = packed / f"PetitMates-{version}-{channel}-full.nupkg"
        asset, = json.loads((packed / f"releases.{channel}.json").read_text(encoding="utf-8-sig"))["Assets"]
        if asset["FileName"] != full.name or asset["SHA256"].lower() != digest(full):
            raise ValueError("Invalid full package")
        full.replace(DIST / full.name)
        archive.replace(DIST / f"Petit-Mates-v{version}-{target}.zip")
        return DIST / full.name


def appcast(target, version, package, seed):
    tool = TOOLS / "bin/sign_update"
    signature = subprocess.check_output([tool, "--ed-key-file", "-", "-p", package], input=seed).decode().strip()
    ET.register_namespace("sparkle", SPARKLE)
    rss = ET.Element("rss", version="2.0")
    channel = ET.SubElement(rss, "channel")
    ET.SubElement(channel, "title").text = "Petit Mates"
    item = ET.SubElement(channel, "item")
    for tag, value in [("version", version), ("shortVersionString", version), ("minimumSystemVersion", "13.0")]:
        ET.SubElement(item, f"{{{SPARKLE}}}{tag}").text = value
    ET.SubElement(item, "enclosure", {"url": f"{ORIGIN}/download/v{version}/{package.name}",
                  "length": str(package.stat().st_size), "type": "application/octet-stream",
                  f"{{{SPARKLE}}}edSignature": signature})
    path = DIST / f"appcast-{target}.xml"
    ET.ElementTree(rss).write(path, encoding="utf-8", xml_declaration=True)
    run(tool, "--ed-key-file", "-", path, input=seed)
    run(tool, "--ed-key-file", "-", "--verify", path, input=seed)


def notes(path, version):
    text = Path(path).read_text(encoding="utf-8")
    section = text.partition(f"### v{version}\n")[2].split("\n### ")[0].strip()
    plain = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", section).replace("**", "").replace("`", "")
    return plain if len(plain) <= 1400 else plain[:1399] + "…"


def publish(target, version):
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValueError("Expected a stable version")
    if os.getenv("GITHUB_REF_TYPE") == "tag" and os.environ["GITHUB_REF_NAME"] != "v" + version:
        raise ValueError("Tag does not match the package version")
    seed = os.environ.pop("PM_UPDATE_PRIVATE_KEY").strip().encode()
    key = Ed25519PrivateKey.from_private_bytes(base64.b64decode(seed, validate=True))
    if key.public_key().public_bytes_raw() != base64.b64decode(public_key()):
        raise ValueError("Update signing key does not match the app")
    if target.startswith("windows-"):
        package = windows(target, version)
    else:
        package = DIST / f"Petit-Mates-v{version}-{target}.zip"
        appcast(target, version, package, seed)
    english = notes("README.md", version) or f"{ORIGIN}/tag/v{version}"
    payload = json.dumps(dict(version=version, target=target, file=package.name,
                         notes=english, notes_ja=notes("README.ja.md", version) or english,
                         sha256=digest(package), size=package.stat().st_size), separators=(",", ":")).encode()
    envelope = dict(payload=base64.b64encode(payload).decode(),
                    signature=base64.b64encode(key.sign(payload)).decode())
    (DIST / f"update-{target}.json").write_text(json.dumps(envelope), encoding="utf-8")


if __name__ == "__main__":
    if sys.argv[1:] == ["test-key"] and os.getenv("GITHUB_EVENT_NAME") == "workflow_dispatch":
        from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
        key = Ed25519PrivateKey.generate()
        secret = base64.b64encode(key.private_bytes_raw()).decode()
        public = base64.b64encode(key.public_key().public_bytes_raw()).decode()
        print(f"::add-mask::{secret}")
        with open(os.environ["GITHUB_ENV"], "a", encoding="utf-8") as f:
            print(f"PM_UPDATE_TEST_KEY={secret}", file=f)
            print(f"PM_UPDATE_PUBLIC_KEY={public}", file=f)
        sys.exit(0)
    command, target, value = sys.argv[1:]
    if command == "bundle":
        bundle(target, Path(value))
    elif command == "sign":
        sign_app(Path(value))
    elif command == "publish":
        publish(target, value)
    else:
        raise ValueError("Unknown release operation")
