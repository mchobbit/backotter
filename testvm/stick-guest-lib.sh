# shellcheck shell=sh disable=SC2012,SC2013,SC2015,SC2034,SC2044,SC2046,SC2086
# Functions for the guest that a virtual USB stick is plugged into, run there by
# sh (also busybox's): testvm/stick-write-check.sh and testvm/stick-update-check.py
# put this file there as /root/sw-lib.sh.  The guest is a throwaway copy.
# /root/sw-folder names the folder that BackOtter is installed in.
PATH=$PATH:/usr/sbin:/sbin
F=$(cat /root/sw-folder 2>/dev/null) SAVED=/var/lib/backotter/stick-saved PENDING=/var/lib/backotter/stick-update
fail() { echo "$*"; exit 1; }
absent() { for f; do [ ! -e "$f" ] || fail "$f is there"; done; }
usb_disks() { for b in /sys/block/sd*; do case $(readlink -f "$b") in */usb*) [ "$(cat "$b/size")" = 0 ] || echo "${b##*/}" ;; esac; done; }
settle() { if command -v udevadm >/dev/null; then udevadm settle; fi; sleep 1; }
# root_disk: the disk under /, also through a mapping.
root_disk() {
    d=$(readlink -f "$(sed -n 's|^\(/dev/[^ ]*\) / .*|\1|p' /proc/mounts | head -n 1)"); d=${d##*/}
    while [ -n "$(ls "/sys/class/block/$d/slaves" 2>/dev/null)" ]; do d=$(ls "/sys/class/block/$d/slaves" | head -n 1); done
    [ ! -e "/sys/class/block/$d/partition" ] || { d=$(readlink -f "/sys/class/block/$d/.."); d=${d##*/}; }
    echo "$d"
}
# close PATTERN: unmounts what /proc/mounts names so (by its device: a place may have a space in it).
close() { for m in $(grep "^$1" /proc/mounts | sed 's/ .*//'); do umount "$m" || umount -l "$m"; done; }
# desktop PART: a FAT, mounted as a desktop does it; says where.
desktop() {
    for i in 1 2 3 4 5 6 7 8 9 10; do [ ! -b "/dev/$1" ] || break; sleep 1; done
    if command -v udisksctl >/dev/null; then udisksctl mount -b "/dev/$1" >/dev/null || fail "udisksctl doesn't mount $1"
    else mkdir -p /media/anna/PHOTOS; mount -t vfat "/dev/$1" /media/anna/PHOTOS || fail "$1 can't be mounted"; fi
    sed -n "s|^/dev/$1 \([^ ]*\) .*|\1|p" /proc/mounts | head -n 1
}
# tool PROGRAM [PACKAGE]: put into this throwaway copy where it is missing.
tool() {
    ! command -v "$1" >/dev/null || return 0
    if command -v apt-get >/dev/null; then
        grep -rqs -e '^deb ' -e '^URIs:' /etc/apt/sources.list /etc/apt/sources.list.d ||
            echo "deb http://deb.debian.org/debian $(sed -n 's/^VERSION_CODENAME=//p' /etc/os-release) main" >/etc/apt/sources.list.d/sw.list
        { apt-get -q update && DEBIAN_FRONTEND=noninteractive apt-get -qy install "${2:-$1}"; } >/root/sw-apt.log 2>&1 || tail -n 3 /root/sw-apt.log
    fi
    command -v "$1" >/dev/null || fail "no $1 here, and it can't be installed"
    echo "${2:-$1}" >>/root/sw-installed
}
pid_of() { for q in /proc/[0-9]*; do case "$(tr '\0' ' ' 2>/dev/null <"$q/cmdline")" in *"$1"*"${2-}"*) echo "${q#/proc/}"; return 0 ;; esac; done; return 1; }
# stick_write: the process id of `stick write` itself, not of a shell or sudo around it.
stick_write() { pid_of "$F/bko-backup stick write "; }
stick_update() { pid_of "$F/bko-backup stick update "; }
# drive_is UUID: the settings name that drive.
drive_is() {
    [ -e /root/sw-real.json ] || cp -p /var/lib/backotter/config.json /root/sw-real.json
    u=$(sed -n 's/.*"uuid": "\([^"]*\)".*/\1/p' /root/answers.json)
    sed "s/$u/$1/g" /root/sw-real.json >/root/sw-new.json; ! cmp -s /root/sw-real.json /root/sw-new.json || fail "config.json doesn't name $u"
    cat /root/sw-new.json >/var/lib/backotter/config.json
}
hold_backup() {
    head -c 402653184 /dev/urandom >/root/ballast; sync
    "$F/bko-backup" run --no-stick >/root/sw-backup 2>&1 </dev/null &
    i=0
    until q=$(pid_of " --password-file /var/lib/backotter/password") && tr '\0' ' ' <"/proc/$q/cmdline" | grep -q ' backup '; do
        i=$((i + 1)); [ $i -lt 3000 ] || fail "no backup seen"; sleep 0.1
    done
    kill -STOP "$q"; echo "$q" >/root/sw-held
}
let_go() {
    kill -CONT "$(cat /root/sw-held)"
    i=0; while pid_of "$F/bko-backup run" >/dev/null; do i=$((i + 1)); [ $i -lt 3000 ] || fail "the backup doesn't end"; sleep 0.2; done
    rm -f /root/ballast /root/sw-held
}
# automounter: mounts each new file system as soon as udisks tells of it, as a desktop does.  Its notes: SECONDS DEVICE PLACE.
automounter() {
    udisksctl status >/dev/null || fail "no udisks here"
    : >/root/sw-mounted
    cat >/root/sw-auto.sh <<'EOA'
echo $$ >/root/sw-auto
mkfifo /root/sw-pipe 2>/dev/null
udisksctl monitor >/root/sw-pipe &
trap 'kill $!; exit' TERM
while read -r line; do
    echo "$line" >>/root/sw-monitor
    case $line in
        *block_devices/*) d=${line##*block_devices/}; d=${d%%[!a-z0-9]*}; case $line in *Added*) ;; *) continue ;; esac ;;
        # (Not at any change: an unmount is one too, and no desktop mounts again after it.)
        *IdUsage:*filesystem*) ;;
        *) continue ;;
    esac
    case $d in sd*) ;; *) continue ;; esac
    ! grep -q "^/dev/$d " /proc/mounts || continue
    r=$(udisksctl mount --no-user-interaction -b "/dev/$d" 2>&1) && echo "$(date +%s) /dev/$d $r" >>/root/sw-mounted
done </root/sw-pipe
EOA
    setsid sh /root/sw-auto.sh >/dev/null 2>&1 </dev/null &
    sleep 2
}
# clean: after a case, whatever became of it.
clean() {
    [ ! -e /root/sw-held ] || kill -CONT "$(cat /root/sw-held)"
    for f in /root/sw-auto /root/sw-holder; do [ ! -e $f ] || kill "$(cat $f)" 2>/dev/null; rm -f $f; done
    ! p=$(stick_write) || kill -KILL "$p"
    ! p=$(stick_update) || kill -KILL "$p"
    close '/dev/[^ ]* /media/'; close '/dev/[^ ]* /run/media/'
    rm -rf $SAVED $SAVED.part $PENDING /root/r /root/v1
    [ ! -e /root/sw-real.json ] || mv /root/sw-real.json /var/lib/backotter/config.json
    [ ! -e /var/lib/backotter/config.json ] || mv /var/lib/backotter/config.json /root/sw-config.json
    [ ! -s /root/sw-installed ] || { sort -u /root/sw-installed; rm /root/sw-installed; }
}
