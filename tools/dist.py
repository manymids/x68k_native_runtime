"""Make what is given to others: a zip for Windows and an APK, in target/dist.

    python tools/dist.py [windows] [android] [--source URL] [--key KEYSTORE] [--sdk DIR]

Only what is named here goes in, so nothing of target/windows (games, saves, fonts)
can slip through. The license texts go with the programs, and the paths of whoever
builds are taken out of them. The finished files are opened again and checked.

The GPL wants the source to go with the program: --source says where it is, and
needs a tree without changes. --key is the key that the APK is signed with; the
password is asked for. Without them the name of a file ends in "-test", and it is
not for giving away.
"""
import argparse
import importlib.util
import os
import re
import subprocess
import sys
import tomllib
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, "target", "dist")
# Its own, since a build with other flags would make the usual one start anew.
BUILT = os.path.join(OUT, "build")
# The places are those of the repository, so that the links to the license texts hold.
NOTICES = [
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "third_party/rust-licenses.txt",
    "assets/fonts/compat16/LICENSE.txt",
    "assets/fonts/compat24/OFL.txt",
]
LIBRARY = "third_party/rust-library.html"
SOURCE = "SOURCE.txt"


def output(*words):
    return subprocess.check_output(words, cwd=ROOT, text=True).strip()


def builder(system):
    """tools/windows/build.py or tools/android/build.py."""
    spec = importlib.util.spec_from_file_location(f"build_{system}", os.path.join(ROOT, "tools", system, "build.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def flags(*more):
    """What the compiler writes in place of the folders of this computer. The last that fits counts."""
    home = os.path.expanduser("~")
    folders = [(home, "home"), (os.environ.get("CARGO_HOME") or os.path.join(home, ".cargo"), "cargo"), (ROOT, "xnr")]
    words = [f"--remap-path-prefix={folder}={name}" for folder, name in folders]
    return {**os.environ, "CARGO_TARGET_DIR": BUILT, "CARGO_INCREMENTAL": "0", "CARGO_ENCODED_RUSTFLAGS": "\x1f".join([*words, *more])}


def notices(version, url):
    """The texts that go with a program, by their names."""
    texts = {}
    for name in NOTICES:
        with open(os.path.join(ROOT, name), "rb") as handle:
            texts[name] = handle.read()
    # The standard library is in every Rust program, and its notices are in the toolchain.
    with open(os.path.join(output("rustc", "--print", "sysroot"), "share", "doc", "rust", "COPYRIGHT-library.html"), "rb") as handle:
        texts[LIBRARY] = handle.read()
    where = (f"ソースコード: {url}\nコミット: {output('git', 'rev-parse', 'HEAD')}\n" if url else
             "これは試験用です。ソースコードの入手先が決まっていないので、人に渡さないでください。\n")
    texts[SOURCE] = (f"XNR (X68K Native Runtime) {version}\nCopyright (C) 2026 manymids\n\n{where}\n"
                     "GNU General Public License の第 3 版、またはそれ以降の版の条件で、使い、変更し、配ることができます。\n"
                     "無保証です。全文は LICENSE、ほかの人の作った部分の許諾文は THIRD_PARTY_NOTICES.md とその先にあります。\n").encode()
    return texts


def check(path, wanted):
    """The names in the finished file, and that no program names a folder of this computer."""
    user = os.path.basename(os.path.expanduser("~"))
    private = [os.path.expanduser("~"), ROOT, f"Users\\{user}"]
    private += [name.replace("\\", "/") for name in private] + [name.replace("\\", "\\\\") for name in private]
    marks = [name.lower().encode(code) for name in private for code in ("utf-8", "utf-16-le")]
    with zipfile.ZipFile(path) as package:
        names = package.namelist()
        if sorted(names) != sorted(wanted):
            sys.exit(f"dist: {path} has {sorted(set(names) ^ set(wanted))} too many or too few")
        for name in names:
            data = package.read(name).lower()
            if any(mark in data for mark in marks):
                sys.exit(f"dist: {name} in {path} names a folder of this computer")
    print(path, os.path.getsize(path), "bytes")


def windows(version, url):
    folder = os.path.join(OUT, "windows")
    # The C runtime goes in, since not every Windows has vcruntime140.dll. Without
    # the second the program has the full path of its debug symbols.
    builder("windows").build(folder, flags("-Ctarget-feature=+crt-static", "-Clink-arg=/PDBALTPATH:%_PDB%"))
    top = f"xnr-{version}-windows" + ("" if url else "-test")
    path = os.path.join(OUT, top + ".zip")
    texts = notices(version, url)
    # What a user of Windows opens first, so with the marks that its editor wants.
    readme = ("XNR\n\nxnr-window.exe を開いてください。ゲームは、同じ場所の games フォルダに置きます。\n"
              "ROM、OS、ゲームは入っていません。\n\n許諾文は licenses フォルダにあります。\n\n").encode() + texts[SOURCE]
    wanted = {f"{top}/README.txt": readme.decode().replace("\n", "\r\n").encode("utf-8-sig")}
    wanted.update((f"{top}/licenses/{name}", text) for name, text in texts.items())
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as package:
        for name in ("xnr.exe", "xnr-window.exe"):
            package.write(os.path.join(folder, name), f"{top}/{name}")
        for name, text in wanted.items():
            package.writestr(name, text)
    check(path, [f"{top}/xnr.exe", f"{top}/xnr-window.exe", *wanted])


def android(version, url, key, sdk):
    folder = os.path.join(OUT, "android")
    texts = {f"assets/licenses/{name}": text for name, text in notices(version, url).items()}
    path = os.path.join(OUT, f"xnr-{version}-android" + ("" if url and key else "-test") + ".apk")
    builder("android").build(path, folder, flags(), sdk, texts, key)
    with zipfile.ZipFile(path) as package:
        signs = [name for name in package.namelist() if re.fullmatch(r"META-INF/[A-Z0-9_]+\.(SF|RSA|EC|DSA|MF)", name)]
    check(path, ["AndroidManifest.xml", "resources.arsc", "classes.dex", "lib/arm64-v8a/libxnr.so", *texts, *signs])


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("what", nargs="*", metavar="windows | android")
    parser.add_argument("--source")
    parser.add_argument("--key")
    parser.add_argument("--sdk")
    args = parser.parse_args()
    if set(args.what) - {"windows", "android"}:
        parser.error("only windows and android can be made")
    if args.source and output("git", "status", "--porcelain"):
        sys.exit("dist: the tree has changes, so its commit does not name the source of this build")
    with open(os.path.join(ROOT, "Cargo.toml"), "rb") as handle:
        version = tomllib.load(handle)["workspace"]["package"]["version"]
    os.makedirs(OUT, exist_ok=True)
    if not args.what or "windows" in args.what:
        windows(version, args.source)
    if not args.what or "android" in args.what:
        android(version, args.source, args.key, args.sdk)


if __name__ == "__main__":
    main()
