"""Build the app for Android: target/android/xnr.apk.

    python tools/android/build.py [--sdk DIR]

Needs the Android SDK with a platform of 34, build tools and an NDK, and a JDK;
no gradle. The key it signs with is made on the first run, stays in
target/android and is for tests on one's own device only.
"""
import argparse
import glob
import os
import shutil
import subprocess
import sys
import zipfile

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
APP = os.path.join(ROOT, "android")
OUT = os.path.join(ROOT, "target", "android")
TARGET = "aarch64-linux-android"
# The key is worth nothing: it proves only that two builds are from one folder.
KEY_WORD = "android"


def newest(pattern):
    def number(path):
        return [int(part) if part.isdigit() else 0 for part in os.path.basename(path).replace("-", ".").split(".")]

    found = sorted(glob.glob(pattern), key=number)
    if not found:
        sys.exit(f"nothing is at {pattern}")
    return found[-1]


def run(*words, **options):
    subprocess.run([str(word) for word in words], check=True, **options)


def build(apk, out, env, sdk=None, more=None, key=None):
    """The app at `apk`, by way of the folder `out`. `more` is what else goes in, by its name.

    `key` is a key of the user's, whose password is asked for, in place of the one for tests.
    """
    sdk = sdk or os.environ.get("ANDROID_HOME") or os.path.expandvars(r"%LOCALAPPDATA%\Android\Sdk")
    tools = newest(os.path.join(sdk, "build-tools", "3*"))
    clang = os.path.join(newest(os.path.join(sdk, "ndk", "*")), "toolchains", "llvm", "prebuilt", "windows-x86_64", "bin",
                         "aarch64-linux-android21-clang.cmd")
    platform = os.path.join(sdk, "platforms", "android-34", "android.jar")
    java = shutil.which("java")
    javac = shutil.which("javac")
    keytool = shutil.which("keytool")

    env = {**env, "CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER": clang}
    run("cargo", "build", "--release", "--locked", "--target", TARGET, "-p", "xnr-cli", cwd=ROOT, env=env)
    built = env.get("CARGO_TARGET_DIR", os.path.join(ROOT, "target"))

    classes = os.path.join(out, "classes")
    shutil.rmtree(classes, ignore_errors=True)
    os.makedirs(classes)
    sources = glob.glob(os.path.join(APP, "src", "**", "*.java"), recursive=True)
    run(javac, "-Xlint:all,-options,-deprecation", "-Werror", "-encoding", "UTF-8", "--release", "11", "-cp", platform, "-d", classes, *sources)
    run(java, "-cp", os.path.join(tools, "lib", "d8.jar"), "com.android.tools.r8.D8", "--release", "--min-api", "26",
        "--lib", platform, "--output", out, *glob.glob(os.path.join(classes, "**", "*.class"), recursive=True))

    loose = os.path.join(out, "loose.apk")
    run(os.path.join(tools, "aapt2"), "link", "--manifest", os.path.join(APP, "AndroidManifest.xml"), "-I", platform, "-o", loose)
    with zipfile.ZipFile(loose, "a", zipfile.ZIP_DEFLATED) as package:
        package.write(os.path.join(out, "classes.dex"), "classes.dex")
        # Android unpacks and lets run only what is named like a library.
        package.write(os.path.join(built, TARGET, "release", "xnr"), "lib/arm64-v8a/libxnr.so")
        for name, data in (more or {}).items():
            package.writestr(name, data)
    run(os.path.join(tools, "zipalign"), "-f", "4", loose, apk)
    os.remove(loose)
    word = []
    if not key:
        key, word = os.path.join(OUT, "test.keystore"), ["--ks-pass", f"pass:{KEY_WORD}"]
    if not os.path.exists(key):
        if not word:
            sys.exit(f"no key is at {key}")
        os.makedirs(OUT, exist_ok=True)
        run(keytool, "-genkeypair", "-keystore", key, "-storepass", KEY_WORD, "-alias", "test", "-keyalg", "RSA",
            "-keysize", "2048", "-validity", "10000", "-dname", "CN=XNR test")
    run(java, "-jar", os.path.join(tools, "lib", "apksigner.jar"), "sign", "--ks", key, *word, apk)
    run(java, "-jar", os.path.join(tools, "lib", "apksigner.jar"), "verify", apk)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--sdk")
    apk = os.path.join(OUT, "xnr.apk")
    build(apk, OUT, os.environ, parser.parse_args().sdk)
    print(apk, os.path.getsize(apk), "bytes")


if __name__ == "__main__":
    main()
