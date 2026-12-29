#!/usr/bin/env bash
# The host side of testvm/holt-warm (docs/design/img-speed.md F14): a warm
# bko-holt build dir, ROOT/TAG/{src,target}, on any build host, and the prune
# of stale tags.  testvm/holt-warm runs it from the Mac; nothing else should.
#
#   holt-warm-host.sh test DIR TOOLCHAIN [CARGO_TEST_ARG...]
#       In DIR's src/holt: cargo test --no-fail-fast --offline (one run names the
#       failures of every test program) with CARGO_TARGET_DIR=DIR/target
#       (warm: it is kept), Rust TOOLCHAIN (RUSTUP_TOOLCHAIN, never the host's
#       rustup default; build-holt.sh's rule), the host row's rustup_home and
#       cargo_home when unset (hosts.sh hosts_rust_env), and TMPDIR in the RAM
#       disk (/mnt/bko-ram, BKO_HOLT_WARM_TMP), removed after.  It stamps
#       DIR/.last-used first, so prune sees the tag in use however old its
#       files (rsync skips a file whose content is unchanged).  testvm/holt-warm runs it
#       under cmp-run.sh --reserve 1 4, which holds that room meanwhile.
#       Unless the environment has them already (or, for the first two, the
#       arguments: -j N, and -- --test-threads N):
#         CARGO_BUILD_JOBS, RUST_TEST_THREADS  half the host's CPUs, so that
#           one job doesn't take a whole host others are testing on;
#         CARGO_PROFILE_DEV_DEBUG  line-tables-only: a backtrace has its
#           file:line, a debugger no variables (2: all of it).  Another setting
#           than the last builds everything anew, beside the old files.
#   holt-warm-host.sh prune ROOT DAYS|- [--cap GIB] [--own TAG] [--whole] [--dry-run]
#       Each tag ROOT/TAG is stale when neither its .last-used nor any file or
#       directory in it changed in DAYS days (-: no such rule, --cap alone).
#       Of a stale tag that is not in use it removes the cargo target dirs (a
#       directory, the tag or one directly in it, holding cargo's
#       CACHEDIR.TAG), the bulk of its size, and keeps its src, logs and the
#       rest; --whole removes the tag.  A tag not stale is left whole.
#       --cap GIB (0: none): then, while ROOT holds more than GIB on disk (du),
#       the same for the tag idle longest (by the newest mtime in it), the next
#       and so on, but none used or changed in the last 2 hours.  With only
#       tags left that must stay it stops above GIB, and says so.
#       In use: a process of this user has its cwd, its root or an open file in
#       the tag or runs one of its files (/proc; lsof +D where there is no
#       /proc), any process names the tag's directory on its command line (a
#       test can wait for hours in cmp-run.sh's line), something is mounted in
#       it, or a .cargo-lock in it is held (flock); what can't be read counts
#       as in use.  So does --own TAG, the tag being tested.
#       All that is looked at again right before a removal, and what goes is
#       renamed first (.holt-warm-pruned.*, beside where it was): a build that
#       starts meanwhile finds no target dir, never half of one.  What an
#       interrupted prune left under that name, the next one removes.  One
#       prune at a time: with another at work in ROOT (a lock on the directory
#       itself) it does nothing, and exits 1.
#       --dry-run says what it would remove, and writes nothing.  One line a
#       tag: "keep TAG: why", "prune TAG: PATH ..." (or "would prune"), then
#       "freed N KiB".
#   holt-warm-host.sh cap ROOT GIB TAG
#       For a test of TAG: starts prune ROOT - --cap GIB --own TAG in the
#       background, its output added to ROOT/.prune.log (at 1 MiB a new one is
#       begun, the old one kept as .prune.log.1), and returns at once, 0
#       whatever comes of it.
#   holt-warm-host.sh idle ROOT TAG MINUTES
#       For testvm/holt-warm, before it moves a tag to another host: exit 0
#       when nothing used or changed tag ROOT/TAG in MINUTES minutes and it is
#       not in use, by prune's signs, or when it isn't there; else 1, also when
#       there is no telling.  Says "free", "not there" or why not, and writes
#       nothing.  (ROOT and TAG apart, so that no command line of the question
#       names the tag.)
#
# prune reads and deletes at the lowest CPU and IO priority; idle reads at the
# normal one, since a test waits for its answer, on a host that is overloaded.
# BKO_HOLT_WARM_PROC (/proc) is for tests.
# Exit 0 when done, 1 on a failure (a test that failed: cargo's status), 2 on
# bad usage.

set -uo pipefail

die() { echo "holt-warm-host.sh: $*" >&2; exit 2; }
SIG='Signature: 8a477f597d28d172789f06886806bc55'
CAP_HOURS=2                         # --cap spares a tag used or changed in that time
ASIDE=.holt-warm-pruned             # ASIDE.PID.N: what a prune has renamed, to delete it
PROC=${BKO_HOLT_WARM_PROC:-/proc}
# What reads or deletes whole trees gives way to the builds (the looks right before a rename don't).
LOW=(nice -n 19)
! command -v ionice >/dev/null || LOW+=(ionice -t -c 3)

do_test() {
    local dir=$1 tc=$2; shift 2
    [[ $dir == /* && -d $dir/src/holt ]] || die "no $dir/src/holt"
    [[ $tc =~ ^[A-Za-z0-9._-]+$ ]] || die "bad toolchain $tc"
    touch "$dir/.last-used" || return 1
    local tv=${BKO_TESTVM:-$HOME/backotter-work/testvm}
    if [[ -r $tv/hosts.sh ]]; then
        # shellcheck source=hosts.sh
        . "$tv/hosts.sh" && hosts_rust_env "$(hostname -s)" 2>/dev/null
    fi
    export RUSTUP_TOOLCHAIN=$tc RUSTUP_AUTO_INSTALL=0 PATH=$HOME/.cargo/bin:$PATH
    rustup run "$tc" rustc -V || { echo "no Rust $tc here (rustup toolchain install $tc)" >&2; return 1; }
    local tb=${BKO_HOLT_WARM_TMP:-/mnt/bko-ram}
    [[ -d $tb && -w $tb ]] || tb=$dir
    # Global, not local: the EXIT trap runs after this function has returned.
    WARM_TMP=$(mktemp -d "$tb/holt-warm-$(basename "$dir").XXXXXX") || return 1
    trap 'rm -rf "$WARM_TMP"' EXIT
    export CARGO_TARGET_DIR=$dir/target TMPDIR=$WARM_TMP
    # Half the CPUs is a thread a core on every build host.  On cage (16 CPUs, 2026-12-23, medians of
    # 3) the whole suite took 130 s with it, 119 without, and 960 CPU seconds instead of 1390; the
    # build the same.  Line tables: target/ 2.2 GiB instead of 3.8, a cold build 55 s instead of 65,
    # and the suite 119 s instead of 157.
    local half=$((($(getconf _NPROCESSORS_ONLN) + 1) / 2))
    export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-$half} RUST_TEST_THREADS=${RUST_TEST_THREADS:-$half}
    export CARGO_PROFILE_DEV_DEBUG=${CARGO_PROFILE_DEV_DEBUG:-line-tables-only}
    # Not twice: cargo refuses a flag given again.
    local all=--no-fail-fast a
    for a; do case $a in --) break ;; --no-fail-fast) all="" ;; esac; done
    echo "holt-warm: $(hostname -s) $dir rust $tc: cargo test ${all:+$all }--offline $*"
    (cd "$dir/src/holt" && cargo test ${all:+"$all"} --offline "$@")
}

# ROOT, the real path of the tags' directory $1, and GIVEN, its last name as given: busy() needs both.
set_root() {
    export LC_ALL=C
    ROOT=$(cd "$1" && pwd -P) || return 1
    GIVEN=${1%/} GIVEN=${GIVEN##*/}
}

# What CMD prints, and its status, once it has ended by itself: a list cut short by a signal must not
# pass for a whole one (find has aborted in a /proc whose processes came and went, 2026-12-29).  A CMD
# killed by one (a status over 128) runs again, 3 times in all; then nothing of its list is printed.
# A crash that the next run made good isn't told: idle takes any complaint for "no telling".
whole() {
    local out rc try
    for try in 1 2 3; do
        { out=$("$@"); rc=$?; } 2>/dev/null
        ((rc > 128)) || { [[ -z $out ]] || printf '%s\n' "$out"; return "$rc"; }
    done
    echo "$1: ended by signal $((rc - 128)), $try times" >&2
    return "$rc"
}
proc_links() { find "$PROC"/[0-9]*/{cwd,root,exe,fd} -maxdepth 1 -type l -exec readlink {} + 2>/dev/null; }
proc_cmdlines() { cat "$PROC"/[0-9]*/cmdline 2>/dev/null | tr '\0' '\n'; }
lock_files() { find "$1" -maxdepth 4 -name .cargo-lock -type f 2>/dev/null; }

# Every path some process of ours has open or runs, its cwd and root, one a line (lsof: those under $1).
open_paths() {
    if [[ -d $PROC/self/fd ]]; then
        # One find, readlink batched: a readlink per fd took 40 s for 8393 fds.
        whole proc_links
    elif command -v lsof >/dev/null; then
        echo   # so that nothing open doesn't read as nothing read
        lsof -w -Fn +D "$1" 2>/dev/null | sed -n 's/^n//p'
    fi
}

# Every process's command line, an argument a line (ps: a process a line).
cmdlines() {
    if [[ -d $PROC/self/fd ]]; then whole proc_cmdlines
    else ps -axww -o command= 2>/dev/null; fi
}

# Whether stdin has one of NAMES (a line each: ROOT's last name/TAG, so by another mount of ROOT
# too), and not as the start of another tag's name: yes, no, or nothing when there was no line.
mentions() {
    NAMES=$1 awk '
        BEGIN { n = split(ENVIRON["NAMES"], name, "\n") }
        { gsub("//+", "/")
          for (i = 1; i <= n; i++)
              for (s = $0; (j = index(s, name[i])) > 0; ) {
                  s = substr(s, j + length(name[i]))
                  rest = s; sub(/^[.-]+/, "", rest)
                  if (rest !~ /^[A-Za-z0-9_]/) found = 1
              } }
        END { if (NR) print (found ? "yes" : "no") }'
}

# Tag T's stamp, which a test of T leaves before its sync and its build, is younger than MINS
# minutes (or can't be read).
stamped() {
    local out
    [[ -e $1/.last-used ]] || return 1
    out=$(find "$1/.last-used" -mmin "-$2" 2>/dev/null) || return 0
    [[ -n $out ]]
}

# Says why tag T is too young to go, used or changed in the last MINS minutes (SPAN, in words); 1 when it isn't.
recent() {
    local out
    if stamped "$1" "$2"; then echo "used in the last $3"; return 0; fi
    out=$("${LOW[@]}" find "$1" -mmin "-$2" -print -quit 2>/dev/null) || { echo "not all of it can be read"; return 0; }
    [[ -n $out ]] || return 1
    echo "changed in the last $3"
}

# "free", or why tag T must stay.  The stamp comes last again: nothing slow is between that and the rename.
busy() {
    local t=$1 mins=$2 span=$3 names l locks
    ! recent "$t" "$mins" "$span" || return 0
    names=$GIVEN/${t##*/}$'\n'${ROOT##*/}/${t##*/}
    case $(open_paths "$t" | mentions "$names") in
        no) ;; yes) echo "a process has it open"; return ;; *) echo "the open files can't be read"; return ;;
    esac
    case $(cmdlines | mentions "$names") in
        no) ;; yes) echo "a process names it on its command line"; return ;; *) echo "the command lines can't be read"; return ;;
    esac
    [[ $(awk '{ print $2 }' "$PROC/self/mounts" 2>/dev/null | mentions "$names") != yes ]] ||
        { echo "something is mounted in it"; return; }
    locks=$(whole lock_files "$t")
    (($? <= 128)) || { echo "its .cargo-lock files can't be read"; return; }
    while IFS= read -r l; do
        [[ -n $l ]] || continue
        (exec 8<"$l" && lock_fd 8) 2>/dev/null || { echo "${l#"$t"/} is held"; return; }
    done < <(printf '%s\n' "$locks")
    ! stamped "$t" "$mins" || { echo "used in the last $span"; return; }
    echo free
}

# Lock what file descriptor FD is open on, or fail at once.  The lock is the open file's, so it
# outlives the child that takes it: flock(1), or python3 where there is none (a Mac).
lock_fd() {
    if command -v flock >/dev/null; then flock -n "$1"
    else python3 -I -c 'import fcntl, sys; fcntl.flock(int(sys.argv[1]), fcntl.LOCK_EX | fcntl.LOCK_NB)' "$1"; fi
}

# The cargo target dirs of tag T: T itself, or else the directories directly in it.
targets() {
    local t=$1 c
    for c in "$t/CACHEDIR.TAG" "$t"/*/CACHEDIR.TAG; do
        [[ -f $c && ! -L $c && ! -L ${c%/CACHEDIR.TAG} ]] || continue
        [[ $(head -n1 "$c" 2>/dev/null) == "$SIG" ]] || continue
        echo "${c%/CACHEDIR.TAG}"
        [[ $c != "$t/CACHEDIR.TAG" ]] || return 0   # (cargo puts one in target/TRIPLE too)
    done
}

# The KiB the paths given hold on disk.
kib() { "${LOW[@]}" du -sk "$@" 2>/dev/null | awk '{ s += $1 } END { printf "%.0f\n", s }'; }
gib() { awk -v k="$1" 'BEGIN { printf "%.1f\n", k / 1048576 }'; }

# Remove tag T's cargo target dirs (T itself with --whole), unless T must stay: MINS and SPAN as
# recent's.  GOT: the KiB that went (--dry-run: would).  NOTE ends the line that says so.
take() {
    local t=$1 mins=$2 span=$3 note=${4:-} tag=${1##*/} why a b bad=0 gone=() aside=()
    GOT=0
    if [[ $tag == "$OWN" ]]; then echo "keep $tag: the tag being tested"; return 0; fi
    if why=$(recent "$t" "$mins" "$span"); then echo "keep $tag: $why"; return 0; fi
    if ((WHOLE)); then gone=("$t"); else while IFS= read -r a; do gone+=("$a"); done < <(targets "$t"); fi
    if [[ ${#gone[@]} -eq 0 ]]; then echo "keep $tag: stale, no cargo target dir"; return 0; fi
    a=$(kib "${gone[@]}")
    why=$(busy "$t" "$mins" "$span")
    if [[ $why != free ]]; then echo "keep $tag: ${why:-no telling whether it is in use}"; return 0; fi
    if ((!DRY)); then
        for b in "${gone[@]}"; do
            SEQ=$((SEQ + 1))
            if mv "$b" "${b%/*}/$ASIDE.$$.$SEQ"; then aside+=("${b%/*}/$ASIDE.$$.$SEQ"); else bad=1; fi
        done
    fi
    GOT=$a TAKEN+=$tag/
    echo "$VERB $tag: ${gone[*]#"$ROOT"/} ($GOT KiB)$note"
    [[ ${#aside[@]} -eq 0 ]] || "${LOW[@]}" rm -rf "${aside[@]}" || bad=1
    if ((bad)); then
        a=$(kib "${gone[@]}" ${aside[@]+"${aside[@]}"})
        echo "not all of $tag could be removed: $a KiB left" >&2
        GOT=$((GOT > a ? GOT - a : 0))
    fi
    FREED=$((FREED + GOT))
    return $bad
}

# Remove what an interrupted prune had renamed, in ROOT and in its tags.
leftovers() {
    local a k rc=0
    for a in "$ROOT/$ASIDE".* "$ROOT"/*/"$ASIDE".*; do
        [[ -d $a && ! -L $a && ! -L ${a%/*} ]] || continue
        k=$(kib "$a")
        echo "$VERB ${a#"$ROOT"/}: left by an interrupted prune ($k KiB)"
        if ((!DRY)) && ! "${LOW[@]}" rm -rf "$a"; then rc=1 k=0; fi
        FREED=$((FREED + k))
    done
    return $rc
}

# For ROOT and each directory right in it: the KiB it holds on disk, the newest mtime in it (epoch
# seconds; 0 when there is no telling) and its path, tab-separated; in one walk where du has
# --time (GNU's).
measure() {
    local k d t mtime=(stat -c %Y)
    if du --version >/dev/null 2>&1; then
        "${LOW[@]}" du -k -d 1 --time --time-style=+%s "$ROOT" 2>/dev/null
        return
    fi
    "${mtime[@]}" "$ROOT" >/dev/null 2>&1 || mtime=(stat -f %m)
    "${LOW[@]}" du -k -d 1 "$ROOT" 2>/dev/null | while IFS=$'\t' read -r k d; do
        t=""
        [[ $d == "$ROOT" ]] || t=$("${LOW[@]}" find "$d" -exec "${mtime[@]}" {} + 2>/dev/null | sort -n | tail -n 1)
        printf '%s\t%s\t%s\n' "$k" "${t:-0}" "$d"
    done
}

# Take the tags idle longest, one by one, while ROOT holds more than CAP GiB.
cap_rule() {
    local cap=$1 cap_k total="" k at t now i=0 rc=0 tags=()
    cap_k=$(awk -v g="$cap" 'BEGIN { printf "%.0f\n", g * 1048576 }')
    if [[ $cap_k == 0 ]]; then echo "cap 0: no limit"; return 0; fi
    while IFS=$'\t' read -r k at t; do
        [[ $k =~ ^[0-9]+$ && $at =~ ^[0-9]+$ ]] || continue
        if [[ $t == "$ROOT" ]]; then total=$k
        elif [[ ${t%/*} == "$ROOT" && ${t##*/} != .* ]]; then tags+=("$at $k $t"); fi
    done < <(measure | sort -t $'\t' -k2,2n -k3)
    [[ -n $total ]] || { echo "can't tell what $ROOT holds (du)" >&2; return 1; }
    ((!DRY)) || total=$((total - FREED))   # what would be gone by now
    echo "$ROOT holds $(gib "$total") GiB, the cap is $cap GiB"
    now=$(date +%s)
    for t in ${tags[@]+"${tags[@]}"}; do
        ((total > cap_k)) || break
        at=${t%% *} t=${t#* } k=${t%% *} t=${t#* }
        if ((at > now - CAP_HOURS * 3600)); then   # and so are those after it
            echo "keep the other $((${#tags[@]} - i)): used or changed in the last $CAP_HOURS hours"
            break
        fi
        i=$((i + 1))
        [[ $TAKEN != */"${t##*/}"/* ]] || continue
        [[ -d $t && ! -L $t ]] || { total=$((total - k)); continue; }   # gone since: the janitor's work
        ((WHOLE)) || [[ -n $(targets "$t") ]] || continue
        take "$t" $((CAP_HOURS * 60)) "$CAP_HOURS hours" ", idle $(((now - at) / 3600)) h" || rc=1
        total=$((total - GOT))
    done
    ((total <= cap_k)) ||
        echo "over the cap still, at $(gib "$total") GiB: what is left must stay (in use, used or changed in the last $CAP_HOURS hours) or is no cargo target dir"
    return $rc
}

do_prune() {
    local given=$1 days=$2 cap="" t rc=0; shift 2
    WHOLE=0 DRY=0 OWN="" VERB=prune FREED=0 GOT=0 TAKEN=/ SEQ=0
    while [[ $# -gt 0 ]]; do
        case $1 in
            --whole) WHOLE=1 ;;
            --dry-run) DRY=1 VERB="would prune" ;;
            --cap) [[ $# -ge 2 && $2 =~ ^[0-9]+([.][0-9]+)?$ ]] || die "--cap needs GIB"; cap=$2; shift ;;
            --own) [[ $# -ge 2 && -n $2 ]] || die "--own needs TAG"; OWN=$2; shift ;;
            *) die "prune: unknown $1" ;;
        esac
        shift
    done
    [[ $given == /* && -d $given ]] || die "no $given"
    [[ $days =~ ^[1-9][0-9]*$ || ($days == - && -n $cap) ]] ||
        die "DAYS must be a whole number of days, 1 or more, or - with --cap"
    set_root "$given" || die "can't enter $given"
    if ((!DRY)); then
        { exec 9<"$ROOT"; } 2>/dev/null || die "can't read $ROOT"
        lock_fd 9 2>/dev/null || { echo "another prune is at work in $ROOT: nothing done" >&2; return 1; }
    fi
    leftovers || rc=1
    if [[ $days != - ]]; then
        for t in "$ROOT"/*; do
            [[ -d $t && ! -L $t ]] || continue
            take "$t" $((days * 1440)) "$days days" || rc=1
        done
    fi
    [[ -z $cap ]] || cap_rule "$cap" || rc=1
    if ((DRY)); then echo "would free $FREED KiB"; else echo "freed $FREED KiB"; fi
    return $rc
}

do_cap() {
    local root=$1 gib=$2 tag=$3 log=$1/.prune.log
    [[ -z $(find "$log" -size +1024k 2>/dev/null) ]] || mv -f "$log" "$log.1"
    { : >>"$log"; } 2>/dev/null || log=/dev/null
    (
        trap '' HUP
        exec </dev/null >>"$log" 2>&1
        echo "== $(date -u +%FT%TZ) for the test of $tag"
        exec bash "$0" prune "$root" - --cap "$gib" --own "$tag"
    ) &
    return 0
}

# Whether nothing uses tag TAG of ROOT, nor did in the last MINS minutes: 0 only when ROOT can be read
# and has no such tag, or when busy() says "free" and nothing else.  What it can't tell it calls in
# use; when it dies or complains there is no telling either.
do_idle() {
    local root=$1 tag=$2 mins=$3 why
    LOW=(env)   # (no nice: a test waits)
    if why=$(ls -A "$root" 2>/dev/null) && [[ $'\n'$why$'\n' != *$'\n'"$tag"$'\n'* ]]; then
        echo "not there"
        return 0
    fi
    if [[ ! -d $root/$tag || -L $root/$tag ]]; then echo "no directory, or it can't be looked at"; return 1; fi
    why=$({ set_root "$root" && busy "$ROOT/$tag" "$mins" "$mins minutes"; } 2>&1)
    echo "${why:-no telling whether it is in use}"
    [[ $why == free ]]
}

case ${1:-} in
    test) [[ $# -ge 3 ]] || die "usage: test DIR TOOLCHAIN [CARGO_TEST_ARG...]"; shift; do_test "$@" ;;
    prune) [[ $# -ge 3 ]] || die "usage: prune ROOT DAYS|- [--cap GIB] [--own TAG] [--whole] [--dry-run]"
           shift; do_prune "$@" </dev/null ;;   # (stdin can be this script)
    cap) [[ $# -eq 4 ]] || die "usage: cap ROOT GIB TAG"; shift; do_cap "$@" ;;
    idle) [[ $# -eq 4 && $2 == /* && $3 =~ ^[A-Za-z0-9_][A-Za-z0-9._-]*$ && $4 =~ ^[1-9][0-9]*$ ]] ||
              die "usage: idle ROOT TAG MINUTES"
          shift; do_idle "$@" </dev/null ;;
    *) die "usage: test DIR TOOLCHAIN [ARG...] | prune ROOT DAYS|- [--cap GIB] [--own TAG] [--whole] [--dry-run] | cap ROOT GIB TAG | idle ROOT TAG MINUTES" ;;
esac
