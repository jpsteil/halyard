#!/usr/bin/env python3
"""Reject a 64-bit Windows program that would be damaged as Windows loads it.

Windows moves programs in memory and adds the distance moved at every place the
relocation table lists. In a 64-bit program each must be a whole 64-bit address
inside the program; anything else means the linker listed the wrong places."""
import struct, sys

def problems(b):
    pe = struct.unpack_from("<I", b, 0x3C)[0]
    if b[pe:pe + 4] != b"PE\0\0" or struct.unpack_from("<H", b, pe + 24)[0] != 0x20B: return ["not a 64-bit Windows program"]
    count, opt = struct.unpack_from("<H", b, pe + 6)[0], pe + 24
    first = opt + struct.unpack_from("<H", b, pe + 20)[0]
    base, size = struct.unpack_from("<Q", b, opt + 24)[0], struct.unpack_from("<I", b, opt + 56)[0]
    sections = [struct.unpack_from("<IIII", b, first + 40 * i + 8) for i in range(count)]
    def at(rva): return next((raw + rva - va for _, va, length, raw in sections if va <= rva < va + length), None)
    rva, length = struct.unpack_from("<II", b, opt + 112 + 40)
    f = at(rva) if length else None
    if f is None: return ["no relocation table"]
    end, bad, good = f + length, [], 0
    while f < end:
        page, block = struct.unpack_from("<II", b, f)
        if block < 8: return ["damaged relocation table"]
        for i in range((block - 8) // 2):
            entry = struct.unpack_from("<H", b, f + 8 + 2 * i)[0]
            kind, place = entry >> 12, page + (entry & 4095)
            if kind == 0: continue
            where = at(place)
            if kind != 10: bad.append(f"type {kind} at {place:#x}")
            elif where is None or not base <= struct.unpack_from("<Q", b, where)[0] <= base + size: bad.append(f"not an address at {place:#x}")
            else: good += 1
        f += block
    return bad or ([] if good else ["empty relocation table"])

if __name__ == "__main__":
    bad = problems(open(sys.argv[1], "rb").read())
    if bad: sys.exit(f"{sys.argv[1]}: {len(bad)} bad relocations, first: {bad[0]}")
    print(f"{sys.argv[1]}: relocations are good")
