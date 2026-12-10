#!/bin/sh
# Runs on the QNX target as root: the sampled sensor under ./supervise, read by
# ./watch --reconnect. The driver is killed with SIGKILL mid-run: supervise
# must start it again, and the client must reconnect within a second and
# finish its readings. Then a panic is injected into one request: that write
# fails, and the same driver goes on serving with no restart. Exit 0 only
# when every check passed.
cd "$(dirname "$0")" || exit 2
[ "$(id -u)" = 0 ] || { echo "run this as root"; exit 2; }
fail=0
ok() { echo "ok: $1"; }
bad() { echo "FAIL: $1"; fail=1; }

./supervise -- ./sensor --sim --rate-hz 100 --fault-injection /dev/sensor0 > supervise.err 2>&1 &
n=0; while [ ! -e /dev/sensor0 ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done
[ -e /dev/sensor0 ] || { echo "FAIL: /dev/sensor0 never appeared"; cat supervise.err; exit 1; }
sleep 0.1

./watch --reconnect --count 100 --timeout-ms 3000 /dev/sensor0 > recover.out 2>&1 &
w=$!
sleep 0.4
# slay's exit status is the number of processes it signalled, not an error;
# the supervise log below shows the kill landed
slay -s KILL -f sensor > /dev/null 2>&1
echo "sent SIGKILL to the driver mid-run"
wait $w
rc=$?
grep "went away\|reconnected" recover.out
tail -1 recover.out
[ $rc = 0 ] && ok "the client finished its 100 readings across the kill" || { bad "watch exited $rc"; tail -5 recover.out; }
gap=$(sed -n 's/.*no reading for \([0-9]*\)\.[0-9] ms.*/\1/p' recover.out | head -1)
[ -n "$gap" ] && [ "$gap" -lt 1000 ] && ok "readings stopped for $gap ms" || bad "the gap was '${gap:-not reported}'"
starts=$(grep -c "supervise: started" supervise.err)
[ "$starts" = 2 ] && ok "supervise started the driver again (2 starts)" || bad "$starts starts"
grep -q "ended after.*signal: 9" supervise.err && ok "supervise saw the SIGKILL" || bad "supervise did not log a SIGKILL end"

# a panic inside one request: that write fails, nothing restarts
if echo panic > /dev/sensor0 2>/dev/null; then bad "the panicking write succeeded"; else ok "the panicking write failed"; fi
grep -q "fault injection: a panic inside a write request" supervise.err && ok "the driver panicked inside the request" || bad "no panic in the driver's log"
sleep 0.05
r=$(cat /dev/sensor0)
echo "$r" | grep -qx 'temperature_mC -\{0,1\}[0-9][0-9]*' && ok "the same driver still serves: $r" || bad "after the panic, cat gave '$r'"
starts=$(grep -c "supervise: started" supervise.err)
[ "$starts" = 2 ] && ok "no restart after the panic (still 2 starts)" || bad "$starts starts after the panic"

slay -f supervise > /dev/null 2>&1; slay -f sensor > /dev/null 2>&1
sleep 0.3
[ -e /dev/sensor0 ] && bad "/dev/sensor0 is still there" || ok "/dev/sensor0 goes with the driver"
echo "--- supervise log"; cat supervise.err
exit $fail
