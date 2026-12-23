# Membuat ikon.ico dan ikon.png. Butuh pymupdf. Jalankan: python aset/buat_ikon.py
import os, struct
import pymupdf

DIR = os.path.dirname(os.path.abspath(__file__))
BLUE, SOFT = '#0D56A6', '#A9C6E8'


def svg(small):
    if small:  # 16-32 px: tanpa arsiran, garis tebal
        mark, w, (x0, y0, x1, y1), n = 26, 16, (34, 26, 222, 230), 40
        sheet, strip = (76, 60, 104, 136), '<rect x="76" y="168" width="104" height="28" fill="%s"/>' % SOFT
    else:
        mark, w, (x0, y0, x1, y1), n = 0, 9, (44, 32, 212, 224), 28
        sheet = (72, 56, 112, 144)
        lines = ''.join('<path d="M%d 200 L%d 174" stroke="%s" stroke-width="5"/>' % (x, x + 26, BLUE) for x in range(74, 160, 15))
        strip = '<rect x="72" y="174" width="112" height="26" fill="#DCE8F7"/>' + lines + '<path d="M72 174 H184" stroke="%s" stroke-width="4"/>' % BLUE
    corners = ''.join('<path d="M%d %d L%d %d L%d %d" fill="none" stroke="#FFFFFF" stroke-width="%d"/>' % (x + dx * n, y, x, y, x, y + dy * n, w)
                      for x, dx in ((x0, 1), (x1, -1)) for y, dy in ((y0, 1), (y1, -1)))
    return ('<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256">'
            '<rect width="256" height="256" rx="44" fill="%s"/>%s<rect x="%d" y="%d" width="%d" height="%d" fill="#FFFFFF"/>%s</svg>' % ((BLUE, corners) + sheet + (strip,)))


def png(size, small):
    page = pymupdf.open(stream=svg(small).encode(), filetype='svg')[0]
    k = size / page.rect.width
    return page.get_pixmap(matrix=pymupdf.Matrix(k, k), alpha=True)


sizes = [16, 20, 24, 32, 40, 48, 64, 128, 256]
pix = [png(s, s <= 32) for s in sizes]
assert all((p.width, p.height) == (s, s) for p, s in zip(pix, sizes))
data = [p.tobytes('png') for p in pix]
at, head, body = 6 + 16 * len(sizes), struct.pack('<HHH', 0, 1, len(sizes)), b''
for s, d in zip(sizes, data):
    head += struct.pack('<BBBBHHII', s % 256, s % 256, 0, 0, 1, 32, len(d), at + len(body))
    body += d
open(os.path.join(DIR, 'ikon.ico'), 'wb').write(head + body)
# ikon jendela dan taskbar selalu tampil kecil, jadi memakai gambar sederhana
open(os.path.join(DIR, 'ikon.png'), 'wb').write(png(256, True).tobytes('png'))
