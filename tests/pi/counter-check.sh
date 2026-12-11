#!/bin/sh
# Runs on the QNX target as root beside ./counter (examples/counter.rs): the
# example does what its comment shows. Exit 0 only when every check passed.
cd "$(dirname "$0")" || exit 2
[ "$(id -u)" = 0 ] || { echo "run this as root"; exit 2; }
fail=0
ok() { echo "ok: $1"; }
bad() { echo "FAIL: $1"; fail=1; }
slay -f counter > /dev/null 2>&1
./counter &
n=0; while [ ! -e /dev/counter ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done
a=$(cat /dev/counter); b=$(cat /dev/counter)
[ "$a $b" = "1 2" ] && ok "two reads count 1, 2" || bad "two reads gave '$a $b'"
echo 100 > /dev/counter && c=$(cat /dev/counter)
[ "$c" = 101 ] && ok "after writing 100 the next read is 101" || bad "after writing 100: '$c'"
# through cat: the shell's own echo may fail with no message (ksh, QNX's /bin/sh)
r=$(echo x | cat 2>&1 > /dev/counter); rc=$?
[ $rc != 0 ] && echo "$r" | grep -q "Invalid argument" && ok "a write of 'x' is refused: $r" || bad "writing x: exit $rc, '$r'"
slay -f counter > /dev/null 2>&1
n=0; while [ -e /dev/counter ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done
[ -e /dev/counter ] && bad "/dev/counter is still there" || ok "/dev/counter goes with the example"
exit $fail
