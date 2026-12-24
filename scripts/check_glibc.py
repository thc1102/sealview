#!/usr/bin/env python3
"""Fail if ELF binaries require a glibc symbol version newer than --max."""

from __future__ import annotations

import argparse
import re
import subprocess
import sys

VERSION_RE = re.compile(r"Name:\s+GLIBC_(\d+(?:\.\d+)+)")


def as_tuple(version: str):
    return tuple(int(part) for part in version.split("."))


def required_versions(readelf: str, path: str):
    result = subprocess.run(
        [readelf, "--version-info", path],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        universal_newlines=True,
    )
    if result.returncode != 0:
        raise SystemExit(
            "readelf failed for {}: {}".format(path, result.stderr.strip())
        )
    versions = set(VERSION_RE.findall(result.stdout))
    # Some readelf variants print the symbol version without the "Name:" prefix.
    versions.update(re.findall(r"GLIBC_(\d+(?:\.\d+)+)", result.stdout))
    return versions


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--max", default="2.28", help="maximum allowed glibc version")
    parser.add_argument("--readelf", default="readelf")
    parser.add_argument("files", nargs="+")
    args = parser.parse_args()

    limit = as_tuple(args.max)
    failed = False
    for path in args.files:
        versions = required_versions(args.readelf, path)
        if not versions:
            print("{}: no glibc symbol versions found".format(path))
            continue
        highest = max(versions, key=as_tuple)
        status = "OK" if as_tuple(highest) <= limit else "TOO NEW"
        print("{}: highest GLIBC_{} (limit {}) {}".format(path, highest, args.max, status))
        if as_tuple(highest) > limit:
            failed = True
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
