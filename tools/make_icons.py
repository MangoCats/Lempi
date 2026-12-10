"""Make the Android app's launcher icons from the one picture [REQ-AND-430].

    python tools/make_icons.py

The picture is player/src/web/icon.png -- MusicIcon.png from the MuLibPlay
project (MIT, MangoCats), copied unchanged. The player serves it as is, as
the pages' icon. This writes the app's adaptive launcher icon from it:
ic_launcher_foreground.png at the five densities, and the XML naming it.

Why it is not simply scaled. An adaptive icon is a 108 dp layer, of which
a launcher shows only the middle 72 dp, cut to its own shape -- a circle or
a squircle. The picture is a rounded square of its own, so dropped in as it
is, its corners would show inside the launcher's shape. Its background is
also not a colour: it is grey 179 with an alpha that rises diagonally, from
about 150 at the top right to about 245 at the bottom left. So the layer is
made by extending that background -- the alpha fitted as a plane over the
picture's background pixels -- to the full 108 dp, laying the note over it
at the scale that keeps the whole note inside the circle, and flattening the
result onto white, as the picture reads on a light page. Run again whenever
the picture changes; the output is committed.
"""
import os
import sys

import numpy as np
from PIL import Image

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SOURCE = os.path.join(ROOT, "player", "src", "web", "icon.png")
RES = os.path.join(ROOT, "android", "app", "src", "main", "res")
# The picture's side as a share of the 108 dp layer: 72 dp is what a launcher
# shows; a little less leaves the note room inside a circular mask.
SHARE = 0.62
DENSITIES = {"mdpi": 1.0, "hdpi": 1.5, "xhdpi": 2.0, "xxhdpi": 3.0, "xxxhdpi": 4.0}
BACKGROUND_GREY = 179

ADAPTIVE = """<?xml version="1.0" encoding="utf-8"?>
<!-- Made by tools/make_icons.py from player/src/web/icon.png [REQ-AND-430].
     The foreground is the whole picture, background included, so the
     background colour below shows only if a launcher draws outside it. -->
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@color/ic_launcher_background" />
    <foreground android:drawable="@mipmap/ic_launcher_foreground" />
</adaptive-icon>
"""

COLORS = """<?xml version="1.0" encoding="utf-8"?>
<!-- Made by tools/make_icons.py [REQ-AND-430]: the picture's background
     at its middle, flattened onto white. -->
<resources>
    <color name="ic_launcher_background">#{hex}</color>
</resources>
"""


def main() -> int:
    src = np.asarray(Image.open(SOURCE).convert("RGBA")).astype(np.float64)
    h, w = src.shape[:2]
    rgb, alpha = src[..., :3], src[..., 3]
    # The background: grey, and not transparent. The note is everything else.
    grey = (np.abs(rgb - BACKGROUND_GREY) <= 2).all(axis=2)
    bg = grey & (alpha > 0)
    note = ~grey & (alpha > 0)
    ys, xs = np.nonzero(bg)
    # Fitted away from the rounded corners' anti-aliased rims.
    inner = (xs > 40) & (xs < w - 40) & (ys > 40) & (ys < h - 40)
    a = np.column_stack([np.ones(inner.sum()), xs[inner], ys[inner]])
    plane, *_ = np.linalg.lstsq(a, alpha[ys[inner], xs[inner]], rcond=None)
    err = np.abs(a @ plane - alpha[ys[inner], xs[inner]]).max()
    print(f"background alpha = {plane[0]:.1f} {plane[1]:+.4f}x {plane[2]:+.4f}y, worst fit {err:.1f}")

    side = int(round(w / SHARE))
    off = (side - w) // 2
    yy, xx = np.mgrid[0:side, 0:side].astype(np.float64)
    pa = np.clip(plane[0] + plane[1] * (xx - off) + plane[2] * (yy - off), 0, 255) / 255.0
    # Flattened onto white: the background grey at its alpha ...
    out = np.empty((side, side, 3))
    out[:] = (255 * (1 - pa) + BACKGROUND_GREY * pa)[..., None]
    # ... and the note's own pixels over it, at their alpha.
    region = out[off:off + h, off:off + w]
    na = np.where(note, alpha, 0)[..., None] / 255.0
    region[:] = rgb * na + region * (1 - na)
    big = Image.fromarray(np.clip(out + 0.5, 0, 255).astype(np.uint8), "RGB")

    for name, scale in DENSITIES.items():
        px = int(round(108 * scale))
        d = os.path.join(RES, f"mipmap-{name}")
        os.makedirs(d, exist_ok=True)
        big.resize((px, px), Image.LANCZOS).save(os.path.join(d, "ic_launcher_foreground.png"), optimize=True)
        print(f"mipmap-{name}: {px} px")
    d = os.path.join(RES, "mipmap-anydpi-v26")
    os.makedirs(d, exist_ok=True)
    for f in ("ic_launcher.xml", "ic_launcher_round.xml"):
        with open(os.path.join(d, f), "w", encoding="utf-8", newline="\n") as fh:
            fh.write(ADAPTIVE)
    mid = big.getpixel((side // 2, side // 2))
    os.makedirs(os.path.join(RES, "values"), exist_ok=True)
    with open(os.path.join(RES, "values", "ic_launcher_background.xml"), "w", encoding="utf-8", newline="\n") as fh:
        fh.write(COLORS.format(hex="%02X%02X%02X" % mid[:3]))
    return 0


if __name__ == "__main__":
    sys.exit(main())
