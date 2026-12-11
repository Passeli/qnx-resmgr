#!/bin/sh
# Runs on the QNX target as root, with the ICM-42688 on /dev/io-spi/spi0/dev0
# lying flat and still: mapped paths, whose record a client reads from memory
# with no message.
# - ./mapped stores as fast as one thread can, every word of a record the
#   store's count; a C reader and a Rust reader, other processes and not
#   root, must never copy a record whose words differ.
# - The real IMU at 2 kHz: the mapped sample is about 1 g and advances, it
#   is the devctl sample when their sequences are the same, and a mapped read
#   is timed against a devctl request.
# - Mappings to write, to execute, past the page, or through a write-only
#   open are refused, and a plain path still cannot be mapped.
# Needs the qnxuser account. Exit 0 only when every check passed.
cd "$(dirname "$0")" || exit 2
[ "$(id -u)" = 0 ] || { echo "run this as root"; exit 2; }
fail=0
ok() { echo "ok: $1"; }
bad() { echo "FAIL: $1"; fail=1; }
wait_for() { n=0; while [ ! -e "$1" ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done; [ -e "$1" ]; }
user=qnxuser

# --- torn reads, across processes
./mapped /dev/mapped > mapped.err 2>&1 &
wait_for /dev/mapped || { echo "FAIL: /dev/mapped never appeared"; cat mapped.err; exit 1; }
on -u $user ./c_client /dev/mapped torn 3 > torn-c.out 2>&1 &
c=$!
on -u $user ./sensorctl /dev/mapped torn 3 > torn-rust.out 2>&1
rr=$?
wait $c
rc=$?
tc=$(cat torn-c.out); tr=$(cat torn-rust.out)
echo "C:    $tc"
echo "Rust: $tr"
[ $rc = 0 ] && echo "$tc" | awk '{ exit !($1 == "reads" && $2 > 100000 && $4 == 0 && $10 > $8) }' \
    && ok "the C reader, as $user, copied over 100,000 records, none torn, while the count went on" \
    || bad "the C reader: '$tc'"
[ $rr = 0 ] && echo "$tr" | awk '{ exit !($1 == "reads" && $2 > 100000 && $4 == 0 && $10 > $8) }' \
    && ok "the Rust reader, as $user, copied over 100,000 records, none torn, while the count went on" \
    || bad "the Rust reader: '$tr'"
r=$(./c_client /dev/mapped refusals)
echo "refusals: $r"
echo "$r" | grep -q "^write EACCES mprotect [A-Z]* exec EACCES two_pages ENXIO offset ENXIO write_only_open [-a-zA-Z]*$" \
    && ! echo "$r" | grep -q allowed \
    && ok "mappings to write, to make writable, to execute, past the page and at an offset are refused" \
    || bad "refusals: '$r'"
slay -f mapped > /dev/null 2>&1

# --- the IMU
./imu --rate-hz 2000 /dev/imu0 > imu-mmap.err 2>&1 &
wait_for /dev/imu0 || { echo "FAIL: /dev/imu0 never appeared"; cat imu-mmap.err; exit 1; }
sleep 0.3
for who in c_client sensorctl; do
    s=$(on -u $user ./$who /dev/imu0 mapped)
    echo "$who: $s"
    echo "$s" | awk '{
        if (NF != 12 || $1 != "temp_mc" || $3 != "accel_ug" || $11 != "sequence") exit 1
        g = sqrt($4 * $4 + $5 * $5 + $6 * $6) / 1e6; exit !(g > 0.9 && g < 1.1 && $12 > 0) } END { if (NR != 1) exit 1 }' \
        && ok "$who, as $user, maps the IMU and reads a sample at rest" || bad "$who mapped gave '$s'"
done
t=$(./sensorctl /dev/imu0 mapped-time 3)
echo "$t"
echo "$t" | awk '{
    split($14, q, "\\.\\."); exit !($1 == "reads" && $2 > 0 && $4 == 0 && $10 > 100 && $12 == 0 && q[2] - q[1] > 5000) }' \
    && ok "for 3 s every mapped read had a sample, the sequence went on, and over 100 matched devctl's sample of the same sequence exactly" \
    || bad "mapped-time: '$t'"
ns=$(echo "$t" | awk '{ print $6 }'); us=$(echo "$t" | awk '{ print $8 }')
echo "a mapped read takes $ns ns, a DCMD_IMU_SAMPLE request $us us (medians)"
r=$(./c_client /dev/imu0 refusals)
echo "refusals: $r"
# root may open the IMU for writing, so here the mmap itself must refuse
echo "$r" | grep -q "^write EACCES mprotect [A-Z]* exec EACCES two_pages ENXIO offset ENXIO write_only_open E[A-Z]*$" \
    && ok "the IMU refuses the same, and a read mapping through an open for writing only" \
    || bad "IMU refusals: '$r'"
p=$(./c_client /dev/imu0-stats mapped 2>&1)
echo "$p"
echo "$p" | grep -q "mmap: No such device or address" && ok "a plain path still cannot be mapped" || bad "the stats path: '$p'"
slay -f imu > /dev/null 2>&1
sleep 0.3
[ -e /dev/imu0 ] && bad "/dev/imu0 is still there" || ok "/dev/imu0 goes with the driver"
exit $fail
