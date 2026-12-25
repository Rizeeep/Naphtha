#!/usr/bin/env python3
"""Draws the overlay's two brand sprites (crates/bogdy-gpu/assets): the BOGDY VI emblem and the BOGDY VI wordmark.

    python scripts/art/overlay_brand.py <emblem.png> <Inter-Bold.ttf> <crates/bogdy-gpu/assets>

Needs Pillow and numpy. The emblem belongs to VIctory Bogdy; the lettering is Inter Bold (OFL 1.1), only its picture is
kept. `lettering` is the one of the 3.1 Deluxe design branch (win/diseno, tools/brand/art.py)."""
import sys
from pathlib import Path

import numpy as np
from PIL import Image, ImageChops, ImageDraw, ImageFont

CHROME = [(0, (255, 255, 255)), (0.42, (213, 216, 222)), (0.55, (139, 144, 154)), (1, (233, 235, 239))]
FOIL = [(0, (255, 78, 92)), (0.45, (225, 6, 19)), (0.56, (150, 4, 16)), (1, (255, 42, 60))]
WORD_HEIGHT = 80
EMBLEM_SIDE = 128


def lettering(text, font, height, stops, slant=0.2):
    """Text cut from metal: a gradient down the letters, a light edge above and a dark one below."""
    face = ImageFont.truetype(str(font), int(height * 1.32))
    box = face.getbbox(text)
    pad = height // 3
    mask = Image.new("L", (box[2] - box[0] + pad * 3, height + pad * 2))
    top = pad + (height - (box[3] - box[1])) // 2 - box[1]
    ImageDraw.Draw(mask).text((pad - box[0], top), text, 255, font=face)
    lean = slant * mask.height
    mask = mask.transform((mask.width + int(lean), mask.height), Image.Transform.AFFINE, (1, slant, -lean, 0, 1, 0), Image.Resampling.BICUBIC)
    inner = np.linspace(0, 1, mask.height)
    colours = np.stack([np.interp((inner * mask.height - pad) / height, [s[0] for s in stops], [s[1][i] for s in stops]) for i in range(3)], 1)
    rgb = np.broadcast_to(colours[:, None, :], (mask.height, mask.width, 3)).copy()
    shape = np.asarray(mask, np.float32) / 255
    up = np.asarray(ImageChops.offset(mask, 0, max(1, height // 26)), np.float32) / 255
    under = np.asarray(ImageChops.offset(mask, 0, -max(1, height // 26)), np.float32) / 255
    rgb += (np.clip(shape - up, 0, 1) * 120)[..., None]
    rgb -= (np.clip(shape - under, 0, 1) * 90)[..., None]
    out = Image.fromarray(np.dstack([np.clip(rgb, 0, 255), shape * 255]).astype(np.uint8), "RGBA")
    return out.crop(out.getchannel("A").getbbox())


def main():
    emblem, font, assets = (Path(arg) for arg in sys.argv[1:4])
    name, number = lettering("BOGDY", font, 160, CHROME), lettering("VI", font, 160, FOIL)
    word = Image.new("RGBA", (name.width + 34 + number.width, max(name.height, number.height)))
    word.alpha_composite(name)
    word.alpha_composite(number, (name.width + 34, 0))
    word = word.resize((round(word.width * WORD_HEIGHT / word.height), WORD_HEIGHT), Image.Resampling.LANCZOS)
    (assets / "bogdy-vi-wordmark.rgba").write_bytes(word.tobytes())
    mark = Image.open(emblem).convert("RGBA")
    mark.thumbnail((EMBLEM_SIDE, EMBLEM_SIDE), Image.Resampling.LANCZOS)
    square = Image.new("RGBA", (EMBLEM_SIDE, EMBLEM_SIDE))
    square.alpha_composite(mark, ((EMBLEM_SIDE - mark.width) // 2, (EMBLEM_SIDE - mark.height) // 2))
    (assets / "bogdy-vi-logo-128.rgba").write_bytes(square.tobytes())
    print("wordmark", word.size, "emblem", square.size)


if __name__ == "__main__":
    main()
