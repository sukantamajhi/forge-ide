"""Draws the Bracer logo: the SVG and every raster size, from one set of coordinates.

The mark is a pair of angular curly braces, `{ }`, with a text caret between them, on a dark tile.
The braces carry a blue-to-teal gradient; the caret is near-white. It says "code" without leaning on the name.
Small sizes (32 px and under) use heavier braces and drop the caret so they stay legible.

    python assets/build_icons.py          (needs Pillow)

Writes assets/bracer-logo.svg, assets/icons/icon-<size>.png and assets/bracer.ico.
"""

from pathlib import Path

from PIL import Image, ImageDraw

HERE = Path(__file__).parent
GRID = 256  # all coordinates below are on a 256 x 256 grid

WHITE = (0xF2, 0xF2, 0xF2)
BLUE, TEAL = (0x4F, 0x9C, 0xFF), (0x2D, 0xD4, 0xBF)
TILE_TOP, TILE_BOTTOM = (0x24, 0x27, 0x30), (0x12, 0x14, 0x19)
TILE_RADIUS = 58

# Angular braces: a pointed middle, chamfered ends. The right one mirrors the left across x = 128.
LEFT_BRACE = [(104, 56), (92, 56), (80, 68), (80, 108), (64, 128), (80, 148), (80, 188), (92, 200), (104, 200)]
RIGHT_BRACE = [(GRID - x, y) for x, y in LEFT_BRACE]
STROKE, STROKE_SMALL = 20, 30
CARET = (122, 90, 12, 76)  # x, y, width, height
SMALL_MAX = 32


def hex_color(rgb):
    return "#%02X%02X%02X" % rgb


def path_d(points):
    first, *rest = points
    return f"M{first[0]} {first[1]}" + "".join(f" L{x} {y}" for x, y in rest)


def svg():
    cx, cy, cw, ch = CARET
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {GRID} {GRID}" width="256" height="256" role="img" aria-label="Bracer">
  <title>Bracer</title>
  <defs>
    <linearGradient id="tile" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0" stop-color="{hex_color(TILE_TOP)}"/>
      <stop offset="1" stop-color="{hex_color(TILE_BOTTOM)}"/>
    </linearGradient>
    <linearGradient id="brace" gradientUnits="userSpaceOnUse" x1="64" y1="56" x2="192" y2="200">
      <stop offset="0" stop-color="{hex_color(BLUE)}"/>
      <stop offset="1" stop-color="{hex_color(TEAL)}"/>
    </linearGradient>
  </defs>
  <rect width="{GRID}" height="{GRID}" rx="{TILE_RADIUS}" fill="url(#tile)"/>
  <g fill="none" stroke="url(#brace)" stroke-width="{STROKE}" stroke-linecap="round" stroke-linejoin="round">
    <path d="{path_d(LEFT_BRACE)}"/>
    <path d="{path_d(RIGHT_BRACE)}"/>
  </g>
  <rect x="{cx}" y="{cy}" width="{cw}" height="{ch}" rx="{cw // 2}" fill="{hex_color(WHITE)}"/>
</svg>
"""


def vertical_gradient(size, top, bottom):
    image = Image.new("RGB", (size, size))
    draw = ImageDraw.Draw(image)
    for y in range(size):
        t = y / max(size - 1, 1)
        draw.line([(0, y), (size, y)], fill=tuple(round(a + (b - a) * t) for a, b in zip(top, bottom)))
    return image


def diagonal_gradient(size, start, end):
    # Pixel-by-pixel along the (64,56) -> (192,200) axis used by the SVG; small and only done once per size.
    scale = size / GRID
    (x0, y0), (x1, y1) = (64 * scale, 56 * scale), (192 * scale, 200 * scale)
    dx, dy = x1 - x0, y1 - y0
    norm = dx * dx + dy * dy
    image = Image.new("RGB", (size, size))
    px = image.load()
    for y in range(size):
        for x in range(size):
            t = min(max(((x - x0) * dx + (y - y0) * dy) / norm, 0), 1)
            px[x, y] = tuple(round(a + (b - a) * t) for a, b in zip(start, end))
    return image


def stroke_mask(size, polylines, width, scale):
    mask = Image.new("L", (size, size), 0)
    draw = ImageDraw.Draw(mask)
    r = width * scale / 2
    for points in polylines:
        pts = [(x * scale, y * scale) for x, y in points]
        draw.line(pts, fill=255, width=round(width * scale), joint="curve")
        for x, y in pts:  # round caps and joins
            draw.ellipse([x - r, y - r, x + r, y + r], fill=255)
    return mask


def render(size):
    big = size * SUPERSAMPLE
    scale = big / GRID
    small = size <= SMALL_MAX
    tile = Image.new("L", (big, big), 0)
    ImageDraw.Draw(tile).rounded_rectangle([0, 0, big - 1, big - 1], radius=TILE_RADIUS * scale, fill=255)
    canvas = vertical_gradient(big, TILE_TOP, TILE_BOTTOM)
    braces = stroke_mask(big, [LEFT_BRACE, RIGHT_BRACE], STROKE_SMALL if small else STROKE, scale)
    canvas.paste(diagonal_gradient(big, BLUE, TEAL), (0, 0), braces)
    if not small:
        x, y, w, h = CARET
        ImageDraw.Draw(canvas).rounded_rectangle(
            [x * scale, y * scale, (x + w) * scale - 1, (y + h) * scale - 1], radius=w / 2 * scale, fill=WHITE
        )
    out = canvas.convert("RGBA")
    out.putalpha(tile)
    return out.resize((size, size), Image.LANCZOS)


SIZES = [16, 24, 32, 48, 64, 128, 256, 512]
ICO_SIZES = [16, 24, 32, 48, 64, 128, 256]
SUPERSAMPLE = 4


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
