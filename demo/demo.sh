#!/bin/sh
# The demonstration, start to end, for a recording: run on the QNX target as
# root, from the folder holding the binaries (the same folder the checks use),
# with the ICM-42688 IMU on /dev/io-spi/spi0/dev0. Each scene prints a heading,
# runs its commands visibly, then waits DEMO_PAUSE seconds (3 by default; 0
# for a dry run). Scene 4 asks for the board to be tilted, and gives
# DEMO_TILT seconds (5 by default) of samples to do it in. Scene 12 runs four
# busy loops for a few seconds. Scene 11 maps the IMU as the user qnxuser,
# who must exist.
cd "$(dirname "$0")" || exit 2
[ "$(id -u)" = 0 ] || { echo "run this as root"; exit 2; }
pause=${DEMO_PAUSE:-3}
tilt=${DEMO_TILT:-5}
dev=/dev/imu0

scene() { printf '\n\033[1m== %s\033[0m\n' "$1"; }
show() { printf '\033[2m$ %s\033[0m\n' "$*"; sh -c "$*"; }
# Writes one word to the device, as `echo` does, and prints the error a
# refused write gets, without the shell's "sh: line 1: echo: write error:".
write() {
    printf '\033[2m$ echo %s > %s\033[0m\n' "$1" "$dev"
    if err=$(sh -c "echo '$1' > $dev" 2>&1); then
        echo "written"
    else
        echo "the write failed: ${err##*write error: }"
    fi
}
wait_scene() { [ "$pause" = 0 ] || sleep "$pause"; }
spin=""
cleanup() {
    [ -n "$spin" ] && kill $spin > /dev/null 2>&1
    spin=""
    slay -f supervise > /dev/null 2>&1
    slay -f imu > /dev/null 2>&1
}
trap cleanup EXIT
cleanup

scene "1. Every hand-written C declaration is checked against the QNX headers"
show "./layout | head -4"
show "./layout-check.sh"
wait_scene

scene "2. A driver in safe Rust: a real IMU on SPI, sampled 100 times a second, kept running by supervise"
./supervise -- ./imu --rate-hz 100 --fault-injection $dev > demo-driver.log 2>&1 &
n=0; while [ ! -e $dev ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done
show "ls -l $dev $dev-stats"
show "cat $dev"
wait_scene

scene "3. Clients wake in poll for each new sample, 10 ms apart"
show "./watch --count 10 $dev"
wait_scene

scene "4. Tilt the board: gravity moves between the axes"
show "./watch --count $((tilt * 100)) $dev | awk 'NR % 25 == 1'"
wait_scene

scene "5. The sampler's deadline record"
show "cat $dev-stats"
wait_scene

scene "6. A typed interface beside the text file: devctl, from Rust and from C"
show "./sensorctl $dev imu"
show "./c_client $dev imu"
wait_scene

scene "7. Calibration by writing to the file: the gyroscope's bias taken off"
show "cat $dev"
show "echo zero_gyro > $dev"
show "sleep 0.7; cat $dev"
write nonsense
wait_scene

scene "8. Kill the driver mid-run: it comes back, and the client carries on"
./watch --reconnect --count 60 --timeout-ms 3000 $dev > demo-watch.log 2>&1 &
w=$!
sleep 0.3
show "slay -s KILL -f imu"
wait $w
show "grep -v ' ms  temp_c' demo-watch.log"
show "grep supervise demo-driver.log"
wait_scene

scene "9. A panic inside one request fails that request only"
write panic
show "grep -m1 'panicked' demo-driver.log"
show "cat $dev"
show "grep -c 'supervise: started' demo-driver.log"
wait_scene

scene "10. Every sample at 2 kHz: the FIFO, emptied by a thread above the clients"
cleanup
sleep 0.3
./imu --rate-hz 2000 $dev > demo-fifo.log 2>&1 &
n=0; while [ ! -e $dev ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done
sleep 0.5
show "pidin -p imu"
show "./sensorctl $dev samples 4000"
show "./c_client $dev batch"
wait_scene

scene "11. The latest sample from memory: a client maps the driver's page, no message sent"
show "on -u qnxuser ./c_client $dev mapped"
show "on -u qnxuser ./sensorctl $dev mapped"
show "./sensorctl $dev mapped-time 2"
show "./c_client $dev refusals"
wait_scene

scene "12. Four busy loops at the clients' priority: the sampler keeps its schedule"
printf '\033[2m$ %s\033[0m\n' "for k in 1 2 3 4; do on -p 10 sh -c 'while :; do :; done' & done"
for k in 1 2 3 4; do
    on -p 10 sh -c 'while :; do :; done' &
    spin="$spin $!"
done
sleep 1
show "on -p 30 ./sensorctl $dev samples 4000"
kill $spin
spin=""
show "cat $dev-stats"
wait_scene

scene "13. The path goes with the driver"
cleanup
sleep 0.3
show "ls $dev 2>/dev/null || echo \"$dev is gone\""
