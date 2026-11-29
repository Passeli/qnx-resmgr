#!/bin/sh
# The demonstration, start to end, for a recording: run on the QNX target as
# root, from the folder holding the binaries (the same folder the checks use).
# Each scene prints a heading, runs its commands visibly, then waits
# DEMO_PAUSE seconds (3 by default; 0 for a dry run).
cd "$(dirname "$0")" || exit 2
[ "$(id -u)" = 0 ] || { echo "run this as root"; exit 2; }
pause=${DEMO_PAUSE:-3}
dev=/dev/sensor0

scene() { printf '\n\033[1m== %s\033[0m\n' "$1"; }
show() { printf '\033[2m$ %s\033[0m\n' "$*"; sh -c "$*"; }
wait_scene() { [ "$pause" = 0 ] || sleep "$pause"; }
cleanup() { slay -f supervise > /dev/null 2>&1; slay -f sensor > /dev/null 2>&1; }
trap cleanup EXIT
cleanup

scene "1. Every hand-written C declaration is checked against the QNX headers"
show "./layout | head -4"
show "./layout-check.sh"
wait_scene

scene "2. A driver in safe Rust: the sensor sampled 100 times a second, kept running by supervise"
./supervise -- ./sensor --sim --rate-hz 100 --fault-injection $dev > demo-driver.log 2>&1 &
n=0; while [ ! -e $dev ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done
show "ls -l $dev $dev-stats"
show "cat $dev"
wait_scene

scene "3. Clients wake in poll for each new sample, 10 ms apart"
show "./watch --count 10 $dev"
wait_scene

scene "4. The sampler's deadline record"
show "cat $dev-stats"
wait_scene

scene "5. A typed interface beside the text file: devctl, from Rust and from C"
show "./sensorctl $dev reading"
show "./c_client $dev"
show "echo 'offset_mC -500' > $dev"
show "./sensorctl $dev reading"
show "./sensorctl $dev offset 0"
show "cat $dev"
wait_scene

scene "6. A bad write is refused, with the reason"
show "echo 'nonsense' > $dev || echo \"refused, exit \$?\""
wait_scene

scene "7. Kill the driver mid-run: it comes back, and the client carries on"
./watch --reconnect --count 60 --timeout-ms 3000 $dev > demo-watch.log 2>&1 &
w=$!
sleep 0.3
show "slay -s KILL -f sensor"
wait $w
show "grep -v ' ms  temperature' demo-watch.log"
show "grep supervise demo-driver.log"
wait_scene

scene "8. A panic inside one request fails that request only"
show "echo panic > $dev || echo \"the write failed, exit \$?\""
show "grep -m1 'panicked' demo-driver.log"
show "cat $dev"
show "grep -c 'supervise: started' demo-driver.log"
wait_scene

scene "9. The path goes with the driver"
cleanup
sleep 0.3
show "ls $dev || echo 'gone'"
