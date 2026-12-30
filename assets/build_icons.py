"""Draws the Bracer logo: the SVG and every raster size, from one set of coordinates.

The mark is syntax-highlighted lines of code on a dark tile: rounded tokens in several colours, indented
like source, with a text caret after the third line. It says "code editor" without leaning on the name.
Small sizes (32 px and under) switch to three heavier bars and drop the caret so they stay legible.

    python assets/build_icons.py          (needs Pillow)

Writes assets/bracer-logo.svg, assets/icons/icon-<size>.png and assets/bracer.ico.
"""

from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).parent
GRID = 256  # all coordinates below are on a 256 x 256 grid

VIOLET, LIGHT, TEAL = (0xA7, 0x8B, 0xFA), (0xE5, 0xE7, 0xEB), (0x2D, 0xD4, 0xBF)
AMBER, BLUE, GREY, CARET = (0xFB, 0xBF, 0x24), (0x5A, 0xA2, 0xFF), (0x8A, 0x90, 0xA0), (0xF2, 0xF2, 0xF2)
TILE_TOP, TILE_BOTTOM = (0x24, 0x27, 0x30), (0x10, 0x12, 0x17)
TILE_RADIUS = 58

# (x, y, width, height, colour): rounded tokens, the corner radius is half the height.
LINES = [
    (54, 58, 40, 22, VIOLET), (102, 58, 68, 22, LIGHT),
    (82, 98, 58, 22, TEAL), (148, 98, 48, 22, AMBER),
    (82, 138, 34, 22, BLUE), (124, 138, 72, 22, GREY),
    (54, 178, 84, 22, BLUE),
    (204, 132, 10, 34, CARET),  # the caret, after the third line
]
LINES_SMALL = [
    (52, 59, 100, 34, BLUE),
    (84, 111, 92, 34, TEAL),
    (52, 163, 124, 34, AMBER),
]

SIZES = [16, 24, 32, 48, 64, 128, 256, 512]
ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]
SUPERSAMPLE = 4


def hex_color(rgb):
    return "#%02X%02X%02X" % rgb


def svg():
    bars = "\n  ".join(
        f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{h / 2:g}" fill="{hex_color(c)}"/>' for x, y, w, h, c in LINES
    )
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {GRID} {GRID}" width="256" height="256" role="img" aria-label="Bracer">
  <title>Bracer</title>
  <defs>
    <linearGradient id="tile" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="{hex_color(TILE_TOP)}"/>
      <stop offset="1" stop-color="{hex_color(TILE_BOTTOM)}"/>
    </linearGradient>
  </defs>
  <rect width="{GRID}" height="{GRID}" rx="{TILE_RADIUS}" fill="url(#tile)"/>
  {bars}
</svg>
"""


def vertical_gradient(size, top, bottom):
    image = Image.new("RGB", (size, size))
    draw = ImageDraw.Draw(image)
    for y in range(size):
        t = y / max(size - 1, 1)
        draw.line([(0, y), (size, y)], fill=tuple(round(a + (b - a) * t) for a, b in zip(top, bottom)))
    return image


def render(size):
    big = size * SUPERSAMPLE
    scale = big / GRID
    mask = Image.new("L", (big, big), 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, big - 1, big - 1], radius=TILE_RADIUS * scale, fill=255)
    canvas = vertical_gradient(big, TILE_TOP, TILE_BOTTOM)
    draw = ImageDraw.Draw(canvas)
    for x, y, w, h, colour in LINES_SMALL if size <= 32 else LINES:
        draw.rounded_rectangle([x * scale, y * scale, (x + w) * scale - 1, (y + h) * scale - 1], radius=h / 2 * scale, fill=colour)
    out = canvas.convert("RGBA")
    out.putalpha(mask)
    return out.resize((size, size), Image.LANCZOS)


def main():
    (HERE / "bracer-logo.svg").write_text(svg(), encoding="utf-8")
    icons = HERE / "icons"
    icons.mkdir(exist_ok=True)
    images = {size: render(size) for size in SIZES}
    for size, image in images.items():
        image.save(icons / f"icon-{size}.png")
    images[256].save(HERE / "bracer.ico", sizes=[(s, s) for s in ICO_SIZES], append_images=[])
    print("wrote bracer-logo.svg, icons/icon-*.png and bracer.ico")


if __name__ == "__main__":
    main()
