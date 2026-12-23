# HT_SOURCE_PREP for fedora44 in the fsmeta/judge comparisons the user
# approved 2026-12-23 (case 06-F, fix 06's silent tools): `rpm -qa` fails,
# for bko-holt's dump only, so that its package list (boot/packages.rs's
# `rpm -qa --qf ...`) can't be read while rpm's database is there: BASE
# records an empty list and load refuses with no_initramfs_generator; FIX
# records packages_error and finds dracut by its program.
#
# A call fails when its words have -qa (or -aq, or -q/--query with
# -a/--all) and a process named bko-holt* is the caller or one of its
# ancestors; every other call goes to the real rpm (ht1.sh's own source
# commands don't call rpm, but nothing of theirs is faulted either way).
#
# bko-holt runs its tools by their full paths in its own PATH (sys.rs's
# SYSTEM_PATH), so a wrapper earlier in the caller's PATH would not be seen:
# the real rpm is copied to /run/bko-fault/real/rpm (its SELinux type
# kept), and the wrapper /run/bko-fault/rpm is bind-mounted over each file
# SYSTEM_PATH finds (Fedora's /usr/sbin links to bin: /usr/bin/rpm once).
# Only the live source sees it, until it is shut down or /run/bko-fault/off
# undoes it (HT_SOURCE_REDUMP's ":off", before the clean dumps).  Nothing
# is written to the disk: the offline backup and the restored disk have the
# real rpm.  The bind mount shows in the fault dump's mounts; the clean
# dumps have none.  /run/bko-fault/hits lists the calls that failed on
# purpose (off prints them): none means the fault never fired.
#
# Before it says it is set, it holds itself to that: through a shell named
# bko-holt-selftest `rpm -qa` fails, and from this script it works.  Its
# last line is neither REBOOT nor AGAIN: a reboot would undo it.  Run as
# root in the guest's throwaway overlay.  BKO_FAULT_ROOT=DIR is for
# fault-prep-test.sh only: every path under DIR, no mount, no self-check.
set -eu
TR=${BKO_FAULT_ROOT:-}
F=$TR/run/bko-fault
SYSTEM_PATH=/usr/sbin:/usr/bin:/sbin:/bin:/run/current-system/sw/sbin:/run/current-system/sw/bin:/run/current-system/profile/sbin:/run/current-system/profile/bin
say() { echo "fault-rpm: $*"; }
die() { echo "fault-rpm: $*" >&2; exit 1; }
if [ -n "$TR" ]; then
    mnt() { echo "mount $*" >> "$TR/mount.log"; }
    MNT_OFF="umount() { echo \"umount \$*\" >> '$TR/mount.log'; }"
else
    mnt() { mount "$@"; }
    MNT_OFF=
fi
[ ! -s "$F/mounted" ] || die "a fault is set already ($(tr '\n' ' ' < "$F/mounted")): $F/off first"

# Each rpm bko-holt could run, as the file it is (links resolved), once.
targets=$(IFS=:; for d in $SYSTEM_PATH; do [ -f "$TR$d/rpm" ] && readlink -f "$TR$d/rpm"; done | awk '!seen[$0]++')
[ -n "$targets" ] || die "no rpm in $SYSTEM_PATH"
first=$(echo "$targets" | head -n 1)
mkdir -p "$F/real"
if [ -z "$TR" ]; then
    ! findmnt -no OPTIONS --target "$F" | tr , '\n' | grep -qx noexec || die "$F is noexec: the real rpm can't run from there"
fi
cp -p "$first" "$F/real/rpm"
# (Its SELinux type too, rpm_exec_t: it runs in rpm_t as the real one does.)
if [ -z "$TR" ] && command -v selinuxenabled >/dev/null 2>&1 && selinuxenabled; then
    chcon --reference="$first" "$F/real/rpm" 2>/dev/null || true
fi
REAL=$F/real/rpm

: > "$F/hits"
cat > "$F/rpm" <<EOF
#!/bin/sh
# bko-fault wrapper over rpm (testvm/holttest1d/prep/fault-rpm.sh): rpm -qa
# fails for a bko-holt* caller; everything else is the real one's.
F='$F' P='$TR/proc'
REAL=\$F/real/rpm
caller() {  # a process named bko-holt* among this one's ancestors
    p=\$PPID n=0
    while [ "\${p:-0}" -gt 1 ] && [ \$n -lt 64 ]; do
        case \$(sed -n 's/^Name:[[:space:]]*//p' "\$P/\$p/status" 2>/dev/null) in bko-holt*) return 0 ;; esac
        p=\$(sed -n 's/^PPid:[[:space:]]*//p' "\$P/\$p/status" 2>/dev/null)
        n=\$((n + 1))
    done
    return 1
}
q= a=
for w in "\$@"; do
    case \$w in -qa|-aq) q=1 a=1 ;; -q|--query) q=1 ;; -a|--all) a=1 ;; esac
done
if [ -n "\$q" ] && [ -n "\$a" ] && caller; then
    printf '%s rpm %s\\n' "\$(date +%s)" "\$*" >> "\$F/hits"
    printf 'bko-fault: rpm %s: fails on purpose (testvm/holttest1d/prep/fault-rpm.sh)\\n' "\$*" >&2
    exit 1
fi
exec "\$REAL" "\$@"
EOF
chmod 755 "$F/rpm"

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
    mnt --bind "$F/rpm" "$t"
    echo "$t" >> "$F/mounted"
done

# The self-check: `rpm -qa` fails for a bko-holt* caller (a line in hits)
# and works for any other, as does a plain query.
if [ -z "$TR" ]; then
    undo_die() { sh "$F/off" >&2 || true; die "$@"; }
    ln -sf /bin/sh "$F/bko-holt-selftest"
    PATH=$SYSTEM_PATH "$F/bko-holt-selftest" -c 'rpm "$@" >/dev/null 2>&1; r=$?; exit $r' sh -qa --qf '%{NAME}\n' || true
    rm -f "$F/bko-holt-selftest"
    PATH=$SYSTEM_PATH rpm -qa --qf '%{NAME}\n' > "$F/selftest.txt" 2>&1 && [ -s "$F/selftest.txt" ] ||
        undo_die "rpm -qa fails or lists nothing for this script too (the wrapper or the real rpm is broken): the fault is off again"
    PATH=$SYSTEM_PATH rpm -q rpm >/dev/null 2>&1 || undo_die "rpm -q rpm fails for this script: the fault is off again"
    n=$(wc -l < "$F/hits" | tr -d ' ')
    [ "$n" = 1 ] || { cat "$F/hits" >&2; undo_die "the self-check failed $n call(s) for bko-holt, not 1: the fault is off again"; }
    say "$(wc -l < "$F/selftest.txt" | tr -d ' ') packages for any other caller"
    rm -f "$F/selftest.txt"
    : > "$F/hits"
fi
say "rpm -qa fails for bko-holt over $(echo "$targets" | tr '\n' ' ')(real copy $REAL); undo: $F/off"
