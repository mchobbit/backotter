#!/usr/bin/env bash
# What cell.sh runs in a test guest, as root (docs/design/mondo-testing.md,
# "Tier 3: a real restore").
#
#   guest.sh awkward   files that a backup program can get wrong, below
#                      /srv/awkward and /var/lib/awkward.  Says so if the file system
#                      has no attributes and no ACLs (NILFS2): they are left out then
#   guest.sh by-hand   mounts what only somebody at the keyboard has mounted: debian13-sv's
#                      subvolume @byhand.  Says where; "nothing" on every other guest
#   guest.sh state     what must be the same before the backup and after the
#                      restore, as text.  Lines below "== note" may differ.  No
#                      section is empty: "nothing" says that nothing was found.
#                      "== end" is the last line, and the exit status 0, only if
#                      nothing took too long
set -u
export LC_ALL=C.UTF-8

awkward() {
    set -e
    local attr="" acl=""       # or ":", which does nothing
    mkdir -p /srv/awkward/{a,zz} /var/lib/awkward; cd /srv/awkward
    # Only where the file system can't, not where a tool fails.
    : > zz/try
    if ! LC_ALL=C setfattr -n user.bko -v 1 zz/try 2> zz/said; then
        grep -q "Operation not supported" zz/said; attr=: acl=:; echo "no attributes on $(stat -f -c %T .)"
    fi
    rm zz/try zz/said
    echo plain > a/plain; touch -d '2020-02-02 02:02:02.123456789 UTC' a/plain
    # Links: in one directory, in two, and far enough away for another set.
    echo hard > a/hard1; ln a/hard1 a/hard2; ln a/hard1 zz/hard3; ln a/hard1 /var/lib/awkward/hard4 || echo "/var/lib is another file system"
    ln -s ../a/plain zz/link; ln -s /nonexistent zz/dangling; ln -s /srv/awkward/a zz/absolute
    touch -h -d '2019-01-01 UTC' zz/link
    # Attributes, with a value of odd bytes, and a capability (cap_net_raw+ep).
    echo x > a/xattr; $attr setfattr -n user.bko -v hello a/xattr; $attr setfattr -n user.bytes -v 0x00ff0a3d a/xattr
    $attr setfattr -n trusted.bko -v t a/xattr
    cp /bin/true a/cap; $attr setfattr -n security.capability -v 0x0100000200200000000000000000000000000000 a/cap
    # ACLs, by a name and by a number that has none, and a directory's default.
    echo acl > a/acl; $acl setfacl -m u:daemon:rw,g:4242:r a/acl
    mkdir a/dacl; $acl setfacl -d -m g:adm:rx a/dacl; echo in > a/dacl/in
    cp /bin/true a/suid; chown daemon:adm a/suid; chmod 4750 a/suid
    echo owner > a/owner; chown 12345:54321 a/owner
    mkfifo a/fifo; mknod a/null c 1 3; mkdir -m 1777 a/sticky; mkdir -m 2700 a/setgid; : > a/empty
    # Names.  Mondo loses the one with a newline.
    echo n > $'a/new\nline'; echo q > "a/quo'te \"dq\" \$x"; echo u > a/ünïcödé; echo b > 'a/sp  ace'
    echo s > 'a/back\slash'; echo g > 'a/glob*?[x]'; echo d > a/-dash; echo l > $'a/latin\xe9'
    echo L > "a/$(printf 'l%.0s' {1..255})"
    # One of 300 MB, which Mondo cuts into slices, with two names.
    dd if=/dev/urandom of=a/big bs=1M count=300 status=none
    chown daemon:adm a/big; chmod 640 a/big; $attr setfattr -n user.big -v yes a/big; $acl setfacl -m u:4242:r a/big
    touch -d '2021-03-03 03:03:03.987654321 UTC' a/big; ln a/big zz/big2
    # Holes, in a long file and in a short one; and zeros that are none.
    truncate -s 200M a/sparse; printf end | dd of=a/sparse bs=1 seek=209715197 conv=notrunc status=none
    truncate -s 1M a/sparse-short; echo end >> a/sparse-short
    head -c 1M /dev/zero > a/zeros
    chattr +i a/empty || :
    sync
}

by_hand() {
    local dev; dev=$(findmnt -nro SOURCE /); dev=${dev%%[[]*}
    if [ -d /srv/byhand ]; then mount -o subvol=@byhand "$dev" /srv/byhand && echo /srv/byhand; else echo nothing; fi
}

something() { grep -a . || echo nothing; }

state() {
    local rc=0 x
    echo "== system"
    if [ -d /run/systemd/system ]; then
        timeout 300 systemctl is-system-running --wait
        [ $? != 124 ] || { echo "still starting after 300 s"; rc=1; }
        systemctl --failed --no-legend --plain | awk '{print "failed " $1}' | sort
    else
        ps -o comm= -p 1; service --status-all 2>&1 | sort
    fi
    echo "== mounts"      # what is on a disk: not the backup's, nor a snap's
    findmnt -rn --real -o TARGET,SOURCE,FSTYPE,OPTIONS | grep -vE "^${WORK:-/mnt/work} | squashfs |^/proc/|^/run/" | sort
    echo "== swaps"
    awk 'NR > 1 {print $1, $2, $3}' /proc/swaps | while read -r dev rest; do
        # dm-1 is a number of the day.
        n=/sys/class/block/${dev##*/}/dm/name; [ ! -r "$n" ] || dev=/dev/mapper/$(cat "$n")
        echo "$dev $rest"
    done | something
    echo "== selinux"
    if command -v getenforce > /dev/null; then getenforce; else echo none; fi
    echo "== fstab"
    findmnt --verify 2>&1 | tail -n 1
    echo "== firmware"
    if [ -d /sys/firmware/efi ]; then
        echo UEFI
        od -An -tu1 /sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c | awk '{print "secure boot " $NF}'
    else echo BIOS; fi
    echo "== packages"    # what the package manager finds changed
    if command -v dpkg > /dev/null; then x=$(timeout 900 dpkg --verify 2>&1)
    elif command -v rpm > /dev/null; then x=$(timeout 900 rpm -Va --nomtime 2>&1)
    else x="no package manager that is known here"
    fi
    [ $? != 124 ] || { echo "not done after 900 s"; rc=1; }
    sort <<< "$x" | something
    echo "== note"
    uname -r; cat /proc/cmdline
    if [ -d /sys/firmware/efi ] && command -v efibootmgr > /dev/null; then efibootmgr; fi
    journalctl -b --no-pager 2> /dev/null | grep -c 'avc:.*denied'
    systemd-analyze time 2> /dev/null
    df -B1 --output=target,used / 2> /dev/null | tail -n 1
    [ "$rc" != 0 ] || echo "== end"
    return "$rc"
}

case ${1:-} in
awkward) awkward ;;
by-hand) by_hand ;;
state) state ;;
*) sed -n '2,/^set /s/^# \{0,1\}//p' "$0" >&2; exit 2 ;;
esac
