# XNR (X68K Native Runtime)

English | [日本語](README.ja.md)

XNR is a runtime that runs Sharp X68000 programs without the original ROM or OS. XNR itself does the work of the Human68k DOS calls, IOCS and the floating-point calls (`$FE`), instead of a ROM and an OS inside the guest. It is written in Rust.

The menus of the apps and the other documents are in Japanese.

> **The original ROM, OS and fonts are not included, and neither are any games.** Use programs and disk images that you legally own.

## What it does

- Runs X68000 programs from executable files, folders, floppy disk images (`.xdf`, `.2hd`) and hard disk images (`.hdf`, `.hds`)
- Graphics, text, sprite and BG screens, FM sound, ADPCM and MIDI output
- Keyboard, mouse and two gamepads
- Save states, 1 to 12 MB of memory, a clock of 10 to 100 MHz
- The processor of an X68000 (68000) or of an X68030 (68EC030, 68EC030 with an FPU, 68030, and a 68040)
- The Sylvia sprite engine and the Olivia 3D engine of the X68030 Serenity extension
- The Mercury Unit (PCM and YMF288; `--ext mercury`, not fitted at first)
- Control from an LLM (MCP) or from scripts

## Getting started

### Windows app

A ready-made zip is on the [Releases](https://github.com/manymids/x68k_native_runtime/releases) page. Unzip it and open `xnr-window.exe`.

To build it yourself you need [Rust](https://rustup.rs/) and Python 3.11 or later. The C# compiler is the one that comes with Windows.

```powershell
python tools/windows/build.py
```

This makes `target/windows/xnr-window.exe`.

Put your software in a folder named `games` next to `xnr-window.exe`, one folder for each title.

```text
games/
  mygame/
    game.txt    the arguments of xnr play, one on each line; the last line is the program
    title.txt   optional; line 1 is the name to show, line 2 says how to start
    disk/       the files of the disk, or one of disk.xdf, disk.2hd, disk.hdf, disk.hds
```

If no arguments are needed, `game.txt` holds only the name of the program. If the program needs a search path, or another program resident first, write it like this:

```text
--path
A:\;A:\BIN
--before
DRIVER.X
MYGAME.X
```

To run software as on an X68030, add `--cpu 68030` (or `68ec030`, `68ec030+fpu`, `68040`) to `game.txt`, each word on its own line. `--ext sylvia,olivia` adds the Sylvia and Olivia engines. The same lines work in the Android and Linux apps.

A 68000 waits on the bus as on the X68000: 1/8 of a cycle on every access to the DRAM for its refresh, and more at the slower devices, as XEiJ 0.26 counts them. `xnr run`, `shell`, `play`, `mcp` and `scenario` take `--no-bus-wait` to run without the waits, as before; the apps and `game.txt` do not take it yet. A 68030 has no waits here.

In the Windows app the processor, Sylvia/Olivia and the Mercury Unit can also be chosen in the 「CPU」 and 「拡張」 (Extensions) menus (68000 and no extension at first). What `game.txt` says wins.

Your software appears in the 「ファイル」 (File) menu. The original files are never changed: the software runs on a copy in `saves`, and what it saves stays there.

### Android app

It runs on 64-bit (arm64-v8a) devices with Android 8.0 or later. To build it you need the Android SDK (API 34, build-tools, NDK), a JDK, and the `aarch64-linux-android` target of Rust.

```powershell
python tools/android/build.py
```

This makes `target/android/xnr.apk`. Put your software in `Android/data/xnr.app/files/games` on the device, laid out as for the Windows app.

### Linux app

`xnr-window` for Linux shows the picture in a window of the X Window System (Xwayland under Wayland) and plays the sound through `pw-cat`, `pacat` or `aplay`, the first one that is installed. It needs no library to build.

```sh
cargo build --release -p xnr-cli -p xnr-linux
target/release/xnr-window --play mygame
```

It finds `xnr` and the `games` folder next to itself; `--xnr` and `--games` name others. Without them the games are in `~/.local/share/xnr/games`, and the copies and save states are in `~/.local/share/xnr` either way. `--run` takes the arguments of `xnr play` instead of a game, and `--cpu`, `--ext`, `--memory` and `--clock` go before it. There are no menus: F11 saves the state, F12 loads it, and Scroll Lock makes the arrows, Z and X the joystick of port 0.

### Command line

```powershell
cargo build --release --workspace
```

This example runs a small test program from this repository in an interactive shell. Type `HELLO` and it prints `hello`. Type `exit` to leave.

```powershell
target/release/xnr shell --drive tests/guest/hello
```

| Command | What it does |
|---|---|
| `xnr run FILE` | Runs one executable file and prints the result as JSON |
| `xnr run --mode app-only --drive FOLDER_OR_IMAGE NAME` | Runs a program from a drive |
| `xnr shell --drive FOLDER_OR_IMAGE` | Runs one command after another as you type them |
| `xnr mcp --drive FOLDER_OR_IMAGE NAME` | Lets an LLM control the program over MCP |

Run `xnr` alone to see all commands and arguments.

### MCP (ARCL v0.6)

`xnr mcp` speaks the ARCL common specification v0.6 ([arcl_common_spec.en.md](arcl_common_spec.en.md), chapter 12) on standard input and output; `arcl_status` says `"arcl_spec": "0.6"`.

- Options: `--layers l0,l1,l2` (control is always on), `--allow-write` (for `arcl_write_mem` and `arcl_write_registers`), `--out FOLDER` (files that `path` names), `--state-dir FOLDER` (named states), `--call-seconds N`.
- Named states: `arcl_save_state {"slot": "NAME"}` keeps `NAME.state` (letters, digits, `_`, `-`, up to 64) in `--state-dir`, or in `arcl-state` inside `--out` when no `--state-dir` is given. A later save of the same name overwrites it; the file stays after the server ends. `path` still saves a new file in `--out`. Loading holds the keys, joypad and mouse buttons again that were held when the state was saved.
- `frames` above its limit (36000 for `arcl_run`, 3600 for a tap) is `limit_exceeded`; below 1 it is `bad_argument`. `grid` of `arcl_screenshot` is a number of source dots, or `true` for 8.
- Every reply has `machine` (`x68k`), `frame`, `state` (`paused`/`running`) and `running`; a program that is over is `paused` with `ended: true`. A failure is `isError` with `{"error": {"code", "message"}}`; besides the codes of the specification XNR uses `ended` for a program that is over.
- Addresses are integers or hex with `0x`, `$` or an `h` suffix. A tap of `arcl_key`, `arcl_joypad` or `arcl_mouse` advances exactly `frames` (default 1).
- Key names are case-insensitive and come back in lower case: `a`-`z`, `0`-`9`, `f1`-`f10`, `return` (`enter`), `space`, `escape` (`esc`), `backspace` (`bs`), `tab`, `shift`, `ctrl`, `up`, `down`, `left`, `right`, `home`, `insert` (`ins`), `delete` (`del`), `minus`, `comma`, `period`, `slash`, `semicolon`, `colon`, `at`, `leftbracket`, `rightbracket`, `backslash` (`yen`), `caret`, `underscore`. The X68000 has no `=` key: `equal` is another name of `caret`, the key to the right of `-` (`arcl_type` types `=` as SHIFT and `-`). Keys of the X68000 only: `kana`, `romaji`, `code`, `capslock`, `hiragana`, `zenkaku`, `xf1`-`xf5`, `undo`, `help`, `clr`, `rollup` (`pagedown`), `rolldown` (`pageup`), `break`, `copy`, `symbol`, `register`, `opt1`, `opt2`, `lshift`, `rshift`, `lctrl`, `rctrl`, `kp0`-`kp9`, `kp_enter`, `kp_plus`, `kp_minus`, `kp_multiply`, `kp_divide`, `kp_equals`, `kp_comma`, `kp_period`. Joypad buttons: `up`, `down`, `left`, `right`, `a`, `b` at port 0 or 1.
- Breakpoints are `exec`, `write` (a byte of main RAM changes), `read` and `access` (reads and writes of the processor itself). `arcl_disasm` is not there yet. `arcl_run` stops at one only with `until_break`; continuous emulation (`arcl_resume`) always stops at one like a debugger, and `arcl_status` and `arcl_pause` then carry `break`. Register values, like addresses, come back as `"0x"` hex strings.
- How precise a hit is (ARCL v0.6 12.10): `exec` stops before the instruction at the address. `write` is seen after the instruction (or the transfer within it) that gives a byte of main RAM another value, with `pc` the start of that instruction; writing the same value again is not seen, and neither is a change that is undone within one call of DOS or IOCS that XNR answers itself. `read` and `access` see only the processor's own accesses: not the DMA controller's, and not those of the DOS and IOCS calls that XNR answers itself. A word read within the 14 bytes from the start of the instruction, or within the 4 bytes from the start of the next one, is taken for an instruction fetch (the 68000's prefetch) and is not counted, so a program that reads its own code just ahead of itself is not seen.

### Several VMs and LLMs

`xnr-hub` runs several VMs together and lets you control them from a page in the browser and over MCP. It is for Windows.

```powershell
target/release/xnr-hub --env demo demo-init
target/release/xnr-hub --env demo ui
```

See [docs/hub.md](docs/hub.md) (in Japanese) for how to use it.

A hub VM can also be backed by any ARCL v0.6 MCP server instead of `xnr worker`: TOWNS, MSX (openMSX), PC-98, goose, arcl_windows_x68k or `xnr mcp` itself. Give the VM a `backend` in `env.yaml`:

```yaml
vms:
  - vm_id: msx
    profile: x68k-10mhz-base      # required, not used by an arcl backend
    backend:
      kind: arcl
      command: [C:/openMSX/openmsx.exe, -machine, C-BIOS_MSX2+, -mcp]
      cwd: C:/openMSX             # default: the VM's work folder
      env:
        OPENMSX_SYSTEM_DATA: C:/openMSX/share
```

`{work}`, `{out}` and `{vm}` in `command`, `cwd` and `env` stand for the VM's work folder, its snapshots folder and its id. The hub then maps its services to `arcl_*` calls: `vm.run_frames` → `arcl_run`, `vm.screen.capture` → `arcl_screenshot`, `vm.console.read` → `arcl_console_read`, `vm.input.*` → `arcl_key`/`arcl_type`/`arcl_joypad`/`arcl_mouse`/`arcl_clear_input`, `vm.state.save/load` → named slots; `vm.wait_until`, `vm.act` and saving for `env.vm.stop`/`env.vm.resume` are built from several calls. The new service `vm.arcl.call {vm, tool, args}` (capability `vm.arcl`, which `vm.*` does not cover: an env lists it by name) calls any tool of the server, machine-specific ones too. `vm.app.run`, `vm.file.*`, `vm.abi.*`, recording and live play in the page are refused as unsupported for backend arcl. Details, and what a hub needs from `arcl_link` to join two machines, are in [docs/hub.md](docs/hub.md).

## Examples

[examples](examples/) holds X68000 programs written in C, with their source. Every picture was taken from the program running in XNR.

### City drive ([examples/city_drive](examples/city_drive/))

<img src="examples/screenshots/city_drive.png" width="256" height="256" alt="A red car in a city at dusk, seen from behind"> <img src="examples/screenshots/city_drive_orbit.png" width="256" height="256" alt="The car turning at a crossing, seen from the front">

A 3D demo of a car racing through a city at dusk. The 22 other cars obey the signals and keep their distance. Olivia draws the city and the cars; Sylvia draws the glow of the lamps and lights, their reflections on the wet road, and the tachometer.

It drives by itself until you press an arrow key. Z: handbrake, A: back to automatic, SPACE: change the view, ESC: quit.

### Jet flight ([examples/flight_demo](examples/flight_demo/))

<img src="examples/screenshots/flight_demo.png" width="256" height="256" alt="A fighter and its wingman over the sea, seen from behind"> <img src="examples/screenshots/flight_demo_outside.png" width="256" height="256" alt="The fighter over a runway and a town, seen from outside">

A 3D demo of a fighter flying over sea, mountains and an air base. Olivia draws the land, the aircraft and the clouds; Sylvia draws the sunlight, the exhaust flames and the instruments.

It flies by itself until you press an arrow key. A: back to automatic, SPACE: change the view, ESC: quit.

### More examples

<table>
<tr>
<td width="50%" valign="top">

<img src="examples/screenshots/serenity_demo.png" width="256" height="256" alt="A ringed planet among points of light">

**Olivia and Sylvia together** ([serenity_demo](examples/serenity_demo/))<br>Olivia draws the planet and the floor, Sylvia the points of light around them, which hide behind the planet. SPACE shows only one of the two engines.

</td>
<td width="50%" valign="top">

<img src="examples/screenshots/sylvia_demo.png" width="256" height="256" alt="Colored balls of many sizes and angles">

**Counting sprites** ([sylvia_demo](examples/sylvia_demo/))<br>Add scaled and rotated sprites, up to 256, and watch the speed. With the argument `BENCH` it prints a table of measurements.

</td>
</tr>
<tr>
<td width="50%" valign="top">

<img src="examples/screenshots/serenity_lib.png" width="256" height="256" alt="An island with a lighthouse, and boats">

**The serenity library** ([serenity_lib](examples/serenity_lib/))<br>A C library for using Olivia and Sylvia without touching their registers, with a sample. Every example but shooter uses it.

</td>
<td width="50%" valign="top">

<img src="examples/screenshots/shooter.png" width="256" height="256" alt="A small ship shooting at green enemies">

**A template for a game** ([shooter](examples/shooter/))<br>A small shooter that uses only what a standard X68000 has, no extension. It runs on a 68000 at 10 MHz. Move with the arrow keys or a joystick, shoot with SPACE.

</td>
</tr>
</table>

### Running the examples

To build them you need [elf2x68k](https://github.com/yunkya2/elf2x68k), and bash and Python 3 for its linker (from MSYS2, for example). Build the Windows app first, then say where the compiler and MSYS2 are.

```powershell
powershell -ExecutionPolicy Bypass -File examples/city_drive/build.ps1 -Run -Toolchain C:\elf2x68k\m68k-xelf\bin -Msys C:\msys64
```

Without `-Run` it only builds. The pictures were taken on a 68030 at 25 MHz (shooter: a 68000 at 10 MHz). The FPS on the screen does not count the time Olivia and Sylvia themselves need to draw.

## Fonts

A compatible font is built in. To see the original letter shapes, use a CGROM dumped from your own machine: put it at `games/cgrom.dat` for the apps, or give it with `--cgrom` on the command line.

## Limitations

- Not all commercial software runs. Programs that depend on the internals of the original ROM may not work.
- `CONFIG.SYS` and `AUTOEXEC.BAT` are not read. Give resident programs with `--before` and device drivers with `--device`.
- Japanese input (`ASK68K.SYS` and the like), external MIDI sound modules and physical gamepads have not been tested enough.
- Some behavior of the devices is not settled by any document and has not been checked on a real machine. [docs/device-sources.md](docs/device-sources.md) (in Japanese) lists it.
- A save state may not load in another version of XNR.
- The X68030 runs as an X68000 with a faster processor: the IPL ROM of the X68030, memory above 12 MB and the 32-bit address space beyond $00FFFFFF are not there (the high byte of an address is not looked at). The Sylvia and Olivia engines follow their specifications; neither has been compared dot by dot with other implementations yet.

## Development

```powershell
# format, lint, tests, build, fuzzing and license checks
.\tools\check.ps1
```

Tests that use the ROM of a real machine pass without doing anything when the files are not in `keropi/`.

These documents are in Japanese:

- [Specification](x68k_native_spec_v0.4.md)
- [Design decisions](docs/adr/)
- [Sources for the devices](docs/device-sources.md)
- Design of `xnr-hub`: [overview](docs/hle-service-platform-design.md), [daemon](docs/hub-daemon-design.md), [real-time play](docs/hub-player-design.md), [actions and recordings](docs/hub-actions-design.md)

When you change the code of a device, write it from public documents, without looking at the source of other emulators. The [license audit](reports/license-audit.md) explains why.

## License

Copyright (C) 2026 manymids

XNR is licensed under the [GNU General Public License](LICENSE), version 3 or any later version (`GPL-3.0-or-later`). It comes with no warranty.

The license texts of the included software and fonts by other authors are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md), and their origins are in [third_party/manifest.toml](third_party/manifest.toml).

X68000 and Human68k are products of their respective owners. XNR is not affiliated with them.
