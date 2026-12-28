#!/bin/bash
# The steps make-rakuos.sh runs, as root: in its RakuOS guest (copied to /run
# over SSH; by bash's name, since RakuOS moves login shells to fish), and,
# for "offline", on the build host.
#   bash guest.sh probe             what runs, for first-boot.txt
#   bash guest.sh wait              until RakuOS's own jobs that write /boot
#                                   or the EFI partition are done and
#                                   layers-boot-check is gone; exit 1 if not
#   bash guest.sh package           rum install the next small package that
#                                   the image lacks
#   bash guest.sh deploy            stage a second deployment of the booted
#                                   commit, with bko.rollback=1
#   bash guest.sh switch IMAGE      a real bootc switch instead (several GB)
#   bash guest.sh second            check the second deployment, booted;
#                                   exit 3: the package layers didn't follow
#   bash guest.sh facts             evidence for docs/design/rakuos-support.md
#                                   section 10, read-only
#   bash guest.sh facts-copy [luks] the rest of it, only in a throwaway boot:
#                                   mounts the EFI partition, picks the other
#                                   kernel and, with luks, adds TPM2 tokens
#                                   (the passphrase on stdin)
#   bash guest.sh offline ROOT      the powered-off disk vm-mount --ro has at ROOT
set -u
step=${1-} arg=${2-}
PACKAGES=/etc/bko-layer-packages       # "name command" lines
JOBS=(rakuos-setup.service rakuos-bootloader-update.service rakuos-rescue-entries.service
    rakuos-kernel-select-sync.service rakuos-os-entries.service)
ESP_TYPE=c12a7328-f81f-11d2-ba4b-00a0c93ec93b
x() {
    local s=0
    echo "+ $*"
    "$@" 2>&1 || { s=$?; echo "BKO exit $s"; }
    return $s
}
# What a step mounts goes again however the step ends: on the build host, vm-umount doesn't know it.
own_mount=""
unmount() {
    [[ -n $own_mount ]] || return 0
    ! mountpoint -q "$own_mount" || umount "$own_mount" || return
    rmdir "$own_mount"
    own_mount=""
}
trap unmount EXIT
trap 'exit 1' HUP INT PIPE TERM
row() { echo; echo "=== $*"; }
deployments() { ostree admin status | grep -E '^[* ] [^ ]+ [0-9a-f]{64}\.[0-9]+'; }
prop() { systemctl show -p "$2" --value "$1"; }
# done, busy, or why it doesn't count: a unit that never started may still be to come
job_state() {
    local s t
    [[ $(prop "$1" LoadState) == loaded ]] || { echo absent; return; }
    s=$(prop "$1" ActiveState) t=$(prop "$1" InactiveExitTimestampMonotonic)
    case $s in activating|deactivating|reloading) echo busy; return ;; failed) echo failed; return ;; esac
    if [[ $t != 0 ]]; then echo "done"
    elif [[ $(prop "$1" ConditionTimestampMonotonic) != 0 && $(prop "$1" ConditionResult) == no ]]; then echo skipped
    else
        # rakuos-os-entries.service is started by its timer, 2 minutes after boot
        s=$1; [[ $s != rakuos-os-entries.service ]] || s=rakuos-os-entries.timer
        case $(systemctl is-enabled "$s" 2>/dev/null) in disabled|masked) echo "not enabled" ;; *) echo "not started" ;; esac
    fi
}
has_package() { rpm -q "$1" >/dev/null 2>&1 || rum list 2>/dev/null | grep -qE "^$1([. ]|-[0-9])"; }
# Entry by entry: how often each word that names the root is there, and the words themselves.
entries() {   # DIR
    local f o w
    for f in "$1"/*.conf; do
        x cat "$f"
        o=$(sed -n 's/^options //p' "$f" | tr ' ' '\n')
        for w in root= rootflags= ostree= rd.luks; do
            echo "BKO $(basename "$f") $w: $(grep -c "^$w" <<<"$o") ($(grep "^$w" <<<"$o" | tr '\n' ' '))"
        done
    done
}
# fs-verity shows as V in lsattr (measured on the first few too, where the tool exists).
verity() {   # NAME DIR FIND-WORDS...
    local name=$1 dir=$2 all v f; shift 2
    [[ -d $dir ]] || { echo "BKO verity $name: no $dir"; return; }
    all=$(find "$dir" -type f "$@" -print0 | xargs -0r lsattr -d 2>&1)
    v=$(awk '$1 ~ /V/' <<<"$all" | wc -l)
    echo "BKO verity $name: $v of $(grep -c . <<<"$all") files have it, $(grep -c '^lsattr:' <<<"$all") could not be read"
    awk '$1 ~ /V/' <<<"$all" | head -n 3
    command -v fsverity >/dev/null || return 0
    find "$dir" -type f "$@" 2>/dev/null | head -n 3 | while read -r f; do x fsverity measure "$f"; done
}
root_device() { findmnt -no SOURCE --mountpoint "$1" | head -n 1 | sed 's/\[.*//'; }
luks_of() { lsblk -nsrpo NAME,FSTYPE "$1" | awk '$2 == "crypto_LUKS" { print $1; exit }'; }
esp_of() {   # DEVICE: the EFI partitions of its disk
    local d
    d=$(lsblk -nsrpo NAME,TYPE "$1" | awk '$2 == "disk" { print $1; exit }')
    lsblk -nrpo NAME,PARTTYPE "$d" | awk -v t=$ESP_TYPE 'tolower($2) == t { print $1 }'
}
tokens() {   # DEVICE: each token's type, key slots and PCRs; the key slots; the header's flags
    cryptsetup luksDump --dump-json-metadata "$1" | python3 -c 'import json, sys
d = json.load(sys.stdin)
print("BKO tokens:", [(t["type"], t["keyslots"], t.get("tpm2-pcrs")) for t in d["tokens"].values()],
      "key slots:", sorted(d["keyslots"]), "flags:", d["config"].get("flags", []))'
}
subvolumes() {   # DEVICE: @home and @snapshots, from the top level
    local t s; t=$(mktemp -d /run/bko-top.XXXXXX)
    own_mount=$t
    mount -o ro,subvolid=5 "$1" "$t" || { unmount; return; }
    x ls -la "$t"
    x btrfs subvolume list "$t"
    for s in @home @snapshots; do
        if [[ -d $t/$s ]]; then echo "BKO $s: $(find "$t/$s" -mindepth 1 | wc -l) things in it"
        else echo "BKO $s: absent"; fi
    done
    unmount
}
esp_facts() {   # its mount point
    x find "$1" -type f
    x ls -la "$1/EFI/fedora" "$1/EFI/BOOT"
    x cat "$1/EFI/fedora/bootuuid.cfg"
    x cat "$1/EFI/fedora/grub.cfg"
}

case $step in
probe)
    x cat /etc/hostname; x uname -r; x cat /proc/cmdline
    x ostree admin status
    x bootc status
    x findmnt -o TARGET,SOURCE,FSTYPE,OPTIONS -t nosysfs,proc,cgroup2
    x efibootmgr -v
    x systemctl --failed --no-pager
    x rum layer-history
    x ls -la /var/lib/rakuos /var/lib/rakuos/layers
    x getent passwd root tester
    x systemctl is-enabled rakuos-updater.timer
    exit 0
    ;;
wait)
    echo "boot finished: $(timeout 1200 systemctl is-system-running --wait)"
    quiet=0 deadline=$((SECONDS + 1200))
    while [[ $quiet -lt 3 ]]; do
        waiting=""
        for u in "${JOBS[@]}"; do
            case $(job_state "$u") in busy|"not started") waiting+=" $u" ;; esac
        done
        [[ ! -e /var/lib/rakuos/layers-boot-check ]] || waiting+=" layers-boot-check"
        if [[ -z $waiting ]]; then quiet=$((quiet + 1)); else quiet=0; fi
        [[ $SECONDS -lt $deadline ]] || break
        sleep 5
    done
    for u in "${JOBS[@]}"; do
        echo "$u: $(job_state "$u"), result $(prop "$u" Result), last started $(prop "$u" InactiveExitTimestamp)"
    done
    echo "layers-boot-check: $([[ -e /var/lib/rakuos/layers-boot-check ]] && echo there || echo gone)"
    [[ -z $waiting ]] || { echo "still waiting for:$waiting"; systemctl status --no-pager display-manager.service 2>&1 | head -n 15; exit 1; }
    sync
    echo "waits: done"
    ;;
package)
    for c in hello:hello pv:pv units:units ncdu:ncdu cmatrix:cmatrix; do
        p=${c%:*} cmd=${c#*:}
        has_package "$p" && continue
        command -v "$cmd" >/dev/null && continue
        x rum install -y "$p" || { echo "rum install $p failed"; exit 1; }
        has_package "$p" || { echo "$p isn't installed after rum install"; exit 1; }
        echo "$p $cmd" >>$PACKAGES
        x rum layer-history
        x ls -la /var/lib/rakuos/layers
        sync
        exit 0
    done
    echo "no package of the list is missing from the image"; exit 1
    ;;
deploy)
    [[ $(deployments | wc -l) == 1 ]] || { ostree admin status; echo "not one deployment"; exit 1; }
    [[ $(rum layer-history) == *"#"* ]] || echo "BKO note: no older layer generation in rum layer-history"
    dep=$(deployments | awk '$1 == "*" { print $3 }')
    os=$(deployments | awk '$1 == "*" { print $2 }')
    origin=/sysroot/ostree/deploy/$os/deploy/$dep.origin
    [[ -f $origin ]] || { echo "no $origin"; exit 1; }
    # The same origin, so bootc still sees the image; the kernel words are the booted entry's.
    x ostree admin deploy --stage --origin-file="$origin" --karg-append=bko.rollback=1 "${dep%.*}" || exit 1
    x ostree admin status
    ;;
switch)
    [[ -n $arg ]] || { echo "switch needs an image"; exit 2; }
    x bootc switch "$arg" || exit 1
    x ostree admin status
    ;;
second)
    x ostree admin status
    x rum layer-history
    x ls -la /var/lib/rakuos/layers /var/lib/rakuos/layers/deployments
    [[ $(deployments | wc -l) == 2 ]] || { echo "not two deployments"; exit 1; }
    [[ $(deployments | head -n 1) == \** ]] || { echo "the first deployment isn't the booted one"; exit 1; }
    if [[ $arg != switched ]]; then
        grep -qw bko.rollback=1 /proc/cmdline || { echo "bko.rollback=1 isn't on the booted command line"; exit 1; }
    fi
    [[ $(wc -l <$PACKAGES) == 2 ]] || { echo "$PACKAGES hasn't two lines"; exit 1; }
    while read -r p cmd; do
        has_package "$p" || { echo "the layered $p isn't installed here"; exit 3; }
        timeout 20 "$cmd" --version </dev/null >/dev/null 2>&1 || timeout 20 "$cmd" -V </dev/null >/dev/null 2>&1 ||
            { echo "the layered $p's $cmd doesn't run"; exit 3; }
        echo "layered $p: $cmd runs"
    done <$PACKAGES
    echo "deployment $(deployments | awk '$1 == "*" { print $3 }')" >/etc/bko-deployment
    x cat /etc/bko-deployment
    sync
    ;;
facts)
    row "A1 fstab"; x cat /etc/fstab
    row "A2 boot entries"; x ls -la /boot/loader /boot/loader/entries; entries /boot/loader/entries
    x cat /proc/cmdline; x /usr/libexec/rakuos/kernel-select status
    row "A3 the directory /boot/efi"; x ls -lan /boot/efi; x stat /boot/efi
    row "A4 automounts, and who mounts the EFI partition"; x findmnt -A
    x systemctl list-units --all --no-pager '*.automount'
    x systemctl list-units --all --no-pager '*.mount'
    x find /run/systemd/generator /run/systemd/generator.early /run/systemd/generator.late -name '*mount'
    x ls -la /efi
    row "A5 /boot's file system"; x blkid "$(root_device /boot)"
    row "A6 the container"; r=$(root_device /sysroot); l=$(luks_of "$r")
    x lsblk -o NAME,TYPE,FSTYPE,UUID,PARTTYPE,MOUNTPOINTS
    x ls -la /etc/crypttab /sysroot/etc/crypttab
    if [[ -n $l ]]; then x cryptsetup luksDump "$l"; x cryptsetup status "$r"; else echo "no LUKS under $r"; fi
    row "A7 layers, /usr, /nix, /snap (what dump makes of them: R4)"
    x findmnt -t overlay,composefs,erofs -o TARGET,SOURCE,FSTYPE,OPTIONS
    for d in / /usr /nix /snap /var /var/lib/rakuos/layers; do x findmnt -T "$d" -o TARGET,SOURCE,FSTYPE,OPTIONS; done
    x cat /proc/self/mountinfo
    x cat $PACKAGES; x rum layer-history; echo "rpm -qa: $(rpm -qa | wc -l) packages"
    row "A8 the initramfs"
    sed -n 's/^initrd //p' /boot/loader/entries/*.conf | sort -u | while read -r i; do
        [[ -f /boot/${i#/} ]] && i=/boot/${i#/}
        x lsinitrd -m "$i"
        x lsinitrd "$i" >/run/bko-lsinitrd
        head -n 25 /run/bko-lsinitrd
        grep -E 'etc/(crypttab|cmdline|fstab|dracut)|hostonly|cryptsetup' /run/bko-lsinitrd
    done
    x journalctl -b --no-pager -u 'systemd-cryptsetup@*'
    row "A9 fs-verity"; x cat /sysroot/ostree/repo/config
    x cat /usr/lib/ostree/prepare-root.conf /etc/ostree/prepare-root.conf
    verity "ostree objects" /sysroot/ostree/repo/objects
    verity "deployments' images" /sysroot/ostree/deploy -maxdepth 4 -name '.ostree.cfs'
    verity "layer store" /var/lib/rakuos/layers/store
    verity "layers' images" /var/lib/rakuos/layers -maxdepth 2 -name usr.cfs
    row "A10 btrfs"; x btrfs inspect-internal dump-super "$r"; x findmnt -no OPTIONS /sysroot
    row "A12 os-release"; x cat /etc/os-release; echo "BKO OSTREE_VERSION lines: $(grep -c '^OSTREE_VERSION' /etc/os-release)"
    row "A15 @home and @snapshots, mounted?"; findmnt -rno TARGET,SOURCE | grep -E '\[/?@(home|snapshots)' || echo "neither is mounted"
    ;;
facts-copy)
    b=$(root_device /boot) r=$(root_device /sysroot)
    row "A3 M1's command, as printed"; e=$(esp_of "$b")
    [[ $(wc -l <<<"$e") == 1 && -b $e ]] || echo "not one EFI partition: $e"
    x mount -o ro,umask=0077 "$e" /boot/efi || echo "FAILED: M1's command"
    mountpoint -q /boot/efi && { x findmnt /boot/efi; row "A5 the EFI partition"; esp_facts /boot/efi
        row "A3 RakuOS's loader update against that mount: as it mounts the partition itself"
        mkdir -p /run/bko-esp
        x unshare --mount --propagation private -- sh -c "mount -t vfat -o rw,umask=0077 $e /run/bko-esp
            echo BKO its mount: exit \$?, \$(findmnt -no OPTIONS /run/bko-esp); touch /run/bko-esp/x; echo BKO its write: exit \$?"
        x umount /boot/efi; }
    row "A15 @home and @snapshots"; subvolumes "$r"
    row "A9 fs-verity, the check's own check: a file that has it"
    f=/var/tmp/bko-verity; echo verity >$f
    # FS_IOC_ENABLE_VERITY, sha256, blocks of 4096; the image has no fsverity tool
    python3 -c 'import fcntl, struct, sys
with open(sys.argv[1], "rb") as f: fcntl.ioctl(f, 0x40806685, struct.pack("<4IQ2IQ11Q", 1, 1, 4096, *[0] * 16))' $f
    x lsattr -d $f; rm -f $f
    row "A2 boot entries after kernel-select set ac"
    x /usr/libexec/rakuos/kernel-select set ac || echo "FAILED: kernel-select set ac"
    entries /boot/loader/entries
    if [[ $arg == luks ]]; then
        row "A11 TPM2 tokens: two added, then wiped"
        umask 077; cat >/run/bko-key
        l=$(luks_of "$r")
        # RakuOS enrols PCR 7; the same PCRs twice are refused as already there
        for pcrs in 7 0+7; do
            x systemd-cryptenroll --unlock-key-file=/run/bko-key --tpm2-device=auto --tpm2-pcrs=$pcrs "$l" </dev/null ||
                echo "FAILED: a TPM2 token for PCRs $pcrs"
        done
        x cryptsetup luksDump "$l"
        x systemd-cryptenroll --wipe-slot=tpm2 "$l" </dev/null || echo "FAILED: --wipe-slot=tpm2"
        tokens "$l"
        row "A11 RakuOS's own reenroll-tpm2, twice, then wiped"
        for _ in 1 2; do { cat /run/bko-key; echo; } | x /usr/libexec/rakuos/reenroll-tpm2; tokens "$l"; done
        x systemd-cryptenroll --wipe-slot=tpm2 "$l" </dev/null
        tokens "$l"
        if cryptsetup open --test-passphrase --key-file=/run/bko-key "$l"; then echo "BKO the passphrase still opens it"
        else echo "BKO the passphrase no longer opens it"; fi
        rm -f /run/bko-key
    fi
    ;;
offline)
    r=$(root_device "$arg")
    [[ -b $r && -d $arg/ostree/repo ]] || { echo "$arg holds no ostree root"; exit 1; }
    d=$(lsblk -nsrpo NAME,TYPE "$r" | awk '$2 == "disk" { print $1; exit }')
    row "the disk"; x sfdisk -d "$d"; x lsblk -o NAME,TYPE,FSTYPE,LABEL,PARTLABEL,PARTTYPE,UUID "$d"
    row "A1 every deployment's fstab"
    for f in "$arg"/ostree/deploy/*/deploy/*/etc/fstab; do x cat "$f"; done
    x ls -la "$arg" "$arg/etc"
    row "A2 boot entries"; x ls -la "$arg/boot" "$arg/boot/loader/entries"; entries "$arg/boot/loader/entries"
    row "A3 the directory /boot/efi"; x ls -lan "$arg/boot/efi"
    row "A5 the EFI partition"; x blkid "$(root_device "$arg/boot")"
    t=$(mktemp -d /run/bko-esp.XXXXXX)
    own_mount=$t
    e=$(esp_of "$r")
    if mount -o ro "$e" "$t"; then esp_facts "$t"; else echo "could not mount '$e'"; fi
    unmount
    row "A6 the container"; l=$(luks_of "$r")
    if [[ -n $l ]]; then x cryptsetup luksDump "$l"; else echo "no LUKS"; fi
    x ls -la "$arg/etc/crypttab" "$arg"/ostree/deploy/*/deploy/*/etc/crypttab
    row "A9 fs-verity"; x cat "$arg/ostree/repo/config"
    verity "ostree objects" "$arg/ostree/repo/objects"
    verity "layer store" "$arg/ostree/deploy/default/var/lib/rakuos/layers/store"
    verity "layers' images" "$arg/ostree/deploy/default/var/lib/rakuos/layers" -maxdepth 2 -name usr.cfs
    x ls -la "$arg/ostree/deploy/default/var/lib/rakuos" "$arg/ostree/deploy/default/var/lib/rakuos/layers"
    row "A10 btrfs"; x btrfs inspect-internal dump-super "$r"
    row "A15 @home and @snapshots"; subvolumes "$r"
    ;;
*) echo "guest.sh: no step '$step'" >&2; exit 2 ;;
esac
