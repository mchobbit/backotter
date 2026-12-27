#!/usr/bin/env bash
# Copy this repository's testvm/ and stick/ to the KVM test hosts, where the
# scripts run from ~/backotter-work: HOST:~/backotter-work/testvm and
# HOST:~/backotter-work/stick.  Run it here, from the checkout, after a
# change and before running anything on the hosts, so that every host runs
# the same scripts.
#
# Usage: sync-hosts.sh [--delete] [--dry-run] [HOST ...]
#
# HOST is an ssh destination, [USER@]NAME, or a host's name in
# testvm/hosts.json (bigfoot: its row's ssh, m@bigfoot.local); the default
# is every enabled host's ssh in testvm/hosts.json: m@chopin.local,
# m@cinqcent.local, m@copland.local, m@cage.local, m@czerny.local,
# m@clementi.local and m@bigfoot.local (every KVM test host, of either arch:
# this copies code only, so a host gets it before it is a default
# host elsewhere).
# Copied with rsync -rlp --checksum: what differs in
# content is copied and gets the time of the copy, and nothing goes by file
# times (never -t: Chopin's clock once ran two hours fast, which made rsync's
# time check skip changed files).  Files there that the repository doesn't
# have stay, unless --delete removes them (from testvm/ and stick/
# only: the rest of ~/backotter-work, vms, results and binaries, is never
# touched).  Each copy then gets a .backotter-commit: the commit it's of
# (make-img*.sh put it in the images' names).  It is removed before the copy
# and written after it only if HEAD and the uncommitted changes here are still
# what they were before; else that host fails: run it again.  A host without
# one holds a copy that broke off, of no commit.  og2's build output
# (testvm/og2/targets/target) is left out.  --dry-run lists what would change.
# BKO_WORK_REMOTE names the directory on the hosts instead (relative to the
# login's home, or absolute).
#
# Uncommitted changes in testvm/ or stick/ (new files too, ignored ones not):
# a real sync is refused (exit 1) and names them; --dry-run is not.
# SYNC_HOSTS_IGNORE_DIRTY=1 copies them anyway, .dirty on the commit: for the
# user only, never in an unattended run.
#
# The farm claim (testvm/ottergrind/farm-claim; CLAUDE.md "Two controllers"):
# while another owner holds it, a real sync is refused (exit 1), since the
# holder's runs need the hosts at its own head.  Ours: FARM_CLAIM_OWNER's on
# this machine, or (FARM_CLAIM_OWNER unset) any claim this machine took, since
# its sessions share one checkout.  If Chopin cannot be asked, it says so and syncs anyway (whoever
# cannot reach Chopin cannot hold the claim either).  --dry-run does not ask.
# SYNC_HOSTS_IGNORE_CLAIM=1 skips the check: for the user only, never in an
# unattended run.  Always name the hosts: with none it also syncs bigfoot,
# which a second controller must not reach.
#
# Needs: rsync (or macOS's openrsync) and ssh, here and on the hosts; bash
# 3.2 will do.

set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)
remote=${BKO_WORK_REMOTE:-backotter-work}
die() { echo "sync-hosts: $*" >&2; exit 1; }

flags=()
while [[ $# -gt 0 ]]; do
    case $1 in
        --delete) flags+=(--delete); shift ;;
        --dry-run) flags+=(--dry-run --itemize-changes); shift ;;
        -*) die "usage: sync-hosts.sh [--delete] [--dry-run] [HOST ...]" ;;
        *) break ;;
    esac
done
[[ -d $repo/testvm && -d $repo/stick ]] || die "$repo has no testvm/ and stick/"
hosts=("$@")
# shellcheck source=hosts.sh
. "$repo/testvm/hosts.sh"
if [[ $# -eq 0 ]]; then
    list=$(hosts_names --field ssh) && [[ -n $list ]] || die "no hosts from testvm/hosts.json"
    # shellcheck disable=SC2206  # ssh destinations: no spaces
    hosts=($list)
else
    # A bare name of the table's (no @, no dot): its row's ssh.
    for i in "${!hosts[@]}"; do
        h=${hosts[$i]}
        if [[ $h != *@* && $h != *.* ]] && s=$(hosts_get "$h" ssh 2>/dev/null) && [[ -n $s ]]; then hosts[$i]=$s; fi
    done
fi

# HEAD's commit, then git status's line for each uncommitted change in
# testvm/ and stick/; nothing when git fails.
tree_state() {
    local c d
    c=$(git -C "$repo" rev-parse --short=7 HEAD) &&
        d=$(git -C "$repo" status --porcelain --untracked-files=normal -- testvm stick) &&
        echo "$c${d:+$'\n'$d}"
}
state_ok() {  # may the tree be copied for real?  $1: its tree_state
    [[ -n $1 ]] || { echo "sync-hosts: refused, git can't say which commit $repo is at" >&2; return 1; }
    [[ $1 == *$'\n'* && ${SYNC_HOSTS_IGNORE_DIRTY:-} != 1 ]] || return 0
    echo "sync-hosts: refused, uncommitted changes (commit them, or wait for the session they belong to):" >&2
    echo "${1#*$'\n'}" >&2
    return 1
}
unmoved() {  # is the tree still at tree_state $1, for the stamp of $2's copy?
    [[ $(tree_state) == "$1" ]] ||
        { echo "sync-hosts: $2: HEAD or the uncommitted changes here moved during the copy: run it again" >&2; return 1; }
}
dry=no
for f in ${flags[@]+"${flags[@]}"}; do [[ $f == --dry-run ]] && dry=yes; done

claim_ok() {  # the farm claim lets this machine sync: free, expired or ours
    local fc=$repo/testvm/ottergrind/farm-claim out rc
    if [[ ${SYNC_HOSTS_IGNORE_CLAIM:-} == 1 ]]; then
        echo "sync-hosts: SYNC_HOSTS_IGNORE_CLAIM=1: the farm claim is not checked" >&2
        return 0
    fi
    [[ -x $fc ]] || return 0
    rc=0
    out=$("$fc" check ${FARM_CLAIM_OWNER:+--owner "$FARM_CLAIM_OWNER"} 2>&1) || rc=$?
    case $rc in
        0) return 0 ;;
        2) echo "sync-hosts: refused, the farm claim is not ours: $out" >&2
           echo "sync-hosts: (FARM_CLAIM_OWNER=${FARM_CLAIM_OWNER:-unset}; the holder syncs; testvm/ottergrind/farm-claim show)" >&2
           return 1 ;;
        *) echo "sync-hosts: the farm claim could not be checked, syncing anyway: $out" >&2
           return 0 ;;
    esac
}
[[ $dry == yes ]] || { state_ok "$(tree_state)" && claim_ok; } || exit 1

# The commit each copy is of, for what on the hosts names it (make-img*.sh's
# dev.DATE.COMMIT image names): both removed before the copy, written after it.
stamps="'$remote/testvm/.backotter-commit' '$remote/stick/.backotter-commit'"
unstamp="rm -f $stamps"
[[ $dry == no ]] || unstamp=:
failed=()
for host in "${hosts[@]}"; do
    echo "== $host:$remote"
    now=$(tree_state) || true
    commit=${now%%$'\n'*}
    [[ $now == "$commit" ]] || commit+=.dirty
    # shellcheck disable=SC2029  # $remote is meant to expand here
    if { [[ $dry == yes ]] || state_ok "$now"; } &&
        ssh -o BatchMode=yes "$host" "mkdir -p '$remote' && $unstamp" &&
        rsync -rlp --checksum ${flags[@]+"${flags[@]}"} --exclude __pycache__ --exclude '*.pyc' \
            --exclude .DS_Store --exclude .backotter-commit --exclude /testvm/og2/targets/target \
            "$repo/testvm" "$repo/stick" "$host:$remote/" &&
        { [[ $dry == yes ]] || { unmoved "$now" "$host" &&
            ssh -o BatchMode=yes "$host" "echo '$commit' | tee $stamps >/dev/null"; }; }; then
        :
    else
        failed+=("$host")
    fi
done
[[ ${#failed[@]} -eq 0 ]] || die "failed: ${failed[*]}"
