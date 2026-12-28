#!/bin/sh
# One step of make-dist.sh, inside a throwaway boot of a MidnightBSD 4.1
# guest; make-dist.sh copies this to /usr/obj/bko (the throwaway build disk)
# and starts each step under daemon(8), as src-upgrade.sh does:
#
#   cd /usr/src && J=N daemon -o /usr/obj/bko/STEP.log /bin/sh /usr/obj/bko/guest.sh STEP
#
# It writes the step's exit status to /usr/obj/bko/STEP.rc when it's done:
#   build  make buildworld, make buildkernel (GENERIC), with -j$J
#   dist   release/Makefile's own "ftp" target, the distribution sets as
#          release(7) makes them for the ISOs' /usr/midnightbsd-dist, but the
#          source and mports trees (NOSRC, NOPORTS): *.txz and their MANIFEST,
#          left in /usr/obj/bko/ftp

PATH=/sbin:/bin:/usr/sbin:/usr/bin
export PATH
B=/usr/obj/bko
J=${J:-2}

build() {
	make -j"$J" buildworld && make -j"$J" buildkernel KERNCONF=GENERIC
}

dist() {
	make -C release NOSRC=1 NOPORTS=1 obj &&
		make -C release NOSRC=1 NOPORTS=1 ftp || return
	o=$(make -C release -V .OBJDIR) || return
	rm -rf "$B/ftp"
	mv "$o/ftp" "$B/ftp"
}

step=$1
case $step in
build | dist) ;;
*)
	echo "usage: $0 build|dist" >&2
	exit 2
	;;
esac
cd /usr/src || exit 1
echo "== $step begins $(date '+%F %T'), -j$J, $(uname -rv)"
case $step in
build) build ;;
dist) dist ;;
esac
rc=$?
echo "== $step ends $(date '+%F %T'), exit $rc"
echo $rc >"$B/$step.rc"
exit $rc
