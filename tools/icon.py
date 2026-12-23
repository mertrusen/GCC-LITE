"""Draws the logo: assets/icon.ico and assets/logo.png.

Usage: python tools/icon.py   (needs numpy and Pillow; not needed for building)

The same shapes are drawn inside the program by `Canvas::logo` in src/ui/gfx.rs.
"""

import io
import struct
from pathlib import Path

import numpy as np
from PIL import Image

N = 1024
ASSETS = Path(__file__).resolve().parent.parent / "assets"
# Along the ring, from its upper end to its lower end
RING = [(255, 92, 168), (139, 92, 255), (56, 128, 255), (45, 226, 200)]
OPEN_FROM, OPEN_TO = -8, 52  # degrees, where the ring is open like a G

Y, X = np.mgrid[0:N, 0:N].astype(np.float64)
X = (X + 0.5) / N * 2 - 1
Y = (Y + 0.5) / N * 2 - 1


def cover(distance):
    """Signed distance to an outline -> how much of the pixel is inside."""
    return np.clip(0.5 - distance * N / 2, 0, 1)


def ramp(t, stops):
    t = np.clip(t, 0, 1) * (len(stops) - 1)
    i = np.minimum(t.astype(int), len(stops) - 2)
    k = (t - i)[..., None]
    stops = np.array(stops, float)
    return stops[i] * (1 - k) + stops[i + 1] * k


def tile(half, radius):
    qx, qy = abs(X) - (half - radius), abs(Y) - (half - radius)
    return np.hypot(np.maximum(qx, 0), np.maximum(qy, 0)) + np.minimum(np.maximum(qx, qy), 0) - radius


def ring(radius, half):
    a = np.degrees(np.arctan2(-Y, X)) % 360
    first, last = OPEN_TO, 360 + OPEN_FROM
    d = np.where((a >= first) & (a <= last), abs(np.hypot(X, Y) - radius), 9.0)
    for end in np.radians([first, last]):
        d = np.minimum(d, np.hypot(X - radius * np.cos(end), Y + radius * np.sin(end)))
    # The two round ends reach into the opening; each keeps its own colour.
    middle = (last + first + 360) / 2 % 360
    along = np.where(a > last, 1.0, np.where(a < middle, 1.0, (a - first) / (last - first)))
    return d - half, along


def fan(size):
    r = np.hypot(X, Y) / size
    step = np.pi / 2
    t = np.clip((r - 0.12) / 0.85, 0, 1)
    half = 0.56 * np.sqrt(np.clip(1 - (2 * t - 1.12) ** 2 / 1.28, 0, 1)) + 0.02
    off = (np.arctan2(Y, X) - (0.62 * t - 0.25) + step / 2) % step - step / 2
    blades = np.maximum(np.maximum((abs(off) - half) * r, r - 0.97), 0.275 - r)
    return np.minimum(blades, r - 0.215) * size


def draw(small: bool) -> Image.Image:
    """Small sizes get a thicker ring and a plain hub, which stay readable."""
    edge = tile(0.98 if small else 0.94, 0.42)
    rgb = ramp((X * 0.35 + Y + 1) / 2, [(31, 40, 51), (12, 16, 21)])

    def paint(color, amount):
        nonlocal rgb
        rgb = rgb * (1 - amount[..., None]) + np.asarray(color, float) * amount[..., None]

    if not small:
        paint((255, 255, 255), cover(abs(edge + 0.012) - 0.006) * 0.10)
    d, along = ring(0.62 if small else 0.64, 0.15 if small else 0.11)
    paint(ramp(along, RING), cover(d))
    paint((242, 246, 250), cover(np.hypot(X, Y) - 0.24 if small else fan(0.44)))
    out = np.dstack([np.clip(rgb, 0, 255), cover(edge) * 255])
    return Image.fromarray(out.round().astype(np.uint8), "RGBA")


def bmp_entry(im: Image.Image) -> bytes:
    w, h = im.size
    pixels = np.asarray(im)[::-1, :, [2, 1, 0, 3]]
    row = (w + 31) // 32 * 4
    mask = bytearray(row * h)
    for y, x in zip(*np.nonzero(pixels[:, :, 3] < 8)):
        mask[y * row + x // 8] |= 0x80 >> (x % 8)
    size = pixels.size + len(mask)
    return struct.pack("<IiiHHIIiiII", 40, w, h * 2, 1, 32, 0, size, 0, 0, 0, 0) + pixels.tobytes() + bytes(mask)


def png_entry(im: Image.Image) -> bytes:
    b = io.BytesIO()
    im.save(b, "PNG", optimize=True)
    return b.getvalue()


def main() -> None:
    small, large = draw(True), draw(False)
    items = []
    for s in (16, 20, 24, 32, 40, 48, 256):
        im = (small if s <= 20 else large).resize((s, s), Image.LANCZOS)
        items.append((s, bmp_entry(im) if s <= 32 else png_entry(im)))
    at = 6 + 16 * len(items)
    head, body = struct.pack("<HHH", 0, 1, len(items)), b""
    for s, data in items:
        head += struct.pack("<BBBBHHII", s & 255, s & 255, 0, 0, 1, 32, len(data), at + len(body))
        body += data
    ASSETS.mkdir(exist_ok=True)
    (ASSETS / "icon.ico").write_bytes(head + body)
    large.resize((512, 512), Image.LANCZOS).save(ASSETS / "logo.png", optimize=True)
    print("icon.ico", len(head + body), "bytes")


if __name__ == "__main__":
    main()
