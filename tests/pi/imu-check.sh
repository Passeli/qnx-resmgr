#!/bin/sh
# Runs on the QNX target as root, with an ICM-42688 on /dev/io-spi/spi0/dev0
# (SCLK pin 23, MOSI pin 19, MISO pin 21, CS pin 24) lying flat and still:
# prints five samples, then serves /dev/imu0 and reads it. Each sample must
# show about 1 g in all (0.9 to 1.1) and under 10 deg/s on every axis.
# Exit 0 only when every check passed.
cd "$(dirname "$0")" || exit 2
[ "$(id -u)" = 0 ] || { echo "run this as root"; exit 2; }
fail=0

# One sample line: 1 g in all, the board at rest.
at_rest() {
    echo "$1" | awk '{
        if (NF != 10 || $1 != "temp_c" || $3 != "accel_g" || $7 != "gyro_dps") exit 1
        g = sqrt($4 * $4 + $5 * $5 + $6 * $6)
        still = ($8 < 10 && $8 > -10 && $9 < 10 && $9 > -10 && $10 < 10 && $10 > -10)
        exit !(g > 0.9 && g < 1.1 && still)
    } END { if (NR != 1) exit 1 }'
}

out=$(./imu --print 2>&1); rc=$?
echo "$out"
[ $rc = 0 ] || { echo "FAIL: imu --print exited $rc"; exit 1; }
echo "$out" | while IFS= read -r line; do at_rest "$line" || { echo "FAIL: not a sample at rest: $line"; exit 1; }; done || fail=1
n=$(echo "$out" | grep -c '^temp_c')
[ "$n" = 5 ] && echo "ok: five samples, each about 1 g and still" || { echo "FAIL: $n sample lines"; fail=1; }

./imu /dev/imu0 > imu.err 2>&1 &
k=0; while [ ! -e /dev/imu0 ] && [ $k -lt 50 ]; do sleep 0.1; k=$((k+1)); done
[ -e /dev/imu0 ] || { echo "FAIL: /dev/imu0 never appeared"; cat imu.err; exit 1; }
a=$(cat /dev/imu0); b=$(cat /dev/imu0)
echo "$a"; echo "$b"
at_rest "$a" && at_rest "$b" && echo "ok: two reads of /dev/imu0 give samples at rest" || { echo "FAIL: /dev/imu0 gave '$a' / '$b'"; fail=1; }
[ "$a" != "$b" ] && echo "ok: each read is a fresh sample" || { echo "FAIL: two reads gave the same line"; fail=1; }

slay -f imu > /dev/null 2>&1
sleep 0.3
[ -e /dev/imu0 ] && { echo "FAIL: /dev/imu0 is still there after the server stopped"; fail=1; } || echo "ok: /dev/imu0 goes with the server"
cat imu.err
exit $fail
