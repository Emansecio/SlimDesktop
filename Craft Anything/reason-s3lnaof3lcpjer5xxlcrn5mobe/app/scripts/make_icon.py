"""Ícone do Slim: quadrado branco de cantos arredondados (molde do macOS) com um anel preto
perto das bordas e o miolo vazio. Desenho por distância com sinal: borda suave sem supersampling.

Uso: python3 -I scripts/make_icon.py <saida.png> [tamanho]
O ícone da janela é `assets/icon.png` (256 px); o do bundle sai daqui em `scripts/bundle-macos.sh`.
"""
import math
import struct
import sys
import zlib

# Proporções (em fração do lado do quadrado branco), as mesmas de `paint_logo` no app.
TILE = 824 / 1024          # quadrado branco dentro da tela do ícone (molde do macOS)
CORNER = 0.225             # raio do canto
RING_OUT = 0.85 / 2        # raio externo do anel: 85% do lado
RING_W = 0.065             # espessura do anel
INK = (0x11, 0x11, 0x11)
PAPER = (0xFF, 0xFF, 0xFF)
SHADOW_ALPHA = 0.24


def rounded_rect_sdf(px, py, half, radius):
    qx = abs(px) - (half - radius)
    qy = abs(py) - (half - radius)
    out = math.hypot(max(qx, 0.0), max(qy, 0.0))
    inside = min(max(qx, qy), 0.0)
    return out + inside - radius


def cover(d):
    """Cobertura de um pixel a partir da distância (negativa dentro)."""
    return min(max(0.5 - d, 0.0), 1.0)


def render(size):
    tile = size * TILE
    half = tile / 2
    radius = tile * CORNER
    r_out = tile * RING_OUT
    w = tile * RING_W
    r_mid = r_out - w / 2
    c = size / 2
    sh_dy = size * 0.010
    sh_sigma = size * 0.012
    rows = []
    for y in range(size):
        row = bytearray()
        py = y + 0.5 - c
        for x in range(size):
            px = x + 0.5 - c
            d_tile = rounded_rect_sdf(px, py, half, radius)
            a_tile = cover(d_tile)
            # Sombra suave embaixo do quadrado (o branco não some num Dock claro).
            d_sh = rounded_rect_sdf(px, py - sh_dy, half, radius)
            a_sh = SHADOW_ALPHA * 0.5 * math.erfc(d_sh / (sh_sigma * math.sqrt(2)))
            d_ring = abs(math.hypot(px, py) - r_mid) - w / 2
            a_ring = cover(d_ring) * a_tile
            # Compõe: sombra (preta) por baixo, quadrado branco, anel por cima.
            col = [0.0, 0.0, 0.0]
            alpha = a_sh
            for k in range(3):
                paper = PAPER[k] * (1 - a_ring) + INK[k] * a_ring
                col[k] = paper * a_tile
            alpha = a_tile + alpha * (1 - a_tile)
            if alpha > 0:
                rgb = [min(255, round(v / alpha)) for v in col]
            else:
                rgb = [0, 0, 0]
            row += bytes(rgb) + bytes([round(alpha * 255)])
        rows.append(bytes(row))
    return rows


def write_png(path, size, rows):
    raw = b"".join(b"\x00" + r for r in rows)
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(raw, 9))
    png += chunk(b"IEND", b"")
    with open(path, "wb") as f:
        f.write(png)


if __name__ == "__main__":
    out = sys.argv[1]
    size = int(sys.argv[2]) if len(sys.argv) > 2 else 512
    if size < 16 or size > 2048:
        sys.exit("tamanho fora de 16..2048")
    write_png(out, size, render(size))
