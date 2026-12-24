#!/usr/bin/env python3
"""Package SealView release binaries for Linux or Windows.

This is used by GitHub Actions (and can be run locally). It creates exactly one
archive plus its .sha256 file in the output directory.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import pathlib
import shutil
import tarfile
import tempfile
import zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent


def read_version() -> str:
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    for line in text.splitlines():
        if line.strip().startswith("version") and "=" in line:
            value = line.split("=", 1)[1].strip().strip('"')
            if value:
                return value
    raise SystemExit("Could not read workspace version from Cargo.toml")


def copy_file(source: pathlib.Path, target: pathlib.Path, mode: int | None = None) -> None:
    if not source.is_file():
        raise SystemExit(f"Missing file: {source}")
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(source, target)
    if mode is not None:
        target.chmod(mode)


def copy_tree(source: pathlib.Path, target: pathlib.Path) -> None:
    if not source.is_dir():
        raise SystemExit(f"Missing directory: {source}")
    if target.exists():
        shutil.rmtree(target)
    shutil.copytree(source, target)


def package_name(version: str, platform: str, arch: str) -> str:
    if platform == "linux":
        suffix = "linux-x86_64" if arch == "x64" else "linux-arm64"
    else:
        suffix = "windows-x64"
    return f"sealview-{version}-{suffix}"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--platform", choices=["linux", "windows"], required=True)
    parser.add_argument("--arch", choices=["x64", "arm64"], required=True)
    parser.add_argument("--version", default=None)
    parser.add_argument("--target-dir", type=pathlib.Path, default=ROOT / "target" / "release")
    parser.add_argument("--pdfium", type=pathlib.Path, default=None)
    parser.add_argument("--output-dir", type=pathlib.Path, default=ROOT / "dist")
    args = parser.parse_args()

    if args.platform == "windows" and args.arch != "x64":
        raise SystemExit("Only Windows x64 is currently packaged")

    version = args.version or read_version()
    target_dir = args.target_dir
    name = package_name(version, args.platform, args.arch)
    output_dir = args.output_dir
    output_dir.mkdir(parents=True, exist_ok=True)

    pdfium = args.pdfium
    if pdfium is None:
        env_pdfium = os.environ.get("SEALVIEW_PDFIUM")
        if env_pdfium:
            pdfium = pathlib.Path(env_pdfium)
        else:
            lib_name = "pdfium.dll" if args.platform == "windows" else "libpdfium.so"
            pdfium = ROOT / "vendor" / "pdfium" / "lib" / lib_name
    pdfium = pdfium.resolve()
    if not pdfium.is_file():
        raise SystemExit(f"Missing PDFium library: {pdfium}")

    exe_suffix = ".exe" if args.platform == "windows" else ""

    with tempfile.TemporaryDirectory(prefix="sealview-package-") as temp_dir:
        package = pathlib.Path(temp_dir) / name
        package.mkdir(parents=True, exist_ok=True)

        copy_file(
            target_dir / f"sealview-viewer{exe_suffix}",
            package / f"sealview-viewer{exe_suffix}",
            0o755 if args.platform == "linux" else None,
        )
        copy_file(
            target_dir / f"sealview{exe_suffix}",
            package / f"sealview{exe_suffix}",
            0o755 if args.platform == "linux" else None,
        )

        if args.platform == "linux":
            copy_file(pdfium, package / "libpdfium.so", 0o755)
            copy_file(ROOT / "scripts" / "run-viewer.sh", package / "run-viewer.sh", 0o755)
            copy_file(
                ROOT / "docs" / "PACKAGE_README.md",
                package / "README.md",
            )
        else:
            copy_file(pdfium, package / "pdfium.dll")
            (package / "run-viewer.bat").write_bytes(
                "@echo off\r\n"
                "setlocal\r\n"
                'set "SEALVIEW_PDFIUM=%~dp0pdfium.dll"\r\n'
                '"%~dp0sealview-viewer.exe" %*\r\n'
                .encode("ascii")
            )
            copy_file(
                ROOT / "docs" / "PACKAGE_README_WINDOWS.md",
                package / "README.md",
            )

        copy_file(ROOT / "THIRD_PARTY_NOTICES.md", package / "THIRD_PARTY_NOTICES.md")
        copy_file(
            ROOT / "crates" / "sealview-gui" / "assets" / "icon.png",
            package / "icon.png",
        )
        copy_file(
            ROOT
            / "crates"
            / "sealview-gui"
            / "assets"
            / "DroidSansFallbackFull.LICENSE.txt",
            package
            / "crates"
            / "sealview-gui"
            / "assets"
            / "DroidSansFallbackFull.LICENSE.txt",
        )

        for doc in ("FORMAT.md", "THREAT_MODEL.md", "WINDOWS_BUILD.md", "GLIBC_COMPAT.md"):
            copy_file(ROOT / "docs" / doc, package / "docs" / doc)
        copy_tree(ROOT / "docs" / "screenshots", package / "docs" / "screenshots")
        copy_tree(ROOT / "demo", package / "demo")

        pdfium_license = ROOT / "vendor" / "pdfium" / "LICENSE"
        pdfium_version = ROOT / "vendor" / "pdfium" / "VERSION"
        copy_file(pdfium_license, package / "vendor" / "pdfium" / "LICENSE")
        copy_file(pdfium_version, package / "vendor" / "pdfium" / "VERSION")

        for legal_file in ("LICENSE-MIT", "LICENSE-APACHE", "PATCH_NOTES.md"):
            copy_file(
                ROOT / "vendor" / "eframe" / legal_file,
                package / "vendor" / "eframe" / legal_file,
            )

        if args.platform == "linux":
            archive = output_dir / f"{name}.tar.gz"
            if archive.exists():
                archive.unlink()
            with tarfile.open(archive, "w:gz") as tar:
                tar.add(package, arcname=name)
        else:
            archive = output_dir / f"{name}.zip"
            if archive.exists():
                archive.unlink()
            with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as zf:
                for path in sorted(package.rglob("*")):
                    if path.is_file():
                        zf.write(path, path.relative_to(package.parent))

    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    checksum = archive.with_name(archive.name + ".sha256")
    checksum.write_text(f"{digest}  {archive.name}\n", encoding="utf-8")
    print(f"Created {archive}")
    print(f"SHA-256 {digest}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
