#!/bin/sh
# What runs in the FreeBSD guest, as root (hook.sh sends it): the source's preparation, before
# its dump, and a look at both file systems, in the source and in the restored system.
#
#   in-guest.sh prep   A (vtbd1p1) mounted by fstab's /link/data, /link being a link to /, so at
#                      /data; then B (vtbd1p2) by hand over it.  Lists each while it can be seen.
#   in-guest.sh look   what is at /data after the boot; then B mounted over it by hand, as in the
#                      source (the harness's dump comes after this), and listed.
#
# Only the test's own second disk is written to, and only while it is blank and 1 GiB; the guest's
# disks are the run's throwaway copies.  Lines: MOUNT DEVICE PLACE, in the order they were mounted;
# A or B, then PATH, mode, owner, size, mtime, links, target, SHA-256, the attribute fcm; END.
# (FCM_ROOT: fcm-test.sh's stand-in for /.)
set -eu
r=${FCM_ROOT:-}
t=$(printf '\t')
no() { echo "in-guest: $*" >&2; exit 1; }

mounts() { mount -p | awk -v d="$r/data" '$3 == "ufs" && $2 == d { print "MOUNT\t" $1 "\t" $2 }'; }
list() {  # LABEL: what is at /data now (newfs's own .snap aside, which mtree compares)
    (cd "$r/data" && find . -name .snap -prune -o -print | sort) | while read -r p; do
        f=$r/data/$p s=- l=- x=-
        if [ -L "$f" ]; then l=$(readlink "$f")
        elif [ -f "$f" ]; then
            s=$(sha256 -q "$f")
            x=$(getextattr -q user fcm "$f" 2>/dev/null) || x=-
        fi
        # (A directory's size and links are the file system's business.)
        if [ -d "$f" ] && [ ! -L "$f" ]; then n="-$t%Fm$t-"; else n="%z$t%Fm$t%l"; fi
        echo "$1$t$p$t$(stat -f "%Sp$t%u:%g$t$n" "$f")$t$l$t$s$t$x"
    done
}

prep() {
    [ "$(uname -s)" = FreeBSD ] || no "this isn't FreeBSD: refused"
    for p in "$r/data" "$r/link"; do if [ -e "$p" ] || [ -L "$p" ]; then no "$p is there already: refused"; fi; done
    [ "$(diskinfo vtbd1 | cut -f3)" = 1073741824 ] || no "vtbd1 isn't the test's 1 GiB disk: refused"
    if gpart show vtbd1 >/dev/null 2>&1; then no "vtbd1 has a partition table: refused"; fi
    gpart create -s gpt vtbd1
    gpart add -t freebsd-ufs -a 1m -s 256m vtbd1
    gpart add -t freebsd-ufs -a 1m -s 256m vtbd1
    newfs -U /dev/vtbd1p1 >/dev/null
    newfs -U /dev/vtbd1p2 >/dev/null
    mkdir "$r/data"
    ln -s / "$r/link"
    [ -z "$(tail -c 1 "$r/etc/fstab")" ] || echo >>"$r/etc/fstab"
    printf '/dev/vtbd1p1\t/link/data\tufs\trw\t2\t2\n' >>"$r/etc/fstab"
    # As the boot does it.
    mount -a -t ufs
    [ "$(mounts)" = "MOUNT$t/dev/vtbd1p1$t$r/data" ] || no "fstab's line isn't mounted at /data: $(mounts)"
    cd "$r/data"
    echo "A's own" >only-a.txt
    echo "the same name, A's" >same.txt
    chmod 640 only-a.txt
    touch -t 202001020304.05 only-a.txt same.txt
    cd /
    list A
    mount -t ufs /dev/vtbd1p2 "$r/data"
    cd "$r/data"
    echo "B's own" >only-b.txt
    echo "the same name, B's" >same.txt
    mkdir sub
    echo "deeper" >sub/file
    ln only-b.txt sub/hard
    ln -s ../same.txt sub/soft
    chown 1001:1002 only-b.txt
    chmod 604 only-b.txt
    chmod 1770 sub
    setextattr user fcm "kept" same.txt
    touch -t 202103040506.07 only-b.txt same.txt sub/file
    touch -h -t 202103040506.08 sub/soft
    touch -t 202103040506.09 sub
    chown 0:5 .
    chmod 751 .
    touch -t 202103040506.10 .
    cd /
    if [ -e "$r/data/.sujournal" ]; then no "newfs made a journal, which no restore keeps"; fi
    list B
    mounts
    echo END
}

look() {
    mounts
    list A
    mount -t ufs /dev/vtbd1p2 "$r/data"
    list B
    echo END
}

case ${1:-} in
prep|look) "$1" ;;
*) no "prep or look" ;;
esac
