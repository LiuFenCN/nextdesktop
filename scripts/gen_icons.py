from pathlib import Path

from PIL import Image, ImageDraw

root = Path(__file__).resolve().parent.parent / "src-tauri" / "icons"
root.mkdir(parents=True, exist_ok=True)


def make_icon(size: int) -> Image.Image:
    img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    # rounded dark plate
    margin = max(1, size // 16)
    d.rounded_rectangle(
        [margin, margin, size - margin, size - margin],
        radius=size // 5,
        fill=(14, 22, 34, 255),
    )
    # accent arc / weather mark
    accent = (62, 140, 255, 255)
    cx, cy = size // 2, size // 2
    r = size // 3
    d.ellipse([cx - r, cy - r, cx + r, cy + r], outline=accent, width=max(2, size // 24))
    # rain drops
    drop = (120, 180, 255, 235)
    for i, dx in enumerate((-size // 6, 0, size // 6)):
        x = cx + dx
        y = cy + size // 10 + (i % 2) * (size // 12)
        rr = max(2, size // 20)
        d.ellipse([x - rr, y - rr * 2, x + rr, y + rr], fill=drop)
    return img


for s in (32, 128, 256, 512):
    make_icon(s).save(root / f"{s}x{s}.png")

make_icon(512).save(root / "icon.png")
make_icon(128).save(root / "128x128@2x.png")
print("icons written to", root)
