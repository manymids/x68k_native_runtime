"""Programs, files and disk images that are wrong on purpose. The same seed makes the same."""
import glob
import os
import struct

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
SUPER = b"\x42\xa7\xff\x20\x58\x8f"
EXIT = b"\xff\x00"
NAMES = [b"A:\\IN.TXT", b"B:\\OUT.TXT", b"..\\..\\SECRET\\S.TXT", b"A:\\..\\..\\*.*", b"B:\\" + b"X" * 300, b"*.*", b"CON", b"NUL",
         b"Z:\\A", b"\x83\\\x83", b"B:..", b"C:\\WINDOWS", b"", b"B:\\A\\B\\C\\D", b"A:/IN.TXT", b"B:\\????????.???", b"\xff\xfe\x80",
         b"B:\\.XNR-1", b"B:\\ONE.TXT", b"B:\\SUB\\TWO.TXT", b"B:\\SUB\\*.*", b"B:\\SUB"]
EDGES = [0, 0xFFFFFFFF, 0x7FFFFFFF, 0x80000000, 0xFFFFFFFE, 0x1FFFFF, 0x200000, 0xBFFFFF, 0xC00000, 0xE00000, 0xE80000, 0xED0000, 0xF00000, 0xFFFFFF]
# These end the program, so nothing after them would run.
ENDS = (0x00, 0x31, 0x4C)
# Bytes of D0 to D7 and A0 to A2.
SEEN = 44
SECTOR = 1024
DISK = 1232 * SECTOR


def program(code, data=b"", room=4096):
    """An .X file."""
    return b"HU" + bytes(2) + struct.pack(">IIIIIII", 0, 0, len(code), len(data), room, 0, 0) + bytes(32) + code + data


def seeds():
    """The guests of the tests, to be damaged."""
    found = []
    for path in sorted(glob.glob(os.path.join(ROOT, "tests", "guest", "*", "*.x"))):
        with open(path, "rb") as handle:
            data = handle.read()
        if 64 < len(data) < 200_000:
            found.append(data)
    return found


def one_call(kind, number):
    """One call with nothing but zeros, then the end. A0 to A4 are a place of zeros."""
    code = b"".join(bytes([0x70 | d * 2, 0]) for d in range(8))
    code += b"\x41\xfa\x00\x60" + b"\x22\x48\x24\x48\x26\x48\x28\x48" + b"\x42\xa7" * 12
    if kind == "iocs":
        code += b"\x20\x3c" + struct.pack(">I", number) + b"\x4e\x4f"
    else:
        code += bytes([0xFF if kind == "dos" else 0xFE, number])
    return program(code + EXIT + bytes(256))


def calls(rng, offered):
    """Calls that XNR offers, now and then others, with anything as arguments."""
    parts = [SUPER] if rng.random() < 0.6 else []
    data = b"".join(rng.choice(NAMES) + b"\0" * rng.randint(1, 2) for _ in range(12))
    data += bytes(len(data) % 2)
    names = len(data)
    data += rng.randbytes(256)

    def number(kind):
        others = [n for n in offered[kind] if kind != "dos" or n not in ENDS]
        return rng.choice(others) if rng.random() < 0.95 else rng.randrange(256)

    def value():
        kind = rng.random()
        if kind < 0.3:
            return rng.randrange(0x100)
        if kind < 0.5:
            return rng.choice(EDGES)
        return rng.randrange(0x10000) if kind < 0.8 else rng.getrandbits(32)

    # What the calls answer: the registers after each, and all of the data.
    answers = len(data)
    data += bytes(SEEN * 14)
    count = 0

    def seen():
        nonlocal count
        count += 1
        return [(b"\x4b\xfa", answers + SEEN * (count - 1)), b"\x48\xd5\x07\xff"]

    def place():
        return rng.randrange(names if rng.random() < 0.8 else answers)

    for _ in range(rng.randint(1, 14)):
        kind = rng.random()
        if kind < 0.6:
            for _ in range(rng.randint(0, 7)):
                what = rng.random()
                if what < 0.4:
                    parts.append((b"\x48\x7a", place()))
                elif what < 0.75:
                    parts.append(b"\x3f\x3c" + struct.pack(">H", value() & 0xFFFF))
                else:
                    parts.append(b"\x2f\x3c" + struct.pack(">I", value()))
            parts.append(bytes([0xFF, number("dos")]))
            parts += seen()
        elif kind < 0.85:
            for d in range(1, 6):
                parts.append(bytes([0x20 | d * 2, 0x3C]) + struct.pack(">I", value()))
            for a in (1, 2):
                if rng.random() < 0.7:
                    parts.append((bytes([0x41 | a * 2, 0xFA]), place()))
                else:
                    parts.append(bytes([0x20 | a * 2, 0x7C]) + struct.pack(">I", value()))
            parts.append(b"\x20\x3c" + struct.pack(">I", number("iocs")) + b"\x4e\x4f")
            parts += seen()
        elif kind < 0.95:
            for d in range(4):
                parts.append(bytes([0x20 | d * 2, 0x3C]) + struct.pack(">I", value()))
            parts.append((b"\x41\xfa", place()))
            parts.append(bytes([0xFE, number("fe")]))
            parts += seen()
        else:
            # Into the vectors, the OS's own work or anywhere.
            to = rng.choice([rng.randrange(0x400) * 4, 0x1C00 + rng.randrange(0x200) * 2, value() & ~1])
            parts.append(b"\x23\xfc" + struct.pack(">II", value(), to))
    parts += show(len(data))
    return joined(parts, data)


def show(size):
    """`_WRITE` to standard output, from the start of the data."""
    return [b"\x2f\x3c" + struct.pack(">I", size), (b"\x48\x7a", 0), b"\x3f\x3c\0\1", b"\xff\x40"]


def joined(parts, data):
    """A program of parts. One of two is an instruction and the place in the data that it names."""
    parts = [*parts, EXIT]
    size = sum(len(part) if isinstance(part, bytes) else 4 for part in parts)
    code = b""
    for part in parts:
        code += part if isinstance(part, bytes) else part[0] + struct.pack(">h", size - len(code) - 2 + part[1])
    return program(code, data)


def files(rng):
    """Calls for files that fit together, most of them on B, so that they come far."""
    names = [b"B:\\ONE.TXT", b"B:\\SUB\\TWO.TXT", b"B:\\NEW.TXT", b"B:\\SUB\\NEW", b"B:\\SUB", b"B:\\DIR", b"B:\\DIR\\IN", b"A:\\IN.TXT", b"B:\\*.*", b"B:\\SUB\\..\\X"]
    data = b"".join(name.ljust(20, b"\0") for name in names) + bytes(256 + 4 * 12)
    room = 20 * len(names)
    word, long = b"\x3f\x3c", b"\x2f\x3c"
    parts = []

    def call(number, *arguments):
        for argument in reversed(arguments):
            parts.append((b"\x48\x7a", argument[0]) if isinstance(argument, tuple) else argument)
        parts.append(bytes([0xFF, number]))

    def small(limit):
        return word + struct.pack(">H", rng.randrange(limit))

    def size():
        return long + struct.pack(">I", rng.choice([0, 1, 100, 1023, 1024, 5000, 60000, 0xFFFFFFFF]))

    for turn in range(rng.randint(2, 12)):
        name, other = (20 * rng.randrange(len(names)),), (20 * rng.randrange(len(names)),)
        handle, kind = small(3)[:3] + bytes([rng.randint(5, 7)]), word + struct.pack(">H", rng.choice([0x20, 0x20, 0x01, 0x10, 0x3F]))
        rng.choice([
            lambda: call(0x3C, name, kind), lambda: call(0x5B, name, kind), lambda: call(0x3D, name, small(3)),
            lambda: call(0x40, handle, (0,), size()), lambda: call(0x40, handle, (0,), size()), lambda: call(0x3F, handle, (room,), long + b"\0\0\0\x80"),
            lambda: call(0x42, handle, size(), small(3)), lambda: call(0x3E, handle), lambda: call(0x41, name), lambda: call(0x43, name, kind),
            lambda: call(0x39, name), lambda: call(0x3A, name), lambda: call(0x3B, name), lambda: call(0x56, name, other),
            lambda: (call(0x4E, (room,), name, word + b"\0\x3f"), call(0x4F, (room,)), call(0x4F, (room,))),
            lambda: call(0x57, handle, size()),
        ])()
        # Its answer goes behind the room for what is read.
        parts.append((b"\x4b\xfa", room + 256 + 4 * turn))
        parts.append(b"\x2a\x80")
    return joined(parts + show(len(data)), data)


def times(rng):
    """Everything that tells a time: the clocks, and the dates of what is there,
    of what is made and written, and of standard input."""
    names = [b"B:\\DIR", b"B:\\DIR\\NEW.TXT", b"B:\\DIR\\*.*", b"B:\\*.*", b"A:\\*.*", b"B:\\NAME.TXT", b"B:\\????.TMP", b"B:\\NEXT.TXT"]
    folder, new, inside, top, given, name, temporary, following = ((20 * n,) for n in range(len(names)))
    data = b"".join(name.ljust(20, b"\0") for name in names)
    parts = []

    def word(value):
        return b"\x3f\x3c" + struct.pack(">H", value)

    def long(value):
        return b"\x2f\x3c" + struct.pack(">I", value)

    def place(size):
        nonlocal data
        data += bytes(size)
        return len(data) - size

    def seen():
        parts.extend([(b"\x4b\xfa", place(SEEN)), b"\x48\xd5\x07\xff"])

    def call(number, *arguments):
        for argument in reversed(arguments):
            parts.append((b"\x48\x7a", argument[0]) if isinstance(argument, tuple) else argument)
        parts.append(bytes([0xFF, number]))
        seen()

    def search(what):
        # 54 bytes, which keep an even place for what follows.
        found = (place(54),)
        call(0x4E, found, what, word(0x3F))
        for _ in range(3):
            following = (place(54),)
            parts.extend([(b"\x41\xfa", found[0]), (b"\x43\xfa", following[0]), b"\x70\x0c", b"\x32\xd8", b"\x51\xc8\xff\xfc"])
            call(0x4F, following)
            found = following

    def clocks():
        for number in rng.sample([0x27, 0x2A, 0x2C] * 4, 12):
            call(number)
        for number in rng.sample([0x54, 0x56, 0x7F] * 2, 6):
            parts.append(b"\x20\x3c" + struct.pack(">I", number) + b"\x4e\x4f")
            seen()

    def dates(handle):
        call(0x57, word(handle), long(0))

    clocks()
    for handle in range(5):
        dates(handle)
    call(0x39, folder)
    call(0x3C, new, word(0x20))
    dates(5)
    call(0x40, word(5), folder, long(rng.randint(1, 100)))
    dates(5)
    if rng.random() < 0.5:
        search(inside)
    call(0x3E, word(5))
    call(0x5A, temporary, word(0x20))
    dates(5)
    call(0x3E, word(5))
    # Written again, and cut.
    call(0x3D, new, word(2))
    dates(5)
    call(0x40, word(5), folder, long(rng.choice([0, 7])))
    dates(5)
    call(0x3E, word(5))
    call(0x5B, following, word(0x20))
    call(0x3E, word(5))
    call(0x56, new, name)
    for what in rng.sample([inside, top, given], 3):
        search(what)
    clocks()
    return joined(parts + show(len(data)), data)


def damaged(rng, whole, head=64):
    """A few bytes changed, most of them in the head, or the end cut off."""
    data = bytearray(whole)
    for _ in range(rng.randint(1, 8)):
        kind = rng.random()
        if kind < 0.5:
            data[rng.randrange(head)] = rng.choice([0, 255, 1, 0x7F, 0x80, rng.randrange(256)])
        elif kind < 0.8:
            data[rng.randrange(len(data))] = rng.randrange(256)
        elif kind < 0.9:
            at = rng.randrange(4, head - 4, 4)
            data[at:at + 4] = struct.pack(">I", rng.choice([0xFFFFFFFF, 0x7FFFFFFF, len(data), rng.getrandbits(32)]))
        else:
            del data[rng.randrange(1, len(data)):]
        if len(data) < head:
            break
    return bytes(data)


def any_program(rng, offered, whole):
    """What it is, its suffix and its bytes."""
    kind = rng.choice(["calls"] * 6 + ["files"] * 3 + ["damaged", "noise"])
    if kind == "files":
        return kind, "X", files(rng)
    if kind == "calls":
        return kind, "X", calls(rng, offered)
    if kind == "damaged":
        return kind, "X", damaged(rng, rng.choice(whole))
    return kind, rng.choice("XR"), rng.randbytes(rng.randrange(400))


def disk():
    """A disk of 1,232 KB with ONE.TXT, and TWO.TXT in the folder SUB."""
    data = bytearray(DISK)
    table = bytearray(2 * SECTOR)

    def link(cluster, to):
        at = cluster * 3 // 2
        pair = table[at] | table[at + 1] << 8
        pair = pair & 0x000F | to << 4 if cluster % 2 else pair & 0xF000 | to
        table[at:at + 2] = struct.pack("<H", pair)

    def entry(name, kind, first, size):
        return name + bytes([kind]) + bytes(10) + struct.pack("<HHHI", 0, 0x2A21, first, size)

    def put(cluster, body):
        at = (11 + cluster - 2) * SECTOR
        data[at:at + len(body)] = body

    table[:3] = b"\xfe\xff\xff"
    for cluster, to in ((2, 3), (3, 4), (4, 0xFFF), (5, 0xFFF), (6, 0xFFF)):
        link(cluster, to)
    data[SECTOR:3 * SECTOR] = data[3 * SECTOR:5 * SECTOR] = table
    root = entry(b"ONE     TXT", 0x20, 2, 2500) + entry(b"SUB        ", 0x10, 5, 0)
    data[5 * SECTOR:5 * SECTOR + len(root)] = root
    for cluster in (2, 3, 4):
        put(cluster, b"1" * SECTOR)
    put(5, entry(b".          ", 0x10, 5, 0) + entry(b"..         ", 0x10, 0, 0) + entry(b"TWO     TXT", 0x20, 6, 3))
    put(6, b"two")
    return bytes(data)


def damaged_disk(rng, whole):
    """The size stays: a file of another size is not taken for a disk at all."""
    data = bytearray(whole)
    for _ in range(rng.randint(1, 10)):
        kind = rng.random()
        if kind < 0.5:
            # The links of the first clusters, in one table or in both.
            at, link = rng.randrange(12), rng.randbytes(2) if rng.random() < 0.5 else rng.choice([b"\2\0", b"\5\x50", b"\xff\xff", b"\0\0", b"\xf7\x7f"])
            for table in (1, 3) if rng.random() < 0.7 else (1,):
                data[table * SECTOR + at:table * SECTOR + at + 2] = link
        elif kind < 0.9:
            # An entry of the root or of the folder.
            start = rng.choice([5, 14]) * SECTOR
            data[start + rng.randrange(96)] = rng.choice([0, 255, 0x10, 0x20, 0x08, 0xE5, 0x2E, 0x5C, 2, 5, rng.randrange(256)])
        elif kind < 0.95:
            at = rng.choice([0, 1, 3, 5, 14]) * SECTOR
            data[at:at + SECTOR] = rng.randbytes(SECTOR)
        else:
            data[rng.randrange(len(data))] = rng.randrange(256)
    return bytes(data)
