#!/bin/sh
# Runs on the QNX target as root, with the ICM-42688 IMU on
# /dev/io-spi/spi0/dev0: serves the IMU at 2 kHz on the server's one thread,
# loads every core with four busy loops at priority 10, and has two clients at
# 10 ask for the largest reply back to back. A client at priority 30 must then
# be answered within 1 ms every time: QNX receives requests in priority order
# and raises the server's thread to the priority of a more urgent client as
# soon as it sends ("Priority inheritance and messages" in the System
# Architecture guide), so the request in progress finishes ahead of the busy
# loops. The same client at 10 is the control: it
# must wait longer than 1 ms at times, or the load did not load.
# Exit 0 only when every check passed.
cd "$(dirname "$0")" || exit 2
[ "$(id -u)" = 0 ] || { echo "run this as root"; exit 2; }
fail=0
slay -f imu > /dev/null 2>&1

./imu --rate-hz 2000 /dev/imu0 > priority.err 2>&1 &
imu=$!
n=0; while [ ! -e /dev/imu0 ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done
[ -e /dev/imu0 ] || { echo "FAIL: /dev/imu0 never appeared"; cat priority.err; exit 1; }

spin=""
for k in 1 2 3 4; do on -p 10 sh -c 'while :; do :; done' & spin="$spin $!"; done
on -p 10 ./sensorctl /dev/imu0 time 14 0 batch > low1.out 2>&1 & l1=$!
on -p 10 ./sensorctl /dev/imu0 time 14 0 batch > low2.out 2>&1 & l2=$!
sleep 1
control=$(on -p 10 ./sensorctl /dev/imu0 time 5 1 imu)
high=$(on -p 30 ./sensorctl /dev/imu0 time 5 1 imu)
wait $l1 $l2
kill $spin
kill $imu

field() { echo "$1" | tr ' ' '\n' | grep -A1 -x "$2" | tail -1; }
echo "client at 10 (control): $control"
echo "client at 30:            $high"
echo "clients at 10, largest replies: $(cat low1.out) / $(cat low2.out)"
low=$(( $(field "$(cat low1.out)" requests) + $(field "$(cat low2.out)" requests) ))
[ "$low" -gt 1000 ] 2>/dev/null && echo "ok: the clients at 10 were answered $low times meanwhile" || { echo "FAIL: the clients at 10 got $low answers"; fail=1; }
[ "$(field "$control" over_1ms)" -gt 0 ] 2>/dev/null && echo "ok: the load held up the control $(field "$control" over_1ms) times past 1 ms" || { echo "FAIL: the control never waited past 1 ms: the load did not load"; fail=1; }
n=$(field "$high" requests); max=$(field "$high" us_max)
[ "$n" -gt 1000 ] 2>/dev/null && [ "$max" -lt 1000 ] 2>/dev/null && [ "$(field "$high" over_1ms)" = 0 ] \
  && echo "ok: the client at 30 was answered within $max us, $n times" || { echo "FAIL: the client at 30: $high"; fail=1; }
exit $fail
