#!/usr/bin/env python3
"""Generates the bot's profile pictures in assets/: a cog, a crescent moon with Ferris in its
hollow, and "luna-rs" in a monospace font, in Tokyo Night colours.

    python3 scripts/generate_profile_pictures.py

Writes profile.svg and profile-dev.svg, and renders each to a 512 px PNG (the bot's avatar)
and a 2048 px PNG (-large). Rendering needs rsvg-convert (librsvg) and the JetBrains Mono font.

Ferris is the public domain "flat happy" Ferris by Karen Rustad Tölva, downloaded from
rustacean.net and recoloured.
"""

import math
import subprocess
import urllib.request
from pathlib import Path

ASSETS = Path(__file__).resolve().parent.parent / "assets"
FERRIS_URL = "https://rustacean.net/assets/rustacean-flat-happy.svg"

# Tokyo Night (night)
BACKGROUND = "#1a1b26"
BACKGROUND_INNER = "#24283b"
FOREGROUND = "#c0caf5"
BLUE = "#7aa2f7"
MAGENTA = "#bb9af7"
YELLOW = "#e0af68"
RED = "#f7768e"
RED_SHADE = "#b8485d"

FONT = "JetBrainsMono Nerd Font, JetBrains Mono, monospace"
SIZES = {"": 512, "-large": 2048}


def ferris_paths() -> str:
    """Ferris's drawing, recoloured from Rust orange to Tokyo Night red."""
    with urllib.request.urlopen(FERRIS_URL, timeout=30) as response:
        svg = response.read().decode()
    inner = svg[svg.index('<g id="Layer-1"') : svg.rindex("</svg>")]
    return inner.replace("rgb(247,76,0)", RED).replace("rgb(165,43,0)", RED_SHADE)


def circle_path(cx: float, cy: float, r: float) -> str:
    return f"M{cx + r},{cy} A{r},{r} 0 1,0 {cx - r},{cy} A{r},{r} 0 1,0 {cx + r},{cy} Z"


def cog_path(cx, cy, r_tip, r_root, r_inner, teeth, rivet_ring, rivet_r) -> str:
    """A ring with square-ish teeth and five rivet holes, for an even-odd fill."""
    points = []
    steps = teeth * 4
    for i in range(steps):
        angle = 2 * math.pi * i / steps - math.pi / 2
        r = r_tip if i % 4 in (1, 2) else r_root
        points.append(f"{cx + r * math.cos(angle):.2f},{cy + r * math.sin(angle):.2f}")
    d = "M" + " L".join(points) + " Z " + circle_path(cx, cy, r_inner)
    for k in range(5):
        angle = 2 * math.pi * k / 5 - math.pi / 2
        d += " " + circle_path(
            cx + rivet_ring * math.cos(angle), cy + rivet_ring * math.sin(angle), rivet_r
        )
    return d


def profile(cog_colour: str, ferris: str, tag: str | None = None) -> str:
    parts = [
        '<svg xmlns="http://www.w3.org/2000/svg" xmlns:serif="http://www.serif.com/" '
        'viewBox="0 0 512 512" width="512" height="512">',
        # A filled background, so the picture reads the same in Discord's light and dark themes.
        f'<circle cx="256" cy="256" r="256" fill="{BACKGROUND}"/>',
        f'<circle cx="256" cy="256" r="196" fill="{BACKGROUND_INNER}"/>',
        f'<path d="{cog_path(256, 256, 244, 222, 196, 32, 209, 7)}" fill="{cog_colour}" '
        'fill-rule="evenodd"/>',
    ]

    # The crescent: the moon minus a disc offset up and to the right.
    mx, my, mr = 246, 212, 120
    hx, hy, hr = 296, 170, 108
    parts.append(
        '<defs><mask id="crescent"><rect width="512" height="512" fill="white"/>'
        f'<circle cx="{hx}" cy="{hy}" r="{hr}" fill="black"/></mask></defs>'
    )
    parts.append(f'<circle cx="{mx}" cy="{my}" r="{mr}" fill="{YELLOW}" mask="url(#crescent)"/>')

    # Ferris in the crescent's hollow: from the cut-out disc's centre, a little way towards the
    # moon's. His drawing is 1200x800 with its centre near (600, 395).
    d = math.dist((mx, my), (hx, hy))
    cx = hx + (mx - hx) / d * 34 + 6
    cy = hy + (my - hy) / d * 34 - 4
    scale = 104 / 1140
    parts.append(
        f'<g transform="translate({cx:.2f},{cy:.2f}) scale({scale:.5f}) translate(-600,-395)" '
        'style="fill-rule:evenodd;clip-rule:evenodd;stroke-linejoin:round;'
        f'stroke-miterlimit:1.41421;">{ferris}</g>'
    )

    parts.append(
        f'<text x="256" y="392" text-anchor="middle" font-family="{FONT}" font-weight="700" '
        f'font-size="50" fill="{FOREGROUND}">luna-rs</text>'
    )
    if tag:
        parts.append(f'<rect x="220" y="406" width="72" height="28" rx="14" fill="{cog_colour}"/>')
        parts.append(
            f'<text x="256" y="426" text-anchor="middle" font-family="{FONT}" font-weight="700" '
            f'font-size="19" fill="{BACKGROUND}">{tag}</text>'
        )
    parts.append("</svg>")
    return "\n".join(parts) + "\n"


def main() -> None:
    ferris = ferris_paths()
    for name, svg in {
        "profile": profile(BLUE, ferris),
        "profile-dev": profile(MAGENTA, ferris, "dev"),
    }.items():
        source = ASSETS / f"{name}.svg"
        source.write_text(svg)
        for suffix, size in SIZES.items():
            subprocess.run(
                ["rsvg-convert", "-w", str(size), "-h", str(size), str(source),
                 "-o", str(ASSETS / f"{name}{suffix}.png")],
                check=True,
            )


if __name__ == "__main__":
    main()
