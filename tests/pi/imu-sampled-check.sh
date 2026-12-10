#!/bin/sh
# Runs on the QNX target as root, with the ICM-42688 on /dev/io-spi/spi0/dev0
# lying flat and still: the real IMU sampled at 100 Hz under ./supervise. A
# poll client must see each new sample; the deadline record, the devctl
# sample and the gyroscope's zeroing must hold; the driver is killed mid-run
# and must come back with the client reconnecting; a panic in one request
# must fail only that write. Exit 0 only when every check passed.
cd "$(dirname "$0")" || exit 2
[ "$(id -u)" = 0 ] || { echo "run this as root"; exit 2; }
fail=0
ok() { echo "ok: $1"; }
bad() { echo "FAIL: $1"; fail=1; }

./supervise -- ./imu --rate-hz 100 --fault-injection /dev/imu0 > imu-supervise.err 2>&1 &
n=0; while [ ! -e /dev/imu0 ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done
[ -e /dev/imu0 ] || { echo "FAIL: /dev/imu0 never appeared"; cat imu-supervise.err; exit 1; }
sleep 0.2

# poll wakes for every new sample
./watch --count 50 --timeout-ms 1000 /dev/imu0 > imu-watch.out 2>&1
rc=$?
tail -2 imu-watch.out
[ $rc = 0 ] && ok "poll woke for 50 new samples" || bad "watch exited $rc"

st=$(cat /dev/imu0-stats)
echo "$st"
echo "$st" | grep -q "period_us 10000 " && ok "the deadline record says a 10 ms period" || bad "stats: '$st'"
missed=$(echo "$st" | sed -n 's/.*missed \([0-9]*\).*/\1/p')
[ "$missed" = 0 ] && ok "no tick missed its deadline" || bad "missed '$missed'"

# the devctl sample: about 1 g in all, in µg
d=$(./sensorctl /dev/imu0 imu)
echo "$d"
echo "$d" | awk '{
    if (NF != 12 || $1 != "temp_mc" || $3 != "accel_ug" || $7 != "gyro_mdps" || $11 != "sequence") exit 1
    g = sqrt($4 * $4 + $5 * $5 + $6 * $6) / 1e6; exit !(g > 0.9 && g < 1.1 && $12 > 0) } END { if (NR != 1) exit 1 }' \
    && ok "DCMD_IMU_SAMPLE gives a sample at rest with its tick" || bad "devctl gave '$d'"
c=$(./c_client /dev/imu0 imu)
echo "$c"
echo "$c" | grep -q '^temp_mc -\{0,1\}[0-9]* accel_ug .* gyro_mdps .* sequence [1-9][0-9]*$' \
    && ok "the C client reads the same command" || bad "c_client gave '$c'"

# zeroing the gyroscope takes its bias off. One sample's rate varies by about
# 0.4 deg/s at rest, so the check is on the mean of 20 samples, a tick apart;
# it must fail before the zeroing, or a pass after it proves nothing.
mean20() {
    for i in $(seq 20); do cat /dev/imu0; sleep 0.01; done | awk '
        { if (NF != 10 || $7 != "gyro_dps") bad = 1; for (i = 8; i <= 10; i++) s[i] += $i }
        END { if (bad || NR != 20) exit 1; printf "%.3f %.3f %.3f\n", s[8] / NR, s[9] / NR, s[10] / NR }'
}
still() { echo "$1" | awk '{ if (NF != 3) exit 1; for (i = 1; i <= 3; i++) if ($i > 0.2 || $i < -0.2) exit 1 } END { if (NR != 1) exit 1 }'; }
before=$(mean20) || before=""
echo "before zero_gyro, the mean of 20: gyro_dps $before"
[ -n "$before" ] && ! still "$before" && ok "before zero_gyro the bias shows: an axis averages 0.2 deg/s or more" \
    || bad "before zero_gyro the mean was '$before': the check below would prove nothing"
echo zero_gyro > /dev/imu0 && ok "zero_gyro is accepted" || bad "zero_gyro was refused"
sleep 0.7    # the bias is the mean of the next 50 ticks
after=$(mean20) || after=""
echo "after zero_gyro, the mean of 20:  gyro_dps $after"
still "$after" && ok "after zero_gyro each axis averages under 0.2 deg/s" || bad "after zero_gyro the mean was '$after'"
st=$(cat /dev/imu0-stats)
echo "$st" | grep -q " missed 0 " && ok "zeroing held up no tick (missed 0)" || bad "after zeroing: '$st'"
if echo spin > /dev/imu0 2>/dev/null; then bad "an unknown command was accepted"; else ok "an unknown command is refused"; fi
echo reset_gyro > /dev/imu0

# a sensor that resets (as on a brief loss of power) comes back with its
# sensors off and its output still: the driver must see that and turn it on
echo sensor_reset > /dev/imu0 && ok "the sensor was reset under the driver" || bad "sensor_reset was refused"
sleep 0.3
grep -q "has not changed for 3 ticks .*turning it on again" imu-supervise.err \
    && ok "the driver saw the sensor's output stop" || bad "the driver did not report the stopped sensor"
./watch --count 20 --timeout-ms 1000 /dev/imu0 > imu-reset-watch.out 2>&1 \
    && ok "after the reset, poll woke for 20 new samples" || { bad "after the reset: $(tail -1 imu-reset-watch.out)"; }

# killed mid-run: supervise brings it back, the client reconnects
./watch --reconnect --count 100 --timeout-ms 3000 /dev/imu0 > imu-recover.out 2>&1 &
w=$!
sleep 0.4
# slay's exit status is the number of processes it signalled, not an error
slay -s KILL -f imu > /dev/null 2>&1
echo "sent SIGKILL to the driver mid-run"
wait $w
rc=$?
grep "went away\|reconnected" imu-recover.out
[ $rc = 0 ] && ok "the client finished its 100 samples across the kill" || { bad "watch --reconnect exited $rc"; tail -5 imu-recover.out; }
starts=$(grep -c "supervise: started" imu-supervise.err)
[ "$starts" = 2 ] && ok "supervise started the driver again (2 starts)" || bad "$starts starts"

# a panic in one request fails that write only
if echo panic > /dev/imu0 2>/dev/null; then bad "the panicking write succeeded"; else ok "the panicking write failed"; fi
sleep 0.05
r=$(cat /dev/imu0)
echo "$r" | grep -q '^temp_c ' && ok "the same driver still serves: $r" || bad "after the panic, cat gave '$r'"
starts=$(grep -c "supervise: started" imu-supervise.err)
[ "$starts" = 2 ] && ok "no restart after the panic (still 2 starts)" || bad "$starts starts after the panic"

slay -f supervise > /dev/null 2>&1; slay -f imu > /dev/null 2>&1
sleep 0.3
[ -e /dev/imu0 ] && bad "/dev/imu0 is still there" || ok "/dev/imu0 goes with the driver"
echo "--- supervise log"; cat imu-supervise.err
exit $fail
