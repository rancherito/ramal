"""Genera assets/Ramal.icns y assets/ramal.png: una rama que es la montura de
unas gafas, y su hoja. Las mismas formas están en src/ui/logo.rs."""
import math, subprocess, tempfile
from pathlib import Path
from PIL import Image, ImageDraw

FONDO, CLARO, AMBAR = (18, 60, 55, 255), (245, 247, 247, 255), (245, 165, 36, 255)
N, K = 1024, 4  # lienzo y sobremuestreo

# La montura, en una sola pieza (trazo original de 407 × 170). A la izquierda la
# rama sigue en punta; a la derecha termina en el mismo corte que el lente.
GAFAS = [(0.14, 72.63), (406.14, 0.63), (374.64, 115.63), (294.64, 154.63), (216.64, 101.13),
         (152.14, 168.63), (79.14, 142.63), (44.64, 85.63)]
HOJA = [((0, 0), (-46, -84), (10, -176), (138, -222)), ((138, -222), (162, -108), (128, -30), (66, 0))]

def bezier(a, b, c, d, n=24):
    for i in range(n + 1):
        t = i / n; u = 1 - t
        yield tuple(u**3 * p + 3 * u * u * t * q + 3 * u * t * t * r + t**3 * s for p, q, r, s in zip(a, b, c, d))

def hoja(hueco, k):
    """Apoyada en la rama, con una hendidura paralela de `hueco`."""
    (x0, y0), (x1, y1) = GAFAS[0], GAFAS[1]
    caida = math.atan2(y1 - y0, x1 - x0); c, s = math.cos(caida), math.sin(caida)
    lejos = 0.685 * math.hypot(x1 - x0, y1 - y0)
    ox, oy = x0 + lejos * c + hueco * s, y0 + lejos * s - hueco * c
    return [(ox + k * (x * c - y * s), oy + k * (x * s + y * c)) for curva in HOJA for x, y in bezier(*curva)]

def dibujar(hueco=16, k=0.565, escala=1.77):
    g, h = GAFAS, hoja(hueco, k)
    xs, ys = zip(*(g + h)); cx, cy = (min(xs) + max(xs)) / 2, (min(ys) + max(ys)) / 2
    poner = lambda p: [((512 + (x - cx) * escala) * K, (514 + (y - cy) * escala) * K) for x, y in p]
    im = Image.new("RGBA", (N * K, N * K), (0, 0, 0, 0)); d = ImageDraw.Draw(im)
    d.rounded_rectangle([100 * K, 100 * K, 924 * K, 924 * K], 185 * K, fill=FONDO)
    d.polygon(poner(g), fill=CLARO); d.polygon(poner(h), fill=AMBAR)
    return im

def main():
    assets = Path(__file__).resolve().parent.parent / "assets"
    grande = dibujar()
    # En tamaños mínimos la hendidura se cerraría: ahí es más ancha.
    chico = dibujar(hueco=32, k=0.62, escala=1.88)
    with tempfile.TemporaryDirectory() as t:
        carpeta = Path(t) / "Ramal.iconset"; carpeta.mkdir()
        for n in (16, 32, 128, 256, 512):
            for f in (1, 2):
                px = n * f
                origen = chico if px <= 32 else grande
                origen.resize((px, px), Image.LANCZOS).save(carpeta / f"icon_{n}x{n}{'@2x' if f == 2 else ''}.png")
        subprocess.run(["iconutil", "-c", "icns", str(carpeta), "-o", str(assets / "Ramal.icns")], check=True)
    grande.resize((512, 512), Image.LANCZOS).save(assets / "ramal.png")
    return grande, chico

if __name__ == "__main__":
    main()
