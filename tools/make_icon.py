"""Gera assets/icon.ico e assets/icon_res.o (recurso COFF x86-64 com o icone).

O toolchain GNU do rustup nao traz windres, entao o recurso e montado aqui
e linkado pelo build.rs. Uso: python tools/make_icon.py  (requer Pillow)
"""
import io, struct
from pathlib import Path
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parent.parent
SIZES = [16, 24, 32, 48, 64, 128, 256]


def draw(size=1024):
    s = size
    img = Image.new("RGBA", (s, s), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    # tile preto piano
    d.rounded_rectangle([0, 0, s - 1, s - 1], radius=int(s * 0.22), fill=(16, 16, 20, 255))
    # trilho do anel + arco de uso (laranja) em ~70 %
    cx = cy = s / 2
    r = s * 0.31
    w = int(s * 0.115)
    ro = r + w / 2  # PIL desenha a espessura para dentro do raio
    box = [cx - ro, cy - ro, cx + ro, cy + ro]
    d.ellipse(box, outline=(52, 52, 60, 255), width=w)
    d.arc(box, start=-90, end=-90 + 252, fill=(255, 140, 50, 255), width=w)
    # pontas arredondadas do arco
    import math
    for ang in (-90, -90 + 252):
        a = math.radians(ang)
        x, y = cx + r * math.cos(a), cy + r * math.sin(a)
        d.ellipse([x - w / 2, y - w / 2, x + w / 2, y + w / 2], fill=(255, 140, 50, 255))
    return img


def png(img, n):
    b = io.BytesIO()
    img.resize((n, n), Image.LANCZOS).save(b, "PNG")
    return b.getvalue()


def make_ico(pngs):
    out = struct.pack("<HHH", 0, 1, len(pngs))
    off = 6 + 16 * len(pngs)
    for n, p in pngs:
        out += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(p), off)
        off += len(p)
    return out + b"".join(p for _, p in pngs)


def make_res_obj(pngs):
    """COFF AMD64 com secao .rsrc: RT_ICON (id 1..n) e RT_GROUP_ICON (id 1)."""
    n = len(pngs)
    grp = struct.pack("<HHH", 0, 1, n) + b"".join(
        struct.pack("<BBBBHHIH", sz % 256, sz % 256, 0, 0, 1, 32, len(p), i + 1)
        for i, (sz, p) in enumerate(pngs)
    )
    # (type, id, data) em ordem de type crescente
    leaves = [(3, i + 1, p) for i, (_, p) in enumerate(pngs)] + [(14, 1, grp)]

    # layout das tabelas
    DIR, ENT, DATA = 16, 8, 16
    types = {}
    for t, i, d in leaves:
        types.setdefault(t, []).append((i, d))
    off = DIR + ENT * len(types)  # raiz
    type_dir = {}
    for t, items in types.items():
        type_dir[t] = off
        off += DIR + ENT * len(items)
    id_dir = {}
    for t, items in types.items():
        for i, _ in items:
            id_dir[(t, i)] = off  # diretorio de idioma
            off += DIR + ENT
    data_ent = {}
    for t, items in types.items():
        for i, _ in items:
            data_ent[(t, i)] = off
            off += DATA
    raw_off, raw = {}, b""
    base = off
    for t, items in types.items():
        for i, d in items:
            raw_off[(t, i)] = base + len(raw)
            raw += d + b"\0" * (-len(d) % 4)

    def dirhdr(nid):
        return struct.pack("<IIHHHH", 0, 0, 0, 0, 0, nid)

    sec = dirhdr(len(types))
    for t in types:
        sec += struct.pack("<II", t, 0x80000000 | type_dir[t])
    for t, items in types.items():
        sec += dirhdr(len(items))
        for i, _ in items:
            sec += struct.pack("<II", i, 0x80000000 | id_dir[(t, i)])
    for t, items in types.items():
        for i, _ in items:
            sec += dirhdr(1) + struct.pack("<II", 0x0409, data_ent[(t, i)])
    relocs = []
    for t, items in types.items():
        for i, d in items:
            relocs.append(len(sec))  # campo OffsetToData
            sec += struct.pack("<IIII", raw_off[(t, i)], len(d), 0, 0)
    assert len(sec) == base
    sec += raw

    # arquivo COFF
    hdr_len, sec_hdr_len = 20, 40
    data_ptr = hdr_len + sec_hdr_len
    reloc_ptr = data_ptr + len(sec)
    sym_ptr = reloc_ptr + 10 * len(relocs)
    sechdr = struct.pack(
        "<8sIIIIIIHHI", b".rsrc", 0, 0, len(sec), data_ptr, reloc_ptr, 0, len(relocs), 0,
        0x40000040,  # initialized data | readable
    )
    reloc = b"".join(struct.pack("<IIH", r, 0, 3) for r in relocs)  # ADDR32NB -> simbolo 0
    sym = struct.pack("<8sIhHBB", b".rsrc", 0, 1, 0, 3, 1) + struct.pack("<IHHIHH", len(sec), len(relocs), 0, 0, 0, 0)[:18]
    sym = sym[:18] + b"\0" * 18  # simbolo de secao + aux (18 bytes)
    strtab = struct.pack("<I", 4)
    filehdr = struct.pack("<HHIIIHH", 0x8664, 1, 0, sym_ptr, 2, 0, 0)
    return filehdr + sechdr + sec + reloc + sym + strtab


def main():
    big = draw()
    pngs = [(n, png(big, n)) for n in SIZES]
    (ROOT / "assets").mkdir(exist_ok=True)
    (ROOT / "assets" / "icon.ico").write_bytes(make_ico(pngs))
    (ROOT / "assets" / "icon_res.o").write_bytes(make_res_obj(pngs))
    big.resize((256, 256), Image.LANCZOS).save(ROOT / "assets" / "icon.png")
    print("ok")


main()
