"""Compare the sound of XNR and of the oracle for the same writes to the chips.

    cargo build --release -p xnr-sound --example tones
    python tools/oracle/sound.py TONES.EXE [--cases N] [--seed N] [--keep DIR] [--xeij]

The guest of the oracle plays a voice of the YM2151 or sends samples to the
MSM6258, made from random numbers, and the oracle records it. XNR gets the same.
The two do not make the same samples: the FM of the oracle is fmgen, that of XNR
is ymfm. So this compares how loud it is in each 20 ms and which tones are in
it, after the begin of the two is put at one time. A line for each case has the level of XNR to that of the oracle in dB, how
far the levels are apart when that is taken away, how alike the tones are (1 is
the same). For the MSM6258 also how far the middles of the wave are apart, in
parts of its level; behind the YM2151 the oracle still has the last sample of the
MSM6258, so there they tell nothing. The summary has the same numbers for all.

With --xeij the same is played on XEiJ, whose chips are other programs again.

    python tools/oracle/sound.py --games ORACLE.WAV XNR.WAV

compares a game: how alike the loudness is, the level of XNR to that of the oracle,
and how alike the tones are. The first is from scenario.py --sound, the other from
the sound that `xnr play --sound` gives. The two do not load in the same time, so each three
seconds of the oracle are looked for in the sound of XNR.
"""
import argparse
import array
import cmath
import math
import os
import random
import shutil
import subprocess
import sys
import tempfile
import wave

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from regbase import tool  # noqa: E402
from screen import Oracle  # noqa: E402
from xeij import Machine  # noqa: E402

RATE, OWN = 44100, 62500
FRAME = 180310  # cycles, 55.46 in a second
PART = RATE // 50
SIZE = 4096
CARRIERS = {0: [3], 1: [3], 2: [3], 3: [3], 4: [1, 3], 5: [1, 2, 3], 6: [1, 2, 3], 7: [0, 1, 2, 3]}
# The operators have the places M1, M2, C1, C2 in the registers.
PLACE = [0, 2, 1, 3]


def voice(rnd):
    """What to write for one tone, and what kind it is."""
    channel, algorithm = rnd.randrange(8), rnd.randrange(8)
    kind = rnd.choice(["plain", "plain", "plain", "lfo", "noise"])
    channel = 7 if kind == "noise" else channel
    sides = rnd.choice([0xC0, 0xC0, 0x40, 0x80])
    writes = [(0x01, 0), (0x0F, 0), (0x18, 0), (0x19, 0), (0x19, 0x80), (0x1B, 0)]
    if kind == "noise":
        writes.append((0x0F, 0x80 | rnd.randrange(32)))
    if kind == "lfo":
        writes += [(0x18, rnd.randrange(0xB0, 0xE0)), (0x19, rnd.randrange(128)), (0x19, 0x80 | rnd.randrange(128)),
                   (0x1B, rnd.randrange(3)), (0x01, 2), (0x01, 0)]
    writes.append((0x20 + channel, sides | rnd.randrange(8) << 3 | algorithm))
    writes.append((0x28 + channel, rnd.randrange(2, 6) << 4 | rnd.choice([0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14])))
    writes.append((0x30 + channel, rnd.randrange(64) << 2))
    writes.append((0x38 + channel, rnd.randrange(8) << 4 | rnd.randrange(4) if kind == "lfo" else 0))
    for operator in range(4):
        at = channel + PLACE[operator] * 8
        loud = operator in CARRIERS[algorithm]
        writes += [(0x40 + at, rnd.randrange(8) << 4 | rnd.choice([0, 1, 1, 2, 3, 4, 7])),
                   (0x60 + at, rnd.randrange(24) if loud else rnd.randrange(16, 64)),
                   (0x80 + at, rnd.randrange(4) << 6 | rnd.randrange(12, 32)),
                   (0xA0 + at, rnd.choice([0, 0x80]) | rnd.randrange(16)),
                   (0xC0 + at, rnd.choice([0, 0, 0, 1, 2, 3]) << 6 | rnd.randrange(10)),
                   (0xE0 + at, rnd.randrange(16) << 4 | rnd.randrange(4, 12))]
    return kind, channel, writes


def table(writes):
    """A guest program that writes registers of the YM2151 and stands still."""
    data = bytes(byte for write in writes for byte in write)
    code = "207c00010000" + "323c%04x" % (len(writes) - 1) + "13d800e90001" + "4e714e71" + "13d800e90003" + "700c51c8fffe" + "51c9ffe8" + "60fe"
    return data, code


class Player(Oracle):
    def jump(self, **registers):
        tool(self.mcp, "arcl_write_registers", registers)

    def guest(self, data, code):
        self.write(0x10000, data)
        tool(self.mcp, "arcl_write_mem", {"address": 0x4100, "data": code})
        self.jump(pc=0x4100)

    def frames(self, count):
        tool(self.mcp, "arcl_run", {"frames": count})

    def record(self, action, path=None):
        tool(self.mcp, "arcl_audio_record", {"action": action, **({"path": path} if path else {})})

    def silence(self):
        quiet = [(0x08, channel) for channel in range(8)] + [(0xE0 + at, 0xFF) for at in range(32)] + [(0x60 + at, 0x7F) for at in range(32)]
        self.guest(*table(quiet))
        self.frames(6)

    def tone(self, channel, writes, held, free, path):
        self.silence()
        self.record("start")
        self.guest(*table(writes + [(0x08, 0x78 | channel)]))
        self.frames(held)
        self.guest(*table([(0x08, channel)]))
        self.frames(free)
        self.record("stop", path)

    def samples(self, data, port, slow, frames, path):
        self.silence()
        self.write(0x10000, data)
        code = "13fc000100e92001" + "13fc001b00e90001" + "4e714e714e71" + "13fc%04x00e90003" % (0x80 if slow else 0)
        code += "13fc%04x00e9a005" % port + "13fc00ff00e840c0" + "13fc008000e840c4" + "13fc003200e840c5" + "13fc000400e840c6"
        code += "33fc%04x00e840ca" % len(data) + "23fc0001000000e840cc" + "23fc00e9200300e840d4" + "13fc000500e840e9" + "13fc000500e840f1"
        code += "13fc000200e92001" + "13fc008000e840c7" + "60fe"
        self.record("start")
        tool(self.mcp, "arcl_write_mem", {"address": 0x4100, "data": code})
        self.jump(pc=0x4100)
        self.frames(frames)
        self.record("stop", path)


class XeijPlayer(Player):
    """XEiJ, which records only while it runs a number of frames."""

    def __init__(self):
        self.work = tempfile.mkdtemp(prefix="xnrx_")
        self.sound = None
        self.machine = Machine("xeij", self.work, None)
        self.mcp = self.machine.mcp
        self.frames(300)
        self.write(0x4000, b"\x60\xfe")
        self.jump(sr=0x2700, pc=0x4000)

    def jump(self, **registers):
        tool(self.mcp, "arcl_write_registers", {"registers": registers})

    def frames(self, count):
        if self.sound is None:
            return super().frames(count)
        path = os.path.join(self.work, "part.wav")
        tool(self.mcp, "arcl_record_audio", {"frames": count, "path": path})
        with wave.open(path, "rb") as part:
            self.sound.frombytes(part.readframes(part.getnframes()))

    def record(self, action, path=None):
        if action == "start":
            self.sound = array.array("h")
            return
        with open(path, "wb") as out:
            self.sound.tofile(out)
        self.sound = None

    def silence(self):
        # Unlike px68k it goes on with the last sample when there is no more.
        self.guest(b"", "13fc000100e92001" + "60fe")
        self.frames(2)
        super().silence()


def in_pieces(theirs, ours):
    """The same as compare() for XEiJ, whose record has holes.

    It gives a piece of 40 ms at a time, which has 2,500 samples of the 62,500 in
    a second, but keeps only the first 1,920 and calls them 48,000 in a second.
    So each piece is compared alone with the same place of ours.
    """
    with open(theirs, "rb") as handle:
        data = array.array("h", handle.read())
    theirs = [data[side::2] for side in (0, 1)]
    with open(ours, "rb") as handle:
        data = array.array("h", handle.read())
    ours = [data[side::2] for side in (0, 1)]
    whole, kept, size = 2500, 1920, 1024
    count = min(len(theirs[0]) // kept, len(ours[0]) // whole) - 1

    def there(side, piece):
        return level(even(theirs[side][piece * kept:][:kept]))

    def here(side, piece, late):
        return level(even(ours[side][piece * whole - late:][:kept]))

    sides = [[sum(there(side, piece) for piece in range(2, count)) for side in (0, 1)],
             [sum(here(side, piece, 0) for piece in range(2, count)) for side in (0, 1)]]
    if max(sides[0]) < 30 * count and max(sides[1]) < 30 * count:
        return None
    if max(sides[0]) < 30 * count:
        return "nothing on XEiJ"
    # What stays of the last sample is up to 25 loud.
    silent = [value < max(max(pair) / 20, 25 * count) for pair in sides for value in pair]
    if silent[:2] != silent[2:]:
        return "the sides differ"
    side = 1 if silent[0] else 0
    left = [there(side, piece) for piece in range(2, count)]
    best = None
    for late in range(0, whole + 1, 125):
        right = [here(side, piece, late) for piece in range(2, count)]
        ratios = [20 * math.log10(max(b, 1) / a) for a, b in zip(left, right) if a > max(left) / 30]
        middle = sorted(ratios)[len(ratios) // 2]
        apart = sum(abs(value - middle) for value in ratios) / len(ratios)
        best = min(best or (apart, late, middle), (apart, late, middle))
    apart, late, middle = best

    def window(line, at):
        part = [value * (0.5 - 0.5 * math.cos(2 * math.pi * place / size)) for place, value in enumerate(even(line[at:at + size]))]
        return [abs(value) for value in fft(part)[:14000 * size // OWN]]

    piece = 2 + max(range(len(left)), key=lambda place: left[place])
    same = alike(window(theirs[side], piece * kept + 400), window(ours[side], piece * whole - late + 400))
    return middle, apart, same, 0


def heard(path):
    with wave.open(path, "rb") as sound:
        assert (sound.getframerate(), sound.getnchannels(), sound.getsampwidth()) == (RATE, 2, 2)
        data = array.array("h", sound.readframes(sound.getnframes()))
    return [list(data[side::2]) for side in (0, 1)]


def own(path):
    """The sound of XNR at the rate of the oracle."""
    data = array.array("h")
    with open(path, "rb") as handle:
        data.frombytes(handle.read())
    return at_rate(data)


def sum_sides(sides):
    return [a + b for a, b in zip(*sides)]


def at_rate(data):
    sides = []
    for side in (0, 1):
        line, out = data[side::2], []
        for at in range((len(line) - 1) * RATE // OWN):
            whole, part = divmod(at * OWN, RATE)
            out.append(line[whole] + (line[whole + 1] - line[whole]) * part / RATE)
        sides.append(out)
    return sides


def even(line):
    """Without what does not move."""
    middle = sum(line) / max(1, len(line))
    return [value - middle for value in line]


def level(line):
    return math.sqrt(sum(value * value for value in line) / max(1, len(line)))


def fft(line):
    if len(line) == 1:
        return line
    left, right = fft(line[::2]), fft(line[1::2])
    turned = [cmath.exp(-2j * math.pi * at / len(line)) * value for at, value in enumerate(right)]
    return [a + b for a, b in zip(left, turned)] + [a - b for a, b in zip(left, turned)]


def tones(line, at):
    window = [value * (0.5 - 0.5 * math.cos(2 * math.pi * place / SIZE)) for place, value in enumerate(even(line[at:at + SIZE]))]
    # Above this XNR's way to the lower rate is heard.
    top = 14000 * SIZE // RATE
    found = [abs(value) for value in fft(window)[:top]]
    # A tone between two places is spread otherwise when it is a hair higher.
    return [math.sqrt(sum(value * value for value in found[max(0, place - 1):place + 2])) for place in range(top)]


def alike(left, right):
    product = sum(a * b for a, b in zip(left, right))
    return product / max(1e-9, math.sqrt(sum(a * a for a in left) * sum(b * b for b in right)))


def lag(theirs, ours):
    """How many samples later the oracle has it: its record begins before the guest does.

    A tone that only dies away does not show it well, so it is not looked for beyond 32 ms.
    """
    unit = RATE // 1000
    left, right = [[level(line[at:at + unit]) for at in range(0, len(line) - unit, unit)] for line in map(even, (theirs, ours))]
    return unit * max(range(33), key=lambda late: alike(left[late:], right[:len(left) - late]))


def compare(theirs, ours):
    """Decibels of ours to theirs, how far apart the parts are, and the tones."""
    quiet = max(map(level, theirs)) < 30 and max(map(level, ours)) < 30
    if quiet:
        return None
    late = lag(*map(sum_sides, (theirs, ours)))
    theirs, ours = [line[late:] for line in theirs], [line[:len(line) - late] for line in ours]
    # The first 40 ms of the oracle have the end of what was there before.
    theirs, ours = [[line[2 * PART:] for line in sides] for sides in (theirs, ours)]
    silent = [level(even(line)) < max(level(even(other)) for other in sides) / 20 for sides in (theirs, ours) for line in sides]
    if silent[:2] != silent[2:]:
        return "the sides differ"
    side = 1 if silent[0] else 0
    left, right = theirs[side], ours[side]
    count = min(len(left), len(right)) // PART
    middles = [sum(right[at * PART:(at + 1) * PART]) / PART - sum(left[at * PART:(at + 1) * PART]) / PART for at in range(1, count)]
    pairs = [(level(even(left[at * PART:(at + 1) * PART])), level(even(right[at * PART:(at + 1) * PART]))) for at in range(1, count)]
    loud = max(a for a, _ in pairs)
    ratios = [20 * math.log10(max(b, 1) / a) for a, b in pairs if a > loud / 30]
    middle = sorted(ratios)[len(ratios) // 2]
    apart = sum(abs(value - middle) for value in ratios) / len(ratios)
    first = max(range(len(pairs)), key=lambda place: pairs[place][0]) * PART
    first = min(first, min(len(left), len(right)) - SIZE)
    return middle, apart, alike(tones(left, first), tones(right, first)), level(middles) / level(left)


def shown(kind, numbers):
    said = "%+.1f dB, %.1f apart, tones %.3f, middles %.3f" % tuple(numbers)
    return said if kind.startswith("adpcm") else said.rpartition(",")[0]


def games(theirs, ours):
    """Where each three seconds are, how alike the loudness is, the level, and the tones."""
    with wave.open(ours, "rb") as sound:
        data = array.array("h", sound.readframes(sound.getnframes()))
    left, right = [sum_sides(sides) for sides in (heard(theirs), at_rate(data))]
    rows = [[level(even(line[at:at + PART])) for at in range(0, len(line) - PART, PART)] for line in (left, right)]
    piece = 150
    for start in range(0, len(rows[0]) - piece, piece):
        part = rows[0][start:start + piece]
        if level(part) < 30:
            continue
        middle = even(part)
        # The tones choose among the places where the loudness is most alike.
        likely = sorted(((alike(middle, even(rows[1][at:at + piece])), at) for at in range(len(rows[1]) - piece)), reverse=True)
        best = max(likely[:12], key=lambda place: alike(tones(left, (start + 60) * PART), tones(right, (place[1] + 60) * PART)))
        there = rows[1][best[1]:best[1] + piece]
        found = []
        for at in range(5, piece - 10, 30):
            if part[at] > 100:
                found.append(max(alike(tones(left, (start + at) * PART), tones(right, (best[1] + at) * PART + shift))
                                 for shift in range(-PART, PART + 1, PART // 2) if (best[1] + at) * PART + shift >= 0))
        print(f"{start // 50:3} s is at {best[1] / 50:5.1f} s: loudness alike {best[0]:.3f}, "
              f"{20 * math.log10(level(there) / level(part)):+.1f} dB, tones " + (f"{sum(found) / len(found):.3f}" if found else "-"))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("tones", nargs="?")
    parser.add_argument("--games", nargs=2)
    parser.add_argument("--cases", type=int, default=40)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--xeij", action="store_true")
    parser.add_argument("--keep", help="leave the sounds here")
    args = parser.parse_args()
    if args.games:
        games(*args.games)
        return
    if not args.tones:
        parser.error("TONES.EXE is missing")
    rnd = random.Random(args.seed)
    out = os.path.abspath(args.keep) if args.keep else tempfile.mkdtemp(prefix="xnrsound_")
    os.makedirs(out, exist_ok=True)
    held, free = 24, 10
    events, kinds = [], []
    oracle = XeijPlayer() if args.xeij else Player()
    try:
        for number in range(args.cases):
            path = os.path.join(out, f"{number}.wav")
            if number % 5 == 4:
                port = rnd.randrange(3) << 2 | rnd.choice([0, 0, 1, 2])
                slow = rnd.random() < 0.3
                rate = [7812, 10416, 15624][port >> 2] // (2 if slow else 1)
                pitch, loud = rnd.uniform(0.02, 0.3), rnd.choice([3, 5, 7])
                nibble = lambda at: (0 if math.sin(at * pitch) >= 0 else 8) | rnd.randrange(loud)  # noqa: E731
                data = bytes(nibble(2 * at) | nibble(2 * at + 1) << 4 for at in range(rate * 9 // 40))
                kinds.append(f"adpcm {rate} port {port}")
                oracle.samples(data, port, slow, 24, path)
                events += [f"0 rate {rate}", f"0 silent {port & 3}", "0 play 1"]
                events += [f"{at * 20_000_000 // rate} samples {byte}" for at, byte in enumerate(data)]
                events.append(f"{24 * FRAME} end {number}")
            else:
                kind, channel, writes = voice(rnd)
                kinds.append(kind)
                oracle.tone(channel, writes, held, free, path)
                events += [f"0 fm {register} {value}" for register, value in writes + [(0x08, 0x78 | channel)]]
                events.append(f"{held * FRAME} fm 8 {channel}")
                events.append(f"{(held + free) * FRAME} end {number}")
    finally:
        oracle.close()
    try:
        with open(os.path.join(out, "events"), "w", encoding="ascii") as handle:
            handle.write("\n".join(events) + "\n")
        subprocess.run([os.path.abspath(args.tones), os.path.join(out, "events"), out], check=True)
        found = {}
        for number, kind in enumerate(kinds):
            files = os.path.join(out, f"{number}.wav"), os.path.join(out, str(number))
            result = in_pieces(*files) if args.xeij else compare(heard(files[0]), own(files[1]))
            if result is None:
                print(f"{number}: {kind}: silent on both")
            elif isinstance(result, str):
                print(f"{number}: {kind}: {result}")
            else:
                print(f"{number}: {kind}: " + shown(kind, result))
                found.setdefault(kind.split()[0], []).append(result)
        for kind, results in found.items():
            middle = [sorted(column)[len(results) // 2] for column in zip(*results)]
            print(f"{kind}: {len(results)} cases, " + shown(kind, middle))
            print(f"    {sum(abs(result[0]) <= 1 for result in results)} within 1 dB, from {min(results)[0]:+.1f} to {max(results)[0]:+.1f} dB; "
                  f"{sum(result[1] > 3 for result in results)} more than 3 apart")
    finally:
        if not args.keep:
            shutil.rmtree(out, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
