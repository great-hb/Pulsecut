"""Optional rebuild of the embedded flag textures. Requires resvg-py and Pillow."""
from io import BytesIO
from pathlib import Path
import hashlib
import re
import urllib.request
import zipfile
from PIL import Image
from resvg_py import svg_to_bytes

ROOT = Path(__file__).resolve().parents[1]
REVISION = "c09927e63705529bbf59ca6684cd9b23225dddad"
DIGEST = "fe3e40259e3d26f130e1516d988f5454cb3b47b66bba97ec3b8a17079d0ca183"


def texture(item):
    code, svg = item
    # Preserve the SVG viewBox while rendering compound paths and clip masks.
    png = svg_to_bytes(svg_string=svg.decode("utf-8-sig"), width=192, skip_system_fonts=True)
    with Image.open(BytesIO(png)) as flag:
        pixels = flag.convert("RGBA").resize((32, 20), Image.Resampling.LANCZOS).tobytes("raw", "BGRA")
    if len(pixels) != 32 * 20 * 4 or not any(pixels[3::4]):
        raise ValueError("Bad flag for " + code)
    return code.upper().encode("ascii") + pixels


if __name__ == "__main__":
    archive = ROOT / "target" / "country-flags.zip"
    archive.parent.mkdir(exist_ok=True)
    if not archive.is_file():
        url = "https://codeload.github.com/hampusborgos/country-flags/zip/" + REVISION
        with urllib.request.urlopen(url, timeout=45) as response:
            archive.write_bytes(response.read())
    if hashlib.sha256(archive.read_bytes()).hexdigest() != DIGEST:
        raise ValueError("Unexpected flag archive")
    with zipfile.ZipFile(archive) as files:
        flags = [(Path(s).stem, files.read(s)) for s in sorted(files.namelist())
                 if re.search(r"/svg/[a-z]{2}\.svg$", s)]
    data = b"".join(map(texture, flags))
    (ROOT / "assets" / "flags.bin").write_bytes(data)
    print(len(flags), "countries and territories")
