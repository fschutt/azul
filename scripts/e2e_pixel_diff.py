#!/usr/bin/env python3
"""e2e_pixel_diff.py: compares the DECODED pixels of the pictures of two e2e output folders.

The hash of a PNG file says nothing about its picture: two runs of the same commit give two files that differ in every
byte (the length of a chunk, the filter of a row, a time stamp, the level of the compression), and the picture is the
same. This tool decodes every picture (width, height, the samples of every pixel) and compares what was decoded. The
compression, the filters, the order and the content of the ancillary chunks (text, time, gamma, colour space) do not
count.

    python3 scripts/e2e_pixel_diff.py DIR_A DIR_B [--json]

Both folders hold the pictures of the scenes, as `demo-out/shots` of the e2e runs does: `<scene>/shot-000.png`. A picture
is matched by its path below the folder. For every picture the answer is one of

    equal          the same size and the same pixels
    size           the sizes differ (both are named)
    pixels         the sizes are equal and N pixels differ, with the bounding box of the differing pixels
    unreadable     a file that is not a PNG this tool can decode (the reason is named); also when it is only in one
                   of the two folders ("only in A", "only in B")

and for every scene (the folder of a picture) the count of each. Only numbers and names are printed. The tool writes no
picture and shows none.

The exit code is 0 when every picture is equal and both folders hold the same pictures, 1 when any is not, 2 when a
folder cannot be read or the arguments are wrong.

Decoded: PNG colour types 0, 2, 3, 4 and 6, bit depths 1, 2, 4, 8 and 16, `tRNS`, non-interlaced. An interlaced picture
is reported as unreadable (the e2e pictures are not interlaced). Sixteen bit and eight bit samples compare after the
eight bit sample v is widened to 16 bits as v * 257. Limits (a file over them is unreadable, never a crash): a file of 64
MiB, a side of 16384 pixels, 64 million pixels, a folder of 20000 pictures. Standard library only.
"""
import argparse
import json
import os
import struct
import sys
import zlib

SIGNATURE = b"\x89PNG\r\n\x1a\n"
MAX_FILE_BYTES = 64 * 1024 * 1024
MAX_SIDE = 16384
MAX_PIXELS = 64 * 1000 * 1000
MAX_PICTURES = 20000
DEPTHS = {0: (1, 2, 4, 8, 16), 2: (8, 16), 3: (1, 2, 4, 8), 4: (8, 16), 6: (8, 16)}
CHANNELS = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}


class PngError(Exception):
    """A file that this tool does not decode: the message says why."""


class Image:
    """A decoded picture: RGBA samples row after row, one byte per sample (deep is False) or two (deep is True, big endian)."""

    def __init__(self, width, height, deep, data):
        self.width, self.height, self.deep, self.data = width, height, deep, data

    def widened(self):
        """The same picture with 16 bit samples: a sample v of 8 bits is v * 257, that is v in both bytes."""
        if self.deep:
            return self
        data = bytearray(len(self.data) * 2)
        data[0::2] = self.data
        data[1::2] = self.data
        return Image(self.width, self.height, True, bytes(data))


class Header:
    def __init__(self, width, height, depth, ctype, interlace):
        self.width, self.height, self.depth, self.ctype, self.interlace = width, height, depth, ctype, interlace

    @property
    def bits_per_pixel(self):
        return self.depth * CHANNELS[self.ctype]

    @property
    def row_bytes(self):
        return (self.width * self.bits_per_pixel + 7) // 8

    def raw_length(self):
        return self.height * (1 + self.row_bytes)


def chunks_of(data):
    """The chunks of a PNG file as (type, body). The checksum of a critical chunk is checked, that of the others is not."""
    if data[:8] != SIGNATURE:
        raise PngError("the file does not begin with the signature of a PNG")
    position, size, seen_end = 8, len(data), False
    while position < size:
        if position + 8 > size:
            raise PngError("a chunk head is cut off")
        length, kind = struct.unpack(">I4s", data[position : position + 8])
        end = position + 8 + length
        if length > 0x7FFFFFFF or end + 4 > size:
            raise PngError(f"the chunk {kind!r} is cut off")
        body = data[position + 8 : end]
        if kind[:1].isupper():
            (crc,) = struct.unpack(">I", data[end : end + 4])
            if zlib.crc32(kind + body) & 0xFFFFFFFF != crc:
                raise PngError(f"the checksum of the chunk {kind.decode('latin-1')} is wrong")
        yield kind, body
        position = end + 4
        if kind == b"IEND":
            seen_end = True
            break
    if not seen_end:
        raise PngError("the file has no IEND chunk (it is cut off)")


def parse(data):
    """(Header, palette bytes, tRNS bytes, the data of all IDAT chunks). Raises PngError."""
    if len(data) > MAX_FILE_BYTES:
        raise PngError(f"the file is over {MAX_FILE_BYTES} bytes")
    header, palette, trns, idat = None, b"", b"", []
    for kind, body in chunks_of(data):
        if kind == b"IHDR":
            if header is not None or len(body) != 13:
                raise PngError("the IHDR chunk is wrong")
            width, height, depth, ctype, compression, filtering, interlace = struct.unpack(">IIBBBBB", body)
            if ctype not in DEPTHS or depth not in DEPTHS[ctype]:
                raise PngError(f"the colour type {ctype} with {depth} bits is not a PNG")
            if compression != 0 or filtering != 0:
                raise PngError("the compression or the filter method is not the one of PNG")
            if interlace == 1:
                raise PngError("an interlaced PNG is not supported")
            if interlace != 0:
                raise PngError("the interlace method is not the one of PNG")
            if width == 0 or height == 0 or width > MAX_SIDE or height > MAX_SIDE or width * height > MAX_PIXELS:
                raise PngError(f"the size {width} x {height} is over the limits (a side of {MAX_SIDE}, {MAX_PIXELS} pixels) or empty")
            header = Header(width, height, depth, ctype, interlace)
        elif header is None:
            raise PngError("the first chunk is not IHDR")
        elif kind == b"PLTE":
            palette = body
        elif kind == b"tRNS":
            trns = body
        elif kind == b"IDAT":
            idat.append(body)
    if header is None:
        raise PngError("the file has no IHDR chunk")
    if header.ctype == 3 and not palette:
        raise PngError("a palette picture has no PLTE chunk")
    if header.ctype == 3 and (len(palette) % 3 != 0 or len(palette) // 3 > 1 << header.depth):
        raise PngError("the PLTE chunk is wrong")
    return header, palette, trns, b"".join(idat)


def inflate(header, idat):
    """The filtered scanlines. The size is known from the header: a stream that has more or less is refused, and a stream that
    would grow past it is cut there (a compression bomb makes no memory)."""
    want = header.raw_length()
    reader = zlib.decompressobj()
    try:
        raw = reader.decompress(idat, want + 1)
    except zlib.error as error:
        raise PngError(f"the compressed data is damaged: {error}")
    if len(raw) != want:
        raise PngError(f"the compressed data has {len(raw)} bytes, the size of the picture needs {want}")
    return raw


def unfilter(header, raw):
    """The rows of the picture without the filter bytes, one after the other."""
    row_bytes, bpp = header.row_bytes, max(1, header.bits_per_pixel // 8)
    out = bytearray(header.height * row_bytes)
    previous = bytes(row_bytes)
    for y in range(header.height):
        start = y * (row_bytes + 1)
        kind = raw[start]
        row = bytearray(raw[start + 1 : start + 1 + row_bytes])
        if kind == 0:
            pass
        elif kind == 1:
            for i in range(bpp, row_bytes):
                row[i] = (row[i] + row[i - bpp]) & 255
        elif kind == 2:
            row = bytearray((a + b) & 255 for a, b in zip(row, previous))
        elif kind == 3:
            for i in range(row_bytes):
                left = row[i - bpp] if i >= bpp else 0
                row[i] = (row[i] + ((left + previous[i]) >> 1)) & 255
        elif kind == 4:
            for i in range(row_bytes):
                a = row[i - bpp] if i >= bpp else 0
                b = previous[i]
                c = previous[i - bpp] if i >= bpp else 0
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                row[i] = (row[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        else:
            raise PngError(f"the row {y} has the filter type {kind}")
        out[y * row_bytes : (y + 1) * row_bytes] = row
        previous = row
    return bytes(out)


def unpacked(header, rows):
    """The samples of a picture of 1, 2 or 4 bits, one value per byte, row by row (the padding of a row is dropped)."""
    depth, width, row_bytes = header.depth, header.width, header.row_bytes
    per_byte, mask = 8 // depth, (1 << depth) - 1
    out = bytearray(header.height * width)
    for y in range(header.height):
        row = rows[y * row_bytes : (y + 1) * row_bytes]
        for x in range(width):
            shift = 8 - depth * (x % per_byte + 1)
            out[y * width + x] = (row[x // per_byte] >> shift) & mask
    return bytes(out)


def to_rgba(header, palette, trns, rows):
    """Image from the unfiltered rows."""
    width, height, ctype, depth = header.width, header.height, header.ctype, header.depth
    count = width * height
    if depth == 16:
        out = bytearray(count * 8)
        if ctype == 6:
            out[:] = rows
        elif ctype == 4:
            for lane in (0, 1):
                out[0 + lane :: 8] = rows[0 + lane :: 4]
                out[2 + lane :: 8] = rows[0 + lane :: 4]
                out[4 + lane :: 8] = rows[0 + lane :: 4]
                out[6 + lane :: 8] = rows[2 + lane :: 4]
        elif ctype == 2:
            for lane in (0, 1):
                for channel in range(3):
                    out[channel * 2 + lane :: 8] = rows[channel * 2 + lane :: 6]
            out[6::8] = b"\xff" * count
            out[7::8] = b"\xff" * count
            if len(trns) == 6:
                key = trns
                for i in range(count):
                    if rows[i * 6 : i * 6 + 6] == key:
                        out[i * 8 + 6 : i * 8 + 8] = b"\x00\x00"
        else:
            for lane in (0, 1):
                for channel in range(3):
                    out[channel * 2 + lane :: 8] = rows[lane::2]
            out[6::8] = b"\xff" * count
            out[7::8] = b"\xff" * count
            if len(trns) == 2:
                for i in range(count):
                    if rows[i * 2 : i * 2 + 2] == trns:
                        out[i * 8 + 6 : i * 8 + 8] = b"\x00\x00"
        return Image(width, height, True, bytes(out))
    out = bytearray(count * 4)
    if depth == 8 and ctype == 6:
        out[:] = rows
    elif depth == 8 and ctype == 4:
        out[0::4] = rows[0::2]
        out[1::4] = rows[0::2]
        out[2::4] = rows[0::2]
        out[3::4] = rows[1::2]
    elif depth == 8 and ctype == 2:
        out[0::4] = rows[0::3]
        out[1::4] = rows[1::3]
        out[2::4] = rows[2::3]
        out[3::4] = b"\xff" * count
        if len(trns) == 6:
            key = bytes([trns[1], trns[3], trns[5]])
            for i in range(count):
                if rows[i * 3 : i * 3 + 3] == key:
                    out[i * 4 + 3] = 0
    else:
        values = rows if depth == 8 else unpacked(header, rows)
        if ctype == 3:
            entries = len(palette) // 3
            alpha = list(trns[:entries]) + [255] * (entries - len(trns[:entries]))
            lookup = [bytes(palette[index * 3 : index * 3 + 3]) + bytes([alpha[index]]) if index < entries else None for index in range(1 << depth)]
            for i, index in enumerate(values):
                colour = lookup[index]
                if colour is None:
                    raise PngError(f"a pixel uses the palette entry {index}, which the palette does not have")
                out[i * 4 : i * 4 + 4] = colour
        else:
            scale = 255 // ((1 << depth) - 1) if depth < 8 else 1
            key = int.from_bytes(trns[:2], "big") if len(trns) == 2 else None
            for i, value in enumerate(values):
                grey = value * scale
                out[i * 4 : i * 4 + 3] = bytes((grey, grey, grey))
                out[i * 4 + 3] = 0 if key is not None and value == key else 255
    return Image(width, height, False, bytes(out))


def decode_parsed(header, palette, trns, idat):
    return to_rgba(header, palette, trns, unfilter(header, inflate(header, idat)))


def decode(data):
    """Image of a PNG file. Raises PngError."""
    header, palette, trns, idat = parse(data)
    return decode_parsed(header, palette, trns, idat)


def read_file(path):
    try:
        size = os.path.getsize(path)
        if size > MAX_FILE_BYTES:
            raise PngError(f"the file is over {MAX_FILE_BYTES} bytes")
        with open(path, "rb") as handle:
            return handle.read()
    except OSError as error:
        raise PngError(f"the file cannot be read: {error.strerror or error}")


def differ(a, b):
    """The answer for two decoded pictures: a dict with `status` equal, size or pixels."""
    if (a.width, a.height) != (b.width, b.height):
        return {"status": "size", "a": [a.width, a.height], "b": [b.width, b.height]}
    if a.deep != b.deep:
        a, b = a.widened(), b.widened()
    if a.data == b.data:
        return {"status": "equal"}
    step = 8 if a.deep else 4
    stride = a.width * step
    count, x0, y0, x1, y1 = 0, a.width, a.height, -1, -1
    for y in range(a.height):
        row_a, row_b = a.data[y * stride : (y + 1) * stride], b.data[y * stride : (y + 1) * stride]
        if row_a == row_b:
            continue
        for x in range(a.width):
            if row_a[x * step : (x + 1) * step] != row_b[x * step : (x + 1) * step]:
                count += 1
                x0, x1, y0, y1 = min(x0, x), max(x1, x), min(y0, y), max(y1, y)
    return {"status": "pixels", "differing": count, "bbox": [x0, y0, x1, y1]}


def parse_file(path, side):
    """parse() of a file, with the side (A or B) named in the reason of a failure."""
    try:
        return parse(read_file(path))
    except PngError as error:
        raise PngError(f"in {side}: {error}")


def compare_files(path_a, path_b):
    """The answer for two PNG files. The two decoded streams are compared first as they are: the same header, the same palette and
    the same filtered rows decode to the same pixels, and that case needs no decoding of the rows."""
    try:
        header_a, palette_a, trns_a, idat_a = parse_file(path_a, "A")
        header_b, palette_b, trns_b, idat_b = parse_file(path_b, "B")
        if (header_a.width, header_a.height) != (header_b.width, header_b.height):
            return {"status": "size", "a": [header_a.width, header_a.height], "b": [header_b.width, header_b.height]}
        same_form = (vars(header_a) == vars(header_b)) and palette_a == palette_b and trns_a == trns_b
        raw_a = inflate(header_a, idat_a)
        if same_form and raw_a == inflate(header_b, idat_b):
            return {"status": "equal"}
        image_a = to_rgba(header_a, palette_a, trns_a, unfilter(header_a, raw_a))
        image_b = decode_parsed(header_b, palette_b, trns_b, idat_b)
        return differ(image_a, image_b)
    except PngError as error:
        return {"status": "unreadable", "why": str(error)}


def pictures_of(root):
    """The relative paths (with `/`) of the PNG files below a folder, sorted. Raises OSError when the folder is not one."""
    if not os.path.isdir(root):
        raise OSError(f"{root} is not a folder")
    found = []
    for folder, _, names in os.walk(root):
        for name in names:
            if name.lower().endswith(".png"):
                found.append(os.path.relpath(os.path.join(folder, name), root).replace(os.sep, "/"))
        if len(found) > MAX_PICTURES:
            raise OSError(f"{root} holds more than {MAX_PICTURES} pictures")
    return sorted(found)


def compare_folders(dir_a, dir_b):
    """{path: answer} for every picture of either folder. A picture that is in one folder only is `only in A` or `only in B`."""
    names_a, names_b = pictures_of(dir_a), pictures_of(dir_b)
    answers = {}
    for name in sorted(set(names_a) | set(names_b)):
        if name not in names_b:
            answers[name] = {"status": "only in A"}
        elif name not in names_a:
            answers[name] = {"status": "only in B"}
        else:
            answers[name] = compare_files(os.path.join(dir_a, name), os.path.join(dir_b, name))
    return answers


def scene_of(name):
    return name.rsplit("/", 1)[0] if "/" in name else "."


def summary(answers):
    """{scene: {status: count}} and the counts of all."""
    scenes, total = {}, {}
    for name, answer in answers.items():
        counts = scenes.setdefault(scene_of(name), {})
        counts[answer["status"]] = counts.get(answer["status"], 0) + 1
        total[answer["status"]] = total.get(answer["status"], 0) + 1
    return scenes, total


def describe(answer):
    status = answer["status"]
    if status == "size":
        return f"size {answer['a'][0]}x{answer['a'][1]} against {answer['b'][0]}x{answer['b'][1]}"
    if status == "pixels":
        x0, y0, x1, y1 = answer["bbox"]
        return f"pixels {answer['differing']} differ, in the box x {x0}..{x1}, y {y0}..{y1}"
    if status == "unreadable":
        return f"unreadable: {answer['why']}"
    return status


def report(answers):
    """The lines of the text report: a line for every picture that is not equal, then a line for every scene, then the total."""
    scenes, total = summary(answers)
    lines = [f"{name}: {describe(answer)}" for name, answer in answers.items() if answer["status"] != "equal"]
    order = ("equal", "pixels", "size", "unreadable", "only in A", "only in B")
    for scene in sorted(scenes):
        counts = scenes[scene]
        lines.append(f"scene {scene}: " + ", ".join(f"{counts[key]} {key}" for key in order if key in counts))
    lines.append("total: " + ", ".join(f"{total[key]} {key}" for key in order if key in total))
    return lines


def main(argv, out=sys.stdout, err=sys.stderr):
    parser = argparse.ArgumentParser(description="compares the decoded pixels of the pictures of two e2e output folders")
    parser.add_argument("dir_a")
    parser.add_argument("dir_b")
    parser.add_argument("--json", action="store_true", help="print one JSON object instead of the lines")
    arguments = parser.parse_args(argv)
    try:
        answers = compare_folders(arguments.dir_a, arguments.dir_b)
    except OSError as error:
        print(f"e2e_pixel_diff: {error}", file=err)
        return 2
    if not answers:
        print("e2e_pixel_diff: neither folder holds a PNG picture", file=err)
        return 2
    scenes, total = summary(answers)
    if arguments.json:
        print(json.dumps({"pictures": answers, "scenes": scenes, "total": total}, sort_keys=True), file=out)
    else:
        print("\n".join(report(answers)), file=out)
    return 0 if set(total) == {"equal"} else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
