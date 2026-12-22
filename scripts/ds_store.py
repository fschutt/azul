"""ds_store.py: the file that tells the Finder how the window of a disk image looks: its size, a plain background colour, where the icons lie.

The Finder writes such a file when somebody arranges a window by hand. Here it is written from numbers, so a disk image is made without a window and
is the same every time. The format is Apple's and not documented by Apple. It is a tree of records (a file name, a kind, a value) in a small
allocator, as the Mac::Finder::DSStore notes describe it; `read` below is a second reading of it for the tests. A Finder that does not like the file
shows the icons in a row, and the image works all the same.
"""
import plistlib
import struct


def record(name, kind, value):
    """One record: the name, a kind of four letters, and the value as `blob`, `long` or `type`."""
    raw = name.encode("utf-16-be")
    head = struct.pack(">I", len(raw) // 2) + raw + kind.encode("ascii")
    if isinstance(value, bytes):
        return head + b"blob" + struct.pack(">I", len(value)) + value
    if isinstance(value, int):
        return head + b"long" + struct.pack(">I", value)
    return head + b"type" + value.encode("ascii")


def window(icons, size=(560, 360), icon=112, colour=(0.96, 0.96, 0.97)):
    """The .DS_Store of a folder with `icons` {name: (x, y)}: the window in `size`, no bars, icons of `icon` pixels on one plain colour."""
    bounds = "{{200, 200}, {%d, %d}}" % size
    look = {"ShowStatusBar": False, "ShowToolbar": False, "ShowTabView": False, "ShowPathbar": False, "ShowSidebar": False, "ContainerShowSidebar": False,
            "SidebarWidth": 0, "WindowBounds": bounds}
    view = {"viewOptionsVersion": 1, "arrangeBy": "none", "iconSize": float(icon), "textSize": 12.0, "gridSpacing": 100.0, "gridOffsetX": 0.0, "gridOffsetY": 0.0,
            "labelOnBottom": True, "showItemInfo": False, "showIconPreview": True, "backgroundType": 1, "backgroundColorRed": colour[0],
            "backgroundColorGreen": colour[1], "backgroundColorBlue": colour[2]}
    rows = [(".", "bwsp", plistlib.dumps(look, fmt=plistlib.FMT_BINARY)), (".", "icvp", plistlib.dumps(view, fmt=plistlib.FMT_BINARY)), (".", "vSrn", 1),
            (".", "icvl", "icnv")]      # icons, also for somebody whose Finder shows lists
    rows += [(name, "Iloc", struct.pack(">IIIHH", x, y, 0xFFFFFFFF, 0xFFFF, 0)) for name, (x, y) in icons.items()]
    return store(rows)


def store(rows):
    """The file with the records `rows` [(name, kind, value)], all in one leaf of the tree."""
    rows = sorted(rows, key=lambda r: (r[0].lower(), r[1]))
    leaf = struct.pack(">II", 0, len(rows)) + b"".join(record(*r) for r in rows)
    page = 4096
    if len(leaf) > page:
        raise ValueError("more records than one page holds")
    # The blocks lie where their size divides their place: 0 is the header (32), 32 the tree's head (32), 2048 the allocator, 4096 the leaf.
    tree = struct.pack(">IIIII", 2, 0, len(rows), 1, page)
    addresses = [2048 | 11, 32 | 5, 4096 | 12]
    allocator = struct.pack(">II", len(addresses), 0) + b"".join(struct.pack(">I", a) for a in addresses).ljust(256 * 4, b"\0")
    allocator += struct.pack(">I", 1) + bytes([4]) + b"DSDB" + struct.pack(">I", 1)
    free = {5: [], 6: [64], 7: [128], 8: [256], 9: [512], 10: [1024], 13: [8192]}
    free.update({n: [1 << n] for n in range(14, 31)})
    allocator += b"".join(struct.pack(">I", len(free.get(n, []))) + b"".join(struct.pack(">I", at) for at in free.get(n, [])) for n in range(32))
    out = bytearray(8192)
    out[0:32] = b"Bud1" + struct.pack(">III", 2048, 2048, 2048) + bytes(16)
    out[32:32 + len(tree)] = tree
    out[2048:2048 + len(allocator)] = allocator
    out[4096:4096 + len(leaf)] = leaf
    return struct.pack(">I", 1) + bytes(out)


def read(data):
    """[(name, kind, value)] of a file with one leaf, following its own addresses."""
    if data[:4] != b"\0\0\0\1" or data[4:8] != b"Bud1":
        raise ValueError("no .DS_Store")
    body = data[4:]
    at, size, again = struct.unpack(">III", body[4:16])
    if at != again:
        raise ValueError("the two places of the allocator differ")
    root = body[at:at + size]
    count = struct.unpack(">I", root[:4])[0]
    addresses = struct.unpack(f">{count}I", root[8:8 + 4 * count])

    def block(n):
        place, length = addresses[n] & ~0x1F, 1 << (addresses[n] & 0x1F)
        if place % length or place + length > len(body):
            raise ValueError(f"block {n} is out of place")
        return body[place:place + length]

    after = 8 + 1024
    if struct.unpack(">I", root[after:after + 4])[0] != 1 or root[after + 4:after + 9] != b"\4DSDB":
        raise ValueError("no tree")
    first, levels, records, nodes, page = struct.unpack(">IIIII", block(struct.unpack(">I", root[after + 9:after + 13])[0])[:20])
    leaf = block(first)
    if levels or nodes != 1 or page != 4096 or struct.unpack(">II", leaf[:8]) != (0, records):
        raise ValueError("not one leaf")
    out, at = [], 8
    for _ in range(records):
        length = struct.unpack(">I", leaf[at:at + 4])[0] * 2
        name = leaf[at + 4:at + 4 + length].decode("utf-16-be")
        at += 4 + length
        kind, form = leaf[at:at + 4].decode(), leaf[at + 4:at + 8]
        at += 8
        if form == b"blob":
            size = struct.unpack(">I", leaf[at:at + 4])[0]
            value, at = leaf[at + 4:at + 4 + size], at + 4 + size
        elif form == b"long":
            value, at = struct.unpack(">I", leaf[at:at + 4])[0], at + 4
        else:
            value, at = leaf[at:at + 4].decode(), at + 4
        out.append((name, kind, value))
    return out
