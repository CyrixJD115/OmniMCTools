"""Build release archives from Cargo binaries. Run from the repository root."""

import argparse
import filecmp
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import struct
import subprocess
import tarfile
import tempfile
import zipfile


def run(*args, **options):
    subprocess.run(args, check=True, **options)


def document(dest):
    dest.mkdir(parents=True, exist_ok=True)
    for name in ("README.md", "LICENSE"):
        shutil.copyfile(name, dest / name)
    notices = {
        "Pixelarticons": "crates/omt-art/assets/pixelarticons/LICENSE",
        "Fira Sans Regular (via Iced)": "packaging/FiraSans-LICENSE.txt",
        "bedrock-leveldb": "vendor/bedrock-leveldb/LICENSE-MIT",
        "iced_tiny_skia": "vendor/iced_tiny_skia/LICENSE",
        "iced_winit": "vendor/iced_winit/LICENSE",
    }
    with (dest / "NOTICES.txt").open("w", encoding="utf-8") as out:
        for name, license_path in notices.items():
            out.write(f"{name}\n\n{Path(license_path).read_text(encoding='utf-8')}\n\n")


def binaries(source, dest, suffix=""):
    dest.mkdir(parents=True, exist_ok=True)
    for name in ("omt", "omt-gui"):
        shutil.copy(source / (name + suffix), dest)


def windows(build, art, work, dist, version):
    payload = work / "payload"
    binaries(build, payload, ".exe")
    document(payload)
    # Windows ICO supports multiple PNG payloads, including 256px (size byte 0).
    images = [(s, (art / f"app-icon-{s}.png").read_bytes()) for s in (32, 64, 128, 256)]
    with (payload / "omt.ico").open("wb") as icon:
        icon.write(struct.pack("<HHH", 0, 1, len(images)))
        offset = 6 + 16 * len(images)
        for size, data in images:
            side = size % 256
            icon.write(struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(data), offset))
            offset += len(data)
        for _, data in images:
            icon.write(data)

    stem = "OmniMCTools-windows-x64"
    with zipfile.ZipFile(dist / f"{stem}.zip", "w", zipfile.ZIP_DEFLATED) as archive:
        for item in sorted(payload.iterdir()):
            archive.write(item, item.name)
    shutil.copy("packaging/windows/installer.nsi", work)
    compiler = shutil.which("makensis") or Path(os.environ["ProgramFiles(x86)"]) / "NSIS/makensis.exe"
    prefix = "/" if os.name == "nt" else "-"
    run(compiler, f"{prefix}DVERSION={version}", "installer.nsi", cwd=work)
    shutil.copy(work / f"{stem}-setup.exe", dist)


def github_asset(work, asset, sha256):
    url = "https://github.com/AppImage/" + asset
    dest = work / Path(asset).name
    run("curl", "--fail", "--silent", "--show-error", "--location", "--retry", "3",
        "--proto", "=https", "--output", dest, url)
    if hashlib.sha256(dest.read_bytes()).hexdigest() != sha256:
        raise ValueError(f"Unexpected SHA-256 for {url}")
    dest.chmod(0o755)
    return dest


def linux(build, art, work, dist, version):
    stem = "OmniMCTools-linux-x86_64"
    root = work / stem
    binaries(build, root)
    document(root)
    with tarfile.open(dist / f"{stem}.tar.gz", "w:gz", compresslevel=6) as archive:
        archive.add(root, arcname=stem)

    app = work / "AppDir"
    binaries(build, app / "usr/bin")
    document(app / "usr/share/doc/omt")
    shutil.copy("packaging/linux/AppRun", app)
    (app / "AppRun").chmod(0o755)
    app_id = "io.github.cyrixjd115.OmniMCTools"
    desktop = app / f"usr/share/applications/{app_id}.desktop"
    desktop.parent.mkdir(parents=True)
    shutil.copyfile("packaging/linux/omt.desktop", desktop)
    run("desktop-file-validate", desktop)
    metadata = app / "usr/share/metainfo"
    metadata.mkdir(parents=True)
    shutil.copyfile("packaging/linux/omt.appdata.xml", metadata / f"{app_id}.appdata.xml")
    (app / desktop.name).symlink_to(desktop.relative_to(app))
    for size in (32, 64, 128, 256):
        target = app / f"usr/share/icons/hicolor/{size}x{size}/apps/{app_id}.png"
        target.parent.mkdir(parents=True)
        shutil.copyfile(art / f"app-icon-{size}.png", target)
    (app / f"{app_id}.png").symlink_to(f"usr/share/icons/hicolor/256x256/apps/{app_id}.png")
    (app / ".DirIcon").symlink_to(f"{app_id}.png")

    tool = github_asset(work, "appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage",
                        "ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0")
    runtime = github_asset(work, "type2-runtime/releases/download/20251108/runtime-x86_64",
                           "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d")
    image = dist / f"{stem}.AppImage"
    run(tool, "--appimage-extract-and-run", "--runtime-file", runtime, app, image,
        env={**os.environ, "ARCH": "x86_64", "VERSION": version}, cwd=work)
    run(image, "--appimage-extract-and-run", "--cli", "roadmap", "--next")
    run(image, "--appimage-extract-and-run", "--version")
    run("tar", "-xzf", dist / f"{stem}.tar.gz", "-C", work / "smoke")
    run(work / "smoke" / stem / "omt", "--version")
    run(image, "--appimage-extract", cwd=work / "smoke")
    extracted = work / "smoke/squashfs-root"
    for name in ("omt", "omt-gui"):
        for folder in (work / "smoke" / stem, extracted / "usr/bin"):
            if not filecmp.cmp(build / name, folder / name, shallow=False):
                raise ValueError(f"Packaged binary mismatch: {folder / name}")
    for name in (".DirIcon", desktop.name, "usr/share/doc/omt/LICENSE", "usr/share/doc/omt/NOTICES.txt"):
        if not (extracted / name).is_file():
            raise FileNotFoundError(extracted / name)


def macos(build, art, work, dist, version):
    payload = work / "payload"
    app = payload / "OmniMCTools.app"
    contents = app / "Contents"
    resources = contents / "Resources"
    document(resources)
    binaries(build, contents / "MacOS")
    with open("packaging/macos/Info.plist", "rb") as f:
        plist = plistlib.load(f)
    plist["CFBundleVersion"] = plist["CFBundleShortVersionString"] = version
    with (contents / "Info.plist").open("wb") as f:
        plistlib.dump(plist, f)
    run("plutil", "-lint", contents / "Info.plist")
    icons = work / "omt.iconset"
    icons.mkdir()
    for size in (16, 32, 128, 256, 512):
        for scale in (1, 2):
            pixels = size * scale
            src = art / f"app-icon-{min(256, max(32, pixels))}.png"
            suffix = "" if scale == 1 else "@2x"
            dest = icons / f"icon_{size}x{size}{suffix}.png"
            run("sips", "-z", str(pixels), str(pixels), src, "--out", dest)
    run("iconutil", "-c", "icns", icons, "-o", resources / "omt.icns")
    # Sign nested executables first. Ad-hoc signing verifies bundle integrity
    # locally and does not establish a Developer ID or notarization status.
    for name in ("omt", "omt-gui"):
        binary = contents / "MacOS" / name
        run("lipo", binary, "-verify_arch", "arm64", "x86_64")
        run("codesign", "--force", "--sign", "-", binary)
    shutil.copy(contents / "MacOS/omt", payload)
    run("codesign", "--force", "--sign", "-", app)
    archive = dist / "OmniMCTools-macos-universal.zip"
    run("ditto", "-c", "-k", payload, archive)
    run("ditto", "-x", "-k", archive, work / "smoke")
    run("codesign", "--verify", "--deep", "--strict", work / "smoke/OmniMCTools.app")
    run(work / "smoke/omt", "--version")
    run(work / "smoke/OmniMCTools.app/Contents/MacOS/omt", "roadmap", "--next")


def main():
    platforms = {"linux": linux, "windows": windows, "macos": macos}
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("platform", choices=platforms)
    parser.add_argument("--bin-dir", type=Path, default=Path("target/release"))
    parser.add_argument("--asset-gen", type=Path)
    parser.add_argument("--dist", type=Path, default=Path("target/packages"))
    args = parser.parse_args()
    meta = subprocess.check_output(["cargo", "metadata", "--format-version=1", "--no-deps", "--locked"])
    semver = next(p["version"] for p in json.loads(meta)["packages"] if p["name"] == "omt-gui")
    version = re.fullmatch(r"(\d+\.\d+\.\d+)(?:[-+].*)?", semver).group(1)
    args.dist.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as temp:
        work = Path(temp)
        (work / "smoke").mkdir()
        art = work / "art"
        run(args.asset_gen or args.bin_dir / ("asset-gen.exe" if os.name == "nt" else "asset-gen"), art)
        platforms[args.platform](args.bin_dir, art, work, args.dist.resolve(), version)


if __name__ == "__main__":
    main()
