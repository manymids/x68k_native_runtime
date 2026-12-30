"""Convert two free fonts to the glyph layout of the X68000 CGROM (FONT-001 (b)).

    python -I tools/fonts/make_compat_font.py shinonome-0.9.11p1.tar.bz2 khdotfont-20150527.zip

It writes assets/fonts/compat16/ from Shinonome Gothic 16 (public domain) and
assets/fonts/compat24/ from KH Dot Hibiya 24 (SIL OFL 1.1), each with its
licence. Nothing is read from a CGROM. The archives are not kept in the
repository; their hashes are below. Only the standard library is used.

Half-width hiragana and the two small half-width sizes are in neither font, and
the second one lacks three signs. They are made here from shapes it has.
"""
import hashlib
import io
import os
import struct
import sys
import tarfile
import zipfile

SOURCES = {
    "shinonome": "95663c95c92ba5765f63ccbdf033eb93b707be01812a989c548db943479c838f",
    "khdot": "51b3798dd66a6a17905fbad58745cef5f2c2547dde1ee9c0a971536db724a04b",
}

# Rows 1 to 8 and 16 to 84 of JIS X 0208, 94 cells each.
ROWS = list(range(1, 9)) + list(range(16, 85))

# Shapes at $80, $81 and $82, which SRAM can put in place of the yen sign, the
# overline and the bar.
OTHER_SHAPES = {0x80: "\\", 0x81: "~", 0x82: "¦"}

# Unicode of JIS cells that fonts are known to disagree about.
ALTERNATIVES = {
    "〜": "～", "‖": "∥", "−": "－", "¢": "￠",
    "£": "￡", "¬": "￢", "—": "―", "―": "—",
    "\\": "＼", "＼": "\\", "¥": "￥", "‾": "￣",
}

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "..", "assets", "fonts")


class Glyph:
    """Lines of a cell as integers, with the left dot in the top bit."""

    def __init__(self, width, height, lines=None):
        self.width = width
        self.height = height
        self.lines = lines or [0] * height

    def put(self, x, y, dots):
        for row, line in enumerate(dots):
            for column, dot in enumerate(line):
                if dot and 0 <= x + column < self.width and 0 <= y + row < self.height:
                    self.lines[y + row] |= 1 << (self.width - 1 - x - column)
        return self

    def dot(self, x, y):
        return self.lines[y] >> (self.width - 1 - x) & 1

    def pack(self):
        size = (self.width + 7) // 8
        pad = size * 8 - self.width
        return b"".join((line << pad).to_bytes(size, "big") for line in self.lines)

    def halved(self, across, down):
        """Half the size one way or both. A dot is set when any it stands for is."""
        dx, dy = 2 if across else 1, 2 if down else 1
        small = Glyph(self.width // dx, self.height // dy)
        return small.put(0, 0, [[any(self.dot(x * dx + i, y * dy + j) for i in range(dx) for j in range(dy))
                                 for x in range(small.width)] for y in range(small.height)])


    def mirrored(self):
        return Glyph(self.width, self.height).put(
            0, 0, [[self.dot(self.width - 1 - x, y) for x in range(self.width)] for y in range(self.height)])

    def without_middle(self):
        middle = self.height // 2
        return Glyph(self.width, self.height,
                     [0 if middle - 2 <= y < middle else line for y, line in enumerate(self.lines)])


def filled(width, height):
    """The substitute for a glyph that does not exist (FONT-002)."""
    return Glyph(width, height, [(1 << width) - 1] * height)


def read_bdf(text, width, height, ascent):
    glyphs = {}
    lines = iter(text.splitlines())
    for line in lines:
        word = line.split()
        if not word:
            continue
        if word[0] == "ENCODING":
            code = int(word[1])
        elif word[0] == "BBX":
            w, h, x, y = map(int, word[1:5])
        elif word[0] == "BITMAP":
            dots = []
            for _ in range(h):
                digits = next(lines).strip()
                value = int(digits, 16)
                dots.append([value >> (len(digits) * 4 - 1 - bit) & 1 for bit in range(w)])
            glyphs[code] = Glyph(width, height).put(x, ascent - y - h, dots)
    return glyphs


class EmbeddedBitmaps:
    """The bitmap strike inside a TrueType file (EBLC, EBDT and a format 4 cmap)."""

    def __init__(self, data):
        self.data = data
        count = self.at("H", 4)[0]
        self.tables = {}
        for index in range(count):
            tag, _, offset, _ = self.at("4sIII", 12 + 16 * index)
            self.tables[tag.decode()] = offset
        self.glyph_of = self.read_cmap()
        self.places = self.read_index()

    def at(self, form, offset):
        return struct.unpack_from(">" + form, self.data, offset)

    def read_cmap(self):
        base = self.tables["cmap"]
        for index in range(self.at("H", base + 2)[0]):
            platform, encoding, offset = self.at("HHI", base + 4 + 8 * index)
            if (platform, encoding) == (3, 1):
                break
        table = base + offset
        assert self.at("H", table)[0] == 4
        segments = self.at("H", table + 6)[0] // 2
        column = lambda number, form: self.at(f"{segments}{form}", table + 14 + number * segments * 2 + (2 if number else 0))
        ends, starts, deltas, ranges = column(0, "H"), column(1, "H"), column(2, "h"), column(3, "H")
        ranges_at = table + 16 + 3 * segments * 2
        glyphs = {}
        for index in range(segments):
            for code in range(starts[index], min(ends[index], 0xFFFE) + 1):
                if ranges[index]:
                    where = ranges_at + index * 2 + ranges[index] + (code - starts[index]) * 2
                    glyph = self.at("H", where)[0]
                    glyph = (glyph + deltas[index]) & 0xFFFF if glyph else 0
                else:
                    glyph = (code + deltas[index]) & 0xFFFF
                if glyph:
                    glyphs[chr(code)] = glyph
        return glyphs

    def read_index(self):
        base = self.tables["EBLC"]
        assert self.at("I", base + 4)[0] == 1
        lists, _, count = self.at("III", base + 8)
        self.ascent = self.at("b", base + 24)[0]
        places = {}
        for index in range(count):
            first, last, more = self.at("HHI", base + lists + 8 * index)
            table = base + lists + more
            form, image, offset = self.at("HHI", table)
            start = self.tables["EBDT"] + offset
            for glyph in range(first, last + 1):
                if form == 1:
                    here, after = self.at("II", table + 8 + (glyph - first) * 4)
                    metrics = None
                    if here == after:
                        continue
                else:
                    assert form == 2
                    size = self.at("I", table + 8)[0]
                    here = size * (glyph - first)
                    metrics = self.at("BBbbB", table + 12)
                places[glyph] = (start + here, image, metrics)
        return places

    def glyph(self, char, width, height):
        for name in (char, ALTERNATIVES.get(char)):
            if name in self.glyph_of and self.glyph_of[name] in self.places:
                break
        else:
            return None
        at, image, metrics = self.places[self.glyph_of[name]]
        if image == 7:
            metrics = self.at("BBbbB", at)
            at += 8
        else:
            assert image == 5
        rows, columns, left, top, advance = metrics
        if advance != width:
            return None
        bit = lambda index: self.data[at + index // 8] >> (7 - index % 8) & 1
        dots = [[bit(row * columns + column) for column in range(columns)] for row in range(rows)]
        return Glyph(width, height).put(left, self.ascent - top, dots)


def jis_char(row, cell):
    try:
        return bytes([0xA0 + row, 0xA0 + cell]).decode("euc_jp")
    except UnicodeDecodeError:
        return None


def in_jis_1983(row, cell):
    """The last two kanji of JIS X 0208 came in 1990. The CGROM is older."""
    return jis_char(row, cell) is not None and (row, cell) not in ((84, 5), (84, 6))


def wide_table(find, size, missing):
    """Cells the standard leaves open are empty, as they are in the machine."""
    table = []
    for row in ROWS:
        for cell in range(1, 95):
            if not in_jis_1983(row, cell):
                table.append(Glyph(size, size))
                continue
            glyph = find(row, cell)
            if glyph is None:
                missing.append(f"{row}-{cell}")
                glyph = filled(size, size)
            table.append(glyph)
    return table


def narrow_table(find, find_wide, width, height, missing):
    table = []
    for code in range(256):
        if code in (0x00, 0x20, 0x7F, 0x90, 0xA0, 0xFE, 0xFF) or 0x83 <= code <= 0x85:
            # The machine has no shape here either.
            table.append(Glyph(width, height))
            continue
        kana = code ^ 0x20
        if 0x86 <= code <= 0x9F or 0xE0 <= code <= 0xFD:
            # Hiragana stand 32 codes away from their katakana.
            glyph = find_wide(hiragana(kana)).halved(True, False)
        elif code < 0x20:
            glyph = None
        else:
            glyph = find(code)
        if glyph is None:
            missing.append(f"${code:02X}")
            glyph = filled(width, height)
        table.append(glyph)
    return table


def hiragana(code):
    """Row and cell of the hiragana for a half-width katakana code."""
    full = bytes([code]).decode("cp932")
    table = dict(zip("ｦｧｨｩｪｫｬｭｮｯ"
                     "ｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿ"
                     "ﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉﾊﾋﾌﾍﾎ"
                     "ﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾙﾚﾛﾜﾝ",
                     "をぁぃぅぇぉゃゅょっ"
                     "あいうえおかきくけこさしすせそ"
                     "たちつてとなにぬねのはひふへほ"
                     "まみむめもやゆよらりるれろわん"))
    high, low = table[full].encode("euc_jp")
    return high - 0xA0, low - 0xA0


def shinonome(archive):
    """16 dots: kanji, then 8 x 8 and 8 x 16."""
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        read = lambda name: tar.extractfile("shinonome-0.9.11/" + name).read()
        wide = read_bdf(read("bdf/shnmk16.bdf").decode("latin-1"), 16, 16, 14)
        kana = read_bdf(read("bdf/shnm8x16r.bdf").decode("latin-1"), 8, 16, 14)
        latin = read_bdf(read("bdf/shnm8x16a.bdf").decode("latin-1"), 8, 16, 14)
        licence = read("LICENSE").decode("euc_jp")
    missing = []
    find_wide = lambda row, cell: wide.get((0x20 + row) << 8 | (0x20 + cell))

    def narrow(code):
        if code in OTHER_SHAPES:
            return latin.get(ord(OTHER_SHAPES[code]))
        return kana.get(code)

    kanji = wide_table(find_wide, 16, missing)
    ank = narrow_table(narrow, lambda place: find_wide(*place), 8, 16, missing)
    small = [glyph.halved(False, True) for glyph in ank]
    return kanji, small, ank, missing, licence


def hibiya(archive):
    """24 dots: 12 x 12 and 12 x 24, then kanji."""
    with zipfile.ZipFile(io.BytesIO(archive)) as package:
        font = EmbeddedBitmaps(package.read("KH-Dot-Hibiya-24.ttf"))
        licence = package.read("SIL_Open_Font_License_1.1.txt").decode("ascii")
    missing = []
    find_wide = lambda row, cell: font.glyph(jis_char(row, cell), 24, 24)

    def narrow(code):
        # The font has a yen sign for "\\" and no half-width "~" or broken bar.
        if code == 0x80:
            return font.glyph("/", 12, 24).mirrored()
        if code == 0x81:
            return find_wide(1, 33).halved(True, False)
        if code == 0x82:
            return font.glyph("|", 12, 24).without_middle()
        char = {0x5C: "¥", 0x7E: "‾"}.get(code) or bytes([code]).decode("cp932")
        return font.glyph(char, 12, 24)

    kanji = wide_table(find_wide, 24, missing)
    ank = narrow_table(narrow, lambda place: find_wide(*place), 12, 24, missing)
    small = [glyph.halved(False, True) for glyph in ank]
    return small, ank, kanji, missing, licence


def write(folder, name, data):
    os.makedirs(os.path.join(OUT, folder), exist_ok=True)
    with open(os.path.join(OUT, folder, name), "wb") as handle:
        handle.write(data)
    print(f"{folder}/{name} {len(data)} {hashlib.sha256(data).hexdigest()}")


def main():
    archives = []
    for path, wanted in zip(sys.argv[1:3], SOURCES.values(), strict=True):
        with open(path, "rb") as handle:
            archives.append(handle.read())
        if hashlib.sha256(archives[-1]).hexdigest() != wanted:
            raise SystemExit(f"{path} is not the archive this script was written for")
    packed = lambda glyphs: b"".join(glyph.pack() for glyph in glyphs)

    kanji, small, ank, missing, licence = shinonome(archives[0])
    # Offsets $00000, $3A000 and $3A800 of the window.
    write("compat16", "glyphs.bin", packed(kanji).ljust(0x3A000, b"\0") + packed(small) + packed(ank))
    write("compat16", "LICENSE.txt", licence.encode("utf-8"))
    print("16 dots without a shape:", *missing)

    small, ank, kanji, missing, licence = hibiya(archives[1])
    # Offsets $3B800, $3D000 and $40000 of the window.
    write("compat24", "glyphs.bin", packed(small) + packed(ank) + packed(kanji))
    notice = ("Copyright (c) Keitarou Hiraki, Font Silo. 1990-2015\n\n"
              "glyphs.bin is a modified version: the 24-dot bitmaps of KH Dot Hibiya 24 in\n"
              "another order, with half-width hiragana and 12 x 12 shapes made from them by\n"
              "tools/fonts/make_compat_font.py.\n\n")
    write("compat24", "OFL.txt", (notice + licence.replace("\r\n", "\n")).encode("utf-8"))
    print("24 dots without a shape:", *missing)


if __name__ == "__main__":
    main()
