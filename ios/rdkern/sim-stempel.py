#!/usr/bin/env python3
"""Stamps arm64 object files built "for iOS" as built "for the iOS simulator".

A device and an Apple-Silicon simulator run the same arm64 code; an object file only
says in one load command which of the two it is meant for, and the linker refuses to
mix them. libvpx's build has no simulator target for arm64, so its device objects are
restamped here: the command LC_VERSION_MIN_IPHONEOS (16 bytes) becomes
LC_BUILD_VERSION (24 bytes, platform "iOS simulator"). The eight bytes more move
everything behind the load commands, so every file offset in them is raised by eight.
(`vtool -set-build-version` can't do this: an object file has no room to spare.)

    sim-stempel.py <minos, e.g. 17.0> <datei.o> ...        (rewrites the files in place)
"""
import struct
import sys

MH_MAGIC_64 = 0xFEEDFACF
LC_SEGMENT_64 = 0x19
LC_SYMTAB = 0x2
LC_DYSYMTAB = 0xB
LC_VERSION_MIN_IPHONEOS = 0x25
LC_DATA_IN_CODE = 0x29
LC_LINKER_OPTIMIZATION_HINT = 0x2E
LC_BUILD_VERSION = 0x32
PLATFORM_IOSSIMULATOR = 7


def version(text):
    parts = [int(p) for p in (text.split(".") + ["0", "0"])[:3]]
    return (parts[0] << 16) | (parts[1] << 8) | parts[2]


def restamp(data, minos):
    magic, cputype, cpusub, filetype, ncmds, sizeofcmds, flags, reserved = struct.unpack_from("<8I", data, 0)
    if magic != MH_MAGIC_64:
        raise ValueError("keine 64-Bit-Mach-O-Datei")
    commands = []
    pos = 32
    for _ in range(ncmds):
        cmd, size = struct.unpack_from("<2I", data, pos)
        commands.append((cmd, bytearray(data[pos:pos + size])))
        pos += size
    if pos != 32 + sizeofcmds:
        raise ValueError("Ladebefehle passen nicht zur Kopfangabe")

    # First pass: how much longer do the load commands get?
    delta = 0
    for cmd, body in commands:
        if cmd == LC_VERSION_MIN_IPHONEOS:
            delta += 24 - len(body)
    stamped = False
    out = []
    for cmd, body in commands:
        def bump(at, body=body):
            (value,) = struct.unpack_from("<I", body, at)
            if value:
                struct.pack_into("<I", body, at, value + delta)

        if cmd == LC_VERSION_MIN_IPHONEOS:
            _, _, _, sdk = struct.unpack_from("<4I", body, 0)
            body = bytearray(struct.pack("<6I", LC_BUILD_VERSION, 24, PLATFORM_IOSSIMULATOR, minos, max(sdk, minos), 0))
            stamped = True
        elif cmd == LC_BUILD_VERSION:
            struct.pack_into("<I", body, 8, PLATFORM_IOSSIMULATOR)
            stamped = True
        elif cmd == LC_SEGMENT_64:
            (fileoff,) = struct.unpack_from("<Q", body, 40)
            if fileoff:
                struct.pack_into("<Q", body, 40, fileoff + delta)
            (nsects,) = struct.unpack_from("<I", body, 64)
            for i in range(nsects):
                base = 72 + i * 80
                bump(base + 48)  # offset of the section's bytes (0 for zero-fill)
                bump(base + 56)  # reloff
        elif cmd == LC_SYMTAB:
            bump(8)   # symoff
            bump(16)  # stroff
        elif cmd == LC_DYSYMTAB:
            for at in (32, 40, 48, 56, 64, 72):  # tocoff, modtaboff, extrefsymoff, indirectsymoff, extreloff, locreloff
                bump(at)
        elif cmd in (LC_DATA_IN_CODE, LC_LINKER_OPTIMIZATION_HINT):
            bump(8)   # dataoff
        out.append(bytes(body))
    if not stamped:
        raise ValueError("kein Plattform-Stempel gefunden")
    cmds = b"".join(out)
    header = struct.pack("<8I", magic, cputype, cpusub, filetype, ncmds, len(cmds), flags, reserved)
    return header + cmds + bytes(data[32 + sizeofcmds:])


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    minos = version(sys.argv[1])
    for path in sys.argv[2:]:
        with open(path, "rb") as f:
            data = f.read()
        try:
            new = restamp(data, minos)
        except (ValueError, struct.error) as e:
            sys.exit(f"{path}: {e}")
        with open(path, "wb") as f:
            f.write(new)


if __name__ == "__main__":
    main()
