#!/usr/bin/env python3
"""Generate Upgradium's placeholder icon set from one vector-ish definition.

Requires Pillow. Outputs PNG sizes, a multi-size .ico, an .icns, and the
macOS/Windows tray variants into assets/icons/.
"""

from __future__ import annotations

from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "assets" / "icons"
OUT.mkdir(parents=True, exist_ok=True)

S = 2048  # supersampled canvas
BG_TOP = (0x14, 0x18, 0x1E)
BG_BOTTOM = (0x23, 0x2B, 0x34)
ACCENT_TOP = (0x5A, 0xEE, 0xB0)
ACCENT_BOTTOM = (0x25, 0xBA, 0x7F)


def scale(value: float) -> float:
    return value * S / 1024.0


def vertical_gradient(size: int, top: tuple[int, int, int], bottom: tuple[int, int, int]) -> Image.Image:
    strip = Image.new("RGB", (1, size))
    for y in range(size):
        t = y / max(1, size - 1)
        strip.putpixel(
            (0, y),
            (
                round(top[0] + (bottom[0] - top[0]) * t),
                round(top[1] + (bottom[1] - top[1]) * t),
                round(top[2] + (bottom[2] - top[2]) * t),
            ),
        )
    return strip.resize((size, size), Image.Resampling.BILINEAR)


def rounded_mask(size: int, inset: float, radius: float) -> Image.Image:
    mask = Image.new("L", (size, size), 0)
    draw = ImageDraw.Draw(mask)
    draw.rounded_rectangle(
        (inset, inset, size - inset, size - inset),
        radius=radius,
        fill=255,
    )
    return mask


def draw_emblem(draw: ImageDraw.ImageDraw, color: tuple[int, int, int, int], bar_color: tuple[int, int, int, int]) -> None:
    # Three ascending bars.
    bars = [
        (330, 560, 430, 780),
        (458, 460, 558, 780),
        (586, 360, 686, 780),
    ]
    for left, top, right, bottom in bars:
        draw.rounded_rectangle(
            (scale(left), scale(top), scale(right), scale(bottom)),
            radius=scale(46),
            fill=bar_color,
        )

    # Upward chevron made of a thick rounded line.
    points = [(scale(330), scale(446)), (scale(508), scale(268)), (scale(686), scale(446))]
    draw.line(points, fill=color, width=round(scale(96)), joint="curve")
    radius = scale(48)
    for x, y in (points[0], points[-1]):
        draw.ellipse((x - radius, y - radius, x + radius, y + radius), fill=color)


def render_master() -> Image.Image:
    canvas = Image.new("RGBA", (S, S), (0, 0, 0, 0))

    tile_gradient = vertical_gradient(S, BG_TOP, BG_BOTTOM).convert("RGBA")
    mask = rounded_mask(S, inset=scale(18), radius=scale(214))
    canvas.paste(tile_gradient, (0, 0), mask)

    # Inner border for a little depth.
    border = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    border_draw = ImageDraw.Draw(border)
    border_draw.rounded_rectangle(
        (scale(18), scale(18), S - scale(18), S - scale(18)),
        radius=scale(214),
        outline=(255, 255, 255, 22),
        width=round(scale(6)),
    )
    canvas = Image.alpha_composite(canvas, border)

    # Emblem layers: bars get their own gradient, then the chevron.
    bar_mask = Image.new("L", (S, S), 0)
    bar_draw = ImageDraw.Draw(bar_mask)
    for left, top, right, bottom in [
        (330, 560, 430, 780),
        (458, 460, 558, 780),
        (586, 360, 686, 780),
    ]:
        bar_draw.rounded_rectangle(
            (scale(left), scale(top), scale(right), scale(bottom)),
            radius=scale(46),
            fill=255,
        )
    accent_gradient = vertical_gradient(S, ACCENT_TOP, ACCENT_BOTTOM).convert("RGBA")
    canvas.paste(accent_gradient, (0, 0), bar_mask)

    chevron = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    chevron_draw = ImageDraw.Draw(chevron)
    draw_chevron_only(chevron_draw)
    canvas = Image.alpha_composite(canvas, chevron)

    return canvas


def draw_chevron_only(draw: ImageDraw.ImageDraw) -> None:
    points = [(scale(330), scale(446)), (scale(508), scale(268)), (scale(686), scale(446))]
    draw.line(points, fill=(0x5A, 0xEE, 0xB0, 255), width=round(scale(96)), joint="curve")
    radius = scale(48)
    for x, y in (points[0], points[-1]):
        draw.ellipse((x - radius, y - radius, x + radius, y + radius), fill=(0x5A, 0xEE, 0xB0, 255))


def monochrome_glyph(size: int) -> Image.Image:
    canvas = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    draw = ImageDraw.Draw(canvas)
    color = (0, 0, 0, 255)
    for left, top, right, bottom in [
        (330, 560, 430, 780),
        (458, 460, 558, 780),
        (586, 360, 686, 780),
    ]:
        draw.rounded_rectangle(
            (scale(left), scale(top), scale(right), scale(bottom)),
            radius=scale(46),
            fill=color,
        )
    points = [(scale(330), scale(446)), (scale(508), scale(268)), (scale(686), scale(446))]
    draw.line(points, fill=color, width=round(scale(96)), joint="curve")
    radius = scale(48)
    for x, y in (points[0], points[-1]):
        draw.ellipse((x - radius, y - radius, x + radius, y + radius), fill=color)
    return canvas.resize((size, size), Image.Resampling.LANCZOS)


def main() -> None:
    master = render_master()
    master.save(OUT / "upgradium-master.png")

    sizes = [1024, 512, 256, 128, 96, 64, 48, 32, 24, 16]
    for size in sizes:
        master.resize((size, size), Image.Resampling.LANCZOS).save(
            OUT / f"upgradium-{size}.png"
        )

    icon_base = master.resize((256, 256), Image.Resampling.LANCZOS)
    icon_base.save(
        OUT / "upgradium.ico",
        sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
    )

    icns_base = master.resize((1024, 1024), Image.Resampling.LANCZOS)
    icns_base.save(OUT / "upgradium.icns")

    master.resize((512, 512), Image.Resampling.LANCZOS).save(OUT / "upgradium.png")
    monochrome_glyph(64).save(OUT / "tray-template.png")
    master.resize((64, 64), Image.Resampling.LANCZOS).save(OUT / "tray.png")

    print(f"wrote icons to {OUT}")


if __name__ == "__main__":
    main()
