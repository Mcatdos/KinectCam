#!/usr/bin/env python3
"""Empaqueta un AppDir como AppImage (tipo 2) sin herramientas externas.

Una AppImage tipo 2 es el runtime oficial de AppImage (un ELF estático) seguido
de una imagen SquashFS 4.0 con el contenido del AppDir. Este script escribe la
imagen SquashFS (bloques de datos comprimidos con zlib, metadatos sin comprimir)
y la concatena al runtime.

uso: mkappimage.py RUNTIME APPDIR SALIDA
"""
import os
import stat
import struct
import sys
import time
import zlib

BLOCK = 128 * 1024
BLOCK_LOG = 17
META = 8192
INVALID = 0xFFFFFFFFFFFFFFFF
T_DIR, T_FILE, T_LINK = 1, 2, 3


class Node:
    def __init__(self, path, name):
        self.path, self.name = path, name
        st = os.lstat(path)
        self.mode = st.st_mode
        self.children = []
        self.ino = 0
        self.pos = 0  # posición del inodo en la tabla (sin comprimir)

    @property
    def kind(self):
        if stat.S_ISLNK(self.mode):
            return T_LINK
        if stat.S_ISDIR(self.mode):
            return T_DIR
        return T_FILE


def scan(path, name=""):
    n = Node(path, name)
    if n.kind == T_DIR:
        for entry in sorted(os.listdir(path), key=lambda s: s.encode()):
            n.children.append(scan(os.path.join(path, entry), entry))
    return n


def meta_ref(pos):
    """Referencia (bloque, desplazamiento) para metadatos sin comprimir."""
    return (pos // META) * (META + 2), pos % META


def meta_blocks(data):
    out = bytearray()
    for i in range(0, len(data), META):
        chunk = data[i:i + META]
        out += struct.pack("<H", len(chunk) | 0x8000) + chunk
    return bytes(out)


def build(appdir):
    root = scan(appdir)
    nodes = []

    def postorder(n):
        for c in n.children:
            postorder(c)
        nodes.append(n)
    postorder(root)
    for i, n in enumerate(nodes):
        n.ino = i + 1
    inode_count = len(nodes)
    now = int(time.time())

    # 1) Datos de archivos (detrás del superbloque)
    data = bytearray()
    file_info = {}
    for n in nodes:
        if n.kind != T_FILE:
            continue
        content = open(n.path, "rb").read()
        start = 96 + len(data)
        sizes = []
        for i in range(0, len(content), BLOCK):
            blk = content[i:i + BLOCK]
            comp = zlib.compress(blk, 9)
            if len(comp) < len(blk):
                data += comp
                sizes.append(len(comp))
            else:
                data += blk
                sizes.append(len(blk) | 0x1000000)
        file_info[id(n)] = (start, len(content), sizes)

    # 2) Tamaño de cada inodo para conocer su posición
    def inode_size(n):
        if n.kind == T_DIR:
            return 16 + 16
        if n.kind == T_LINK:
            return 16 + 8 + len(os.readlink(n.path).encode())
        return 16 + 16 + 4 * len(file_info[id(n)][2])

    pos = 0
    for n in nodes:
        n.pos = pos
        pos += inode_size(n)

    # 3) Tabla de directorios
    dir_table = bytearray()
    dir_loc = {}
    for n in nodes:
        if n.kind != T_DIR:
            continue
        start = len(dir_table)
        listing = bytearray()
        kids = n.children
        i = 0
        while i < len(kids):
            blk = meta_ref(kids[i].pos)[0]
            base = kids[i].ino
            group = []
            while (i < len(kids) and len(group) < 256 and meta_ref(kids[i].pos)[0] == blk
                   and -32768 <= kids[i].ino - base <= 32767):
                group.append(kids[i])
                i += 1
            listing += struct.pack("<III", len(group) - 1, blk, base)
            for c in group:
                nm = c.name.encode()
                listing += struct.pack("<HhHH", meta_ref(c.pos)[1], c.ino - base, c.kind, len(nm) - 1) + nm
        dir_table += listing
        dir_loc[id(n)] = (start, len(listing) + 3)

    # 4) Tabla de inodos
    parent_of = {}
    for n in nodes:
        for c in n.children:
            parent_of[id(c)] = n
    inodes = bytearray()
    for n in nodes:
        perm = stat.S_IMODE(n.mode)
        hdr = struct.pack("<HHHHII", n.kind, perm, 0, 0, now, n.ino)
        if n.kind == T_DIR:
            start, size = dir_loc[id(n)]
            blk, off = meta_ref(start)
            nlink = 2 + sum(1 for c in n.children if c.kind == T_DIR)
            parent = parent_of[id(n)].ino if id(n) in parent_of else inode_count + 1
            inodes += hdr + struct.pack("<IIHHI", blk, nlink, size, off, parent)
        elif n.kind == T_LINK:
            target = os.readlink(n.path).encode()
            inodes += hdr + struct.pack("<II", 1, len(target)) + target
        else:
            start, size, sizes = file_info[id(n)]
            inodes += hdr + struct.pack("<IIII", start, 0xFFFFFFFF, 0, size)
            inodes += b"".join(struct.pack("<I", s) for s in sizes)
        assert len(inodes) == n.pos + inode_size(n)

    # 5) Ensamblar: superbloque, datos, inodos, directorios, ids
    inode_table_start = 96 + len(data)
    inode_blob = meta_blocks(bytes(inodes))
    dir_table_start = inode_table_start + len(inode_blob)
    dir_blob = meta_blocks(bytes(dir_table))
    frag_table_start = dir_table_start + len(dir_blob)
    id_block_pos = frag_table_start
    id_blob = meta_blocks(struct.pack("<I", 0))
    id_table_start = id_block_pos + len(id_blob)
    id_index = struct.pack("<Q", id_block_pos)
    bytes_used = id_table_start + len(id_index)

    rblk, roff = meta_ref(root.pos)
    root_ref = (rblk << 16) | roff
    flags = 0x0001 | 0x0010 | 0x0200 | 0x0800  # inodos sin comprimir, sin fragmentos, sin xattrs, ids sin comprimir
    sb = struct.pack(
        "<IIIIIHHHHHHQQQQQQQQ",
        0x73717368, inode_count, now, BLOCK, 0, 1, BLOCK_LOG, flags, 1, 4, 0,
        root_ref, bytes_used, id_table_start, INVALID,
        inode_table_start, dir_table_start, frag_table_start, INVALID,
    )
    assert len(sb) == 96
    img = sb + bytes(data) + inode_blob + dir_blob + id_blob + id_index
    assert len(img) == bytes_used
    pad = (-len(img)) % 4096
    return img + b"\0" * pad


def main():
    runtime, appdir, out = sys.argv[1:4]
    rt = open(runtime, "rb").read()
    if rt[8:11] != b"AI\x02":
        sys.exit("el runtime no es de AppImage tipo 2")
    sq = build(appdir)
    with open(out, "wb") as f:
        f.write(rt)
        f.write(sq)
    os.chmod(out, 0o755)
    print(f"{out}: {len(rt) + len(sq)} bytes (runtime {len(rt)}, squashfs {len(sq)}, desplazamiento {len(rt)})")


if __name__ == "__main__":
    main()
