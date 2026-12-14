#!/bin/sh
# Runs on the QNX target as root, with the ICM-42688 on /dev/io-spi/spi0/dev0
# lying flat and still: the IMU at 2 kHz through its FIFO. A client asking
# for every sample must get 4000 in order with none lost, at about 2000 a
# second by the part's clock, each about 1 g; the timer that empties the FIFO
# 100 times a second, on a thread at priority 50, must miss no deadline, the
# FIFO must never fill and no
# read of it be refused as misread; the C client must read a batch; and a
# rate the part does not offer must be refused. Exit 0 only when every check passed.
cd "$(dirname "$0")" || exit 2
[ "$(id -u)" = 0 ] || { echo "run this as root"; exit 2; }
fail=0
ok() { echo "ok: $1"; }
bad() { echo "FAIL: $1"; fail=1; }

./imu --rate-hz 300 /dev/imu0 > /dev/null 2>&1
rc=$?
[ $rc = 2 ] && ok "--rate-hz 300, not a rate the part offers, is refused (exit 2)" || bad "--rate-hz 300 exited $rc"

./imu --rate-hz 2000 /dev/imu0 > imu-fifo.err 2>&1 &
n=0; while [ ! -e /dev/imu0 ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done
[ -e /dev/imu0 ] || { echo "FAIL: /dev/imu0 never appeared"; cat imu-fifo.err; exit 1; }
sleep 0.3

# the sampler thread runs above the clients' priority of 10
pidin -p imu | awk '$2 == 2 && $4 == "50r" { found = 1 } END { exit !found }' \
    && ok "the sampler thread runs at priority 50" || bad "the sampler's priority: $(pidin -p imu | awk '$2 == 2')"

# every sample, through DCMD_IMU_BATCH
r=$(./sensorctl /dev/imu0 samples 4000)
echo "$r"
field() { echo "$r" | awk -v k="$1" '{ for (i = 1; i < NF; i++) if ($i == k) print $(i + 1) }'; }
[ "$(field samples)" = 4000 ] && ok "4000 samples came" || bad "samples: '$(field samples)'"
[ "$(field lost)" = 0 ] && ok "none lost" || bad "lost: '$(field lost)'"
field sequence | awk -F'[.][.]' '{ exit !($2 - $1 == 3999) }' && ok "their numbers run without a gap" || bad "sequence: '$(field sequence)'"
field part_hz | awk '{ exit !($1 > 1900 && $1 < 2100) }' && ok "about 2000 a second by the part's clock" || bad "part_hz: '$(field part_hz)'"
field wall_hz | awk '{ exit !($1 > 1900 && $1 < 2100) }' && ok "about 2000 a second by the Pi's clock" || bad "wall_hz: '$(field wall_hz)'"
field accel_g | awk -F'[.][.]' '{ exit !($1 > 0.9 && $2 < 1.1) }' && ok "every sample about 1 g at rest" || bad "accel_g: '$(field accel_g)'"

st=$(cat /dev/imu0-stats)
echo "$st"
echo "$st" | grep -q "period_us 10000 " && ok "the FIFO is emptied every 10 ms" || bad "stats: '$st'"
echo "$st" | grep -q " missed 0 " && ok "no tick missed its deadline" || bad "stats: '$st'"

c=$(./c_client /dev/imu0 batch)
echo "$c"
echo "$c" | awk '{ exit !($1 == "count" && $2 == 40 && $3 == "lost" && $4 == 0 && $9 == "span_us" && $10 > 18000 && $10 < 21000 && $11 == "accel_z_ug" && $12 > 900000 && $12 < 1100000) }' \
    && ok "the C client reads the latest 40 samples, 0.5 ms apart, none lost" || bad "c_client gave '$c'"

./watch --count 50 --timeout-ms 1000 /dev/imu0 > imu-fifo-watch.out 2>&1 \
    && ok "poll woke for 50 new samples on the text file" || bad "watch: $(tail -1 imu-fifo-watch.out)"
grep -q "filled" imu-fifo.err && bad "the FIFO filled: $(grep filled imu-fifo.err | head -1)" || ok "the FIFO never filled"
grep -qE "header|timestamp" imu-fifo.err && bad "a FIFO read was misread: $(grep -E 'header|timestamp' imu-fifo.err | head -1)" || ok "no FIFO read was misread"

slay -f imu > /dev/null 2>&1
sleep 0.3
[ -e /dev/imu0 ] && bad "/dev/imu0 is still there" || ok "/dev/imu0 goes with the driver"
echo "--- driver log"; cat imu-fifo.err
exit $fail
