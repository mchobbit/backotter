#!/bin/bash
# Install EasyOS 7.5.3 (Excalibur series, Devuan packages) on a real UEFI
# machine from another running Linux (the BackOtter rescue stick), the way
# its author tells you to: dd the drive image to the whole disk.  Then the
# first boot's questions are answered in advance, offline, by writing into
# the working partition exactly what EasyOS's own first boot writes with
# those answers, replayed from the image's own initrd (/init and inc/*, the
# copy of /skeleton and /etc/shadow inside it, extracted here at run time),
# for BackShot1 (docs/design/easyos.md).  As root, on the rescue:
#
#   easyos-bootstrap.sh SERIAL IMG KEYS_DIR HOSTNAME
#
#   SERIAL    the one disk to ERASE, by serial number (lsblk -dno SERIAL):
#             not a USB disk, not the one holding IMG or KEYS_DIR, not the
#             stick's; 512-byte logical sectors (the image's MBR counts them)
#   IMG       easy-7.5.3-amd64.img (the mirror's: easyos.org refuses scripted
#             downloads; the author publishes an MD5 only and signs nothing);
#             its size and SHA-256 are checked here
#   KEYS_DIR  BackShot1's keys/ on the backup drive: authorized_keys (root's
#             login) and ssh_host_ed25519_key{,.pub} (the fixed host key)
#
# The disk is the image, byte for byte (MBR): p1 at sector 2048, 96256
# sectors, type ef, bootable, FAT label EASYOS1 holding Limine (removable
# path EFI/BOOT/BOOTX64.EFI, limine.conf timeout 0, cmdline wkg_uuid= p2's
# UUID wkg_dir=easyos/); p2 at 98304, 2310144 sectors (1128 MiB), ext4 label
# easyos2 with the encrypt feature, easyos/{vmlinuz,initrd,easy.sfs}.  No
# UUID, label, feature or partition is changed.  No NVRAM entry is made or
# needed: the firmware's own boot option for the disk takes the removable
# path, as with the author's dd'd USB sticks and SSDs.  The ext4 is grown to
# the end of the disk by EasyOS's first boot (inc/01resize-wkg: fdisk then
# resize2fs, done only while p2 is still the image's 98304 + 1128 MiB, so
# exactly once), as the author's install note says; that is vendor
# behaviour and safe offline (the partition and file system are unmounted
# then), so it is left to EasyOS.
#
# What the first boot would write, with these answers (inc/02read-wkg,
# inc/03first-boot-kb-pw, inc/05first-boot-extra), written here instead:
#   easyos/.qlang           "en" (no newline), so /sbin/ask-language isn't run
#   containers releases files sfs .session .tempwork data   made as 03 makes
#                           them, then /skeleton's containers (with each
#                           one's .sessionSKEL copied into its .session),
#                           releases, files and sfs copied in (cp -a)
#   sfs/settings/initrd/CONFIG   KEYMAP='us' (ENTER at the keyboard prompt:
#                           the 45th of the initrd's /lib/keymaps),
#                           ALLOW_ASK_PW='' (ENTER at the password prompt: no
#                           fscrypt policy anywhere, so no later boot asks),
#                           KB_HW_PROFILE='<profile>'
#   sfs/settings/initrd/keymap.<profile>   "us"; <profile> is computed on
#                           this rescue by init's own pipeline (the names of
#                           the input devices that have a capslock LED); it
#                           runs on the same machine, so the first boot's
#                           inc/04next-boot-kb-pw finds its keymap and asks
#                           nothing.  Should the profile differ (a USB
#                           keyboard plugged in for the rescue only), 04 asks
#                           once, read -t 300, and on the timeout writes the
#                           new profile's keymap.us itself: a 5-minute wait,
#                           once, nothing else
#   .session/session1/root (700) and .session/tempwork, as 03 makes them
#   .session/session1/etc/shadow   as 05 writes it (the initrd's /etc/shadow
#                           less its root and zeus lines, then zeus and
#                           root, mode 644 as 05's touch and > leave it), but
#                           zeus "!" and root "*": a root line, so 05 asks no
#                           root password; "*" rather than "!", because this
#                           sshd (UsePAM unset, so off) refuses every login,
#                           keys too, to an account whose hash starts with
#                           "!"; "*" is the image's own root entry and no
#                           password matches it
#   easyos/.zramtl.flg      "0" (as /usr/sbin/ask-save-zram1 writes it): the
#                           upper layer is .session/session1 itself, written
#                           as it goes, not a zram copy saved (and asked
#                           about) at shutdown; the one deliberate change to
#                           the author's defaults (EOS_TOP_LEVEL_ZRAM=1)
# The first boot then runs as any later boot: the menu waits 15 s and boots
# by itself, 05 makes root's GnuPG key (unprompted), 07new-version moves
# easy.sfs into sfs/easyos/ and snapshots the session as
# releases/easy-7.5.3/rw-7.5.3.sfs.  Nothing is written that 07 would treat
# as an upgrade (no .session/session1/etc/DISTRO_SPECS).
#
# Then, for BackShot1 only, written into .session/session1 through an
# overlay mounted as EasyOS's initrd mounts it (lower easy.sfs, inc/layer0's
# options), so each file changed is a genuine overlay copy-up of the sfs's
# (owner and mode kept, content rewritten in place); a chroot into it (its
# own /dev, never the host's) runs the image's sshd -t / -T and xauth:
#   /etc/ssh/sshd_config    the image's, with a BackShot1 block first: root
#                           by key only (PermitRootLogin prohibit-password,
#                           PasswordAuthentication no, KbdInteractive no) and
#                           HostKey only the fixed ed25519 key; the image's
#                           lines that would contradict it commented out (it
#                           has no Include, so no drop-in would be read)
#   /etc/ssh/ssh_host_ed25519_key{,.pub}   the fixed host key (the image
#                           ships the same host keys to every user; the
#                           others stay, unused)
#   /root/.ssh/authorized_keys
#   /etc/hosts.allow        plus "sshd: ALL": the image's sshd-session is
#                           built with TCP wrappers and its hosts.deny is
#                           ALL: ALL, hosts.allow ALL: LOCAL
#   /etc/init.d/sshd-backshot1   a new start script (mode 755), run by
#                           rc.services at boot and rc.shutdown at
#                           poweroff, starting the image's /usr/sbin/sshd.
#                           The image's /etc/init.d/sshd is left as it is
#                           (644: off, BUILD_CHOICE_INITD_DAEMON_DEFAULT_OFF):
#                           made executable it would not start sshd, as it
#                           runs /usr/libexec/openssh/sshd_check_keys, which
#                           7.5.3 doesn't have, under set -e
#   the host name           as EasyOS's own hostname-set does it:
#                           /etc/hostname (no newline), /etc/hosts
#                           "127.0.0.1 localhost HOSTNAME", a fresh X cookie
#                           for HOSTNAME/unix:0 in /root/.Xauthority (xauth),
#                           smb.conf's netbios name if it has one (7.5.3's
#                           doesn't).  Not EASYPC: rc.sysinit renames that.
# Wired DHCP at boot is the image's own: /etc/init.d/network-manager is
# executable, rc.services starts NetworkManager (keyfile plugin, internal
# DHCP, no no-auto-default), which brings up "Wired connection 1" with no
# GUI.  No firewall is on by default (no rc.firewall in /etc/init.d;
# firewall_ng installs one only when a person runs it), so nothing is
# opened.  No mDNS: the image has avahi's client libraries but no
# avahi-daemon, and nothing is downloaded, so HOSTNAME.local doesn't
# resolve; BackShot1 uses the address.  The desktop is left on (tty1's
# autologin starts X): BackShot1 doesn't need it gone, and the boot doesn't
# wait for it.
#
# Needs nothing from the network.  Prints BKO-EASYOS-INSTALL-OK.

set -euo pipefail
USAGE="usage: easyos-bootstrap.sh SERIAL IMG KEYS_DIR HOSTNAME"
IMG_NAME=easy-7.5.3-amd64.img
IMG_BYTES=1234173952
IMG_SHA256=08b06fc3b289923a82bdf3e0bdbe9cef0ef611b520ddecc62d9b85440bc373b4
DISTRO_VER=7.5.3
# The image's partitions (sfdisk -d, 512-byte sectors) and its working
# partition (limine.conf's wkg_uuid= and wkg_dir=).
P1_START=2048
P1_SIZE=96256
P2_START=98304
P2_SIZE=2310144
WKG_UUID=0be90b8b-f199-4087-a35e-8c30e52b6bf4
WKG_DIR=easyos
# inc/layer0's overlay options (session on the working partition, sfs not
# copied to RAM; layer1, sfs in RAM, has the same).
OVL_OPTS=xino=on,nfs_export=off,index=off,uuid=null,verity=off,redirect_dir=off,metacopy=off
# The answers: ENTER at the keyboard prompt (number 45), language en, no
# password, the session written straight to the working partition.
KB_ENTER=45
KEYMAP=us
QLANG=en
ZRAMTL=0
# 05first-boot-extra's shadow lines (its fixed day 17693).
SHADOW_DAY=17693
START_SCRIPT=sshd-backshot1
W=/run/bko-easyos
umask 022    # init's (the kernel's default): 03 and 05's files get its modes

die() { echo "easyos-bootstrap: $*" >&2; exit 1; }
step() { echo "== $(date +%T) $*"; }

# --- EasyOS's rules, as functions (the unit tests run them) -----------------------------

# mbr_parts SFDISK_DUMP: "label: dos" and, for each partition, "N START SIZE
# TYPE BOOT" (BOOT * or -), from `sfdisk -d`'s output.
mbr_parts() {
    printf '%s\n' "$1" | awk '
        /^label:/ { print "label: " $2; next }
        /^\/dev\/.* : / {
            dev = $1; sub(/^.*[^0-9]/, "", dev)
            line = $0; sub(/^[^:]*: */, "", line)
            n = split(line, f, /, */); st = ""; sz = ""; ty = ""; bo = "-"
            for (i = 1; i <= n; i++) {
                gsub(/ /, "", f[i])
                if (f[i] ~ /^start=/) { st = f[i]; sub(/^start=/, "", st) }
                else if (f[i] ~ /^size=/) { sz = f[i]; sub(/^size=/, "", sz) }
                else if (f[i] ~ /^type=/) { ty = f[i]; sub(/^type=/, "", ty) }
                else if (f[i] == "bootable") bo = "*"
            }
            print dev " " st " " sz " " ty " " bo
        }'
}

# image_parts: what mbr_parts must say of the disk once the image is on it.
image_parts() {
    echo "label: dos"
    echo "1 $P1_START $P1_SIZE ef *"
    echo "2 $P2_START $P2_SIZE 83 -"
}

# kb_hw_profile ROOT: init's NEW_KB_HW_PROFILE, from ROOT/sys (ROOT empty:
# this machine): each input device with a capslock LED, in ls order, its
# name, newlines dropped, then only [0-9a-zA-Z], at most 60 characters.
# init's "cut -f 1-5 -d /" is the LED's parent, /sys/class/input/inputN.
kb_hw_profile() {
    { LC_ALL=C ls -1 -d "$1"/sys/class/input/*/*::capslock 2>/dev/null || true; } |
        sed 's%/[^/]*$%%' | { xargs -r -I XXX cat XXX/name 2>/dev/null || true; } |
        LC_ALL=C tr -d '\n' | LC_ALL=C sed -e 's%[^0-9a-zA-Z]%%g' | cut -c 1-60
}

# config_text KEYMAP ALLOW_ASK_PW KB_HW_PROFILE: 03's
# sfs/settings/initrd/CONFIG.
config_text() {
    echo "KEYMAP='$1'"
    echo "ALLOW_ASK_PW='$2'"
    echo "KB_HW_PROFILE='$3'"
}

# shadow_text: the initrd's /etc/shadow (stdin) as 05 writes
# .session/session1/etc/shadow: its lines but those starting zeus or root,
# then zeus and root with 05's fields; zeus locked, root no password ("*").
shadow_text() {
    { grep -v -E '^zeus|^root' || true; }
    echo "zeus:!:$SHADOW_DAY:0:99999:7:::"
    echo "root:*:$SHADOW_DAY:0:99999:7:::"
}

# sshd_config_text: the image's sshd_config (stdin) with BackShot1's block
# first (sshd takes a keyword's first value; HostKey lines add up, so the
# image's own, if any, are commented out like every line that would say
# otherwise).
sshd_config_text() {
    printf '# BackShot1 (easyos-bootstrap.sh): root by key only, the fixed host key.\n'
    printf 'PermitRootLogin prohibit-password\nPasswordAuthentication no\nKbdInteractiveAuthentication no\n'
    printf 'HostKey /etc/ssh/ssh_host_ed25519_key\n\n'
    awk '{
        k = $1; sub(/^[ \t]+/, "", k); k = tolower(k)
        if (k ~ /^(permitrootlogin|passwordauthentication|kbdinteractiveauthentication|challengeresponseauthentication|hostkey)$/) {
            print "#BackShot1# " $0; next
        }
        print
    }'
}

# hosts_text HOSTNAME: /etc/hosts as hostname-set writes it from the old one
# (stdin): "127.0.0.1 localhost HOSTNAME", then the old lines without the
# word localhost.
hosts_text() {
    echo "127.0.0.1 localhost $1"
    grep -vw 'localhost' || true
}

# hosts_allow_text: /etc/hosts.allow (on stdin) as it was, plus "sshd: ALL"
# unless it has that line (the daemon name the image's sshd-session gives
# libwrap); hosts.deny stays as it is.
hosts_allow_text() {
    local f
    f=$(cat; echo .)
    f=${f%.}
    printf '%s' "$f"
    [[ -z $f || $f == *$'\n' ]] || echo
    grep -qx 'sshd: ALL' <<<"$f" || echo 'sshd: ALL'
}

# initrd_unpacker MAGIC: how to read an initrd that starts with MAGIC (its
# first six bytes, hex): cat for a plain newc cpio (7.5.3's), else the
# decompressor; nothing (and status 1) for anything else.
initrd_unpacker() {
    case $1 in
        30373037303[12]) echo cat ;;
        1f8b*) echo "gzip -dc" ;;
        fd377a585a00) echo "xz -dc" ;;
        28b52ffd*) echo "zstd -dc" ;;
        *) return 1 ;;
    esac
}

# newc_reader_py: a newc cpio reader for python3 -I -c (the rescue has no
# cpio): reads one archive on stdin and makes, in DEST (argv 1, a real
# directory), the entries whose names match a PATTERN (argv 2...; fnmatch,
# as cpio's: * matches / too), as `cpio -idm` would as root: missing parent
# directories made (0755 under umask 022), regular files, directories,
# symlinks and hard links with their mode, owner (when root) and mtime
# (directories' set last); device nodes, FIFOs and sockets are skipped (the
# replay reads none).  It refuses, before or while writing: a bad header, a
# truncated archive, data after the trailer (a second archive), any name
# that is absolute or has an empty, "." or ".." part, a path whose parent
# inside DEST isn't a real directory (a symlink planted by an earlier
# entry), and any path that exists already.  Prints "N made, M skipped".
newc_reader_py() {
    cat <<'EOF'
import fnmatch, os, stat, sys

def die(msg):
    sys.stderr.write("newc: %s\n" % msg)
    sys.exit(1)

if len(sys.argv) < 3:
    die("usage: DEST PATTERN...")
dest = os.fsencode(sys.argv[1])
pats = [os.fsencode(p) for p in sys.argv[2:]]
try:
    if not stat.S_ISDIR(os.lstat(dest).st_mode):
        die("%s isn't a directory" % sys.argv[1])
except FileNotFoundError:
    die("no %s" % sys.argv[1])
root = os.geteuid() == 0
data = sys.stdin.buffer.read()

def clean(name):
    if name.startswith(b"./"):
        name = name[2:]
    if name in (b"", b"."):
        return None
    if name.startswith(b"/"):
        die("absolute name %r" % name)
    if any(p in (b"", b".", b"..") for p in name.split(b"/")):
        die("unsafe name %r" % name)
    return name

def place(rel, isdir=False):
    cur = dest
    for part in rel.split(b"/")[:-1]:
        cur = os.path.join(cur, part)
        try:
            st = os.lstat(cur)
        except FileNotFoundError:
            os.mkdir(cur, 0o755)
            continue
        if not stat.S_ISDIR(st.st_mode):
            die("%r: %r isn't a directory" % (rel, cur))
    path = os.path.join(dest, rel)
    if os.path.lexists(path) and not (isdir and stat.S_ISDIR(os.lstat(path).st_mode)):
        die("%r exists already" % rel)
    return path

def write(path, body, e):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
    try:
        view = memoryview(body)
        while view:
            view = view[os.write(fd, view):]
        if root:
            os.fchown(fd, e["uid"], e["gid"])
        os.fchmod(fd, e["mode"] & 0o7777)
    finally:
        os.close(fd)
    os.utime(path, (e["mtime"], e["mtime"]), follow_symlinks=False)

def oserror(kind, value, tb):
    if issubclass(kind, OSError):
        die(str(value))
    sys.__excepthook__(kind, value, tb)

sys.excepthook = oserror
pos, made, skipped = 0, 0, 0
dirs, written, pending = [], {}, {}
while True:
    if pos + 110 > len(data):
        die("truncated header at byte %d" % pos)
    hdr = data[pos:pos + 110]
    if hdr[:6] not in (b"070701", b"070702"):
        die("not a newc header at byte %d" % pos)
    try:
        f = [int(hdr[6 + 8 * i:14 + 8 * i], 16) for i in range(13)]
    except ValueError:
        die("bad header at byte %d" % pos)
    ino, mode, uid, gid, nlink, mtime, size, dmaj, dmin, _, _, namesize, _ = f
    npos = pos + 110
    if namesize < 1 or npos + namesize > len(data):
        die("bad name size at byte %d" % pos)
    raw = data[npos:npos + namesize]
    if raw[-1:] != b"\0" or b"\0" in raw[:-1]:
        die("bad name at byte %d" % pos)
    dpos = (npos + namesize + 3) & ~3
    end = dpos + size
    if end > len(data):
        die("truncated data for %r" % raw[:-1])
    body = data[dpos:end]
    pos = (end + 3) & ~3
    if raw[:-1] == b"TRAILER!!!":
        break
    name = clean(raw[:-1])
    if name is None:
        continue
    want = any(fnmatch.fnmatchcase(name, p) for p in pats)
    e = {"mode": mode, "uid": uid, "gid": gid, "mtime": mtime}
    kind = stat.S_IFMT(mode)
    if kind == stat.S_IFREG and nlink > 1:
        key = (ino, dmaj, dmin)
        if key in written:
            if want:
                os.link(written[key], place(name))
                made += 1
        elif size == 0:
            if want:
                pending.setdefault(key, []).append((place(name), e))
        else:
            todo = pending.pop(key, [])
            if want:
                todo.insert(0, (place(name), e))
            if todo:
                write(todo[0][0], body, e)
                written[key] = todo[0][0]
                for path, _ in todo[1:]:
                    os.link(todo[0][0], path)
                made += len(todo)
        continue
    if not want:
        continue
    path = place(name, kind == stat.S_IFDIR)
    if kind == stat.S_IFDIR:
        if not os.path.lexists(path):
            os.mkdir(path, 0o700)
        dirs.append((path, e))
    elif kind == stat.S_IFREG:
        write(path, body, e)
    elif kind == stat.S_IFLNK:
        os.symlink(body, path)
        if root:
            os.lchown(path, uid, gid)
        os.utime(path, (mtime, mtime), follow_symlinks=False)
    else:
        skipped += 1
        continue
    made += 1
if data[pos:].strip(b"\0"):
    die("data after the trailer at byte %d (a second archive?)" % pos)
for key, todo in pending.items():
    write(todo[0][0], b"", todo[0][1])
    for path, _ in todo[1:]:
        os.link(todo[0][0], path)
    made += len(todo)
for path, e in sorted(dirs, key=lambda d: -d[0].count(b"/")):
    if root:
        os.lchown(path, e["uid"], e["gid"])
    os.chmod(path, e["mode"] & 0o7777)
    os.utime(path, (e["mtime"], e["mtime"]))
print("%d made, %d skipped" % (made, skipped))
EOF
}

# start_script_text: /etc/init.d/sshd-backshot1.
start_script_text() {
    cat <<'EOF'
#!/bin/sh
# BackShot1 (easyos-bootstrap.sh): root's SSH.  rc.services runs every
# executable /etc/init.d/* with start at boot, rc.shutdown with stop.  The
# image's own /etc/init.d/sshd stays off: it runs
# /usr/libexec/openssh/sshd_check_keys, which EasyOS 7.5.3 doesn't have.
# start-stop-daemon matches the pid file and the executable both, so a pid
# file left by a power cut that names another process starts sshd anyway.
PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
case "$1" in
start)
    mkdir -p -m 755 /run/sshd
    [ -s /etc/ssh/ssh_host_ed25519_key ] || ssh-keygen -q -t ed25519 -N '' -f /etc/ssh/ssh_host_ed25519_key
    start-stop-daemon --start --quiet --oknodo --pidfile /run/sshd.pid --exec /usr/sbin/sshd
    ;;
stop)
    start-stop-daemon --stop --quiet --oknodo --pidfile /run/sshd.pid --exec /usr/sbin/sshd
    ;;
restart)
    "$0" stop
    "$0" start
    ;;
*)
    echo "usage: $0 start|stop|restart" >&2
    exit 1
    ;;
esac
exit 0
EOF
}

# --- Arguments --------------------------------------------------------------------------
[[ $# -eq 4 ]] || die "$USAGE"
SERIAL=$1 IMG=$2 KEYS=$3 HOST=$4
[[ $SERIAL =~ ^[A-Za-z0-9._-]+$ ]] || die "SERIAL \"$SERIAL\" isn't a plain serial number"
[[ $HOST =~ ^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$ ]] || die "HOSTNAME \"$HOST\" isn't a plain host name"
[[ $HOST != easypc ]] || die "HOSTNAME easypc is the one rc.sysinit replaces with a random name"
[[ $IMG == /* && $KEYS == /* ]] || die "IMG and KEYS_DIR take absolute paths"
[[ $EUID -eq 0 ]] || die "run it as root"
[[ -d /sys/firmware/efi/efivars ]] || die "this system wasn't booted by UEFI"
[[ -s $IMG ]] || die "no $IMG"
for f in authorized_keys ssh_host_ed25519_key ssh_host_ed25519_key.pub; do
    [[ -s $KEYS/$f ]] || die "no $KEYS/$f"
done
for t in lsblk findmnt blkid blockdev wipefs udevadm sha256sum sfdisk dumpe2fs lsattr losetup chroot mknod cmp \
    find awk od stat python3; do
    command -v $t >/dev/null || die "this system has no $t"
done
for m in loop squashfs overlay vfat ext4; do
    grep -qw "$m" /proc/filesystems 2>/dev/null || modprobe "$m" 2>/dev/null || true
done

step "checking $(basename "$IMG")"
size=$(stat -Lc %s "$IMG")
[[ $size == "$IMG_BYTES" ]] || die "$IMG is $size bytes, not $IMG_BYTES ($IMG_NAME)"
sum=$(sha256sum "$IMG" | awk '{ print $1 }')
[[ $sum == "$IMG_SHA256" ]] || die "$IMG's sha256 is $sum, not $IMG_SHA256 ($IMG_NAME)"

# The disk, by serial and nothing else: not USB, nor the one holding the
# image or the keys (the backup drive), nor the stick's.
holder() { lsblk -snlpo NAME,TYPE "$1" 2>/dev/null | awk '$2 == "disk" { print $1 }'; }
disks=$(lsblk -dnrpo NAME,TYPE,SERIAL | awk -v s="$SERIAL" '$2 == "disk" && $3 == s { print $1 }')
[[ -n $disks && $(wc -l <<<"$disks") -eq 1 ]] || die "not exactly one disk has serial $SERIAL (found: $(paste -sd ' ' - <<<"${disks:-none}"))"
DISK=$disks
[[ $(lsblk -dno TRAN "$DISK" | tr -d ' ') != usb ]] || die "$DISK (serial $SERIAL) is a USB disk"
for p in "$IMG" "$KEYS"; do
    [[ $(holder "$(findmnt -nro SOURCE --target "$p")") != "$DISK" ]] || die "$p is on $DISK"
done
if src=$(findmnt -nro SOURCE /cdrom 2>/dev/null) && [[ -n $src ]]; then
    [[ $(holder "$src") != "$DISK" ]] || die "the stick is on $DISK"
fi
if lsblk -nro MOUNTPOINTS "$DISK" | grep -q .; then die "something on $DISK is mounted"; fi
lss=$(blockdev --getss "$DISK")
[[ $lss == 512 ]] || die "$DISK has $lss-byte logical sectors: the image's MBR counts 512-byte ones"
sectors=$(blockdev --getsz "$DISK")
(( sectors * 512 >= 4 * 1024 * 1024 * 1024 )) || die "$DISK is smaller than 4 GiB"
part() { case $DISK in *[0-9]) echo "${DISK}p$1" ;; *) echo "$DISK$1" ;; esac; }
BOOTP=$(part 1) WKGP=$(part 2)

# --- Work space -------------------------------------------------------------------------
# $W is a private tmpfs: nothing mounted below it reaches other mount
# namespaces.
in_chroot_procs() {
    local p r
    for p in /proc/[0-9]*; do
        r=$(readlink "$p/root" 2>/dev/null) || continue
        [[ $r == "$W"/* ]] && echo "${p#/proc/}"
    done
    return 0
}
teardown() {
    local pids
    findmnt -rn "$W" >/dev/null || return 0
    pids=$(in_chroot_procs)
    if [[ -n $pids ]]; then
        echo "stopping $(wc -w <<<"$pids") processes left in the chroot"
        # shellcheck disable=SC2086
        kill $pids 2>/dev/null || true
        sleep 2
        pids=$(in_chroot_procs)
        # shellcheck disable=SC2086
        [[ -z $pids ]] || kill -9 $pids 2>/dev/null || true
    fi
    umount -R "$W" 2>/dev/null || umount -R -l "$W" || true
}
cleanup() {
    set +e
    teardown
    if findmnt -rno TARGET | grep -q "^$W"; then
        echo "easyos-bootstrap: $W still has mounts; left in place" >&2
    else
        rmdir "$W" 2>/dev/null
    fi
}
[[ ! -e $W ]] || { findmnt -rn "$W" >/dev/null && die "$W is mounted: another run, or a failed one (umount -R $W)"; rmdir "$W" 2>/dev/null || die "$W is in the way"; }
trap cleanup EXIT
mkdir -m 700 "$W"
mount -t tmpfs -o size=256M,mode=0700 bko-easyos "$W"
mount --make-private "$W"
mkdir -p "$W"/{boot,wkg,sfs,root,ird}

# --- the image onto the disk ------------------------------------------------------------
step "erasing $DISK ($SERIAL, $(lsblk -dno SIZE,MODEL "$DISK" | tr -s ' '))"
lsblk -o NAME,SIZE,FSTYPE,LABEL "$DISK"
for n in $(lsblk -lnpo NAME "$DISK"); do swapoff "$n" 2>/dev/null || true; done
lsblk -lnpo NAME "$DISK" | sort -r | xargs wipefs -aq
# Zero the first 4 MiB and the last 1 MiB (an old GPT's backup header: the
# image's MBR must be the only table fdisk sees when the first boot grows p2).
dd if=/dev/zero of="$DISK" bs=1M count=4 conv=fsync status=none
dd if=/dev/zero of="$DISK" bs=512 seek=$((sectors - 2048)) count=2048 conv=fsync status=none

step "writing $IMG_NAME to $DISK (dd, as the author's install note says)"
t0=$(date +%s)
dd if="$IMG" of="$DISK" bs=4M conv=fsync status=none
cmp -n "$IMG_BYTES" "$IMG" "$DISK" || die "$DISK doesn't read back as $IMG_NAME"
echo "written and read back in $(( $(date +%s) - t0 )) s"
blockdev --rereadpt "$DISK" 2>/dev/null || true
udevadm settle
for _ in $(seq 20); do [[ -b $BOOTP && -b $WKGP ]] && break; sleep 1; udevadm settle; done
[[ -b $BOOTP && -b $WKGP ]] || die "no $BOOTP and $WKGP after writing the image"

have=$(mbr_parts "$(sfdisk -d "$DISK")")
[[ $have == "$(image_parts)" ]] || { printf '%s\n' "$have" >&2; die "$DISK's partition table isn't the image's"; }
[[ $(blkid -s TYPE -o value "$BOOTP") == vfat && $(blkid -s LABEL -o value "$BOOTP") == EASYOS1 ]] ||
    die "$BOOTP isn't the image's FAT EASYOS1"
[[ $(blkid -s TYPE -o value "$WKGP") == ext4 && $(blkid -s LABEL -o value "$WKGP") == easyos2 &&
   $(blkid -s UUID -o value "$WKGP") == "$WKG_UUID" ]] || die "$WKGP isn't the image's ext4 easyos2 $WKG_UUID"
features=$(dumpe2fs -h "$WKGP" 2>/dev/null | sed -n 's/^Filesystem features: *//p')
grep -qw encrypt <<<"$features" || die "$WKGP has no encrypt feature (the image's has)"

step "the boot partition: Limine on the removable path, wkg_uuid= the ext4"
mount -t vfat -o ro "$BOOTP" "$W/boot"
[[ -s $W/boot/EFI/BOOT/BOOTX64.EFI && -s $W/boot/limine.conf ]] || die "$BOOTP has no EFI/BOOT/BOOTX64.EFI or limine.conf"
grep -qE '^ *timeout: *0 *$' "$W/boot/limine.conf" || die "limine.conf has no \"timeout: 0\""
grep -qE "^ *(kernel_)?cmdline:.* wkg_uuid=$WKG_UUID wkg_dir=$WKG_DIR/( |\$)" "$W/boot/limine.conf" ||
    die "limine.conf's cmdline doesn't name wkg_uuid=$WKG_UUID wkg_dir=$WKG_DIR/"
grep -E '^ *(kernel_)?cmdline:' "$W/boot/limine.conf" | sed 's/^ */    /'
umount "$W/boot"

# --- the working partition, the initrd's rules -------------------------------------------
step "the working partition, and the image's initrd (its first-boot rules)"
mount -t ext4 -o noatime "$WKGP" "$W/wkg"
E=$W/wkg/$WKG_DIR
[[ -d $E ]] || die "$WKGP has no $WKG_DIR/"
listing=$(cd "$E" && find . -mindepth 1 -maxdepth 1 -printf '%f\n' | LC_ALL=C sort | paste -sd ' ' -)
[[ $listing == "easy.sfs initrd vmlinuz" ]] || die "$WKG_DIR/ holds \"$listing\", not just the image's easy.sfs, initrd and vmlinuz"
# Only what the replay reads, by newc_reader_py (the rescue has no cpio).
magic=$(od -An -tx1 -N6 "$E/initrd" | tr -d ' \n')
unpack=$(initrd_unpacker "$magic") || die "$WKG_DIR/initrd starts with $magic: not a newc cpio, gzip, xz or zstd"
[[ $unpack == cat ]] || command -v "${unpack%% *}" >/dev/null || die "$WKG_DIR/initrd needs ${unpack%% *}, which this system hasn't"
# shellcheck disable=SC2086  # the decompressor and its option
$unpack <"$E/initrd" | python3 -I -c "$(newc_reader_py)" "$W/ird" init 'inc/*' build-choices etc/shadow etc/DISTRO_SPECS \
    'skeleton*' 'lib/keymaps/*' || die "can't unpack $WKG_DIR/initrd"
I=$W/ird
grep -qxE "DISTRO_VERSION=['\"]?${DISTRO_VER}['\"]?" "$I/etc/DISTRO_SPECS" || die "the initrd's DISTRO_SPECS isn't EasyOS $DISTRO_VER"
for f in init inc/02read-wkg inc/03first-boot-kb-pw inc/04next-boot-kb-pw inc/05first-boot-extra inc/layer0 build-choices etc/shadow; do
    [[ -f $I/$f ]] || die "the initrd has no /$f"
done
for d in containers releases files sfs; do [[ -d $I/skeleton/$d ]] || die "the initrd has no /skeleton/$d"; done
# The rules replayed below are the ones this initrd has.
grep -qF "NEW_KB_HW_PROFILE=\"\$(ls -1 -d /sys/class/input/*/*::capslock 2>/dev/null | cut -f 1-5 -d '/' | xargs -I XXX cat XXX/name | tr -d '\\n'| sed -e 's%[^0-9a-zA-Z]%%g' | cut -c 1-60)\"" "$I/init" ||
    die "init's keyboard profile isn't computed as this script computes it"
grep -qx "P2S='$P2_START'" "$I/init" && grep -qx "P2M='$((P2_SIZE / 2048))'" "$I/init" ||
    die "init's skeleton size (P2S, P2M) isn't the image's p2"
grep -qF "if [ ! -d /mnt/\${WKG_DEV}/\${WKG_DIR}.session ];then" "$I/init" || die "init doesn't take a missing .session for the first boot"
grep -qF 'EOS_TOP_LEVEL_ZRAM=$(cat /mnt/${WKG_DEV}/${WKG_DIR}.zramtl.flg)' "$I/inc/02read-wkg" &&
    grep -qF 'if [ ! -s /mnt/${WKG_DEV}/${WKG_DIR}.qlang ];then' "$I/inc/02read-wkg" || die "inc/02read-wkg doesn't read .zramtl.flg and .qlang"
grep -qF 'echo "KB_HW_PROFILE='"'"'${NEW_KB_HW_PROFILE}'"'"'" >> /mnt/${WKG_DEV}/${WKG_DIR}sfs/settings/initrd/CONFIG' "$I/inc/03first-boot-kb-pw" &&
    grep -qF 'echo -n "${KEYMAP}" > /mnt/${WKG_DEV}/${WKG_DIR}sfs/settings/initrd/keymap.${NEW_KB_HW_PROFILE}' "$I/inc/03first-boot-kb-pw" ||
    die "inc/03first-boot-kb-pw doesn't write CONFIG and keymap.<profile> as replayed here"
grep -qF "grep -q '^root' /mnt/\${WKG_DEV}/\${WKG_DIR}.session/session1/etc/shadow" "$I/inc/05first-boot-extra" ||
    die "inc/05first-boot-extra doesn't skip its root password on a root line"
grep -F "$OVL_OPTS,lowerdir=\${EXTRASFS}\${ROdir}/easy_sfs,upperdir=\${RWdir}/session1,workdir=\${RWdir}/tempwork" "$I/inc/layer0" | grep -q '^mount ' ||
    die "inc/layer0's overlay isn't mounted with $OVL_OPTS"
containers=$(sed -nE "s/^EOS_SUPPORT_CONTAINERS=['\"]?([^'\"]*)['\"]?$/\1/p" "$I/build-choices")
[[ $(sed -nE "s/^EOS_TOP_LEVEL_ZRAM=['\"]?([^'\"]*)['\"]?$/\1/p" "$I/build-choices") == 1 ]] || die "the build's EOS_TOP_LEVEL_ZRAM isn't 1"
km=$(cd "$I/lib/keymaps" && LC_ALL=C ls -1 | head -n "$KB_ENTER" | tail -n 1)
[[ $km == "$KEYMAP.gz" ]] || die "ENTER at the keyboard prompt picks $km, not $KEYMAP.gz"
PROFILE=$(kb_hw_profile "")
echo "image: EasyOS $DISTRO_VER, containers \"$containers\"; keyboard hardware profile here: \"$PROFILE\""
[[ -n $PROFILE ]] || echo "  (no input device here has a capslock LED: the first boot reads the same empty profile unless its kernel sees a keyboard this one doesn't)"

# --- 02 and 03: the language, the folders, the skeleton, CONFIG ---------------------------
step "the first boot's answers: language $QLANG, keyboard $KEYMAP, no password, .zramtl.flg $ZRAMTL"
for d in containers releases files sfs .tempwork data .session .qlang .zramtl.flg; do
    [[ ! -e $E/$d ]] || die "$WKG_DIR/$d already exists"
done
printf '%s' "$QLANG" >"$E/.qlang"
[[ $containers == 0 ]] || mkdir "$E/containers"
mkdir "$E/releases" "$E/files"
mkdir -p "$E/sfs"
mkdir "$E/.session" "$E/.tempwork" "$E/data"
if [[ $containers != 0 ]]; then
    cp -a -f "$I/skeleton/containers" "$E/"
    for c in "$I"/skeleton/containers/*/; do
        c=$(basename "$c")
        cp -a -f "$I/skeleton/containers/$c/.sessionSKEL"/* "$E/containers/$c/.session/"
        [[ ! -d $I/skeleton/containers/$c/.sessionSKEL/.control ]] || cp -a -f "$I/skeleton/containers/$c/.sessionSKEL/.control" "$E/containers/$c/.session/"
    done
fi
cp -a -f "$I/skeleton/releases" "$E/"
cp -a -f "$I/skeleton/files" "$E/"
cp -a -f "$I/skeleton/sfs" "$E/"
[[ -d $E/sfs/settings/initrd ]] || die "the skeleton has no sfs/settings/initrd"
config_text "$KEYMAP" "" "$PROFILE" >"$E/sfs/settings/initrd/CONFIG"
printf '%s' "$KEYMAP" >"$E/sfs/settings/initrd/keymap.$PROFILE"
mkdir -p "$E/.session/session1/root"
chmod 700 "$E/.session/session1/root"
mkdir -p "$E/.session/tempwork"
# 05: root's line, so no root password is asked.
mkdir -p "$E/.session/session1/etc"
touch "$E/.session/session1/etc/shadow"
shadow_text <"$I/etc/shadow" >"$E/.session/session1/etc/shadow"
printf '%s' "$ZRAMTL" >"$E/.zramtl.flg"
sed 's/^/    /' "$E/sfs/settings/initrd/CONFIG"

# --- BackShot1, through the overlay as the initrd stacks it -------------------------------
step "the session layer: EasyOS's root as the overlay of easy.sfs and .session/session1"
mount -t squashfs -o loop,ro "$E/easy.sfs" "$W/sfs" || die "can't mount easy.sfs (zstd squashfs?)"
grep -qxE "DISTRO_VERSION=['\"]?${DISTRO_VER}['\"]?" "$W/sfs/etc/DISTRO_SPECS" || die "easy.sfs's DISTRO_SPECS isn't $DISTRO_VER"
R=$W/root
mount -t overlay bko-easyos-root -o "$OVL_OPTS,lowerdir=$W/sfs,upperdir=$E/.session/session1,workdir=$E/.session/tempwork" "$R" ||
    die "this kernel can't mount the overlay with inc/layer0's options ($OVL_OPTS)"
grep -q 'for service_script in /etc/init.d/\*' "$R/etc/rc.d/rc.services" || die "rc.services doesn't run /etc/init.d/*"
[[ ! -x $R/etc/init.d/sshd ]] || die "the image's /etc/init.d/sshd is executable (this script expects it off)"
[[ -x $R/etc/init.d/network-manager ]] || die "the image's /etc/init.d/network-manager isn't executable: no wired DHCP at boot"
[[ ! -e $R/etc/init.d/rc.firewall ]] || die "the image has an /etc/init.d/rc.firewall: tcp 22 would need opening"
[[ $(cat "$R/etc/hostname") == EASYPC ]] || die "the image's /etc/hostname isn't EASYPC"
grep -qx 'ALL: ALL' "$R/etc/hosts.deny" || die "the image's hosts.deny isn't ALL: ALL"
grep -qi '^[[:space:]]*Include' "$R/etc/ssh/sshd_config" && die "the image's sshd_config has an Include: this script expects none"
[[ -x $R/usr/sbin/sshd && -x $R/usr/sbin/start-stop-daemon && -x $R/usr/bin/xauth ]] ||
    die "the image has no /usr/sbin/sshd, /usr/sbin/start-stop-daemon or /usr/bin/xauth"
for f in etc/hostname etc/hosts etc/hosts.allow etc/ssh etc/ssh/sshd_config etc/ssh/ssh_host_ed25519_key \
    etc/ssh/ssh_host_ed25519_key.pub etc/samba/smb.conf root/.ssh root/.Xauthority "etc/init.d/$START_SCRIPT"; do
    [[ ! -L $R/$f ]] || die "the image's /$f is a link to $(readlink "$R/$f")"
done
[[ ! -e $R/etc/init.d/$START_SCRIPT && ! -e $R/root/.ssh && ! -e $R/root/.Xauthority ]] ||
    die "the image already has /etc/init.d/$START_SCRIPT, /root/.ssh or /root/.Xauthority"
# Its own /dev, /proc, and tmpfs where nothing should reach the session.
mount -t tmpfs -o mode=0755,size=1M bko-dev "$R/dev"
mknod -m 666 "$R/dev/null" c 1 3; mknod -m 666 "$R/dev/zero" c 1 5; mknod -m 666 "$R/dev/full" c 1 7
mknod -m 666 "$R/dev/random" c 1 8; mknod -m 666 "$R/dev/urandom" c 1 9; mknod -m 666 "$R/dev/tty" c 5 0
ln -s /proc/self/fd "$R/dev/fd"; ln -s fd/0 "$R/dev/stdin"; ln -s fd/1 "$R/dev/stdout"; ln -s fd/2 "$R/dev/stderr"
mount -t proc proc "$R/proc"
mount -t tmpfs -o mode=0755 run "$R/run"
mount -t tmpfs -o mode=1777 tmp "$R/tmp"
in_root() { chroot "$R" /usr/bin/env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin \
    HOME=/root LANG=C "$@"; }

step "SSH for BackShot1: root by key only, the fixed host key; host name $HOST"
# Changed files are written in place (open, truncate), so the overlay copies
# each up with the sfs's owner and mode; new ones are made with install.
sshd_config_text <"$R/etc/ssh/sshd_config" >"$W/sshd_config"
cat "$W/sshd_config" >"$R/etc/ssh/sshd_config"
cat "$KEYS/ssh_host_ed25519_key" >"$R/etc/ssh/ssh_host_ed25519_key"
cat "$KEYS/ssh_host_ed25519_key.pub" >"$R/etc/ssh/ssh_host_ed25519_key.pub"
[[ $(stat -c %a:%u:%g "$R/etc/ssh/ssh_host_ed25519_key") == 600:0:0 ]] || die "/etc/ssh/ssh_host_ed25519_key isn't 600 root:root"
install -d -m 700 "$R/root/.ssh"
install -m 600 "$KEYS/authorized_keys" "$R/root/.ssh/authorized_keys"
hosts_allow_text <"$R/etc/hosts.allow" >"$W/hosts.allow"
cat "$W/hosts.allow" >"$R/etc/hosts.allow"
start_script_text >"$R/etc/init.d/$START_SCRIPT"
chmod 755 "$R/etc/init.d/$START_SCRIPT"
mkdir -m 755 "$R/run/sshd"
in_root /usr/sbin/sshd -t || die "sshd -t refuses the configuration"
in_root /usr/sbin/sshd -T >"$W/sshd-T.txt" 2>&1 || true
grep -qixE 'permitrootlogin (without-password|prohibit-password)' "$W/sshd-T.txt" &&
    grep -qix 'passwordauthentication no' "$W/sshd-T.txt" && grep -qix 'kbdinteractiveauthentication no' "$W/sshd-T.txt" ||
    die "sshd -T: root isn't key-only"
[[ $(grep -ic '^hostkey ' "$W/sshd-T.txt") == 1 ]] && grep -qix 'hostkey /etc/ssh/ssh_host_ed25519_key' "$W/sshd-T.txt" ||
    die "sshd -T: the host key isn't the fixed ed25519 one alone"
# The host name, as hostname-set leaves it.
printf '%s' "$HOST" >"$R/etc/hostname"
hosts_text "$HOST" <"$R/etc/hosts" >"$W/hosts"
cat "$W/hosts" >"$R/etc/hosts"
cookie=$(od -An -tx1 -N16 /dev/urandom | tr -d ' \n')
[[ $cookie =~ ^[0-9a-f]{32}$ ]] || die "no X cookie from /dev/urandom"
in_root sh -c ': >/root/.Xauthority && xauth -f /root/.Xauthority add "$1/unix:0" . "$2"' sh "$HOST" "$cookie" ||
    die "xauth couldn't write /root/.Xauthority"
unset cookie
if [[ -f $R/etc/samba/smb.conf ]] && grep -q 'netbios name = ' "$R/etc/samba/smb.conf"; then
    sed -e "s%netbios name = .*%netbios name = $HOST%" "$R/etc/samba/smb.conf" >"$W/smb.conf"
    cat "$W/smb.conf" >"$R/etc/samba/smb.conf"
fi

# --- tidy, check, unmount ---------------------------------------------------------------
step "checks"
cmp -s "$KEYS/ssh_host_ed25519_key" "$R/etc/ssh/ssh_host_ed25519_key" &&
    cmp -s "$KEYS/ssh_host_ed25519_key.pub" "$R/etc/ssh/ssh_host_ed25519_key.pub" ||
    die "/etc/ssh/ssh_host_ed25519_key isn't the fixed host key"
[[ $(stat -c %a "$R/root") == 700 && $(stat -c %a "$R/root/.ssh") == 700 ]] || die "/root or /root/.ssh isn't 700"
[[ $(cat "$R/etc/hostname") == "$HOST" ]] || die "/etc/hostname isn't $HOST"
grep -qx 'sshd: ALL' "$R/etc/hosts.allow" || die "/etc/hosts.allow has no \"sshd: ALL\""
in_root sh -c 'xauth -f /root/.Xauthority list' | grep -q "^$HOST/unix:0 " || die "/root/.Xauthority has no $HOST/unix:0"
grep -qx 'root:\*:.*' "$R/etc/shadow" && grep -qx 'zeus:!:.*' "$R/etc/shadow" || die "/etc/shadow's root and zeus lines aren't ours"
grep -E '^(permitrootlogin|passwordauthentication|kbdinteractiveauthentication|hostkey|port|usepam) ' -i "$W/sshd-T.txt" | sed 's/^/    /'
ssh-keygen -lf "$R/etc/ssh/ssh_host_ed25519_key.pub" 2>/dev/null || cat "$R/etc/ssh/ssh_host_ed25519_key.pub"
for m in tmp run proc dev; do umount "$R/$m"; done
umount "$R"
umount "$W/sfs"
# The overlay's work dir left empty, as inc/layer0 empties it at each boot.
find "$E/.session/tempwork" -mindepth 1 -delete
# No fscrypt policy anywhere (lsattr's E), so no boot asks a password.
for d in containers releases files sfs .session .session/session1 data; do
    [[ -e $E/$d ]] || continue
    a=$(lsattr -d "$E/$d" 2>/dev/null | awk '{ print $1 }')
    [[ $a != *E* ]] || die "$WKG_DIR/$d is encrypted (lsattr $a)"
done
dev=$(find "$E/.session/session1" -type c | head -n 5)
[[ -z $dev ]] || die "the session layer has whiteouts or device nodes: $dev"
for d in dev proc run tmp; do
    [[ -z $(find "$E/.session/session1/$d" -mindepth 1 -maxdepth 1 2>/dev/null | head -n 1) ]] || die "the session layer has /$d contents"
done
[[ ! -e $E/.session/session1/etc/DISTRO_SPECS ]] || die "the session layer has etc/DISTRO_SPECS (07new-version would take it for an upgrade)"

step "facts"
sfdisk -d "$DISK" | sed 's/^/    /'
lsblk -o NAME,SIZE,FSTYPE,LABEL,UUID "$DISK"
echo "$WKG_DIR/: $(cd "$E" && find . -mindepth 1 -maxdepth 1 -printf '%f ' | tr -s ' ')"
echo ".qlang \"$(cat "$E/.qlang")\", .zramtl.flg \"$(cat "$E/.zramtl.flg")\", keymap files: $(cd "$E/sfs/settings/initrd" && ls -1 keymap.* | paste -sd ' ' -)"
echo "session layer: $(du -sh "$E/.session/session1" | cut -f1), $(find "$E/.session/session1" | wc -l) entries"
(cd "$E/.session/session1" && find . -mindepth 1 | LC_ALL=C sort | sed 's/^/    /' | head -n 40)
df -h "$W/wkg"

step "unmounting"
sync
umount "$W/wkg"
sync
trap - EXIT
teardown
rmdir "$W"
sync
echo BKO-EASYOS-INSTALL-OK
