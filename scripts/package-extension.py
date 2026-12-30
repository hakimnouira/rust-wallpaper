#!/usr/bin/env python3
"""Package the Chromium extension as a Chrome Web Store ZIP or signed CRX3."""

from __future__ import annotations

import argparse
import base64
import hashlib
import json
import os
import shutil
import struct
import subprocess
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
EXTENSION_DIR = ROOT / "extensions" / "chrome"
CRX_PATH = ROOT / "extensions" / "chrome.crx"
RUNTIME_FILES = (
    "background.js",
    "content.js",
    "content.css",
    "popup.html",
    "popup.js",
)


def resolve_key_path() -> Path:
    env_key = os.environ.get("RUST_WALLPAPER_EXTENSION_KEY")
    if env_key:
        return Path(env_key)

    appdata_key = (
        Path(os.environ.get("APPDATA", Path.home()))
        / "RustWallpaper"
        / "keys"
        / "chrome-extension.pem"
    )
    if appdata_key.is_file():
        return appdata_key

    repo_key = ROOT / "extensions" / "chrome.pem"
    if repo_key.is_file():
        return repo_key

    return appdata_key


def varint(value: int) -> bytes:
    out = bytearray()
    while value > 0x7F:
        out.append((value & 0x7F) | 0x80)
        value >>= 7
    out.append(value)
    return bytes(out)


def field_bytes(number: int, value: bytes) -> bytes:
    return varint((number << 3) | 2) + varint(len(value)) + value


def find_openssl() -> str:
    found = shutil.which("openssl")
    if found:
        return found
    git_bin = shutil.which("git")
    candidates = [
        Path("C:/Program Files/Git/usr/bin/openssl.exe"),
        Path("D:/Program Files/Git/usr/bin/openssl.exe"),
    ]
    if git_bin:
        git_root = Path(git_bin).resolve().parents[1]
        candidates.insert(0, git_root / "usr" / "bin" / "openssl.exe")
        candidates.insert(1, git_root / "mingw64" / "bin" / "openssl.exe")
    for candidate in candidates:
        if candidate.is_file():
            return str(candidate)
    raise SystemExit("openssl executable not found. Install openssl or ensure Git is in PATH.")


def validate_manifest(manifest: dict) -> None:
    if manifest.get("manifest_version") != 3:
        raise SystemExit(f"Invalid manifest_version: {manifest.get('manifest_version')!r} (expected 3)")

    description = manifest.get("description", "")
    if not isinstance(description, str) or len(description) > 132:
        raise SystemExit(f"Manifest description must be <= 132 chars (got {len(description)})")

    icons = manifest.get("icons", {})
    if not isinstance(icons, dict) or not icons:
        raise SystemExit("Manifest must define icons")

    for size, rel_path in icons.items():
        icon_file = EXTENSION_DIR / rel_path
        if not icon_file.is_file():
            raise SystemExit(f"Missing icon for size {size}: {icon_file}")


def collect_runtime_files() -> list[tuple[Path, str]]:
    files: list[tuple[Path, str]] = []
    for name in RUNTIME_FILES:
        path = EXTENSION_DIR / name
        if not path.is_file():
            raise SystemExit(f"Missing required runtime file: {path}")
        files.append((path, name))

    icons_dir = EXTENSION_DIR / "icons"
    if not icons_dir.is_dir():
        raise SystemExit(f"Missing icons directory: {icons_dir}")
    for icon_path in sorted(icons_dir.glob("*.png")):
        files.append((icon_path, f"icons/{icon_path.name}"))

    return files


def build_cws_zip(output_path: Path) -> None:
    manifest_path = EXTENSION_DIR / "manifest.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    validate_manifest(manifest)

    # Chrome Web Store rejects packages that include a hardcoded public "key".
    cws_manifest = dict(manifest)
    cws_manifest.pop("key", None)

    runtime_files = collect_runtime_files()
    output_path.parent.mkdir(parents=True, exist_ok=True)

    with zipfile.ZipFile(output_path, "w", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr("manifest.json", json.dumps(cws_manifest, indent=2) + "\n")
        for src_path, arc_name in runtime_files:
            archive.write(src_path, arc_name)

    print(f"Wrote CWS ZIP: {output_path} ({output_path.stat().st_size} bytes)")
    print(f"Version: {cws_manifest.get('version')} | Files: {len(runtime_files) + 1}")


def build_crx3() -> None:
    key_path = resolve_key_path()
    if not key_path.is_file():
        raise SystemExit(
            f"Signing key not found: {key_path}. "
            "Set RUST_WALLPAPER_EXTENSION_KEY or place chrome-extension.pem in %APPDATA%\\RustWallpaper\\keys\\ or extensions/chrome.pem."
        )

    openssl_bin = find_openssl()

    with tempfile.TemporaryDirectory(prefix="rw-extension-") as temp_dir:
        temp = Path(temp_dir)
        public_der = temp / "public.der"
        subprocess.run(
            [openssl_bin, "pkey", "-in", str(key_path), "-pubout", "-outform", "DER", "-out", str(public_der)],
            check=True,
            stdout=subprocess.DEVNULL,
        )
        public_key = public_der.read_bytes()
        public_b64 = base64.b64encode(public_key).decode("ascii")

        manifest_path = EXTENSION_DIR / "manifest.json"
        manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
        manifest["key"] = public_b64
        validate_manifest(manifest)
        manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")

        zip_path = temp / "extension.zip"
        with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_DEFLATED) as archive:
            for src_path, arc_name in collect_runtime_files():
                archive.write(src_path, arc_name)
            archive.writestr("manifest.json", manifest_path.read_bytes())
        zip_bytes = zip_path.read_bytes()

        crx_id = hashlib.sha256(public_key).digest()[:16]
        signed_header_data = field_bytes(1, crx_id)
        signed_data = (
            b"CRX3 SignedData\0"
            + struct.pack("<I", len(signed_header_data))
            + signed_header_data
            + zip_bytes
        )
        signed_data_path = temp / "signed-data.bin"
        signature_path = temp / "signature.bin"
        signed_data_path.write_bytes(signed_data)
        subprocess.run(
            [
                openssl_bin,
                "dgst",
                "-sha256",
                "-sign",
                str(key_path),
                "-out",
                str(signature_path),
                str(signed_data_path),
            ],
            check=True,
            stdout=subprocess.DEVNULL,
        )
        proof = field_bytes(1, public_key) + field_bytes(2, signature_path.read_bytes())
        crx_header = field_bytes(1, proof) + field_bytes(10_000, signed_header_data)
        CRX_PATH.write_bytes(b"Cr24" + struct.pack("<II", 3, len(crx_header)) + crx_header + zip_bytes)

        extension_id = "".join(
            chr(ord("a") + nibble) for byte in crx_id for nibble in (byte >> 4, byte & 0x0F)
        )
        print(f"Wrote {CRX_PATH} ({CRX_PATH.stat().st_size} bytes)")
        print(f"Extension ID: {extension_id}")


def main() -> None:
    parser = argparse.ArgumentParser(description="Package RustWallpaper Companion Chrome extension.")
    parser.add_argument(
        "--cws-zip",
        type=Path,
        default=None,
        help="Build a clean Chrome Web Store upload ZIP (strips manifest key and non-runtime files).",
    )
    args = parser.parse_args()

    if args.cws_zip is not None:
        build_cws_zip(args.cws_zip)
    else:
        build_crx3()


if __name__ == "__main__":
    main()
