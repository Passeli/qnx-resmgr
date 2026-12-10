#!/bin/sh
# Runs on the QNX target as root: serves the simulated demonstration sensor at
# /dev/sensor0, reads it the ways a client would, and stops it again. Exit 0
# only when every check passed.
cd "$(dirname "$0")" || exit 2
[ "$(id -u)" = 0 ] || { echo "run this as root"; exit 2; }
fail=0
line_ok() { echo "$1" | grep -qx 'temperature_mC -\{0,1\}[0-9][0-9]*'; }
value() { echo "$1" | cut -d' ' -f2; }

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

# a calibration offset is taken and shifts the readings after it; the simulated
# device stays within 20 to 25 degrees, so -100 degrees puts every reading below zero
if echo "offset_mC -100000" > /dev/sensor0; then echo "ok: the offset write is taken"; else echo "FAIL: the offset write was refused"; fail=1; fi
d=$(cat /dev/sensor0)
if line_ok "$d" && [ "$(value "$d")" -le -75000 ] && [ "$(value "$d")" -ge -80000 ]; then
    echo "ok: the reading after it is offset: $d"
else
    echo "FAIL: after the offset write, cat gave '$d'"; fail=1
fi

# anything that is not a command is refused, and the server goes on
if echo nonsense > /dev/sensor0 2>/dev/null; then echo "FAIL: a bad command was accepted"; fail=1; else echo "ok: a bad command is refused"; fi
e=$(cat /dev/sensor0)
line_ok "$e" && [ "$(value "$e")" -lt 0 ] && echo "ok: still serving, offset kept, after the refused write: $e" || { echo "FAIL: after the bad write, cat gave '$e'"; fail=1; }

slay -f sensor > /dev/null 2>&1
sleep 0.3
if [ -e /dev/sensor0 ]; then echo "FAIL: /dev/sensor0 is still there after the server stopped"; fail=1; else echo "ok: /dev/sensor0 goes with the server"; fi
cat sensor.err
exit $fail
