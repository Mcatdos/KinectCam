#!/usr/bin/env python3
"""Genera el icono PNG de la app (mismo diseño que el icono de la ventana)."""
import sys
from PIL import Image, ImageDraw

S = 1024  # se dibuja grande y se reduce para suavizar bordes
k = S / 64.0
img = Image.new("RGBA", (S, S), (0, 0, 0, 0))

# fondo: degradado dentro de un cuadrado redondeado
grad = Image.new("RGBA", (S, S))
gd = ImageDraw.Draw(grad)
for y in range(S):
    t = y / S
    c = tuple(int(a + (b - a) * t) for a, b in zip((0x2B, 0x31, 0x3C), (0x14, 0x17, 0x1C)))
    gd.line([(0, y), (S, y)], fill=c + (255,))
mask = Image.new("L", (S, S), 0)
ImageDraw.Draw(mask).rounded_rectangle([2 * k, 2 * k, S - 2 * k, S - 2 * k], radius=14 * k, fill=255)
img.paste(grad, (0, 0), mask)

d = ImageDraw.Draw(img)
def rr(box, r, fill):
    d.rounded_rectangle([v * k for v in box], radius=r * k, fill=fill)
def circ(cx, cy, r, fill):
    d.ellipse([(cx - r) * k, (cy - r) * k, (cx + r) * k, (cy + r) * k], fill=fill)

rr((9, 22, 55, 37), 7.5, (0x0B, 0x0C, 0x0F))
rr((10.5, 23.5, 53.5, 35.5), 6, (0x23, 0x27, 0x2F))
circ(19, 29.5, 4, (0x0A, 0x0B, 0x0D)); circ(19, 29.5, 2.2, (0x3A, 0x5F, 0xA0))
circ(32, 29.5, 2.5, (0x52, 0xB0, 0x43))
circ(45, 29.5, 4, (0x0A, 0x0B, 0x0D)); circ(45, 29.5, 2.2, (0x5A, 0x2A, 0x2A))
rr((27, 37, 37, 46), 2, (0x0B, 0x0C, 0x0F))
rr((18, 45, 46, 51), 3, (0x0B, 0x0C, 0x0F))

size = int(sys.argv[2]) if len(sys.argv) > 2 else 256
img.resize((size, size), Image.LANCZOS).save(sys.argv[1])
print("ok", sys.argv[1], size)
