"""Draws docs/banner.png, the picture at the top of the README and in link previews.

Usage: python tools/banner.py [folder with system.png and fans.png]
Without a folder, the pictures in docs/en are used. Needs Pillow and Windows' fonts.
"""

import math
import pathlib
import sys

from PIL import Image, ImageDraw, ImageFont

ROOT = pathlib.Path(__file__).parent.parent
SCALE = 2  # drawn larger, then made smaller for smooth edges
WIDTH, HEIGHT = 1280, 640
BACK, TEXT, DIM, ACCENT, LINE = "#0c0f14", "#f2f5f8", "#9aa5b1", "#2dd4bf", "#2a313b"
RING = [(45, 212, 191), (59, 130, 246), (139, 92, 246), (236, 72, 153)]


def font(name, size):
    return ImageFont.truetype(f"C:/Windows/Fonts/{name}.ttf", round(size * SCALE))


def mix(at):
    at *= len(RING) - 1
    i = min(int(at), len(RING) - 2)
    return tuple(round(a + (b - a) * (at - i)) for a, b in zip(RING[i], RING[i + 1]))


def ticks(draw, x, y, inner, outer, count, first, sweep):
    """The ring of lines from the gauges of the program."""
    for i in range(count):
        a = math.radians(first + sweep * i / (count - 1))
        dx, dy = math.sin(a), -math.cos(a)
        ends = [(x + r * dx) * SCALE for r in (inner, outer)], [(y + r * dy) * SCALE for r in (inner, outer)]
        draw.line([(ends[0][0], ends[1][0]), (ends[0][1], ends[1][1])], mix(i / (count - 1)), round(5 * SCALE))


def page(banner, picture, x, y, width):
    """A page of the program with round corners and a thin border."""
    w = round(width * SCALE)
    h = round(picture.height * w / picture.width)
    x, y, r = round(x * SCALE), round(y * SCALE), 12 * SCALE
    mask = Image.new("L", (w, h))
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, w - 1, h - 1), r, 255)
    banner.paste(picture.convert("RGB").resize((w, h), Image.LANCZOS), (x, y), mask)
    ImageDraw.Draw(banner).rounded_rectangle((x, y, x + w - 1, y + h - 1), r, None, LINE, 2 * SCALE)


def main():
    folder = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else None
    names = [folder / "system.png", folder / "fans.png"] if folder else [
        ROOT / "docs/en/system-dark.png",
        ROOT / "docs/en/fans-dark.png",
    ]
    system, fans = (Image.open(n) for n in names)

    # GitHub's lists cut off 77 pixels at the top and at the bottom.
    banner = Image.new("RGB", (WIDTH * SCALE, HEIGHT * SCALE), BACK)
    draw = ImageDraw.Draw(banner)
    ticks(draw, 905, 330, 372, 408, 88, -128, 256)
    page(banner, system, 620, 102, 760)
    page(banner, fans, 520, 352, 470)

    logo = Image.open(ROOT / "assets/logo.png").convert("RGBA").resize((84 * SCALE,) * 2, Image.LANCZOS)
    banner.paste(logo, (64 * SCALE, 118 * SCALE), logo)
    left = 64 * SCALE
    draw.text((left, 208 * SCALE), "GCC LITE", TEXT, font("seguisb", 76))
    draw.multiline_text(
        (left, 314 * SCALE),
        "Fans, lights, temperatures\nand updates for\nGIGABYTE motherboards",
        DIM,
        font("segoeui", 27),
        spacing=7 * SCALE,
    )
    draw.text((left, 456 * SCALE), "One small program.", ACCENT, font("seguisb", 25))
    draw.text((left, 488 * SCALE), "No driver, no account.", ACCENT, font("seguisb", 25))
    banner.resize((WIDTH, HEIGHT), Image.LANCZOS).save(ROOT / "docs/banner.png", optimize=True)


main()
