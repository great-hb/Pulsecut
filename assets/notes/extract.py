#!/usr/bin/env python3
"""Extract ChroViewer's note meshes and procedural reflection cube map.

Usage:
  python assets/notes/extract.py [note-mesh-data.ts] [note-reflection.ts] [output.bin]

The output is PCN1, followed by the five packed triangle meshes and six 256x256
reflection faces. Mesh vertices retain ChroViewer's position and normal data.
"""

from __future__ import annotations

import argparse
import base64
import math
import re
import struct
import zlib
from pathlib import Path


MESH_NAMES = ("noteBodyMesh", "arrowMesh", "dotMesh", "bombMesh", "chainLinkMesh")
SIZE = 256
GOLDEN_ANGLE = math.pi * (3.0 - math.sqrt(5.0))


def packed_mesh(source: str, name: str) -> tuple[int, bytes]:
    match = re.search(
        rf"export const {name}: PackedMesh = \{{\s*vertexCount:\s*(\d+),\s*data:\s*\[(.*?)\]\.join\(''\)",
        source,
        re.DOTALL,
    )
    if match is None:
        raise ValueError(f"could not find packed mesh {name}")
    count = int(match.group(1))
    encoded = "".join(re.findall(r"'([^']*)'", match.group(2)))
    data = zlib.decompress(base64.b64decode(encoded))
    expected = count * 6 * 4
    if len(data) != expected or count % 3:
        raise ValueError(f"invalid {name}: {count} vertices, {len(data)} bytes")
    values = struct.unpack(f"<{count * 6}f", data)
    positions = values[: count * 3]
    normals = values[count * 3 :]
    interleaved = bytearray()
    for vertex in range(count):
        start = vertex * 3
        interleaved.extend(struct.pack("<6f", *positions[start : start + 3], *normals[start : start + 3]))
    return count, bytes(interleaved)


def reflection_cube(source: str) -> bytes:
    match = re.search(r"const WEIGHTS = new Float64Array\(\[(.*?)\]\);", source, re.DOTALL)
    if match is None:
        raise ValueError("could not find the reflection weights")
    weights = [float(value) for value in re.findall(r"[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?", match.group(1))]
    if not weights:
        raise ValueError("reflection weight table is empty")

    terms = []
    for index, weight in enumerate(weights):
        y = 1.0 - (2.0 * (index + 0.5)) / len(weights)
        radius = math.sqrt(1.0 - y * y)
        angle = index * GOLDEN_ANGLE
        terms.append((math.cos(angle) * radius, y, math.sin(angle) * radius, weight))

    faces = []
    for face in range(6):
        pixels = bytearray()
        for row in range(SIZE):
            v = ((row + 0.5) / SIZE) * 2.0 - 1.0
            for column in range(SIZE):
                u = ((column + 0.5) / SIZE) * 2.0 - 1.0
                if face == 0:
                    direction = (1.0, -v, -u)
                elif face == 1:
                    direction = (-1.0, -v, u)
                elif face == 2:
                    direction = (u, 1.0, v)
                elif face == 3:
                    direction = (u, -1.0, -v)
                elif face == 4:
                    direction = (u, -v, 1.0)
                else:
                    direction = (-u, -v, -1.0)

                inverse_length = 1.0 / math.sqrt(sum(component * component for component in direction))
                x, y, z = (component * inverse_length for component in direction)
                value = 0.420983
                for tx, ty, tz, weight in terms:
                    dot = x * tx + y * ty + z * tz
                    value += weight * math.exp(128.0 * (dot - 1.0))
                value = min(max(value, 24.0 / 255.0), 1.0)
                if value < 80.0 / 255.0:
                    progress = (value - 24.0 / 255.0) / (56.0 / 255.0)
                    value = 64.0 / 255.0 + progress * (16.0 / 255.0)
                pixels.append(math.floor(value * 255.0 + 0.5))
        faces.append(bytes(pixels))
    return b"".join(faces)


def main() -> None:
    root = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mesh_source", nargs="?", type=Path, default=root / "chroviewer-main/src/renderer/note-mesh-data.ts")
    parser.add_argument("reflection_source", nargs="?", type=Path, default=root / "chroviewer-main/src/renderer/note-reflection.ts")
    parser.add_argument("output", nargs="?", type=Path, default=root / "assets/notes/chroviewer.bin")
    args = parser.parse_args()

    mesh_text = args.mesh_source.read_text(encoding="utf-8")
    reflection_text = args.reflection_source.read_text(encoding="utf-8")
    output = bytearray(b"PCN1")
    output.extend(struct.pack("<I", len(MESH_NAMES)))
    counts = []
    for name in MESH_NAMES:
        count, data = packed_mesh(mesh_text, name)
        counts.append(count)
        output.extend(struct.pack("<I", count))
        output.extend(data)
    output.extend(reflection_cube(reflection_text))

    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_bytes(output)
    print(f"wrote {args.output}: meshes={dict(zip(MESH_NAMES, counts))}, bytes={len(output)}")


if __name__ == "__main__":
    main()
