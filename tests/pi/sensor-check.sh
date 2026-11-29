#!/bin/sh
# Runs on the QNX target as root: serves the simulated demonstration sensor at
# /dev/sensor0, reads it the ways a client would, and stops it again. Exit 0
# only when every check passed.
cd "$(dirname "$0")" || exit 2
[ "$(id -u)" = 0 ] || { echo "run this as root"; exit 2; }
fail=0
line_ok() { echo "$1" | grep -qx 'temperature_mC [0-9][0-9]*'; }

./sensor --sim /dev/sensor0 > sensor.err 2>&1 &
n=0; while [ ! -e /dev/sensor0 ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done
[ -e /dev/sensor0 ] || { echo "FAIL: /dev/sensor0 never appeared"; cat sensor.err; exit 1; }

a=$(cat /dev/sensor0)
line_ok "$a" && echo "ok: cat gives a reading: $a" || { echo "FAIL: cat gave '$a'"; fail=1; }
b=$(cat /dev/sensor0)
[ "$a" != "$b" ] && echo "ok: the next open gives a new reading: $b" || { echo "FAIL: two opens gave the same '$a'"; fail=1; }

# 3-byte reads of one open reassemble one whole line, not pieces of several readings
c=$(dd if=/dev/sensor0 bs=3 2>/dev/null)
line_ok "$c" && echo "ok: 3-byte reads give one whole reading: $c" || { echo "FAIL: dd bs=3 gave '$c'"; fail=1; }

if echo x > /dev/sensor0 2>/dev/null; then echo "FAIL: a write was accepted"; fail=1; else echo "ok: a write is refused"; fi
d=$(cat /dev/sensor0)
line_ok "$d" && echo "ok: still serving after the refused write" || { echo "FAIL: after the write, cat gave '$d'"; fail=1; }

slay -f sensor > /dev/null 2>&1
sleep 0.3
if [ -e /dev/sensor0 ]; then echo "FAIL: /dev/sensor0 is still there after the server stopped"; fail=1; else echo "ok: /dev/sensor0 goes with the server"; fi
cat sensor.err
exit $fail
