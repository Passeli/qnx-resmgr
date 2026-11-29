#!/bin/sh
# Runs on the QNX target beside ./probe (tests/layout/probe.c built with qcc)
# and ./layout (the crate's binary). Every size, offset and constant the Rust
# declarations state must appear, with the same value, in what the probe reads
# from the C headers. Exit 0 only when all of them do.
cd "$(dirname "$0")" || exit 2
./probe > probe.out || { echo "FAIL: the probe did not run"; exit 2; }
./layout > layout.out || { echo "FAIL: the layout binary did not run"; exit 2; }
[ -s layout.out ] || { echo "FAIL: the layout binary printed nothing"; exit 2; }
fail=0; n=0
while IFS= read -r line; do
    n=$((n+1))
    if ! grep -qxF "$line" probe.out; then
        name=$(echo "$line" | cut -d' ' -f1-2)
        c=$(grep "^$name " probe.out)
        echo "FAIL: Rust states '$line', the C headers give '${c:-nothing}'"
        fail=1
    fi
done < layout.out
[ $fail = 0 ] && echo "ok: all $n declarations match the C headers"
exit $fail
