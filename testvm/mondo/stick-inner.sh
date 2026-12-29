#!/usr/bin/env bash
# What stick.sh runs in the rescue image, as root, beside rescuer.sh, which does the
# restore's own steps there as it does in the test rescuer.
#
#   stick-inner.sh facts        what this rescue system has: NAME TAB VALUE.  stick.sh asks
#                               the test rescuer the same
#   stick-inner.sh given        puts pack/bzip2 and pack/lzop into /usr/local/bin, where
#                               bko-mondo looks last.  `given` has the SHA-256 of each
#                               program that was handed in
#   stick-inner.sh media        mounts the backup's disk and its ISO files, so that nothing
#                               is written there, no journal replayed
#   stick-inner.sh tools [image]
#                               the programs that this backup needs, as they will be found:
#                               NAME TAB PATH TAB SHA-256 TAB VERSION.  Fails if one is
#                               missing, or isn't the one that was handed in; with `image`,
#                               if bko-holt or bko-mondo isn't the one of the image's record
#   stick-inner.sh watch        until out/stop is there: the memory, each second, in
#                               out/memory.tsv; and in out/ran each program seen running,
#                               in out/ran-in.tsv with the number of steps that had ended then
#   stick-inner.sh guided before
#                               for stick.sh --guided: the image has bko-stick-mondo; what
#                               `media` mounted is unmounted, for that command mounts the
#                               backup itself; and guided.py writes down its steps from now on
#   stick-inner.sh guided after  a copy of its run folder in out/guided-run, and `media` again
#                               once guided.py has ended.  Fails if that had a fault
#   stick-inner.sh disks WHEN   WHEN, disk, serial number, and so far: write requests, sectors
#                               written, sectors discarded, flushes.  A request to empty the
#                               disk's cache (fsync on a disk does it, and setting up a loop
#                               device) counts as a write request, of 0 sectors
set -u
HERE=$(cd "$(dirname "$0")" && pwd); cd "$HERE" && mkdir -p out || exit 1
export PATH=$HERE:$PATH LC_ALL=C.UTF-8     # as rescuer.sh has it
M=/mnt/media

# Where bko-mondo finds an unpacker: codec.rs, TOOL_DIRS.
unpacker() { local d; for d in /usr/bin /bin /usr/local/bin; do [ ! -x "$d/$1" ] || { echo "$d/$1"; return; }; done; return 1; }
version() {
    case ${1##*/} in
    bzip2) "$1" --help 2>&1 ;;
    mkfs.fat) "$1" /dev/null/none 2> /dev/null ;;       # it says so only when it is to make one
    mke2fs | mkfs.xfs | efibootmgr) "$1" -V 2>&1 ;;
    lvm) "$1" version 2>&1 ;;
    sh) readlink -f "$1" ;;
    *) "$1" --version 2>&1 ;;
    esac < /dev/null | grep -a . | head -n 1 | tr '\t' ' ' | cut -c1-120
}

facts() {
    local p f
    printf 'kernel\t%s\n' "$(uname -r)"
    printf 'system\t%s\n' "$(sed -nE 's/^PRETTY_NAME="?([^"]*)"?$/\1/p' /etc/os-release)"
    printf 'image\t%s\n' "$(sed -nE 's/^ *"(image_id|built)": "(.*)",?$/\2/p' /cdrom/.disk/backotter.json 2> /dev/null | paste -sd' ')"
    printf 'command line\t%s\n' "$(cat /proc/cmdline)"
    printf 'live medium\t%s\n' "$(findmnt -no FSTYPE /cdrom)"
    printf 'memory\t%s\n' "$(awk '/^(MemTotal|SwapTotal):/ {printf "%s %d MiB  ", $1, $2 / 1024}' /proc/meminfo)"
    printf 'mke2fs.conf\t%s\n' "$(sha256sum < /etc/mke2fs.conf | cut -c1-16)"
    # What `load` runs for the systems that bko-mondo takes, what bko-mondo runs, and what the test does.
    for p in wipefs dd blockdev sfdisk sgdisk partprobe udevadm blkid lsblk findmnt mke2fs mkfs.xfs mkfs.fat mkfs.btrfs btrfs \
        mkfs.f2fs mkfs.nilfs2 mkswap lvm pvcreate vgcfgrestore vgchange thin_check mount chroot efibootmgr setfiles restorecon \
        gzip bzip2 xz lzop zstd bko-holt bko-mondo python3 bash sh tar; do
        f=$(command -v "$p") || { printf 'tool %s\tmissing\n' "$p"; continue; }
        case $p in pvcreate | vgcfgrestore | vgchange) printf 'tool %s\t%s\n' "$p" "$f"; continue ;; esac
        printf 'tool %s\t%s  %s\n' "$p" "$f" "$(version "$f")"
    done
}

given() {
    local p f
    for f in pack/*; do
        [ -e "$f" ] || continue
        p=${f##*/}
        [ ! -e "/usr/local/bin/$p" ] || { echo "/usr/local/bin/$p is there already"; return 1; }
        install -m 755 "$f" "/usr/local/bin/$p" || return 1
        ! ldd "/usr/local/bin/$p" 2>&1 | grep 'not found' || { echo "$p: the image lacks a library of it"; return 1; }
    done
}

media() {
    local d f i=0
    mkdir -p /mnt/work $M
    # As the image's own bko-store does it (RO_OPTS): through a loop device that is
    # read-only itself, and with no journal replay.
    d=/dev/disk/by-id/virtio-mondo-work
    mount -o ro,noload,loop,nodev,nosuid,noexec "$d" /mnt/work || return 1
    for f in /mnt/work/iso/*.iso; do
        i=$((i + 1)); mkdir -p $M/$i; mount -o loop,ro "$f" $M/$i || return 1
    done
    findmnt -rn -o TARGET,SOURCE,FSTYPE,OPTIONS | grep -E '^/mnt/(work|media)'
    ls -l /mnt/work/iso
}

# The unpackers that this backup needs: by the names of its sets and slices, and a star
# set's, whose name needn't say it, by its first bytes.
wanted() {
    local f
    find $M/*/archives -type f | sed -nE 's/.*\.(afio|star|dat)\.(bz2|lzo|lzma|xz)$/\2/p'
    find $M/*/archives -type f -name '*.star*' | while read -r f; do
        case $(head -c 6 "$f" | od -An -tx1 | tr -d ' ') in 425a68*) echo bz2 ;; 894c5a4f*) echo lzo ;; fd377a585a*) echo xz ;; esac
    done
}
tools() {
    local p f sum rc=0 rec=/usr/lib/backotter/holt-mondo
    if [ "${1:-}" = image ] && ! grep -Eqx 'commit [0-9a-f]{40}' $rec; then
        echo "the image has no record of its bko-holt's and bko-mondo's commit in $rec" >&2; rc=1
    fi
    for p in bko-mondo bko-holt python3 $(wanted | sort -u | sed 's/^bz2$/bzip2/; s/^lzo$/lzop/; s/^lzma$/xz/' | sort -u); do
        case $p in
        bko-* | python3) f=$(command -v "$p") ;;
        *) f=$(unpacker "$p") ;;
        esac || { echo "missing: $p" >&2; rc=1; continue; }
        f=$(readlink -f "$f"); sum=$(sha256sum < "$f" | cut -d' ' -f1)
        if grep -q "  $p\$" given 2> /dev/null && ! grep -qx "$sum  $p" given; then
            echo "$p: $f would run, which isn't the one that was handed in" >&2; rc=1
        fi
        case ${1:-}:$p in
        image:bko-*)
            if [ "$f" != "/usr/local/bin/$p" ] || ! grep -qxF "$sum  /usr/local/bin/$p" $rec; then
                echo "$p: $f isn't the one in $rec" >&2; rc=1
            fi ;;
        esac
        printf '%s\t%s\t%s\t%s\n' "$p" "$f" "$sum" "$(version "$f")"
    done
    return $rc
}

watch() {
    local n
    touch out/ran out/ran-in.tsv
    printf 'time\tsteps\tavailable\tswap\trun\troot\n' > out/memory.tsv
    while [ ! -e out/stop ]; do
        n=$(wc -l < out/steps.tsv 2> /dev/null)
        printf '%s\t%s\t%s\t%s\n' "$(date +%s)" "${n:-0}" "$(awk '/^MemAvailable:/ {a = $2} /^SwapTotal:/ {s = $2} /^SwapFree:/ {s -= $2} END {print a "\t" s}' /proc/meminfo)" \
            "$(df -k --output=used /run / | tail -n 2 | tr -d ' ' | paste -s)" >> out/memory.tsv
        # (Of a program in the new system the path begins with its place in here.  Not by one
        # readlink for all: the image's, of uutils, seems to end at the first link that it can't read,
        # and a kernel thread has none.  find goes on, and -lname leaves those out.)
        # (The new files are made outside of out/, which is copied while this runs.)
        find /proc/[0-9]*/exe -maxdepth 0 -lname '?*' -printf '%l\n' 2> /dev/null | sort -u > ran.now
        sort -u ran.now out/ran > ran.new; mv ran.new out/ran
        sed "s/^/${n:-0}\t/" ran.now | sort -u - out/ran-in.tsv > ran.new; mv ran.new out/ran-in.tsv
        sleep 1
    done
}

guided() {
    local d run
    case ${1:-} in
    before)
        [ -x /usr/local/bin/bko-stick-mondo ] || { echo "the image has no bko-stick-mondo"; return 1; }
        for d in $M/* /mnt/work; do umount "$d" || return 1; done
        ! findmnt -rn -o TARGET | grep -E '^/mnt/' || { echo "still mounted"; return 1; }
        # (guided-ended also when it fails, so that `after` doesn't wait for nothing.)
        rm -f guided-stop guided-ended
        nohup setsid bash -c 'python3 -I -B guided.py watch "$1" out > out/guided-watch.log 2>&1; echo "$?" > guided-ended' \
            guided /run/backotter/stick-mondo > /dev/null 2>&1 < /dev/null & ;;
    after)
        run=$(ls -d /run/backotter/stick-mondo/[0-9]* | tail -n 1) && [ -s "$run/run.log" ] || { echo "it left no run folder"; return 1; }
        mkdir -p out/guided-run && cp -r "$run/." out/guided-run/ || { echo "its run folder couldn't be copied"; return 1; }
        # It looks once a second, and once more when it is told to stop.  From then on it writes nothing.
        touch guided-stop
        for _ in {1..60}; do [ ! -s guided-ended ] || break; sleep 1; done
        [ "$(cat guided-ended 2> /dev/null)" = 0 ] && [ ! -s out/guided-watch.log ] ||
            { echo "guided.py watch: $(tail -n 1 out/guided-watch.log 2> /dev/null | grep . || echo "it didn't end")"; return 1; }
        media > /dev/null ;;    # `tools` looks into it once more
    *) return 2 ;;
    esac
}

disks() {
    local d
    udevadm settle
    for d in /sys/block/vd*; do
        printf '%s\t%s\t%s\t%s\n' "$1" "${d##*/}" "$(cat "$d/serial")" "$(awk '{print $5 "\t" $7 "\t" $14 "\t" $16}' "$d/stat")"
    done
}

case ${1:-} in
facts | given | media | tools | watch | guided | disks) "$@" ;;
*) sed -n '2,/^set /s/^# \{0,1\}//p' "$0" >&2; exit 2 ;;
esac
