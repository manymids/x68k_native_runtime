#!/bin/sh
# Run the tests that `cargo test --no-run --target ...` built, on Linux or in
# QEMU: sh run_tests.sh LIST [QEMU],
# with the root of the repository, as Windows wrote it, in BUILT_IN. Each line
# of LIST is a name and the path of a program
# of tests; the one of xnr itself comes first.
list=$1
export QEMU="$2"
work=$(mktemp -d)
export TMPDIR=$work/tmp
mkdir "$TMPDIR"
# The tests look for ROMs and disks of the user from the folder of their crate,
# as the machine that built them named it. Without them they pass and do
# nothing, so make those names lead here.
root=$(cd "$(dirname "$0")/../.." && pwd)
for crate in "$root"/crates/*; do
    ln -s "$crate" "$work/$BUILT_IN\\crates\\$(basename "$crate")"
done
fail=0
while read -r kind path; do
    cp "$path" "$work/$kind"
    chmod +x "$work/$kind"
    if [ "$kind" = xnr ]; then
        # A program that starts xnr starts it through QEMU too.
        export XNR_EXE="$work/xnr"
        if [ -n "$QEMU" ]; then
            printf '#!/bin/sh\nexec "%s" "%s/xnr" "$@"\n' "$QEMU" "$work" > "$work/start"
            chmod +x "$work/start"
            export XNR_EXE="$work/start"
        fi
        continue
    fi
    echo "== $kind"
    (cd "$work" && $QEMU "./$kind" --show-output $XNR_TESTS < /dev/null > "$work/$kind.log" 2>&1) || fail=1
    grep -E "^test result|FAILED|panicked|^error" -A2 "$work/$kind.log" | grep -v "^--\|^$"
    grep -E "^skip" "$work/$kind.log" | sort | uniq -c
done < "$list"
rm -rf "$work"
exit $fail
