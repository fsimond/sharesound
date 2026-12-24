"""Draws the icon: headphones with a broadcast signal inside.

Needs Pillow. Run `python assets/icon.py` to write sharesound.ico and icon.png again.
"""

from math import cos, radians, sin
from pathlib import Path

from PIL import Image, ImageDraw

N = 1024
# Close to the blue of Bluetooth.
TOP, BOTTOM = (40, 150, 255), (0, 92, 214)
WHITE, PALE = (255, 255, 255), (190, 225, 255)


def draw(small):
    """Small sizes get thicker lines and a single colour, to stay readable."""
    shade = Image.new("RGB", (1, N))
    for y in range(N):
        t = y / (N - 1)
        shade.putpixel((0, y), tuple(round(a + (b - a) * t) for a, b in zip(TOP, BOTTOM)))
    mask = Image.new("L", (N, N), 0)
    ImageDraw.Draw(mask).rounded_rectangle((24, 24, N - 24, N - 24), 230, fill=255)
    icon = Image.new("RGBA", (N, N), (0, 0, 0, 0))
    icon.paste(shade.resize((N, N)), (0, 0), mask)
    d = ImageDraw.Draw(icon)

    def arc(cy, r, start, end, width, color):
        box = (512 - r - width / 2, cy - r - width / 2, 512 + r + width / 2, cy + r + width / 2)
        d.arc(box, start, end, fill=color, width=width)
        for angle in (start, end):
            x, y = 512 + r * cos(radians(angle)), cy + r * sin(radians(angle))
            d.ellipse((x - width / 2, y - width / 2, x + width / 2, y + width / 2), fill=color)

    line = 96 if small else 74
    cup = 170 if small else 160
    arc(500, 300, 180, 360, line, WHITE)
    for side in (-1, 1):
        x = 512 + side * 300
        d.rectangle((x - line / 2, 498, x + line / 2, 620), fill=WHITE)
        left = x - cup * (0.62 if side < 0 else 0.38)
        d.rounded_rectangle((left, 536, left + cup, 836), cup * 0.42, fill=WHITE)

    arc(560, 150 if small else 160, 208, 332, line, WHITE if small else PALE)
    dot = 78 if small else 66
    d.ellipse((512 - dot, 640 - dot, 512 + dot, 640 + dot), fill=WHITE)
    return icon


def main():
    folder = Path(__file__).parent
    sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
    images = [draw(size <= 32).resize((size, size), Image.LANCZOS) for size in sizes]
    images[-1].save(folder / "icon.png")
    images[-1].save(
        folder / "sharesound.ico", sizes=[(s, s) for s in sizes], append_images=images[:-1]
    )


main()
