#!/bin/bash
# vm-rngcheck.sh - exercise the installed rngd, rngtest and randstat on the test VM, for the packaging rehearsal
#
# 20261208 - Created by Claude (claude.ai, Anthropic) - scottfk
#
# Usage (as root on the VM): vm-rngcheck.sh OUTFILE
#
# Runs the same steps whichever build of sys-apps/rng-tools is installed (C 6.17
# or rng-tools-rs), with hydra's configuration (Gentoo's /etc/conf.d/rngd, all
# defaults; rngd in the default runlevel): the installed files and the libraries
# they need, the service started, restarted and stopped through OpenRC, its
# process, pid file, open files and log messages, the kernel's write wakeup
# threshold it sets, rngd in the foreground with the real /dev/random (debug,
# test mode, one source at a time, dropping privileges), rngtest on fixed input,
# and randstat. What depends on timing (counts of repeated lines, rates, pids)
# is reduced to its shape, so two runs can be diffed.

set -u
out=$1
# metalog's: "Dec 08 13:50:31 [rngd] message".
log=/var/log/everything/current
thr=/proc/sys/kernel/random/write_wakeup_threshold

shape() {
	sed -E -e 's/[0-9]+(\.[0-9]+)?/N/g' -e 's/ +/ /g'
}

# Lines since the mark, rngd's, without the timestamp.
log_since() {
	tail -n +"$(($1 + 1))" $log | grep -F '[rngd]' | sed -E 's/^[A-Z][a-z]{2} [ 0-9]{2} [0-9:]{8} //'
}

# A foreground rngd for $1 seconds with the rest as arguments: exit status, then
# its output's distinct lines in first-seen order.
fg() {
	local t=$1
	shift
	echo "-- rngd $*"
	timeout -s TERM "$t" rngd "$@" >/tmp/rngcheck.out 2>&1
	echo "exit $?"
	shape </tmp/rngcheck.out | awk '!seen[$0]++'
}

# Fixed, random-looking input: AES-128-CTR of zeros under a fixed key.
fixed() {
	openssl enc -aes-128-ctr -K 000102030405060708090a0b0c0d0e0f -iv 0 -nosalt -in /dev/zero 2>/dev/null | head -c "$1"
}

{
	echo "== versions"
	rngd --version
	echo "exit $?"
	rngtest --version
	echo "exit $?"
	echo "== installed files"
	qlist sys-apps/rng-tools | grep -v '/usr/share/doc/' | sort | while read -r f; do
		stat -c '%A %U:%G %n' "$f"
	done
	echo "== libraries"
	for f in /usr/sbin/rngd /usr/bin/rngtest /usr/bin/randstat; do
		echo "$f: $(scanelf -qn "$f" | awk '{print $1}')"
	done
	echo "== conf.d"
	grep -v '^#' /etc/conf.d/rngd | grep -v '^$'
	echo "== hardware"
	ls -l /dev/hwrng | awk '{print $1, $3, $4, $NF}'
	cat /sys/class/misc/hw_random/rng_available /sys/class/misc/hw_random/rng_current
	grep -o -w -E 'rdrand|rdseed|aes' /proc/cpuinfo | sort -u | tr '\n' ' '
	echo
	echo "== rngd -l"
	rngd -l
	echo "exit $?"

	rc-service rngd stop >/dev/null 2>&1
	echo 256 >$thr
	mark=$(wc -l <$log)

	echo "== start"
	rc-service rngd start 2>&1 | sed 's/\x1b\[[0-9;]*[A-Za-z]//g'
	echo "exit ${PIPESTATUS[0]}"
	sleep 2
	pid=$(cat /run/rngd.pid)
	echo "== process"
	ps -o user=,group=,args= -p "$pid"
	grep -E '^(Uid|Gid|Groups|Cap(Inh|Prm|Eff|Bnd|Amb)|NoNewPrivs|Seccomp):' /proc/"$pid"/status
	echo "pid file: $(wc -c </run/rngd.pid) bytes, $( [ "$(head -n1 /run/rngd.pid)" = "$pid" ] && echo matches || echo differs)"
	stat -c '%A %U:%G %n' /run/rngd.pid
	echo "== open files"
	for fd in /proc/"$pid"/fd/*; do
		echo "${fd##*/} $(readlink "$fd")"
	done | sed -E 's/(socket|pipe|anon_inode):.*/\1/' | sort -n
	echo "== write_wakeup_threshold"
	cat $thr
	echo "== restart"
	rc-service rngd restart 2>&1 | sed 's/\x1b\[[0-9;]*[A-Za-z]//g'
	echo "exit ${PIPESTATUS[0]}"
	sleep 2
	newpid=$(cat /run/rngd.pid)
	[ "$newpid" != "$pid" ] && echo "new pid" || echo "same pid"
	echo "== stop"
	rc-service rngd stop 2>&1 | sed 's/\x1b\[[0-9;]*[A-Za-z]//g'
	echo "exit ${PIPESTATUS[0]}"
	sleep 1
	ls /run/rngd.pid 2>&1
	ps -C rngd -o args= || echo "no rngd running"
	echo "== log"
	log_since "$mark" | awk '!seen[$0]++'

	echo "== foreground"
	echo 256 >$thr
	fg 3 -f
	fg 3 -f -d
	echo "threshold: $(cat $thr)"
	fg 3 -f -d -x hwrng
	fg 3 -f -d -x rdrand
	fg 3 -f -d -x hwrng -O rdrand:use_aes:1
	fg 3 -f -d -x hwrng -x rdrand -n tpm
	fg 3 -f -d -x hwrng -s 2500 -W 100
	echo "threshold: $(cat $thr)"
	fg 3 -f -d --random-device=/dev/urandom -x hwrng
	fg 3 -f -d --random-device=/nonexistent -x hwrng
	fg 4 -f -t -x hwrng
	fg 2 -f -n darn
	echo "-- rngd -f -D nobody:nobody"
	rngd -f -q -x hwrng -D nobody:nobody &
	sleep 2
	grep -E '^(Uid|Gid|Groups|CapEff):' /proc/$!/status
	kill $!
	wait $!
	echo "exit $?"
	echo 256 >$thr

	echo "== rngtest"
	fixed 2500032 | rngtest -c 1000 >/tmp/rngcheck.out 2>&1
	echo "exit $?"
	grep -v -E 'speed|run time|wait on input' /tmp/rngcheck.out
	echo "timing lines: $(grep -c -E 'speed|run time|wait on input' /tmp/rngcheck.out)"
	fixed 250032 | rngtest -p 2>/dev/null | sha256sum
	head -c 25032 /dev/zero | rngtest 2>&1 | grep -v -E 'speed|run time|wait on input'
	echo "exit ${PIPESTATUS[1]}"
	echo "== randstat"
	randstat | shape
	echo "exit ${PIPESTATUS[0]}"
	su -s /bin/sh nobody -c randstat
	echo "exit (nobody) $?"
} >"$out" 2>&1
rm -f /tmp/rngcheck.out
