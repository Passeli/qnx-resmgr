#!/bin/sh
# Runs on the QNX target as root: serves the simulated demonstration sensor
# sampled by a timer at 100 Hz, waits for 50 new readings with ./watch (poll),
# reads the sampler's deadline record and stops the server; has ./ticker's own
# thread change a path while ./watch polls it; then serves the sensor under
# /dev/sensors/ and lists that as a directory. Exit 0 only when
# every check passed.
cd "$(dirname "$0")" || exit 2
[ "$(id -u)" = 0 ] || { echo "run this as root"; exit 2; }
fail=0

./sensor --sim --rate-hz 100 /dev/sensor0 > sampled.err 2>&1 &
n=0; while [ ! -e /dev/sensor0-stats ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done
[ -e /dev/sensor0-stats ] || { echo "FAIL: /dev/sensor0-stats never appeared"; cat sampled.err; exit 1; }

# each of 50 polls must wake for a new reading, within 2 s
./watch --count 50 /dev/sensor0 > watch.out 2>&1
rc=$?
tail -1 watch.out
if [ $rc = 0 ]; then echo "ok: poll woke for 50 new readings"; else echo "FAIL: watch exited $rc"; sed -n 1,5p watch.out; fail=1; fi
# 50 samples at 100 Hz take about 500 ms
ms=$(tail -1 watch.out | sed -n 's/.* in \([0-9]*\)\.[0-9] ms.*/\1/p')
if [ -n "$ms" ] && [ "$ms" -ge 400 ] && [ "$ms" -le 1000 ]; then echo "ok: 50 readings in $ms ms"; else echo "FAIL: 50 readings took '${ms:-?}' ms"; fail=1; fi

stats=$(cat /dev/sensor0-stats)
echo "stats: $stats"
field() { echo "$stats" | tr ' ' '\n' | grep -A1 -x "$1" | tail -1; }
[ "$(field period_us)" = 10000 ] && echo "ok: the period is 10 ms" || { echo "FAIL: period_us $(field period_us)"; fail=1; }
[ "$(field ticks)" -ge 50 ] 2>/dev/null && echo "ok: $(field ticks) ticks" || { echo "FAIL: ticks $(field ticks)"; fail=1; }
[ "$(field missed)" = 0 ] && echo "ok: no tick missed its deadline" || { echo "FAIL: $(field missed) ticks missed"; fail=1; }

slay -f sensor > /dev/null 2>&1
sleep 0.3
if [ -e /dev/sensor0 ] || [ -e /dev/sensor0-stats ]; then echo "FAIL: a path is still there after the server stopped"; fail=1; else echo "ok: both paths go with the server"; fi
cat sampled.err

# a plain thread of the driver's own says the content changed, with no pulse:
# each of 50 polls must still wake for a new tick
./ticker /dev/ticker > sampled.err 2>&1 &
n=0; while [ ! -e /dev/ticker ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done
./watch --count 50 /dev/ticker > watch.out 2>&1
rc=$?
tail -1 watch.out
if [ $rc = 0 ]; then echo "ok: poll woke for 50 ticks changed from another thread"; else echo "FAIL: watch on /dev/ticker exited $rc"; sed -n 1,5p watch.out; fail=1; fi
slay -f ticker > /dev/null 2>&1
sleep 0.3
cat sampled.err

# one server's paths under a common prefix list as a directory, with no
# directory code: the path manager answers for it
./sensor --sim --rate-hz 100 /dev/sensors/temp0 > sampled.err 2>&1 &
n=0; while [ ! -e /dev/sensors/temp0-stats ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done
names=$(echo $(ls /dev/sensors))
[ "$names" = "temp0 temp0-stats" ] && echo "ok: ls /dev/sensors lists $names" || { echo "FAIL: ls /dev/sensors: '$names'"; fail=1; }
ls -ld /dev/sensors | grep -q '^d' && echo "ok: /dev/sensors is a directory" || { echo "FAIL: $(ls -ld /dev/sensors)"; fail=1; }
grep -q temperature_mC /dev/sensors/temp0 && echo "ok: /dev/sensors/temp0 reads" || { echo "FAIL: /dev/sensors/temp0 did not read"; fail=1; }
slay -f sensor > /dev/null 2>&1
sleep 0.3
[ -e /dev/sensors ] && { echo "FAIL: /dev/sensors is still there after the server stopped"; fail=1; } || echo "ok: the directory goes with the server"
exit $fail
