#!/usr/bin/env python3
"""Fetch and unpack the pinned CEF archive into $CEF_PATH.

Workaround for download-cef 2.3.2 hitting ureq's 10 MiB JSON body limit now
that Spotify's CEF index.json exceeds 10 MiB. Mirrors download-cef's layout
and archive.json so cef-dll-sys skips its own download.
"""

from __future__ import annotations

import hashlib
import json
import os
import platform
import re
import shutil
import sys
import tarfile
import time
import urllib.error
import urllib.request
from pathlib import Path

DEFAULT_CDN = "https://cef-builds.spotifycdn.com"
ROOT = Path(__file__).resolve().parent.parent


def pinned_cef_version() -> str:
    lock = (ROOT / "Cargo.lock").read_text(encoding="utf-8")
    m = re.search(
        r'name = "cef-dll-sys"\s*\nversion = "[^"\n]+\+([^"\n]+)"',
        lock,
    )
    if not m:
        raise RuntimeError("Could not find cef-dll-sys version in Cargo.lock")
    return m.group(1)


def host_platform() -> tuple[str, str, str]:
    arch = platform.machine().lower()
    if sys.platform == "darwin":
        if arch in ("arm64", "aarch64"):
            return ("macos", "aarch64", "macosarm64")
        if arch in ("x86_64", "amd64"):
            return ("macos", "x86_64", "macosx64")
    elif sys.platform.startswith("linux"):
        if arch in ("x86_64", "amd64"):
            return ("linux", "x86_64", "linux64")
        if arch in ("aarch64", "arm64"):
            return ("linux", "aarch64", "linuxarm64")
    elif sys.platform in ("win32", "cygwin", "msys"):
        if arch in ("amd64", "x86_64"):
            return ("windows", "x86_64", "windows64")
        if arch in ("arm64", "aarch64"):
            return ("windows", "aarch64", "windowsarm64")
    raise RuntimeError(f"Unsupported platform: {sys.platform} / {arch}")


def fetch_with_retry(url: str, dest: Path | None = None, retries: int = 3) -> bytes:
    last_err: Exception | None = None
    for attempt in range(1, retries + 1):
        try:
            req = urllib.request.Request(url, headers={"User-Agent": "lythos-fetch-cef"})
            with urllib.request.urlopen(req, timeout=120) as resp:
                if dest is None:
                    return resp.read()
                sha = hashlib.sha1()
                with dest.open("wb") as out:
                    while chunk := resp.read(1024 * 1024):
                        out.write(chunk)
                        sha.update(chunk)
                return sha.hexdigest().encode("ascii")
        except (urllib.error.URLError, TimeoutError, OSError) as err:
            last_err = err
            if attempt < retries:
                time.sleep(5 * attempt)
    raise RuntimeError(f"Failed to download {url}: {last_err}")


def extract_cef(archive_path: Path, version_dir: Path, os_name: str, cef_dir: Path) -> None:
    stem = archive_path.name.removesuffix(".tar.bz2")
    extracted = version_dir / stem
    if extracted.exists():
        shutil.rmtree(extracted)

    with tarfile.open(archive_path, "r:bz2") as tf:
        if hasattr(tarfile, "tar_filter"):
            tf.extractall(version_dir, filter="tar")
        else:
            tf.extractall(version_dir)

    if cef_dir.exists():
        shutil.rmtree(cef_dir)
    (extracted / "Release").rename(cef_dir)

    if os_name != "macos":
        resources = extracted / "Resources"
        for entry in resources.iterdir():
            entry.rename(cef_dir / entry.name)

    for name in ("CMakeLists.txt", "cmake", "include", "libcef_dll", "CREDITS.html"):
        (extracted / name).rename(cef_dir / name)

    shutil.rmtree(extracted)


def main() -> int:
    dry_run = "--dry-run" in sys.argv[1:]
    args = [a for a in sys.argv[1:] if a != "--dry-run"]
    cef_root = Path(args[0] if args else os.environ.get("CEF_PATH", ""))
    if not str(cef_root):
        print("CEF_PATH is not set; pass a directory or set CEF_PATH.", file=sys.stderr)
        return 1

    cef_version = pinned_cef_version()
    os_name, arch, cdn_key = host_platform()
    version_dir = cef_root / cef_version
    cef_dir = version_dir / f"cef_{os_name}_{arch}"

    if not dry_run:
        if (cef_dir / "archive.json").is_file():
            print(f"CEF already present: {cef_dir}")
            return 0
        direct_meta = cef_root / "archive.json"
        if direct_meta.is_file():
            try:
                meta = json.loads(direct_meta.read_text(encoding="utf-8"))
                if f"cef_binary_{cef_version}+" in meta.get("name", ""):
                    print(f"CEF already present: {cef_root}")
                    return 0
            except (OSError, ValueError):
                pass

    base_url = os.environ.get("CEF_DOWNLOAD_URL", DEFAULT_CDN).rstrip("/")
    print(f"Fetching CEF index for {cef_version} ({cdn_key})...")
    index = json.loads(fetch_with_retry(f"{base_url}/index.json"))

    versions = index.get(cdn_key, {}).get("versions", [])
    prefix = f"{cef_version}+"
    match = next((v for v in versions if v.get("cef_version", "").startswith(prefix)), None)
    if match is None:
        raise RuntimeError(f"CEF {cef_version} not found for {cdn_key} in index.json")

    minimal = next((f for f in match.get("files", []) if f.get("type") == "minimal"), None)
    if minimal is None:
        raise RuntimeError(f"No minimal archive for CEF {cef_version} ({cdn_key})")

    file_name = minimal["name"]
    expected_sha1 = minimal["sha1"]
    if dry_run:
        print(f"Resolved {file_name} (sha1={expected_sha1}) -> {cef_dir}")
        return 0

    version_dir.mkdir(parents=True, exist_ok=True)
    archive_path = version_dir / file_name
    print(f"Downloading {base_url}/{file_name}...")
    actual_sha1 = fetch_with_retry(f"{base_url}/{file_name}", dest=archive_path).decode("ascii")
    if actual_sha1 != expected_sha1:
        archive_path.unlink(missing_ok=True)
        raise RuntimeError(f"SHA1 mismatch for {file_name}: got {actual_sha1}, expected {expected_sha1}")

    print(f"Extracting to {cef_dir}...")
    extract_cef(archive_path, version_dir, os_name, cef_dir)
    archive_path.unlink(missing_ok=True)

    archive_meta = {"type": "minimal", "name": file_name, "sha1": expected_sha1}
    (cef_dir / "archive.json").write_text(json.dumps(archive_meta, indent=2), encoding="utf-8")
    print(f"Ready: {cef_dir}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
