"""Genera assets/Ramal.icns con la misma marca que dibuja la app (ui/icons.rs)."""
import subprocess, tempfile
from pathlib import Path
from PIL import Image, ImageDraw

S = 2048
img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
d = ImageDraw.Draw(img)
m = S * 0.098  # margen del estándar de íconos de macOS
d.rounded_rectangle((m, m, S - m, S - m), radius=S * 0.18, fill=(28, 32, 33, 255))

side, off = S * 0.60, S * 0.20
k = side / 32
at = lambda x, y: (off + x * k, off + y * k)

def stroke(pts, color, w):
    # Un círculo por punto: sin cortes en las curvas.
    r = w * k / 2
    for p in pts:
        x, y = at(*p)
        d.ellipse((x - r, y - r, x + r, y + r), fill=color)

track, amber = (227, 231, 230, 255), (245, 165, 36, 255)
stroke([(10, 3 + 26 * t / 600) for t in range(601)], track, 4.4)
P = [(10, 24), (10, 15), (23, 18), (23, 9)]
b = lambda t, i: sum(c * p[i] for c, p in zip(((1-t)**3, 3*(1-t)**2*t, 3*(1-t)*t*t, t**3), P))
stroke([(b(t / 600, 0), b(t / 600, 1)) for t in range(601)], amber, 4.4)
x, y = at(23, 8)
d.ellipse((x - 5 * k, y - 5 * k, x + 5 * k, y + 5 * k), fill=amber)

assets = Path(__file__).resolve().parent.parent / "assets"
with tempfile.TemporaryDirectory() as t:
    set_ = Path(t) / "Ramal.iconset"
    set_.mkdir()
    for n in (16, 32, 128, 256, 512):
        for scale in (1, 2):
            name = f"icon_{n}x{n}{'@2x' if scale == 2 else ''}.png"
            img.resize((n * scale, n * scale), Image.LANCZOS).save(set_ / name)
    subprocess.run(["iconutil", "-c", "icns", str(set_), "-o", str(assets / "Ramal.icns")], check=True)
img.resize((512, 512), Image.LANCZOS).save(assets / "ramal.png")
