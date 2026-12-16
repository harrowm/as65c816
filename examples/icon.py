#!/usr/bin/env python3
"""Draw a Finder icon as text and write it as an icon file (ProDOS type $CA).

    python3 examples/icon.py game-icon.icn [PROGRAM]
    as65c816 disk add GAME.po GAME:GAME.s16 --icon game-icon.icn

`as65c816 disk add` puts a built-in icon on every program of type $B3; this is how to give one your
own picture. No dependencies. Edit ART and SMALL below: one letter per nibble.

The Finder draws icons in 640 mode, where each pixel is two bits and a nibble is two neighbouring
pixels. With the desktop palette the even pixels are black, red, green, white and the odd ones black,
blue, yellow, white, so a nibble is a dither of one colour from each row. The letters below name the
ones the art uses. The layout is in CiderPress II's GSFinderIcon-notes.md and in the Apple II File
Type Note $CA/xxxx.
"""
import struct
import sys

NIBBLE = {
    ".": 0x0,  # black
    "w": 0xF,  # white
    "g": 0xC,  # grey (white and black)
    "Y": 0xE,  # pale yellow (white, yellow)
    "A": 0xA,  # lime (green, yellow)
    "o": 0x6,  # orange (red, yellow)
    "r": 0x4,  # dark red (red, black)
    "c": 0x9,  # cyan (green, blue)
    "D": 0xD,  # pale blue (white, blue)
    "p": 0x5,  # magenta (red, blue)
    "b": 0x1,  # dark blue (black, blue)
}

# A flame: 20 nibbles (40 pixels) wide. The 4 corners are see-through.
ART = [
    "....................",
    ".wwwwwwwwwwwwwwwwww.",
    ".wwwwwwwwoowwwwwwww.",
    ".wwwwwwwoooowwwwwww.",
    ".wwwwwwooAAoowwwwww.",
    ".wwwwwooAYYAoowwwww.",
    ".wwwwoooAYYAooowwww.",
    ".wwwwooAAYYAAoowwww.",
    ".wwwwooAYYYYAoowwww.",
    ".wwwwoooAYYAooowwww.",
    ".wwwwwooooooooowwww.",
    ".wwwwwwooooooowwwww.",
    ".wwwwwwwrrrrrwwwwww.",
    ".wwwwwwwwwwwwwwwwww.",
    ".wwwwwwwwwwwwwwwwww.",
    ".wwwwwwwwwwwwwwwwww.",
    ".wwwwwwwwwwwwwwwwww.",
    ".wwwwwwwwwwwwwwwwww.",
    ".wwwwwwwwwwwwwwwwww.",
    "....................",
]
SMALL = [
    "........",
    ".wwoowww",
    ".wooYoww",
    ".woYYow.",
    ".wwrrwww",
    "........",
]


def picture(rows):
    """One picture and its mask: type, size, height, width, the image, then the mask."""
    cols = len(rows[0])
    assert cols % 2 == 0 and all(len(r) == cols for r in rows), "rows must be equal and of even length"
    pack = lambda cells: bytes(cells[i] << 4 | cells[i + 1] for i in range(0, len(cells), 2))
    image = pack([NIBBLE[ch] for r in rows for ch in r])
    mask = [[0xF] * cols for _ in rows]
    for y, x in ((0, 0), (0, cols - 1), (len(rows) - 1, 0), (len(rows) - 1, cols - 1)):
        mask[y][x] = 0
    return struct.pack("<HHHH", 0, len(image), len(rows), cols) + image + pack([v for r in mask for v in r])


def pascal(text, size):
    raw = bytes([len(text)]) + text.encode()
    assert len(raw) <= size, f"`{text}` is too long"
    return raw + bytes(size - len(raw))


def icon_file(program, file_type=0xB3, aux=0):
    """A header, one record for the program (matched by name and type, on any volume), and the end."""
    record = pascal("*:" + program, 64) + pascal(program, 16) + struct.pack("<HH", file_type, aux)
    record += picture(ART) + picture(SMALL)
    return (struct.pack("<IHI", 0, 1, 0) + pascal("my icon", 16)
            + struct.pack("<H", 2 + len(record)) + record + struct.pack("<H", 0))


if __name__ == "__main__":
    if len(sys.argv) < 2:
        raise SystemExit(__doc__)
    open(sys.argv[1], "wb").write(icon_file((sys.argv[2] if len(sys.argv) > 2 else "GAME").upper()))
