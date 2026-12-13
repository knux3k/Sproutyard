#!/usr/bin/env python3
"""Makes the small fixtures of the file format tests (AST-6, decision 0550) in
examples/assets/formats/. Run from the repository root: `python3 tools/make_format_fixtures.py`
(needs Pillow for the JPEG and WebP files; the KTX2 and glTF files are written by hand here).

The picture is 16 x 16: four flat 8 x 8 squares, so a lossy file decodes close to its source.
"""
import json
import struct
from pathlib import Path

from PIL import Image

OUT = Path("examples/assets/formats")
OUT.mkdir(parents=True, exist_ok=True)
RED, GREEN, BLUE, YELLOW = (224, 32, 32), (32, 200, 40), (40, 48, 208), (232, 224, 40)


def quad(alpha=None):
    img = Image.new("RGBA", (16, 16))
    for x in range(16):
        for y in range(16):
            c = [[RED, GREEN], [BLUE, YELLOW]][y // 8][x // 8]
            a = 255
            if alpha is not None and x // 8 == 1 and y // 8 == 1:
                a = alpha
            img.putpixel((x, y), (*c, a))
    return img


quad().convert("RGB").save(OUT / "quad.jpg", quality=95, subsampling=0)
quad().convert("RGB").save(OUT / "quad.webp", quality=95)
quad(alpha=128).save(OUT / "quad-alpha.webp", lossless=True)


def ktx2(path, vk_format, type_size, data):
    ident = b"\xabKTX 20\xbb\r\n\x1a\n"
    index_at = 80
    levels_at = index_at
    dfd_at = levels_at + 24
    dfd = struct.pack("<I", 4)  # no descriptor blocks: only the total size field
    data_at = (dfd_at + len(dfd) + 15) // 16 * 16
    head = struct.pack("<9I", vk_format, type_size, 16, 16, 0, 0, 1, 1, 0)
    index = struct.pack("<4I2Q", dfd_at, len(dfd), 0, 0, 0, 0)
    level = struct.pack("<3Q", data_at, len(data), len(data))
    blob = ident + head + index + level + dfd
    blob += b"\0" * (data_at - len(blob)) + data
    path.write_bytes(blob)


def pixels(srgb_format, bytes_of):
    return bytes(b for y in range(16) for x in range(16) for b in bytes_of([[RED, GREEN], [BLUE, YELLOW]][y // 8][x // 8]))


ktx2(OUT / "quad-rgba8.ktx2", 43, 1, pixels(43, lambda c: (*c, 255)))  # R8G8B8A8_SRGB
ktx2(OUT / "quad-rgb8.ktx2", 23, 1, pixels(23, lambda c: c))  # R8G8B8_UNORM


def rgb565(c):
    return ((c[0] >> 3) << 11) | ((c[1] >> 2) << 5) | (c[2] >> 3)


# BC1: 16 blocks of 8 bytes, colour0 = colour1 = the square's colour, all indices 0.
blocks = b""
for by in range(4):
    for bx in range(4):
        c = rgb565([[RED, GREEN], [BLUE, YELLOW]][by // 2][bx // 2])
        blocks += struct.pack("<HHI", c, c, 0)
ktx2(OUT / "quad-bc1.ktx2", 133, 1, blocks)  # BC1_RGBA_UNORM_BLOCK


def glb(path, doc, blob):
    j = json.dumps(doc, separators=(",", ":")).encode()
    j += b" " * (-len(j) % 4)
    blob += b"\0" * (-len(blob) % 4)
    total = 12 + 8 + len(j) + 8 + len(blob)
    path.write_bytes(
        struct.pack("<4sII", b"glTF", 2, total)
        + struct.pack("<I4s", len(j), b"JSON") + j
        + struct.pack("<I4s", len(blob), b"BIN\0") + blob
    )


# One triangle in the corner of a unit square, stored as in KHR_mesh_quantization: positions
# as 16-bit integers (scaled back by the node), normals as normalized 8-bit, texture
# coordinates as normalized 16-bit. The node scale 0.001 turns 1000 into 1 metre.
pos = b"".join(struct.pack("<hhhh", *p, 0) for p in [(0, 0, 0), (1000, 0, 0), (0, 1000, 0)])
nor = b"".join(struct.pack("<bbbb", 0, 0, 127, 0) for _ in range(3))
uv = b"".join(struct.pack("<HH", *t) for t in [(0, 65535), (65535, 65535), (0, 0)])
idx = struct.pack("<HHH", 0, 1, 2)
parts = [pos, nor, uv, idx]
offsets, at = [], 0
for p in parts:
    offsets.append(at)
    at += len(p) + (-len(p) % 4)
blob = b"".join(p + b"\0" * (-len(p) % 4) for p in parts)
doc = {
    "asset": {"version": "2.0"},
    "extensionsUsed": ["KHR_mesh_quantization"],
    "extensionsRequired": ["KHR_mesh_quantization"],
    "scene": 0,
    "scenes": [{"nodes": [0]}],
    "nodes": [{"mesh": 0, "scale": [0.001, 0.001, 0.001]}],
    "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2}, "indices": 3}]}],
    "accessors": [
        {"bufferView": 0, "componentType": 5122, "count": 3, "type": "VEC3", "min": [0, 0, 0], "max": [1000, 1000, 0]},
        {"bufferView": 1, "componentType": 5120, "normalized": True, "count": 3, "type": "VEC3"},
        {"bufferView": 2, "componentType": 5123, "normalized": True, "count": 3, "type": "VEC2"},
        {"bufferView": 3, "componentType": 5123, "count": 3, "type": "SCALAR"},
    ],
    "bufferViews": [
        {"buffer": 0, "byteOffset": offsets[0], "byteLength": len(pos), "byteStride": 8, "target": 34962},
        {"buffer": 0, "byteOffset": offsets[1], "byteLength": len(nor), "byteStride": 4, "target": 34962},
        {"buffer": 0, "byteOffset": offsets[2], "byteLength": len(uv), "byteStride": 4, "target": 34962},
        {"buffer": 0, "byteOffset": offsets[3], "byteLength": len(idx), "target": 34963},
    ],
    "buffers": [{"byteLength": len(blob)}],
}
glb(OUT / "quantized-triangle.glb", doc, blob)

# The same file asking for a compressed-mesh extension this engine does not read.
doc["extensionsUsed"] = ["KHR_draco_mesh_compression"]
doc["extensionsRequired"] = ["KHR_draco_mesh_compression"]
glb(OUT / "draco-required.glb", doc, blob)
