#!/usr/bin/env bash
# The steps BackOtter runs as root on a KDE Linux that install.sh --guest
# installed, once it boots: shared by make-kdelinux.sh (the kdelinux and
# kdelinux-luks guests) and BackShot1's A100 run (realworld/
# kdelinux-bootstrap.sh's header; its rehearsal kdelinux-bootstrap-qemu.sh).
# Run from a copy (bash steps.sh STEP ARGS), or read over SSH:
#   ssh root@HOST bash -s -- STEP ARGS <steps.sh
# (every step runs with its stdin from /dev/null, so nothing it starts
# reads the rest of the script).
#
#   first-boot [--keep-target] [--password-hash HASH] [--by NAME] V
#       V's first boot (V is os-release's IMAGE_VERSION): /etc/bko-version
#       V; sshd enabled for good and install.sh --guest's drop-in
#       (multi-user.target.d/bko-sshd.conf) gone, since etc-mstack's first
#       migration keeps no symlink (install.sh); multi-user.target the
#       default (--keep-target: the image's own, graphical); the user tester
#       (wheel, zsh, its home a subvolume, as plasma-setup makes it), its
#       password HASH (crypt(3); without it, locked); tester's snapper
#       config home_UID and one snapshot, "NAME: first boot" (NAME
#       steps.sh by default)
#   transfers
#       /etc/sysupdate.d: the image's transfers with InstancesMax=2
#       (decision 8: two versions kept)
#   update SOURCE
#       systemd-sysupdate's update from a mirror of the sysupdate set:
#       SOURCE its http(s) URL, or a directory holding it (served on
#       127.0.0.1 by python3 -m http.server for this update only).  The delta
#       proxy kde-linux-sysupdated is stopped first (the update doc's own
#       workaround), the transfers' Path= comes from /run drop-ins, gone
#       after.  Exits with updatectl's status
#   user-files V
#       tester's files to back up, in ~tester/bko-files: notes.txt, 4 MiB
#       of random bytes, a symlink, a file with a user.bko xattr, an empty
#       directory (made once, after first-boot's snapshot, so the snapshot
#       and the live home differ); per version a file from-V.txt and a line
#       more in notes.txt; and a line for V in /etc/bko-changes (the booted
#       version's /etc layer)
#   version V
#       this boot is V's (os-release's IMAGE_VERSION): /etc/bko-version V
#   oneshot V
#       the next boot, once, V's UKI: bootctl set-oneshot with the one entry
#       bootctl lists for V; prints the entry's id
#
# Nothing here prints a secret (HASH is a crypt hash, never a password).

set -euo pipefail
export LC_ALL=C PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin

die() { echo "steps.sh: $*" >&2; exit 1; }
version_ok() { [[ $1 =~ ^[0-9]{12}$ ]] || die "'$1' isn't a KDE Linux version (12 digits)"; }

step_first_boot() {
    local keep=no hash="" by=steps.sh v uid
    while [[ $# -gt 0 ]]; do
        case $1 in
            --keep-target) keep=yes; shift ;;
            --password-hash) hash=$2; shift 2 ;;
            --by) by=$2; shift 2 ;;
            -*) die "first-boot: unknown option $1" ;;
            *) break ;;
        esac
    done
    [[ $# -eq 1 ]] || die "usage: first-boot [--keep-target] [--password-hash HASH] [--by NAME] V"
    v=$1
    version_ok "$v"
    echo "$v" >/etc/bko-version
    systemctl enable sshd.service
    [[ $keep == yes ]] || systemctl set-default multi-user.target
    rm /etc/systemd/system/multi-user.target.d/bko-sshd.conf
    rmdir /etc/systemd/system/multi-user.target.d
    useradd -m -G wheel -s /bin/zsh tester
    [[ -z $hash ]] || usermod -p "$hash" tester
    touch /home/tester/.zshrc
    chown tester: /home/tester/.zshrc
    uid=$(id -u tester)
    systemctl start "kde-linux-snapper-home-config@$uid.service"
    snapper -c "home_$uid" create -d "$by: first boot"
    snapper -c "home_$uid" list
    # (head closes the pipe early: its status is the pipeline's, as before.)
    btrfs subvolume show /home/tester | head -n 3 || true
}

step_transfers() {
    local f
    [[ $# -eq 0 ]] || die "usage: transfers"
    mkdir -p /etc/sysupdate.d
    for f in /usr/lib/sysupdate.d/*.transfer; do
        sed "s/^InstancesMax=.*/InstancesMax=2/" "$f" >/etc/sysupdate.d/"${f##*/}"
    done
    grep -H InstancesMax /etc/sysupdate.d/*.transfer
}

http_pid=""
stop_http() { [[ -z $http_pid ]] || kill "$http_pid" 2>/dev/null || true; http_pid=""; }

step_update() {
    local src url port t rc=0 i
    [[ $# -eq 1 ]] || die "usage: update URL|DIR"
    src=$1
    if [[ $src =~ ^https?://[^[:space:]]+$ ]]; then
        url=${src%/}/
    elif [[ -d $src ]]; then
        [[ -s $src/SHA256SUMS && -s $src/SHA256SUMS.gpg ]] || die "$src has no SHA256SUMS(.gpg): not a sysupdate set"
        port=$(python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
        python3 -m http.server --bind 127.0.0.1 --directory "$src" "$port" >/run/bko-mirror-http.log 2>&1 &
        http_pid=$!
        trap stop_http EXIT
        url=http://127.0.0.1:$port/
        for i in $(seq 40); do
            python3 -c 'import sys, urllib.request; urllib.request.urlopen(sys.argv[1] + "SHA256SUMS", timeout=5).read(1)' "$url" 2>/dev/null && break
            [[ $i -lt 40 ]] || die "the mirror's server on $url never answered (/run/bko-mirror-http.log)"
            sleep 0.5
        done
        echo "the mirror $src served on $url"
    else
        die "update: SOURCE is an http(s) URL or a directory, not '$src'"
    fi
    set -x
    systemctl stop kde-linux-sysupdated.socket kde-linux-sysupdated.service
    for t in 50-root-x86-64-erofs 50-root-x86-64-caibx 60-esp; do
        mkdir -p /run/sysupdate.d/$t.transfer.d
        printf '[Source]\nPath=%s\n' "$url" >/run/sysupdate.d/$t.transfer.d/90-bko-mirror.conf
    done
    /usr/lib/systemd/systemd-sysupdate list || true
    time updatectl update </dev/null || rc=$?
    /usr/lib/systemd/systemd-sysupdate list || true
    ls -la /system /boot/EFI/Linux || true
    ls /system/etc.mstack.v || true
    rm -rf /run/sysupdate.d
    { set +x; } 2>/dev/null
    stop_http
    return "$rc"
}

step_user_files() {
    local v d=/home/tester/bko-files
    [[ $# -eq 1 ]] || die "usage: user-files V"
    v=$1
    version_ok "$v"
    id tester >/dev/null 2>&1 || die "no user tester: run first-boot first"
    if [[ ! -d $d ]]; then
        install -d -o tester -g tester -m 0755 "$d" "$d/empty"
        printf 'BackOtter test files, made on %s\n' "$v" >"$d/notes.txt"
        head -c 4194304 /dev/urandom >"$d/random.bin"
        ln -s notes.txt "$d/link-to-notes"
        printf 'tagged\n' >"$d/xattr.txt"
        python3 -c 'import os, sys; os.setxattr(sys.argv[1], "user.bko", sys.argv[2].encode())' "$d/xattr.txt" "$v"
    fi
    printf '%s booted at %s\n' "$v" "$(date -u +%FT%TZ)" >>"$d/notes.txt"
    printf 'only %s wrote this\n' "$v" >"$d/from-$v.txt"
    chown -hR tester:tester "$d"
    printf '%s %s\n' "$v" "$(date -u +%FT%TZ)" >>/etc/bko-changes
    ls -la "$d"
}

step_version() {
    local v got
    [[ $# -eq 1 ]] || die "usage: version V"
    v=$1
    version_ok "$v"
    # shellcheck disable=SC1091
    got=$(. /usr/lib/os-release && echo "${IMAGE_VERSION:-}")
    [[ $got == "$v" ]] || die "this boot is ${got:-no version}'s, not $v's"
    echo "$v" >/etc/bko-version
}

step_oneshot() {
    local v id
    [[ $# -eq 1 ]] || die "usage: oneshot V"
    v=$1
    version_ok "$v"
    id=$(bootctl list --json=short --no-pager | python3 -c '
import json, sys
ids = [e["id"] for e in json.load(sys.stdin) if sys.argv[1] in e.get("id", "")]
print(ids[0] if len(ids) == 1 else "")' "$v")
    [[ -n $id ]] || die "bootctl lists no single entry for $v"
    bootctl set-oneshot "$id"
    echo "$id"
}

main() {
    [[ $(id -u) == 0 ]] || die "run as root"
    local s=${1:-}
    [[ $# -gt 0 ]] && shift
    case $s in
        first-boot) step_first_boot "$@" ;;
        transfers) step_transfers "$@" ;;
        update) step_update "$@" ;;
        user-files) step_user_files "$@" ;;
        version) step_version "$@" ;;
        oneshot) step_oneshot "$@" ;;
        *) die "STEP is first-boot, transfers, update, user-files, version or oneshot" ;;
    esac
}

# The whole script is read before this line runs (bash -s reads stdin as it
# goes): nothing below main may read stdin.
if [[ ${BASH_SOURCE[0]:-$0} == "$0" ]]; then main "$@" </dev/null; exit; fi
