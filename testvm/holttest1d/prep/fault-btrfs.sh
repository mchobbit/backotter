# HT_SOURCE_PREP for tumbleweed in the fsmeta/judge comparisons the user
# approved 2026-12-23 (case 06-T, fix 06's silent tools): btrfs fails, for
# bko-holt's dump only, at the questions fix 06 answers another way
# (report/btrfs.rs):
#
#   set t (the default): `btrfs subvolume get-default`, `btrfs subvolume
#     list` with both -a and -r (the read-only list), and `btrfs qgroup show`;
#   set m1: only `subvolume list -a -r` (prep/fault-microos-m1.sh);
#   set m2: that, and `btrfs property get` on the booted and the default
#     subvolume, by their IDs, read here before the fault is set
#     (prep/fault-microos-m2.sh): whatever path the dump reaches them by.
#
# BKO_FAULT_SET=t|m1|m2 picks one.  Every other call, and every call made by
# anything but a process named bko-holt* or one of its children (ht1.sh's own
# records: SNAPS's `subvolume list -r`, ht1-tu.sh's get-default, the
# source's baselines), goes to the real btrfs.  Its pattern alone would leave
# SNAPS alone too (`list -r` has no -a), but not m2's property get.
#
# bko-holt runs its tools by their full paths in its own PATH (sys.rs's
# SYSTEM_PATH), so a wrapper earlier in the caller's PATH would not be seen:
# the real btrfs is copied to /run/bko-fault/real/btrfs, and the wrapper
# /run/bko-fault/btrfs is bind-mounted over each file SYSTEM_PATH finds
# (/usr/sbin/btrfs, /usr/bin/btrfs; a link's target once).  Only the live
# source sees it, until it is shut down or /run/bko-fault/off undoes it
# (HT_SOURCE_REDUMP's ":off", before the clean dumps).  Nothing is written
# to the disk: the offline backup and the restored disk have the real btrfs.
# The bind mounts show in the fault dump's mounts; the clean dumps have none.
# /run/bko-fault/hits lists the calls that failed on purpose (off prints
# them): none means the fault never fired, and the run proves nothing.
#
# Before it says it is set, it holds itself to that: through a shell named
# bko-holt-selftest the faulted calls fail, and from this script they work.
# Its last line is neither REBOOT nor AGAIN: a reboot would undo it.  Run as
# root in the guest's throwaway overlay.  BKO_FAULT_ROOT=DIR is for
# fault-prep-test.sh only: every path under DIR, no mount, no self-check.
set -eu
SET=${BKO_FAULT_SET:-t}
case $SET in t|m1|m2) ;; *) echo "fault-btrfs: unknown set '$SET' (t, m1 or m2)" >&2; exit 1 ;; esac
TR=${BKO_FAULT_ROOT:-}
F=$TR/run/bko-fault
SYSTEM_PATH=/usr/sbin:/usr/bin:/sbin:/bin:/run/current-system/sw/sbin:/run/current-system/sw/bin:/run/current-system/profile/sbin:/run/current-system/profile/bin
say() { echo "fault-btrfs: $*"; }
die() { echo "fault-btrfs: $*" >&2; exit 1; }
if [ -n "$TR" ]; then
    mnt() { echo "mount $*" >> "$TR/mount.log"; }
    MNT_OFF="umount() { echo \"umount \$*\" >> '$TR/mount.log'; }"
else
    mnt() { mount "$@"; }
    MNT_OFF=
fi
[ ! -s "$F/mounted" ] || die "a fault is set already ($(tr '\n' ' ' < "$F/mounted")): $F/off first"

# Each btrfs bko-holt could run, as the file it is (links resolved), once.
targets=$(IFS=:; for d in $SYSTEM_PATH; do [ -f "$TR$d/btrfs" ] && readlink -f "$TR$d/btrfs"; done | awk '!seen[$0]++')
[ -n "$targets" ] || die "no btrfs in $SYSTEM_PATH"
first=$(echo "$targets" | head -n 1)
mkdir -p "$F/real"
if [ -z "$TR" ]; then
    ! findmnt -no OPTIONS --target "$F" | tr , '\n' | grep -qx noexec || die "$F is noexec: the real btrfs can't run from there"
fi
cp -p "$first" "$F/real/btrfs"
# (Its SELinux type too, so that it runs in the domain the real one does.)
if [ -z "$TR" ] && command -v selinuxenabled >/dev/null 2>&1 && selinuxenabled; then
    chcon --reference="$first" "$F/real/btrfs" 2>/dev/null || true
fi
REAL=$F/real/btrfs

# m2: the subvolumes whose property get fails, by ID (the real btrfs's).
ids=
if [ "$SET" = m2 ]; then
    b=$("$REAL" inspect-internal rootid /) || die "btrfs inspect-internal rootid /: failed"
    d=$("$REAL" subvolume get-default / | awk '{print $2}') || die "btrfs subvolume get-default /: failed"
    case $b$d in *[!0-9]*|'') die "the booted subvolume '$b', the default '$d': not IDs" ;; esac
    ids=$b; [ "$d" = "$b" ] || ids="$b $d"
fi

: > "$F/hits"
cat > "$F/btrfs" <<EOF
#!/bin/sh
# bko-fault wrapper over btrfs (testvm/holttest1d/prep/fault-btrfs.sh, set
# $SET): fails what that set fails, for a bko-holt* caller; else the real one.
F='$F' P='$TR/proc' SET='$SET' IDS='$ids'
REAL=\$F/real/btrfs
caller() {  # a process named bko-holt* among this one's ancestors
    p=\$PPID n=0
    while [ "\${p:-0}" -gt 1 ] && [ \$n -lt 64 ]; do
        case \$(sed -n 's/^Name:[[:space:]]*//p' "\$P/\$p/status" 2>/dev/null) in bko-holt*) return 0 ;; esac
        p=\$(sed -n 's/^PPid:[[:space:]]*//p' "\$P/\$p/status" 2>/dev/null)
        n=\$((n + 1))
    done
    return 1
}
both_a_r() {  # -a and -r among the options (also as -ar)
    a= r=
    for w in "\$@"; do
        case \$w in --*) ;; -*a*r*|-*r*a*) a=1 r=1 ;; -*a*) a=1 ;; -*r*) r=1 ;; esac
    done
    [ -n "\$a" ] && [ -n "\$r" ]
}
object() {  # property get [-t TYPE] OBJECT [NAME]: OBJECT
    shift 2
    while [ \$# -gt 0 ]; do
        case \$1 in -t) [ \$# -ge 2 ] || return; shift 2 ;; --) shift; break ;; -*) shift ;; *) break ;; esac
    done
    printf '%s' "\${1-}"
}
hit=
case "\${1-} \${2-}" in
"subvolume get-default") [ \$SET != t ] || hit=1 ;;
"subvolume list") ! both_a_r "\$@" || hit=1 ;;
"qgroup show") [ \$SET != t ] || hit=1 ;;
"property get") [ \$SET != m2 ] || hit=maybe ;;
esac
if [ -n "\$hit" ] && caller; then
    if [ \$hit = maybe ]; then
        id=\$("\$REAL" inspect-internal rootid "\$(object "\$@")" 2>/dev/null)
        case " \$IDS " in *" \${id:-none} "*) ;; *) hit= ;; esac
    fi
    if [ -n "\$hit" ]; then
        printf '%s btrfs %s\\n' "\$(date +%s)" "\$*" >> "\$F/hits"
        printf 'bko-fault: btrfs %s: fails on purpose (testvm/holttest1d/prep/fault-btrfs.sh, set %s)\\n' "\$*" "\$SET" >&2
        exit 1
    fi
fi
exec "\$REAL" "\$@"
EOF
chmod 755 "$F/btrfs"

# The undo, the same for every prep/fault-*.sh: each bind mount it lists
# taken away, then what failed while it was set; its last line sums it up
# (ht1-lib.sh's ht_redump notes it).
cat > "$F/off" <<EOF
#!/bin/sh
# Undo of testvm/holttest1d/prep/fault-*.sh: the real tools again.
F='$F'
$MNT_OFF
[ -s "\$F/mounted" ] || { echo "bko-fault: off: no fault is set"; exit 0; }
rc=0 left=
while read -r t; do
    if umount "\$t"; then echo "bko-fault: off: \$t is the real one again"; else rc=1 left="\$left\$t
"; echo "bko-fault: off: umount \$t failed" >&2; fi
done < "\$F/mounted"
printf '%s' "\$left" > "\$F/mounted"
sed 's/^/  failed: /' "\$F/hits"
echo "bko-fault: off: \$(wc -l < "\$F/hits" | tr -d ' ') call(s) failed on purpose while it was set\$([ \$rc = 0 ] || echo "; still set: \$(tr '\\n' ' ' < "\$F/mounted")")"
exit \$rc
EOF
chmod 755 "$F/off"

for t in $targets; do
    mnt --bind "$F/btrfs" "$t"
    echo "$t" >> "$F/mounted"
done

# The self-check: the faulted calls fail for a bko-holt* caller (each one a
# line in hits) and work for any other.
if [ -z "$TR" ]; then
    ln -sf /bin/sh "$F/bko-holt-selftest"
    as_holt() { PATH=$SYSTEM_PATH "$F/bko-holt-selftest" -c 'btrfs "$@" >/dev/null 2>&1; r=$?; exit $r' sh "$@" || true; }
    undo_die() { sh "$F/off" >&2 || true; die "$@"; }
    as_us() { PATH=$SYSTEM_PATH btrfs "$@" >/dev/null 2>&1 || undo_die "btrfs $* fails for this script too (the wrapper or the real btrfs is broken): the fault is off again"; }
    want=1
    as_holt subvolume list -a -r /
    as_us subvolume list -a -r /
    as_us subvolume list -r /
    as_us subvolume list -a -p -u -q /
    case $SET in
    t)
        as_holt subvolume get-default /; as_us subvolume get-default /
        as_holt qgroup show -p -r -e --raw /
        want=3 ;;
    m2)
        as_holt property get -t s / ro; as_us property get -t s / ro
        want=2 ;;
    esac
    rm -f "$F/bko-holt-selftest"
    n=$(wc -l < "$F/hits" | tr -d ' ')
    [ "$n" = $want ] || { cat "$F/hits" >&2; undo_die "the self-check failed $n call(s) for bko-holt, not $want: the fault is off again"; }
    : > "$F/hits"
    if [ "$SET" = t ]; then
        u=$(findmnt -no UUID / 2>/dev/null || true)
        if [ -d "/sys/fs/btrfs/$u/qgroups" ]; then q=on; else q="off (the qgroup show fault proves nothing)"; fi
        say "quotas on / ($u): $q"
    fi
fi
[ -z "$ids" ] || say "property get fails for subvolume(s) $ids (the booted, the default)"
say "set $SET over $(echo "$targets" | tr '\n' ' ')(real copy $REAL); undo: $F/off"
