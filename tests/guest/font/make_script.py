"""Write ref.bin: a script of text operations for ref.c and for the reference
drawing in crates/xnr-kernel/src/reference.rs. Words are big-endian.

    1 colour                              _B_COLOR
    2 column row                          _B_LOCATE
    3 count code...                       _B_PUTC
    4 bytes text (padded to a word)       _B_PRINT
    5 part                                _B_CLR_ST
    6 part                                _B_ERA_ST
    7                                     _B_DOWN_S
    8 x y magnification colour type|turn bytes text    _SYMBOL
    9 code size x y planes                _FNTGET and _TEXTPUT
   10 code size column y plane            _FNTADR, then the guest writes the dots
    0                                     end
"""
import random
import struct

# The oracle shows the IPL ROM at $FA0000 to $FAFFFF, as an X68030 does, also
# when it is a 68000 machine. The large shapes that the CGROM has there come out
# as program code, so the script does not use them.
def readable_on_the_oracle(row, cell):
    at = 0xF40000 + ((row - 8 if row > 8 else row - 1) * 94 + cell - 1) * 72
    return at + 72 <= 0xFA0000 or at >= 0xFB0000


KANJI = [(row, cell) for row in list(range(1, 9)) + list(range(16, 85)) for cell in range(1, 95)
         if (row, cell) not in ((84, 5), (84, 6))]


def defined(row, cell):
    try:
        bytes([0xA0 + row, 0xA0 + cell]).decode("euc_jp")
        return True
    except UnicodeDecodeError:
        return False


KANJI = [place for place in KANJI if defined(*place)]
LARGE = [place for place in KANJI if readable_on_the_oracle(*place)]
rng = random.Random(19870328)
words = []


def shift_jis(row, cell):
    high = (row - 1) // 2 + (0x81 if row < 63 else 0xC1)
    if row % 2:
        low = cell + (0x3F if cell < 64 else 0x40)
    else:
        low = cell + 0x9E
    return high << 8 | low


def wide(places=KANJI):
    return shift_jis(*rng.choice(places))


def narrow():
    return rng.choice([rng.randrange(0x21, 0x7F), rng.randrange(0xA1, 0xE0)])


def text(columns, places=KANJI):
    """Bytes of mixed text that fill at most this many columns."""
    out = b""
    while columns >= 2:
        if rng.random() < 0.5:
            out += struct.pack(">H", wide(places))
            columns -= 2
        else:
            out += bytes([narrow()])
            columns -= 1
    return out


def put_text(data):
    words.append(len(data))
    data += b"\0" * (2 - len(data) % 2)
    words.extend(struct.unpack(f">{len(data) // 2}H", data))


def any_code(places=KANJI):
    kind = rng.randrange(8)
    if kind < 3:
        return narrow()
    if kind < 5:
        return wide(places)
    if kind == 5:
        row, cell = rng.choice(places)
        return (0x20 + row) << 8 | (0x20 + cell)
    if kind == 6:
        return 0x8000 | rng.choice([rng.randrange(0xA6, 0xC0), rng.randrange(0xC0, 0xDE), 0x41])
    return rng.choice([0xF000, 0xF100, 0xF200, 0xF300]) | narrow()


words += [5, 2]
for step in range(700):
    kind = rng.randrange(20)
    if kind < 3:
        words += [1, rng.randrange(16)]
    elif kind < 9:
        column = rng.randrange(80)
        words += [2, column, rng.randrange(31)]
        codes = [any_code() for _ in range(rng.randrange(1, 8))]
        words += [3, len(codes), *codes]
    elif kind < 13:
        column = rng.randrange(70)
        words += [2, column, rng.randrange(31), 4]
        put_text(text(rng.randrange(2, 24)))
    elif kind == 13:
        if rng.random() < 0.1:
            words += [5, rng.randrange(3)]
        else:
            words += [6, rng.randrange(3)]
    elif kind == 14:
        words += [2, rng.randrange(90), rng.choice([30, rng.randrange(31)]), 7]
    elif kind < 17:
        size = rng.randrange(3)
        # The smallest single-byte shapes are in the IPL ROM.
        letters = text(8, LARGE) if size else b"".join(struct.pack(">H", wide(LARGE)) for _ in range(3))
        words += [8, rng.randrange(-40, 780) & 0xFFFF, rng.randrange(-40, 530) & 0xFFFF,
                  rng.randrange(0, 4) << 8 | rng.randrange(0, 4), rng.randrange(16), size << 8 | rng.randrange(4)]
        put_text(letters)
    elif kind < 19:
        size = rng.choice([6, 8, 12])
        code = wide(LARGE) if size == 6 else any_code(LARGE)
        words += [9, code, size, rng.randrange(740), rng.randrange(480), rng.choice([1, 2, 3, 4, 8])]
    else:
        size = rng.choice([6, 8, 12])
        code = wide(LARGE) if size == 6 else any_code(LARGE)
        words += [10, code, size, rng.randrange(90), rng.randrange(480), rng.randrange(4)]
words.append(0)
with open("ref.bin", "wb") as handle:
    handle.write(struct.pack(f">{len(words)}H", *words))
print(len(words), "words")
