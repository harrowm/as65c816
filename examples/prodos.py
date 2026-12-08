#!/usr/bin/env python3
"""Put files on a ProDOS disk image (a `.po`: 512-byte blocks in order).

    prodos.py new IMAGE.po [--blocks 1600] [--name VOLUME]      make an empty volume
    prodos.py add IMAGE.po NAME:FILE[:TYPE[:AUX]] ...           add files to the root directory
    prodos.py ls IMAGE.po                                       list the root directory

TYPE is a number ($06 BIN is the default) and AUX the load address ($2000 by default); both may be
written as `0x...` or `$...`. A new volume is not bootable (it has no ProDOS or BASIC.SYSTEM on
it): put the programs on a disk that is, with `add` on a copy of your system disk, or start the
emulator from one and mount this as a second drive.
"""
import re
import sys

BLOCK = 512
ENTRY = 0x27           # a directory entry is 39 bytes
PER_BLOCK = 13


def le(value, n):
    return value.to_bytes(n, "little")


def num(text):
    return int(text.lstrip("$"), 16) if text.startswith("$") else int(text, 0)


class Volume:
    def __init__(self, data):
        self.data = bytearray(data)
        if len(self.data) % BLOCK or len(self.data) < 280 * BLOCK:
            raise SystemExit("not a ProDOS-order disk image (the size is not a whole number of blocks)")
        header = self.block(2)
        if header[4] >> 4 != 0xF:
            raise SystemExit("block 2 is not a ProDOS volume directory header")
        self.total = int.from_bytes(header[0x29:0x2B], "little")
        self.bitmap = int.from_bytes(header[0x27:0x29], "little")
        self.total = min(self.total, len(self.data) // BLOCK)

    @staticmethod
    def blank(blocks, name):
        if not 280 <= blocks <= 65535:
            raise SystemExit("a volume has 280 to 65535 blocks")
        data = bytearray(blocks * BLOCK)
        name = re.sub(r"[^A-Z0-9.]", ".", name.upper())[:15]
        # Blocks 0-1 are the boot code (none here), 2-5 the volume directory, 6 on the bitmap.
        for block in (2, 3, 4, 5):
            d = bytearray(BLOCK)
            d[0:2] = le(block - 1 if block > 2 else 0, 2)       # previous block
            d[2:4] = le(block + 1 if block < 5 else 0, 2)       # next block
            if block == 2:
                d[4] = 0xF0 | len(name)                          # volume directory header
                d[5:5 + len(name)] = name.encode()
                d[4 + 30] = 0xC3                                 # access
                d[4 + 31] = ENTRY
                d[4 + 32] = PER_BLOCK
                d[4 + 35:4 + 37] = le(6, 2)                      # where the bitmap is
                d[4 + 37:4 + 39] = le(blocks, 2)
            data[block * BLOCK:(block + 1) * BLOCK] = d
        volume = Volume(data)
        first_free = 6 + (blocks + 4095) // 4096
        for b in range(blocks):
            volume.set_free(b, b >= first_free)
        return volume

    def block(self, n):
        return self.data[n * BLOCK:(n + 1) * BLOCK]

    def set_free(self, n, free):
        byte = self.bitmap * BLOCK + n // 8
        mask = 0x80 >> (n % 8)
        if free:
            self.data[byte] |= mask
        else:
            self.data[byte] &= ~mask & 0xFF

    def is_free(self, n):
        return bool(self.data[self.bitmap * BLOCK + n // 8] & (0x80 >> (n % 8)))

    def allocate(self, count):
        found = [n for n in range(self.total) if self.is_free(n)][:count]
        if len(found) < count:
            raise SystemExit("the disk is full")
        for n in found:
            self.set_free(n, False)
        return found

    def entries(self):
        """(block, offset) of each directory entry slot, in order."""
        block = 2
        while block:
            for slot in range(PER_BLOCK):
                if block == 2 and slot == 0:
                    continue           # the volume header takes the first slot of the first block
                yield block, 4 + slot * ENTRY
            block = int.from_bytes(self.data[block * BLOCK + 2:block * BLOCK + 4], "little")

    def listing(self):
        out = []
        for block, off in self.entries():
            base = block * BLOCK + off
            kind = self.data[base] >> 4
            if kind in (1, 2, 3):
                name = self.data[base + 1:base + 1 + (self.data[base] & 15)].decode()
                out.append((name, self.data[base + 0x10], int.from_bytes(self.data[base + 0x1F:base + 0x21], "little"),
                            int.from_bytes(self.data[base + 0x15:base + 0x18], "little"),
                            int.from_bytes(self.data[base + 0x13:base + 0x15], "little")))
        return out

    def add(self, name, content, file_type=0x06, aux=0x2000):
        name = name.upper()
        if not re.fullmatch(r"[A-Z][A-Z0-9.]{0,14}", name):
            raise SystemExit(f"`{name}` is not a ProDOS name (a letter, then up to 14 letters, digits, dots)")
        if any(n == name for n, *_ in self.listing()):
            raise SystemExit(f"`{name}` is already on the disk")
        data_blocks = max(1, (len(content) + BLOCK - 1) // BLOCK)
        if data_blocks > 256:
            raise SystemExit(f"`{name}` is too big for this script (over 128 KB)")
        if data_blocks == 1:
            storage, blocks = 1, self.allocate(1)
            key, used = blocks[0], 1
            self.data[key * BLOCK:key * BLOCK + len(content)] = content
        else:
            blocks = self.allocate(data_blocks + 1)
            key, used, storage = blocks[0], data_blocks + 1, 2
            for i, b in enumerate(blocks[1:]):
                chunk = content[i * BLOCK:(i + 1) * BLOCK]
                self.data[b * BLOCK:b * BLOCK + len(chunk)] = chunk
                self.data[key * BLOCK + i] = b & 0xFF               # index block: low bytes,
                self.data[key * BLOCK + 256 + i] = b >> 8           # then high bytes
        for block, off in self.entries():
            base = block * BLOCK + off
            if self.data[base] >> 4 == 0:
                e = bytearray(ENTRY)
                e[0] = storage << 4 | len(name)
                e[1:1 + len(name)] = name.encode()
                e[0x10] = file_type
                e[0x11:0x13] = le(key, 2)
                e[0x13:0x15] = le(used, 2)
                e[0x15:0x18] = le(len(content), 3)
                e[0x1C] = 0                                           # version
                e[0x1E] = 0xE3                                        # access
                e[0x1F:0x21] = le(aux, 2)
                e[0x25:0x27] = le(2, 2)                               # the directory's key block
                self.data[base:base + ENTRY] = e
                header = 2 * BLOCK + 4
                count = int.from_bytes(self.data[header + 33:header + 35], "little") + 1
                self.data[header + 33:header + 35] = le(count, 2)
                return
        raise SystemExit("the root directory is full (51 files)")


def main(argv):
    if len(argv) < 3 or argv[1] not in ("new", "add", "ls"):
        print(__doc__)
        return 2
    command, path = argv[1], argv[2]
    if command == "new":
        blocks, name = 1600, "EXAMPLES"
        rest = argv[3:]
        while rest:
            flag, value, rest = rest[0], rest[1], rest[2:]
            if flag == "--blocks":
                blocks = int(value)
            elif flag == "--name":
                name = value
            else:
                raise SystemExit(f"unknown option {flag}")
        open(path, "wb").write(Volume.blank(blocks, name).data)
        return 0
    volume = Volume(open(path, "rb").read())
    if command == "ls":
        for name, kind, aux, size, used in volume.listing():
            print(f"{name:<16} ${kind:02X} ${aux:04X} {size:>7} bytes {used:>4} blocks")
        return 0
    for spec in argv[3:]:
        parts = spec.split(":")
        if len(parts) < 2:
            raise SystemExit(f"`{spec}`: write NAME:FILE[:TYPE[:AUX]]")
        name, file = parts[0], parts[1]
        file_type = num(parts[2]) if len(parts) > 2 and parts[2] else 0x06
        aux = num(parts[3]) if len(parts) > 3 and parts[3] else 0x2000
        volume.add(name, open(file, "rb").read(), file_type, aux)
    open(path, "wb").write(volume.data)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
