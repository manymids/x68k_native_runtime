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

Your software appears in the 「ファイル」 (File) menu. The original files are never changed: the software runs on a copy in `saves`, and what it saves stays there.

### Android app

It runs on 64-bit (arm64-v8a) devices with Android 8.0 or later. To build it you need the Android SDK (API 34, build-tools, NDK), a JDK, and the `aarch64-linux-android` target of Rust.

```powershell
python tools/android/build.py
```

This makes `target/android/xnr.apk`. Put your software in `Android/data/xnr.app/files/games` on the device, laid out as for the Windows app.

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

### Several VMs and LLMs

`xnr-hub` runs several VMs together and lets you control them from a page in the browser and over MCP. It is for Windows.

```powershell
target/release/xnr-hub --env demo demo-init
target/release/xnr-hub --env demo ui
```

See [docs/hub.md](docs/hub.md) (in Japanese) for how to use it.

## Fonts

A compatible font is built in. To see the original letter shapes, use a CGROM dumped from your own machine: put it at `games/cgrom.dat` for the apps, or give it with `--cgrom` on the command line.

## Limitations

- Not all commercial software runs. Programs that depend on the internals of the original ROM may not work.
- `CONFIG.SYS` and `AUTOEXEC.BAT` are not read. Give resident programs with `--before` and device drivers with `--device`.
- Japanese input (`ASK68K.SYS` and the like), external MIDI sound modules and physical gamepads have not been tested enough.
- Some behavior of the devices is not settled by any document and has not been checked on a real machine. [docs/device-sources.md](docs/device-sources.md) (in Japanese) lists it.
- A save state may not load in another version of XNR.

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
