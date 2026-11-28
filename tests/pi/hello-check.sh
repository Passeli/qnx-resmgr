#!/bin/sh
# Runs on the QNX target as root (registering a path needs the path-space
# ability): starts the hello resource manager, reads /dev/hello the ways a
# client would, and stops it again. Exit 0 only when every check passed.
cd "$(dirname "$0")" || exit 2
[ "$(id -u)" = 0 ] || { echo "run this as root"; exit 2; }
want="Hello from a QNX resource manager written in Rust"
fail=0

./qnx-resmgr /dev/hello > hello.err 2>&1 &
n=0; while [ ! -e /dev/hello ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done
[ -e /dev/hello ] || { echo "FAIL: /dev/hello never appeared"; cat hello.err; exit 1; }

ls -l /dev/hello
got=$(cat /dev/hello)
[ "$got" = "$want" ] && echo "ok: cat gives the message" || { echo "FAIL: cat gave '$got'"; fail=1; }

# reads of 7 bytes at a time reassemble the same text
got=$(dd if=/dev/hello bs=7 2>/dev/null)
[ "$got" = "$want" ] && echo "ok: 7-byte reads give the message" || { echo "FAIL: dd bs=7 gave '$got'"; fail=1; }

# writing is not supported, and the server stays up after the refusal
if echo x > /dev/hello 2>/dev/null; then echo "FAIL: a write was accepted"; fail=1; else echo "ok: a write is refused"; fi
got=$(cat /dev/hello)
[ "$got" = "$want" ] && echo "ok: still serving after the refused write" || { echo "FAIL: after the write, cat gave '$got'"; fail=1; }

slay -f qnx-resmgr > /dev/null 2>&1
sleep 0.3
if [ -e /dev/hello ]; then echo "FAIL: /dev/hello is still there after the server stopped"; fail=1; else echo "ok: /dev/hello goes with the server"; fi
cat hello.err
exit $fail
