#!/usr/bin/env python3
"""Genera assets/font.bin: atlas de glifos antialiasados (Inter, licencia OFL)
para el renderizador por software de la interfaz. Se ejecuta una sola vez;
el binario resultante se incrusta en el ejecutable con include_bytes!."""
import struct
import sys
from PIL import ImageFont

INTER = "/usr/share/fonts/opentype/inter/"
FONTS = [
    (INTER + "Inter-Regular.otf", 14),   # 0 cuerpo
    (INTER + "Inter-SemiBold.otf", 14),  # 1 negrita
    (INTER + "Inter-Medium.otf", 12),    # 2 pequeño
    (INTER + "Inter-Bold.otf", 19),      # 3 título
    (INTER + "Inter-SemiBold.otf", 34),  # 4 grande (cartel "sin señal")
]
CHARS = [chr(c) for c in range(32, 127)] + list("áéíóúÁÉÍÓÚñÑüÜ¿¡°·×—–…→↔←↑↓●•✓✗«»“”")

out_meta = bytearray()
blob = bytearray()
out_meta += b"KFNT" + struct.pack("<I", len(FONTS))
for path, size in FONTS:
    f = ImageFont.truetype(path, size)
    ascent, descent = f.getmetrics()
    glyphs = []
    for ch in CHARS:
        adv = f.getlength(ch)
        if ch == " ":
            glyphs.append((ord(ch), adv, 0, 0, 0, 0, len(blob)))
            continue
        mask, (ox, oy) = f.getmask2(ch, mode="L", anchor="ls")
        w, h = mask.size
        data = bytes(mask)
        glyphs.append((ord(ch), adv, ox, oy, w, h, len(blob)))
        blob += data
    out_meta += struct.pack("<IiiiI", size, ascent, descent, ascent + descent + 3, len(glyphs))
    for cp, adv, ox, oy, w, h, off in glyphs:
        out_meta += struct.pack("<IfhhHHI", cp, adv, ox, oy, w, h, off)

with open(sys.argv[1], "wb") as fh:
    fh.write(out_meta)
    fh.write(blob)
print("ok", len(out_meta), len(blob))
