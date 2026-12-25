#!/usr/bin/env python3
"""Draws the start picture's two sprites (crates/bogdy-gpu/assets): the BOGDY VI emblem with its light, and the
BOGDY VI wordmark at a size that is never drawn enlarged, up to a 4K screen.

    python scripts/art/splash_brand.py <splash-emblem.png> <Inter-Bold.ttf> <crates/bogdy-gpu/assets>

Needs Pillow and numpy. <splash-emblem.png> is the picture of the 3.1 Deluxe design branch (win/diseno), whose lower
part has a name of its own: only the emblem above it is kept, at the same width, so its place in the layout is the
same. The emblem belongs to VIctory Bogdy; the lettering is Inter Bold (OFL 1.1), only its picture is kept."""
import sys
from pathlib import Path

from PIL import Image

from overlay_brand import CHROME, FOIL, lettering

# The rows of the picture that hold the emblem, its light and its reflection.
EMBLEM_ROWS = 1190
WORD_HEIGHT = 140


def main():
    picture, font, assets = (Path(arg) for arg in sys.argv[1:4])
    emblem = Image.open(picture).convert("RGBA")
    emblem = emblem.crop((0, 0, emblem.width, EMBLEM_ROWS))
    emblem.save(assets / "splash-emblem.png", optimize=True)
    name, number = lettering("BOGDY", font, 320, CHROME), lettering("VI", font, 320, FOIL)
    word = Image.new("RGBA", (name.width + 68 + number.width, max(name.height, number.height)))
    word.alpha_composite(name)
    word.alpha_composite(number, (name.width + 68, 0))
    word = word.resize((round(word.width * WORD_HEIGHT / word.height), WORD_HEIGHT), Image.Resampling.LANCZOS)
    word.save(assets / "splash-wordmark.png", optimize=True)
    print("emblem", emblem.size, "wordmark", word.size)


if __name__ == "__main__":
    main()
