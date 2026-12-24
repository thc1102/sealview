#!/usr/bin/env python3
"""Download and verify the pinned PDFium binary for a target platform.

The release packages are built with the same PDFium version and the SHA-256
digests are pinned here, so CI builds are reproducible and do not silently
pick up a new PDFium release.
"""

from __future__ import annotations

import argparse
import hashlib
import os
import pathlib
import tarfile
import tempfile
import urllib.request

PDFIUM_VERSION = "161.0.8206.0"
PDFIUM_TAG = "chromium%2F8206"
BASE_URL = (
    "https://github.com/bblanchon/pdfium-binaries/"
    "releases/download/" + PDFIUM_TAG
)

# (platform, arch) -> (archive name, sha256, path inside archive, output file name)
ASSETS = {
    ("linux", "x64"): (
        "pdfium-linux-x64.tgz",
        "d9a0530e58ba813240eb699ad47c1c699e4dd6f967941b4a76ca1e9e61f38d89",
        "lib/libpdfium.so",
        "libpdfium.so",
    ),
    ("linux", "arm64"): (
        "pdfium-linux-arm64.tgz",
        "f45c3e58b3d1a478533ac19fd8a508e19c6bb847a98de6b320c0e51b14628971",
        "lib/libpdfium.so",
        "libpdfium.so",
    ),
    ("windows", "x64"): (
        "pdfium-win-x64.tgz",
        "6b24b1d1247e2471ef90042546ec8500bffc3d6948b03c367bc148e87dd45489",
        "bin/pdfium.dll",
        "pdfium.dll",
    ),
}


def fetch(asset: str, expected_sha256: str) -> bytes:
    url = f"{BASE_URL}/{asset}"
    request = urllib.request.Request(
        url,
        headers={"User-Agent": "SealView-CI/0.1 (+https://github.com/thc1102/sealview)"},
    )
    with urllib.request.urlopen(request, timeout=120) as response:
        data = response.read()
    digest = hashlib.sha256(data).hexdigest()
    if digest != expected_sha256:
        raise SystemExit(
            f"SHA-256 mismatch for {asset}: expected {expected_sha256}, got {digest}"
        )
    return data


def extract(data: bytes, platform: str, arch: str, dest: pathlib.Path) -> pathlib.Path:
    asset, _digest, member_name, output_name = ASSETS[(platform, arch)]
    tmp_dir = pathlib.Path(tempfile.mkdtemp(prefix="sealview-pdfium-"))
    archive_path = tmp_dir / asset
    archive_path.write_bytes(data)
    try:
        with tarfile.open(archive_path, "r:gz") as archive:
            wanted = {
                member_name: f"lib/{output_name}",
                "LICENSE": "LICENSE",
                "VERSION": "VERSION",
            }
            found = set()
            for member in archive.getmembers():
                name = member.name.lstrip("./")
                if name not in wanted or not member.isfile():
                    continue
                source = archive.extractfile(member)
                if source is None:
                    raise SystemExit(f"Unable to read {member.name} from {asset}")
                target = dest / wanted[name]
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(source.read())
                found.add(name)
            missing = set(wanted) - found
            if missing:
                raise SystemExit(f"{asset} is missing: {', '.join(sorted(missing))}")
        library = dest / "lib" / output_name
        library.chmod(0o755)
        return library
    finally:
        for child in tmp_dir.glob("*"):
            try:
                child.unlink()
            except FileNotFoundError:
                pass
        try:
            tmp_dir.rmdir()
        except OSError:
            pass


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--platform", choices=["linux", "windows"], required=True)
    parser.add_argument("--arch", choices=["x64", "arm64"], required=True)
    parser.add_argument(
        "--dest",
        type=pathlib.Path,
        default=pathlib.Path("vendor/pdfium"),
        help="destination root (default: vendor/pdfium)",
    )
    args = parser.parse_args()

    asset, sha256, _member, _output = ASSETS[(args.platform, args.arch)]
    data = fetch(asset, sha256)
    dest = args.dest
    dest.mkdir(parents=True, exist_ok=True)
    library = extract(data, args.platform, args.arch, dest).resolve()
    print(f"PDFium {PDFIUM_VERSION} ({args.platform}/{args.arch})")
    print(f"library: {library}")

    # GitHub Actions: make the library available to following steps.
    if os.environ.get("GITHUB_ENV"):
        with open(os.environ["GITHUB_ENV"], "a", encoding="utf-8") as env_file:
            env_file.write(f"SEALVIEW_PDFIUM={library}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
