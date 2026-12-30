"""Write the input scripts of the S2 programs (reports/p3-s2.md).

    python tests/s2/make_scripts.py

A script is what crates/xnr-kernel/src/scenario.rs reads. `type` is expanded
here into taps of the X68000 keys.
"""
import os

HERE = os.path.dirname(os.path.abspath(__file__))

KEYS = {
    **{letter: (letter, code) for letter, code in zip("qwertyuiop", range(0x11, 0x1B))},
    **{letter: (letter, code) for letter, code in zip("asdfghjkl", range(0x1E, 0x27))},
    **{letter: (letter, code) for letter, code in zip("zxcvbnm", range(0x2A, 0x31))},
    **{digit: (digit, code) for digit, code in zip("1234567890", range(0x02, 0x0C))},
    " ": ("space", 0x35), "\n": ("return", 0x1D), ".": ("period", 0x32), ",": ("comma", 0x31),
}
NAMED = {"up": 0x3C, "down": 0x3E, "left": 0x3B, "right": 0x3D, "escape": 0x01, "return": 0x1D,
         "f1": 0x63, "tab": 0x10, "space": 0x35}


def tap(name, code, frames=8):
    return [f"tap {name} {code:02x}", f"run {frames}"]


def typed(text):
    lines = []
    for char in text:
        lines += tap(*KEYS[char])
    return lines


def keys(*names, frames=20):
    lines = []
    for name in names:
        lines += tap(name, NAMED[name], frames)
    return lines


SCRIPTS = {
    # The editor on a new file: text, a few lines, the cursor around.
    "ed": ["run 2500", "snap start", *typed("hello x68000\nthe quick brown fox\n12345 67890\n"),
           "run 60", "snap typed", *keys("up", "up", "right", "right", "right"), *typed("abc"),
           "run 60", "snap edited"],
    # The settings menu: down the list and back.
    "switch": ["run 2500", "snap start", *keys("down", "down", "down", "down"), "run 60", "snap down",
               *keys("up", "up"), "run 60", "snap up"],
    # tests/s2/draw.bas draws and stops at the prompt.
    "draw": ["run 4000", "snap drawn"],
    # The sprite editor: the mouse over the grid, a few dots.
    # It first asks whether to explain itself: no.
    "sprite": ["run 4000", "snap asked", *typed("n"), "run 1500", "snap start", "move 40 30", "run 30", "move 40 30", "run 30", "snap moved",
               "press-button left", "run 10", "release-button left", "run 30", "move 16 0", "run 30",
               "press-button left", "run 10", "release-button left", "run 60", "snap dots"],
}


def main():
    for name, lines in SCRIPTS.items():
        with open(os.path.join(HERE, f"{name}.txt"), "w", encoding="ascii", newline="\n") as handle:
            handle.write(f"# S2 {name}. Written by make_scripts.py.\n" + "\n".join(lines) + "\n")
    print(", ".join(SCRIPTS))


if __name__ == "__main__":
    main()
