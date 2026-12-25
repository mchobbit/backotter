#!/bin/sh
# One step of a MidnightBSD source upgrade, inside the guest; src-upgrade.sh
# copies this to /usr/obj/bko (the throwaway build disk, so the finished
# guest keeps nothing of it) and starts each step under daemon(8), so that
# it outlives the ssh session:
#
#   cd /usr/src && J=N daemon -o /usr/obj/bko/STEP.log /bin/sh /usr/obj/bko/guest.sh STEP
#
# It writes the step's exit status to /usr/obj/bko/STEP.rc when it's done,
# which the host waits for.  The steps are UPDATING's "To rebuild everything
# and install it on the current system" (COMMON ITEMS), with the reboots
# between them left to the host:
#   build          make buildworld, make buildkernel (GENERIC), with -j$J
#   installkernel  make installkernel (GENERIC); the host reboots after it
#   installworld   etcupdate -p, make installworld, etcupdate -B,
#                  make delete-old; the host reboots after it
#   finish         make delete-old-libs, then mport upgrade if any package
#                  is installed
# Every etcupdate conflict is resolved "mine-full" (the guest's own file is
# kept, the new release's changes to it are not merged), after its merged
# file, with the conflict markers, is saved in /usr/obj/bko/conflicts-WHEN/
# and "etcupdate status" in etcupdate-WHEN.status, so the host's logs show
# each one.  make delete-old and delete-old-libs run with
# BATCH_DELETE_OLD_FILES (no questions); check-old*.txt list what they found.
#
# sshd: installworld replaces /usr/sbin/sshd (and its helpers, e.g. a newer
# OpenSSH's sshd-session), and the running listener, the old release's,
# re-execs that new binary for every connection, which fails ("send_rexec_
# state: ssh_msg_send failed"): no new login works, so the host couldn't read
# STEP.rc.  So after installworld (whatever its status) sshd is restarted
# before the .rc is written; the step runs under daemon(8), not in an ssh
# session, so that doesn't stop it, and open sessions keep their processes.
# finish needs none: it runs after the host's reboot, under the new sshd, and
# delete-old-libs removes only libraries the new world no longer links.

PATH=/sbin:/bin:/usr/sbin:/usr/bin:/usr/local/sbin:/usr/local/bin
export PATH
B=/usr/obj/bko
J=${J:-2}

# etcupdate's conflicts after its WHEN run (pre or post), logged and resolved.
conflicts() {
	etcupdate status >"$B/etcupdate-$1.status" 2>&1
	echo "etcupdate status after $1:"
	cat "$B/etcupdate-$1.status"
	c=/var/db/etcupdate/conflicts
	if [ -d "$c" ] && [ -n "$(find "$c" ! -type d)" ]; then
		echo "CONFLICTS after etcupdate $1 (kept mine-full):"
		(cd "$c" && find . ! -type d)
		mkdir -p "$B/conflicts-$1"
		tar -cf - -C "$c" . | tar -xf - -C "$B/conflicts-$1"
		yes mf | etcupdate resolve
		etcupdate status
		if [ -n "$(find "$c" ! -type d 2>/dev/null)" ]; then
			echo "conflicts are left after etcupdate resolve"
			return 1
		fi
	fi
	return 0
}

build() {
	make -j"$J" buildworld && make -j"$J" buildkernel KERNCONF=GENERIC
}

installkernel() {
	make installkernel KERNCONF=GENERIC
}

installworld() {
	etcupdate -p || return
	conflicts pre || return
	make installworld || return
	etcupdate -B || return
	conflicts post || return
	cp /var/db/etcupdate/log "$B/etcupdate.log" 2>/dev/null
	make check-old >"$B/check-old.txt" 2>&1
	echo "make check-old:"
	cat "$B/check-old.txt"
	make delete-old BATCH_DELETE_OLD_FILES=yes
}

finish() {
	make check-old-libs >"$B/check-old-libs.txt" 2>&1
	echo "make check-old-libs:"
	cat "$B/check-old-libs.txt"
	make delete-old-libs BATCH_DELETE_OLD_FILES=yes || return
	echo "mport list:"
	mport list >"$B/mport-list.txt" 2>&1
	cat "$B/mport-list.txt"
	if [ -s "$B/mport-list.txt" ]; then
		mport upgrade
	else
		echo "no packages installed: nothing for mport to upgrade"
	fi
}

step=$1
case $step in
build | installkernel | installworld | finish) ;;
*)
	echo "usage: $0 build|installkernel|installworld|finish" >&2
	exit 2
	;;
esac
cd /usr/src || exit 1
echo "== $step begins $(date '+%F %T'), -j$J, $(uname -rv)"
case $step in
build) build ;;
installkernel) installkernel ;;
installworld) installworld ;;
finish) finish ;;
esac
rc=$?
if [ "$step" = installworld ]; then
	echo "restarting sshd, so that its listener is the new world's:"
	/usr/sbin/sshd -t || echo "sshd -t: the new sshd doesn't like sshd_config"
	service sshd onerestart || echo "sshd restart failed"
fi
echo "== $step ends $(date '+%F %T'), exit $rc"
echo $rc >"$B/$step.rc"
exit $rc
