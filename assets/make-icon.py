"""Rebuild starlight.ico with Python, NumPy and Pillow. Installation only needs the ICO."""

from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter

OUT = Path(__file__).resolve().parent
SIZES = (16, 20, 24, 32, 40, 48, 64, 80, 96, 128, 160, 192, 256)
SCALE = 4
S = 256 * SCALE
y, x = np.mgrid[:S, :S].astype(np.float32) / SCALE


def rgb(hex_color):
    return np.array(list(bytes.fromhex(hex_color)), dtype=np.float32)


def blend(a, b, t):
    return a + (b - a) * np.clip(t, 0, 1)[..., None]


def gradient(t, *stops):
    result = rgb(stops[0])
    for index, stop in enumerate(stops[1:]):
        result = blend(result, rgb(stop), t * (len(stops) - 1) - index)
    return result


def glow(mask, radius):
    alpha = Image.fromarray(np.uint8(255 * mask))
    return np.asarray(alpha.filter(ImageFilter.GaussianBlur(radius * SCALE)), np.float32)[..., None] / 255


def ripple(tile, cy, rx, ry, width, *colors):
    u, v = (x - 128) / rx, (y - cy) / ry
    # Approximate normal distance so the narrow ends stay as bright as the front.
    distance = (np.hypot(u, v) - 1) * ry / np.sqrt((u * ry / rx) ** 2 + v ** 2 + 0.01)
    mask = (np.abs(distance) < width * (0.78 + 0.16 * v) / 2).astype(np.float32)
    mask *= np.where(v < 0, np.clip((abs(u) - 0.30) * 1.75, 0, 1) ** 1.3, 1)
    band = gradient(0.5 + u * 0.49, *colors)
    tile += band * (0.48 * glow(mask, 8) + 0.24 * glow(mask, 3))
    return blend(tile, band, mask)


def star(tile, cx, cy, rx, ry, glint=False):
    u, v = (x - cx) / rx, (y - cy) / ry
    shape = (u * u + 0.0015) ** 0.285 + (v * v + 0.0015) ** 0.285
    mask = (shape < 1.154).astype(np.float32)
    if glint:
        tile += rgb("a8c9ff") * glow(mask, 4) * 0.75
        return blend(tile, rgb("e0f7ff"), mask)

    tile += rgb("479aff") * glow(mask, 16) * 0.55 + rgb("71e8ff") * glow(mask, 5) * 0.5
    t = (v + 1) / 2
    light = gradient(t, "ffeace", "fff3f8", "ffffff", "9efffa", "3bdaff")
    shade = gradient(t, "ffe7ee", "eed1ff", "def2ff", "91cdff", "8e83ff")
    facets = blend(light, shade, np.where(u * v > 0, abs(u) + abs(v), 0))
    center = np.exp(-0.5 * ((u / 0.34) ** 2 + (v / 0.40) ** 2))
    return blend(tile, blend(facets, rgb("ffffff"), center * 0.95), mask)


def render(compact=False):
    # Match the dark tile, inset and corner radius of the other desktop controls.
    tile = gradient(y / 256, "242430", "0c0c11")
    haze = np.exp(-0.5 * (((x - 128) / 51) ** 2 + ((y - 151) / 34) ** 2))
    tile += rgb("4470ff") * haze[..., None] * 0.18
    width = 15 if compact else 11.5
    tile = ripple(tile, 165, 79, 35, width, "5156d4", "7971ff", "e36cff", "ff84c5")
    tile = ripple(tile, 162, 46, 18, width, "6785ff", "97fbff", "46deff")
    tile = star(tile, 128, 100, 49, 56)
    if not compact:
        tile = star(tile, 181, 66, 10.5, 13.5, glint=True)
        tile = star(tile, 71, 117, 6.5, 8.5, glint=True)

    image = Image.fromarray(np.uint8(np.clip(tile + 0.5, 0, 255))).convert("RGBA")
    mask = Image.new("L", image.size)
    box = (36, 36, S - 36, S - 36)
    ImageDraw.Draw(mask).rounded_rectangle(box, 228, 255)
    image.putalpha(mask)
    ImageDraw.Draw(image).rounded_rectangle(box, 228, outline=(255, 255, 255, 30), width=6)
    return image


if __name__ == "__main__":
    large, small = render(), render(compact=True)
    frames = [(small if n <= 32 else large).resize((n, n), Image.Resampling.LANCZOS) for n in SIZES]
    for frame in frames:
        # Remove nearly transparent pixels left outside the corners by resampling.
        frame.putalpha(frame.getchannel("A").point(lambda a: 0 if a < 4 else a))
    frames[-1].save(OUT / "starlight.ico", sizes=[f.size for f in frames], append_images=frames[:-1])
    frames[-1].save(OUT / "starlight.png")
