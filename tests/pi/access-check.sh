#!/bin/sh
# Runs on the QNX target as root, with the users qnxuser and user1: qnxuser is
# in group 2001 (abuild) and user1 is not. A path's mode, owner and group are
# what every open is checked against, as for a file. Exit 0 only when every
# check passed.
cd "$(dirname "$0")" || exit 2
[ "$(id -u)" = 0 ] || { echo "run this as root"; exit 2; }
id qnxuser > /dev/null 2>&1 && id user1 > /dev/null 2>&1 || { echo "needs the users qnxuser and user1"; exit 2; }
fail=0
ok() { echo "ok: $1"; }
bad() { echo "FAIL: $1"; fail=1; }
# from /, which every user may enter, so the only refusal is the device's
as() { u=$1; shift; (cd / && sudo -u "$u" sh -c "$*" 2>&1); }
serve() {
    ./sensor --sim "$@" /dev/sensor0 2> access.err &
    n=0; while [ ! -e /dev/sensor0 ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done
}
unserve() { slay -f sensor > /dev/null 2>&1; n=0; while [ -e /dev/sensor0 ] && [ $n -lt 50 ]; do sleep 0.1; n=$((n+1)); done; }
unserve

# the default: root's to write, everyone's to read
serve
ls -l /dev/sensor0 | grep -q '^nrw-r--r-- .* root  *root ' && ok "by default: rw-r--r-- root root" || bad "default listing: $(ls -l /dev/sensor0)"
r=$(as qnxuser cat /dev/sensor0)
echo "$r" | grep -q '^temperature_mC ' && ok "qnxuser reads: $r" || bad "qnxuser could not read: $r"
r=$(as qnxuser "echo 'offset_mC -100000' > /dev/sensor0")
[ $? != 0 ] && echo "$r" | grep -q "sensor0: Permission denied" && ok "qnxuser's write is refused: $r" || bad "qnxuser's write: '$r'"
cat /dev/sensor0 | grep -q '^temperature_mC [0-9]' && ok "the offset did not change" || bad "the refused write changed the reading: $(cat /dev/sensor0)"
unserve

# group 2001 may write, others only read
serve --access 664:0:2001
ls -l /dev/sensor0 | grep -q '^nrw-rw-r-- .* root  *abuild ' && ok "--access 664:0:2001: rw-rw-r-- root abuild" || bad "listing: $(ls -l /dev/sensor0)"
r=$(as qnxuser "echo 'offset_mC -100000' > /dev/sensor0")
[ $? = 0 ] && ok "qnxuser, in the group, writes the offset" || bad "qnxuser's write: '$r'"
r=$(as user1 cat /dev/sensor0)
echo "$r" | grep -q '^temperature_mC -' && ok "user1 reads the shifted value: $r" || bad "user1 read '$r'"
r=$(as user1 "echo 'offset_mC 0' > /dev/sensor0")
[ $? != 0 ] && echo "$r" | grep -q "sensor0: Permission denied" && ok "user1, outside the group, is refused: $r" || bad "user1's write: '$r'"
r=$(as user1 cat /dev/sensor0)
echo "$r" | grep -q '^temperature_mC -' && ok "the offset stayed" || bad "after user1's write: '$r'"
unserve

# owned by qnxuser, nobody else
serve --access 600:1000:1000
r=$(as qnxuser cat /dev/sensor0)
echo "$r" | grep -q '^temperature_mC ' && ok "600 owned by qnxuser: qnxuser reads" || bad "qnxuser read '$r'"
r=$(as user1 cat /dev/sensor0)
[ $? != 0 ] && echo "$r" | grep -q "sensor0: Permission denied" && ok "user1 cannot even read: $r" || bad "user1 read '$r'"
unserve

# a mode that is not permission bits is refused before serving
./sensor --sim --access 4755 /dev/sensor0 > /dev/null 2>&1
rc=$?
[ $rc = 2 ] && [ ! -e /dev/sensor0 ] && ok "--access 4755 is refused (exit 2), nothing served" || bad "--access 4755: exit $rc"
exit $fail
