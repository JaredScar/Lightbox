#!/usr/bin/env python3
"""Write a mixed synthetic library that can be uploaded to Lightbox.

The default run writes 5,100 small files:

- JPEG with no GPS, and JPEG with a GPS EXIF block
- PNG photos and PNG screenshots
- MP4 and MOV, each copied from one ffmpeg encode
- Live-photo pairs (a JPEG and a MOV that share a stem)
- DNG files that are tiny uncompressed TIFF images

HEIC is not produced. The ffmpeg build used here has no HEIC muxer, and a
renamed MP4 would not be a HEIC file. Camera RAW samples are not invented
beyond this synthetic DNG.

Example:
  python tools/seed/seed.py --out tools/seed/out
  python tools/seed/seed.py --out tools/seed/out --count 24
"""

from __future__ import annotations

import argparse
import shutil
import struct
import subprocess
import tempfile
from pathlib import Path

# 1x1 baseline JPEG, used as the no-GPS photo and as the base of the GPS photo.
JPEG = bytes(
    [
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 0x4A, 0x46, 0x49, 0x46, 0x00, 0x01,
        0x01, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0xFF, 0xDB, 0x00, 0x43,
        0x00, 0x08, 0x06, 0x06, 0x07, 0x06, 0x05, 0x08, 0x07, 0x07, 0x07, 0x09,
        0x09, 0x08, 0x0A, 0x0C, 0x14, 0x0D, 0x0C, 0x0B, 0x0B, 0x0C, 0x19, 0x12,
        0x13, 0x0F, 0x14, 0x1D, 0x1A, 0x1F, 0x1E, 0x1D, 0x1A, 0x1C, 0x1C, 0x20,
        0x24, 0x2E, 0x27, 0x20, 0x22, 0x2C, 0x23, 0x1C, 0x1C, 0x28, 0x37, 0x29,
        0x2C, 0x30, 0x31, 0x34, 0x34, 0x34, 0x1F, 0x27, 0x39, 0x3D, 0x38, 0x32,
        0x3C, 0x2E, 0x33, 0x34, 0x32, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x01,
        0x00, 0x01, 0x01, 0x01, 0x11, 0x00, 0xFF, 0xC4, 0x00, 0x14, 0x00, 0x01,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x09, 0xFF, 0xC4, 0x00, 0x14, 0x10, 0x01, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00,
        0x7F, 0x00, 0xFF, 0xD9,
    ]
)

# Default mix sums to 5,100 files. A live pair is two files.
MIX = (
    ("jpeg", 2500),
    ("jpeg-gps", 1000),
    ("png", 500),
    ("screenshot", 300),
    ("mp4", 300),
    ("mov", 200),
    ("live", 100),
    ("dng", 100),
)


def main() -> None:
    parser = argparse.ArgumentParser(description="write a mixed synthetic photo library")
    parser.add_argument("--out", type=Path, default=Path("tools/seed/out"))
    parser.add_argument("--count", type=int, default=sum(count for _, count in MIX))
    args = parser.parse_args()
    if args.count < 1:
        raise SystemExit("--count must be at least 1")
    ffmpeg = shutil.which("ffmpeg")
    if ffmpeg is None:
        raise SystemExit("ffmpeg is required to encode the PNG, MP4, and MOV samples")
    templates = encode_templates(ffmpeg)
    plan = scale(args.count)
    args.out.mkdir(parents=True, exist_ok=True)
    width = max(4, len(str(args.count)))
    index = 0
    for kind, count in plan:
        for _ in range(count):
            write_one(args.out, kind, index, width, templates)
            index += 1 if kind != "live" else 2
    manifest = args.out / "MANIFEST.txt"
    lines = [f"{kind} {count}" for kind, count in plan]
    lines.append("heic skipped: this ffmpeg build has no HEIC muxer")
    lines.append("dng files are synthetic uncompressed TIFF images, not camera RAW")
    manifest.write_text("\n".join(lines) + "\n", encoding="utf-8")
    files = index
    print(f"wrote {files} files to {args.out}")


def scale(count: int) -> list[tuple[str, int]]:
    total = sum(item for _, item in MIX)
    if count == total:
        return list(MIX)
    raw = [(kind, count * item / total) for kind, item in MIX]
    plan = [(kind, int(amount)) for kind, amount in raw]
    short = count - sum(amount for _, amount in plan)
    order = [
        index
        for _, index in sorted(
            ((amount - int(amount), index) for index, (_, amount) in enumerate(raw)),
            reverse=True,
        )
    ]
    cursor = 0
    while short > 0 and order:
        kind, amount = plan[order[cursor % len(order)]]
        plan[order[cursor % len(order)]] = (kind, amount + 1)
        short -= 1
        cursor += 1
    return [(kind, amount) for kind, amount in plan if amount > 0]


def write_one(out: Path, kind: str, index: int, width: int, templates: dict[str, bytes]) -> None:
    stem = f"seed-{index:0{width}d}"
    if kind == "jpeg":
        (out / f"{stem}.jpg").write_bytes(templates["jpeg"])
    elif kind == "jpeg-gps":
        (out / f"{stem}.jpg").write_bytes(templates["jpeg-gps"])
    elif kind == "png":
        (out / f"{stem}.png").write_bytes(templates["png"])
    elif kind == "screenshot":
        (out / f"screenshot-{index:0{width}d}.png").write_bytes(templates["png"])
    elif kind == "mp4":
        (out / f"{stem}.mp4").write_bytes(templates["mp4"])
    elif kind == "mov":
        (out / f"{stem}.mov").write_bytes(templates["mov"])
    elif kind == "live":
        (out / f"{stem}.jpg").write_bytes(templates["jpeg"])
        (out / f"{stem}.mov").write_bytes(templates["mov"])
    elif kind == "dng":
        (out / f"{stem}.dng").write_bytes(templates["dng"])
    else:
        raise SystemExit(f"unknown kind {kind}")


def encode_templates(ffmpeg: str) -> dict[str, bytes]:
    with tempfile.TemporaryDirectory() as temp_name:
        temp = Path(temp_name)
        png = temp / "sample.png"
        mp4 = temp / "sample.mp4"
        mov = temp / "sample.mov"
        run(
            ffmpeg,
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=0x336699:s=16x16:d=0.2",
            "-frames:v",
            "1",
            str(png),
        )
        run(
            ffmpeg,
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=16x16:d=0.2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            str(mp4),
        )
        run(
            ffmpeg,
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=gray:s=16x16:d=0.2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-f",
            "mov",
            str(mov),
        )
        return {
            "jpeg": JPEG,
            "jpeg-gps": jpeg_with_gps(JPEG),
            "png": png.read_bytes(),
            "mp4": mp4.read_bytes(),
            "mov": mov.read_bytes(),
            "dng": tiny_tiff(),
        }


def run(program: str, *args: str) -> None:
    result = subprocess.run([program, *args], check=False)
    if result.returncode != 0:
        raise SystemExit(f"{program} failed while encoding a seed sample")


def jpeg_with_gps(jpeg: bytes) -> bytes:
    """Insert an EXIF APP1 segment with a fixed GPS position after the SOI."""
    if not jpeg.startswith(b"\xff\xd8"):
        raise SystemExit("seed JPEG is missing its SOI marker")
    payload = b"Exif\x00\x00" + gps_tiff()
    segment = b"\xff\xe1" + struct.pack(">H", len(payload) + 2) + payload
    return jpeg[:2] + segment + jpeg[2:]


def gps_tiff() -> bytes:
    """Little-endian TIFF: IFD0 points at a GPS IFD for 40°41'0\" N, 74°0'0\" W."""
    gps_ifd = 26
    latitude_offset = 80
    longitude_offset = 104

    def entry(tag: int, kind: int, count: int, value: int) -> bytes:
        return struct.pack("<HHII", tag, kind, count, value)

    ifd0 = struct.pack("<H", 1)
    ifd0 += entry(0x8825, 4, 1, gps_ifd)
    ifd0 += struct.pack("<I", 0)
    gps = struct.pack("<H", 4)
    gps += entry(1, 2, 2, 0x0000004E)  # "N\0" in the value field
    gps += entry(2, 5, 3, latitude_offset)
    gps += entry(3, 2, 2, 0x00000057)  # "W\0"
    gps += entry(4, 5, 3, longitude_offset)
    gps += struct.pack("<I", 0)

    def rationals(*pairs: tuple[int, int]) -> bytes:
        return b"".join(struct.pack("<II", num, den) for num, den in pairs)

    body = (
        b"II\x2a\x00"
        + struct.pack("<I", 8)
        + ifd0
        + gps
        + rationals((40, 1), (41, 1), (0, 1), (74, 1), (0, 1), (0, 1))
    )
    if len(body) != longitude_offset + 24:
        raise SystemExit(f"GPS TIFF layout drifted: {len(body)}")
    return body


def tiny_tiff() -> bytes:
    """8×8 uncompressed RGB TIFF. Saved with a .dng name by the caller."""
    width = 8
    height = 8
    pixels = bytes([index % 256 for index in range(width * height * 3)])
    bits_offset = 8 + 2 + 12 * 11 + 4
    strip_offset = bits_offset + 6

    def entry(tag: int, kind: int, count: int, value: int) -> bytes:
        return struct.pack("<HHII", tag, kind, count, value)

    ifd = struct.pack("<H", 11)
    ifd += entry(256, 3, 1, width)  # ImageWidth
    ifd += entry(257, 3, 1, height)  # ImageLength
    ifd += entry(258, 3, 3, bits_offset)  # BitsPerSample, 8,8,8
    ifd += entry(259, 3, 1, 1)  # Compression none
    ifd += entry(262, 3, 1, 2)  # RGB
    ifd += entry(273, 4, 1, strip_offset)  # StripOffsets
    ifd += entry(277, 3, 1, 3)  # SamplesPerPixel
    ifd += entry(278, 3, 1, height)  # RowsPerStrip
    ifd += entry(279, 4, 1, len(pixels))  # StripByteCounts
    ifd += entry(282, 5, 1, strip_offset + len(pixels))  # XResolution
    ifd += entry(283, 5, 1, strip_offset + len(pixels) + 8)  # YResolution
    ifd += struct.pack("<I", 0)
    header = b"II\x2a\x00" + struct.pack("<I", 8)
    bits = struct.pack("<HHH", 8, 8, 8)
    resolution = struct.pack("<II", 72, 1) + struct.pack("<II", 72, 1)
    body = header + ifd + bits
    if len(body) != strip_offset:
        raise SystemExit(f"TIFF layout drifted: {len(body)} != {strip_offset}")
    return body + pixels + resolution


if __name__ == "__main__":
    main()
