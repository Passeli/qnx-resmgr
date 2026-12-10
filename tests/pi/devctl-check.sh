#!/bin/sh
# Runs on the QNX target as root: serves the simulated demonstration sensor
# sampled at 100 Hz and drives its devctl interface from Rust (./sensorctl) and
# from C (./c_client); checks the typed and text sides agree, and that a path
# with no devctl commands refuses them. Exit 0 only when every check passed.
cd "$(dirname "$0")" || exit 2
[ "$(id -u)" = 0 ] || { echo "run this as root"; exit 2; }
fail=0
ok() { echo "ok: $1"; }
bad() { echo "FAIL: $1"; fail=1; }
field() { echo "$1" | tr ' ' '\n' | grep -A1 -x "$2" | tail -1; }

./sensor --sim --rate-hz 100 /dev/sensor0 > devctl.err 2>&1 &
./hello /dev/hello > hello.err 2>&1 &
n=0; while { [ ! -e /dev/sensor0 ] || [ ! -e /dev/hello ]; } && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done
[ -e /dev/sensor0 ] && [ -e /dev/hello ] || { echo "FAIL: the paths never appeared"; cat devctl.err hello.err; exit 1; }
sleep 0.1

a=$(./sensorctl /dev/sensor0 reading) || bad "sensorctl reading exited non-zero"
echo "rust: $a"
sleep 0.05
b=$(./sensorctl /dev/sensor0 reading)
s1=$(field "$a" sequence); s2=$(field "$b" sequence)
[ -n "$s1" ] && [ -n "$s2" ] && [ "$s2" -gt "$s1" ] && ok "the sequence advances with the sampler: $s1 then $s2" || bad "sequence $s1 then $s2"

./sensorctl /dev/sensor0 offset -100000 && ok "the offset is set through devctl" || bad "the offset devctl was refused"
c=$(./sensorctl /dev/sensor0 reading)
[ "$(field "$c" offset_mc)" = -100000 ] && [ "$(field "$c" millicelsius)" -lt 0 ] && ok "the typed reading carries it: $c" || bad "after the offset: $c"
t=$(cat /dev/sensor0)
v=$(echo "$t" | cut -d' ' -f2)
[ "$v" -lt -70000 ] && ok "the text file shows the same offset: $t" || bad "the text file gave '$t'"
echo "offset_mC 0" > /dev/sensor0
[ "$(field "$(./sensorctl /dev/sensor0 reading)" offset_mc)" = 0 ] && ok "an offset written as text reaches the typed side" || bad "the text offset did not reach devctl"

d=$(./c_client /dev/sensor0) && ok "the C client reads it: $d" || bad "c_client: $d"
[ "$(field "$d" offset_mc)" = 0 ] && [ "$(field "$d" sequence)" -gt "$s2" ] || bad "the C client's reading does not match: $d"

st=$(./sensorctl /dev/sensor0 stats) || bad "sensorctl stats exited non-zero"
echo "stats: $st"
[ "$(field "$st" period_us)" = 10000 ] && [ "$(field "$st" ticks)" -gt 0 ] && ok "the deadline record comes through devctl" || bad "stats gave '$st'"

e=$(./sensorctl /dev/hello reading 2>&1) && bad "a path with no devctl commands answered: $e" || {
    echo "$e" | grep -q "Inappropriate I/O control operation" && ok "a path with no devctl commands refuses them: ENOTTY" || bad "/dev/hello refused with '$e'"
}

slay -f sensor > /dev/null 2>&1; slay -f hello > /dev/null 2>&1
sleep 0.3
[ -e /dev/sensor0 ] || [ -e /dev/hello ] && bad "a path is still there after the servers stopped" || ok "the paths go with the servers"
exit $fail
