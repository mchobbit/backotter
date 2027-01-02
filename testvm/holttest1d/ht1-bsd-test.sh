#!/usr/bin/env bash
# ht1-bsd.sh's dump readers and script writers, on synthetic layouts: no
# VM, no root, no RAM disk.  Run it anywhere python3 and bash are:
#
#   ./ht1-bsd-test.sh
#
# It takes the functions out of ht1-bsd.sh itself (the script runs a round
# trip when it is run, so it can't be sourced) and calls them with the
# globals they read set as a run would set them.  The layouts are the GELI
# guests' (docs/design/geli.md, docs/design/geli2.md), small by hand:
# freebsd15-geli-bios (ZFS root on GELI, onetime swap) and
# freebsd15-geli-ufs (UFS root on GELI with key slot 1, and /data on a
# provider a key file alone opens, that key file on the encrypted root), and
# freebsd15-geli-bootpool (the installer's boot-pool layout: zroot on a
# provider keyed by both, its key file /boot/encryption.key in bootpool).
# ht1-illumos-be.sh, its part for illumos' inactive boot environments, is a
# file of functions and is sourced; its layouts are at the end.
# One "ok" or "FAIL" line a case; exit 1 if any case FAILs.
set -uo pipefail
HERE=$(dirname "$(realpath "$0")")
BSD=$HERE/ht1-bsd.sh
[[ -r $BSD ]] || { echo "ht1-bsd-test: no ht1-bsd.sh beside $0" >&2; exit 2; }

# The functions under test, by name: each from its "name() {" to the next
# line that is a "}" of its own (none of their heredocs has one).
want=(esp_list_script esp_list esp_compare geli_provs sr_vols geli_fstab_mp geli_keycopy geli_holds_pool onetime_swaps geli_files_list geli_slot1_script mount_script umount_script log_panicked wait_why img_dead vm_wait resc_up backup_failed put ask list_tree list_err list_tree_watched list_poll_sh list_diag_sh rescuer_kernel rescuer_fma_sh rescuer_fma source_state restored_state tree_compare list_attrs attrs_plant_sh attrs_planted attrs_plant_resc attrs_compare rescue_status_exported)
src=""
for f in "${want[@]}"; do
    one=$(sed -n "/^$f() {/,/^}$/p" "$BSD")
    [[ -n $one && $(tail -n 1 <<<"$one") == "}" ]] || { echo "ht1-bsd-test: can't take $f out of ht1-bsd.sh" >&2; exit 2; }
    src+=$one$'\n'
done
eval "$src" || { echo "ht1-bsd-test: the functions don't parse" >&2; exit 2; }

# The globals those functions read, as a FreeBSD run sets them: the rescuer's
# own disk is vtbd0, the source's (or the target's) vtbd1, the decoy vtbd2.
# (PLAT, RN and GELI_DIR are read by the functions eval'd above; the checker
# can't see into an eval, hence the disables.)
# shellcheck disable=SC2034
PLAT=freebsd
# shellcheck disable=SC2034
RN=(vtbd0 vtbd1 vtbd2)
# shellcheck disable=SC2034
GELI_DIR=/tmp/ht1-geli GELI_KEY=/tmp/ht1-geli/passphrase GELI_KEY1=/tmp/ht1-geli/passphrase-slot1
T=$(mktemp -d "${TMPDIR:-/tmp}/ht1-bsd-test.XXXXXX") || exit 2; trap 'rm -rf "$T"' EXIT

ncase=0 nfail=0
chk() { local what=$1; shift
    ncase=$((ncase + 1))
    if "$@" >/dev/null 2>&1; then echo "ok   $what"; else echo "FAIL $what"; nfail=$((nfail + 1)); fi
}
# A file's lines, for the checks below: hasx an exact line, has a regexp,
# before A's first line earlier than B's.
hasx() { grep -qxF "$2" "$1"; }
has() { grep -qE "$2" "$1"; }
no() { ! grep -qE "$2" "$1"; }
before() {
    local a b
    a=$(grep -n -E "$2" "$1" | head -n 1 | cut -d: -f1)
    b=$(grep -n -E "$3" "$1" | head -n 1 | cut -d: -f1)
    [[ -n $a && -n $b ]] && ((a < b))
}

# ---- the layouts ------------------------------------------------------

# freebsd15-geli-ufs: p1 the ESP, p2 plain swap, p3 the UFS root on GELI
# (keys 0 and 1, a passphrase), p4 /data on GELI with authentication, opened
# by /etc/geli/p4.key alone -- a file on p3's own file system.  KEYED and
# KEYFILES override p4's, for the cases that aren't the guest's.
mk_ufs() { # FILE [KEYED] [KEYFILES-JSON] [P4-MOUNT]
    python3 - "$1" "${2:-keyfile}" "${3:-[\"/etc/geli/p4.key\"]}" "${4:-/data}" <<'PY'
import json, sys
out, keyed, kfs, p4mp = sys.argv[1], sys.argv[2], json.loads(sys.argv[3]), sys.argv[4]
def prov(name, keys, keyed, kfs, aalgo):
    return {"version": 7, "flags": ["BOOT", "GELIBOOT"], "ealgo": "AES-XTS", "keylen": 256,
            "aalgo": aalgo, "provsize": 1 << 30, "sectorsize": 4096, "keys": keys,
            "iterations": 3031038, "provider": name + ".eli", "attached": True, "onetime": False,
            "keyed_by": keyed, "keyfiles": kfs, "content": {"type": "ufs", "usage": "filesystem"}}
d = {"os": {"family": "freebsd", "id": "freebsd"}, "storage": {
    "disks": [{"name": "vtbd0", "size_bytes": 16 << 30, "partitions": [
        {"name": "vtbd0p1", "content": {"type": "vfat", "usage": "filesystem"}},
        {"name": "vtbd0p2", "content": None},
        {"name": "vtbd0p3", "content": {"type": "geli", "usage": "crypto"},
         "geli": prov("vtbd0p3", [0, 1], "passphrase", [], None)},
        {"name": "vtbd0p4", "content": {"type": "geli", "usage": "crypto"},
         "geli": prov("vtbd0p4", [0], keyed, kfs, "HMAC/SHA256")},
    ]}],
    "zfs": {"pools_from_labels": [], "zpool_cache": None, "tools": None},
    "fstab": [
        {"spec": "/dev/vtbd0p3.eli", "file": "/", "type": "ufs", "options": "rw", "resolves_to": "vtbd0p3", "eli": True},
        {"spec": "/dev/gpt/efiboot0", "file": "/boot/efi", "type": "msdosfs", "options": "rw", "resolves_to": "vtbd0p1"},
        {"spec": "/dev/vtbd0p2", "file": "none", "type": "swap", "options": "sw", "resolves_to": "vtbd0p2"},
        {"spec": "/dev/vtbd0p4.eli", "file": p4mp, "type": "ufs", "options": "rw", "resolves_to": "vtbd0p4", "eli": True},
    ],
    "swaps": [{"device": "vtbd0p2", "onetime": False, "size_bytes": 1 << 30}],
}}
json.dump(d, open(out, "w"))
PY
}
# freebsd15-geli-bios: p1 freebsd-boot, p2 onetime swap (vtbd0p2.eli in
# fstab, no metadata on the partition), p3 the zroot pool on GELI.
mk_bios() { # FILE
    python3 - "$1" <<'PY'
import json, sys
d = {"os": {"family": "freebsd", "id": "freebsd"}, "storage": {
    "disks": [{"name": "vtbd0", "size_bytes": 16 << 30, "partitions": [
        {"name": "vtbd0p1", "content": None},
        {"name": "vtbd0p2", "content": None},
        {"name": "vtbd0p3", "content": {"type": "geli", "usage": "crypto"},
         "geli": {"version": 7, "flags": ["BOOT", "GELIBOOT"], "ealgo": "AES-XTS", "keylen": 256,
                  "aalgo": None, "provsize": 1 << 30, "sectorsize": 4096, "keys": [0],
                  "iterations": 3031038, "provider": "vtbd0p3.eli", "attached": True,
                  "onetime": False, "keyed_by": "passphrase", "keyfiles": [],
                  "content": {"type": "zfs_member", "usage": "filesystem", "pool_name": "zroot"}}},
    ]}],
    "zfs": {"pools_from_labels": [], "zpool_cache": None, "tools": {
        "imported_pools": [{"name": "zroot", "properties": {"guid": "7771", "bootfs": "zroot/ROOT/default"}, "vdevs": {}}],
        "datasets": [{"name": "zroot/ROOT/default", "mountpoint": "/", "mounted": "yes", "canmount": "noauto"}]}},
    "fstab": [{"spec": "/dev/vtbd0p2.eli", "file": "none", "type": "swap", "options": "sw", "resolves_to": "vtbd0p2", "eli": True}],
    "swaps": [{"device": "vtbd0p2", "onetime": True, "size_bytes": 2 << 30}],
}}
json.dump(d, open(sys.argv[1], "w"))
PY
}

# freebsd15-geli-bootpool: p1 the ESP, p2 the plain bootpool (/boot a link
# into it), p3 onetime swap, p4 zroot on GELI keyed by both, its key file
# /boot/encryption.key (loader.conf's geli_vtbd0p4_keyfile0_*).
mk_bootpool() { # FILE
    python3 - "$1" <<'PY'
import json, sys
d = {"os": {"family": "freebsd", "id": "freebsd"}, "storage": {
    "disks": [{"name": "vtbd0", "size_bytes": 16 << 30, "partitions": [
        {"name": "vtbd0p1", "content": {"type": "vfat"}},
        {"name": "vtbd0p2", "content": {"type": "zfs_member", "usage": "filesystem", "pool_name": "bootpool"}},
        {"name": "vtbd0p3", "content": None},
        {"name": "vtbd0p4", "content": {"type": "geli", "usage": "crypto"},
         "geli": {"version": 7, "flags": ["BOOT"], "ealgo": "AES-XTS", "keylen": 256,
                  "aalgo": None, "provsize": 1 << 30, "sectorsize": 4096, "keys": [0],
                  "iterations": 3031038, "provider": "vtbd0p4.eli", "attached": True,
                  "onetime": False, "keyed_by": "both", "keyfiles": ["/boot/encryption.key"],
                  "content": [{"type": "zfs_member", "usage": "filesystem", "pool_name": "zroot"}]}},
    ]}],
    "zfs": {"pools_from_labels": [], "zpool_cache": None, "tools": {
        "imported_pools": [{"name": "bootpool", "properties": {"guid": "5551"}, "vdevs": {}},
                           {"name": "zroot", "properties": {"guid": "7772", "bootfs": "zroot/ROOT/default"}, "vdevs": {}}],
        "datasets": [{"name": "bootpool", "mountpoint": "/bootpool", "mounted": "yes", "canmount": "on"},
                     {"name": "zroot/ROOT/default", "mountpoint": "/", "mounted": "yes", "canmount": "noauto"}]}},
    "fstab": [{"spec": "/dev/gpt/efiboot0", "file": "/boot/efi", "type": "msdosfs", "options": "rw,late", "resolves_to": "vtbd0p1"},
              {"spec": "/dev/vtbd0p3.eli", "file": "none", "type": "swap", "options": "sw", "resolves_to": "vtbd0p3", "eli": True}],
    "swaps": [{"device": "vtbd0p3", "onetime": True, "size_bytes": 2 << 30}],
}}
json.dump(d, open(sys.argv[1], "w"))
PY
}

mk_ufs "$T/ufs.json"
mk_bios "$T/bios.json"
mk_bootpool "$T/bootpool.json"

# ---- geli_provs ------------------------------------------------------

geli_provs "$T/ufs.json" > "$T/provs-ufs.txt" 2>&1
chk "geli_provs: the -ufs guest's two providers, nothing else" eval '[[ $(grep -c . "$T/provs-ufs.txt") == 2 ]]'
chk "geli_provs: p3 passphrase, key slots 0 and 1, no key file" \
    hasx "$T/provs-ufs.txt" "vtbd0p3 vtbd0p3 passphrase 0,1 -"
chk "geli_provs: p4 keyfile, slot 0, /etc/geli/p4.key" \
    hasx "$T/provs-ufs.txt" "vtbd0p4 vtbd0p4 keyfile 0 /etc/geli/p4.key"
geli_provs "$T/bios.json" > "$T/provs-bios.txt" 2>&1
chk "geli_provs: the -bios guest's one provider, slot 0 by default" \
    eval 'same=$(grep -c . "$T/provs-bios.txt"); [[ $same == 1 ]]' \
    && chk "  its line" hasx "$T/provs-bios.txt" "vtbd0p3 vtbd0p3 passphrase 0 -"
# A record with no keys at all still says slot 0: nothing asks for slot 1.
python3 - "$T/ufs.json" "$T/nokeys.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
for p in d["storage"]["disks"][0]["partitions"]:
    if "geli" in p:
        del p["geli"]["keys"]
json.dump(d, open(sys.argv[2], "w"))
PY
geli_provs "$T/nokeys.json" > "$T/provs-nokeys.txt" 2>&1
chk "geli_provs: a record with no keys field reads as slot 0" \
    eval '[[ $(awk "{print \$4}" "$T/provs-nokeys.txt" | sort -u | tr "\n" " ") == "0 " ]]'
# A key file whose path would be read as two fields is refused, not silently
# cut in half.
mk_ufs "$T/badkf.json" keyfile '["/etc/geli/p 4.key"]'
chk "geli_provs: a key file with white space in its path is refused" \
    eval '! geli_provs "$T/badkf.json" >"$T/provs-bad.txt" 2>&1'
chk "  and it says which path and why" has "$T/provs-bad.txt" "p 4.key.*white space"

# ---- mount_script: the keyfile provider's place -----------------------

mount_script "$T/ufs.json" 1 /mnt/src > "$T/mount-ufs.sh" 2>&1
chk "mount_script: the -ufs layout writes a script" eval '[[ -s "$T/mount-ufs.sh" ]]'
chk "mount_script: p3 attached read-only with the passphrase" \
    hasx "$T/mount-ufs.sh" "[ -c /dev/vtbd1p3.eli ] || geli attach -r -j $GELI_KEY /dev/vtbd1p3"
chk "mount_script: p4 attached read-only with the key file on the mounted root" \
    hasx "$T/mount-ufs.sh" "[ -c /dev/vtbd1p4.eli ] || geli attach -r -p -k /mnt/src/etc/geli/p4.key /dev/vtbd1p4"
chk "mount_script: p4's attach comes after the root is mounted" \
    before "$T/mount-ufs.sh" "mount -r -t ufs /dev/vtbd1p3\.eli /mnt/src\$" "geli attach -r -p -k"
chk "mount_script: and before /data on it is mounted" \
    before "$T/mount-ufs.sh" "geli attach -r -p -k" "mount -r -t ufs /dev/vtbd1p4\.eli /mnt/src/data\$"
chk "mount_script: both providers go in the attached list, for the detach" \
    eval 'hasx "$T/mount-ufs.sh" "echo /dev/vtbd1p3.eli >> $GELI_DIR/attached" &&
          hasx "$T/mount-ufs.sh" "echo /dev/vtbd1p4.eli >> $GELI_DIR/attached"'
chk "mount_script: p4's own .eli is checked after its attach" \
    has "$T/mount-ufs.sh" "^\[ -c /dev/vtbd1p4\.eli \] \|\| \{ echo 'geli attach /dev/vtbd1p4: no /dev/vtbd1p4\.eli'; exit 1; \}$"
chk "mount_script: the ESP is still mounted under the root" \
    hasx "$T/mount-ufs.sh" "mkdir -p /mnt/src/boot/efi 2>/dev/null || true; mount -r -t msdosfs /dev/vtbd1p1 /mnt/src/boot/efi"
chk "mount_script: slot 1's passphrase is never an attach's key here" no "$T/mount-ufs.sh" "passphrase-slot1"
chk "mount_script: nothing says the run has only the passphrase any more" no "$T/mount-ufs.sh" "only the passphrase"

# A provider keyed by both: the passphrase and the key file together, no -p.
mk_ufs "$T/both.json" both '["/etc/geli/p4.key"]'
mount_script "$T/both.json" 1 /mnt/src > "$T/mount-both.sh" 2>&1
chk "mount_script: keyed by both takes -j and -k, not -p" \
    hasx "$T/mount-both.sh" "[ -c /dev/vtbd1p4.eli ] || geli attach -r -j $GELI_KEY -k /mnt/src/etc/geli/p4.key /dev/vtbd1p4"

# Two key files: a -k each, in the record's order.
mk_ufs "$T/two.json" keyfile '["/etc/geli/a.key", "/etc/geli/b.key"]'
mount_script "$T/two.json" 1 /mnt/src > "$T/mount-two.sh" 2>&1
chk "mount_script: a -k for each of the record's key files" \
    hasx "$T/mount-two.sh" "[ -c /dev/vtbd1p4.eli ] || geli attach -r -p -k /mnt/src/etc/geli/a.key -k /mnt/src/etc/geli/b.key /dev/vtbd1p4"

# A key file the layout mounts nothing for, and a record that names none:
# the script says so and stops, instead of attaching with nothing.
mk_ufs "$T/nokf.json" keyfile '[]'
mount_script "$T/nokf.json" 1 /mnt/src > "$T/mount-nokf.sh" 2>&1
chk "mount_script: keyfile and no key file in the dump stops the script" \
    eval 'has "$T/mount-nokf.sh" "names no key file" && has "$T/mount-nokf.sh" "^echo .*; exit 1$"'
# A key file under no mount point of the layout's: a layout whose root this
# script doesn't mount (no fstab root, no pool) holds nothing.
mk_ufs "$T/offkf.json" keyfile '["/media/stick/p4.key"]'
python3 - "$T/offkf.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
d["storage"]["fstab"] = [e for e in d["storage"]["fstab"] if e["file"] != "/"]
json.dump(d, open(sys.argv[1], "w"))
PY
mount_script "$T/offkf.json" 1 /mnt/src > "$T/mount-offkf.sh" 2>&1
chk "mount_script: a key file under no mount point of the layout's stops the script" \
    has "$T/mount-offkf.sh" "/media/stick/p4\.key\) is not on one file system this script mounts"
chk "  and a key file the root holds is the root's, whatever its directory" \
    eval 'mk_ufs "$T/deep.json" keyfile "[\"/media/stick/p4.key\"]" &&
          mount_script "$T/deep.json" 1 /mnt/src | grep -qxF "[ -c /dev/vtbd1p4.eli ] || geli attach -r -p -k /mnt/src/media/stick/p4.key /dev/vtbd1p4"'
# The key file on the provider's own file system: the mount would need the
# attach that needs the mount.
mk_ufs "$T/self.json" keyfile '["/data/p4.key"]' /data
mount_script "$T/self.json" 1 /mnt/src > "$T/mount-self.sh" 2>&1
chk "mount_script: a key file on the provider's own file system stops the script" \
    has "$T/mount-self.sh" "its key file is under /data, which this script mounts later"
chk "  and it mounts nothing from that provider first" no "$T/mount-self.sh" "mount -r -t ufs /dev/vtbd1p4"

# ---- mount_script: the passphrase-only guests are as they were --------

mount_script "$T/bios.json" 1 /mnt/src > "$T/mount-bios.sh" 2>&1
chk "mount_script: the -bios layout attaches p3 with the passphrase" \
    hasx "$T/mount-bios.sh" "[ -c /dev/vtbd1p3.eli ] || geli attach -r -j $GELI_KEY /dev/vtbd1p3"
chk "mount_script: and imports zroot read-only by its GUID" \
    hasx "$T/mount-bios.sh" "zpool import -f -N -o readonly=on -R /mnt/src 7771"
chk "mount_script: the attach comes before the import" \
    before "$T/mount-bios.sh" "geli attach" "zpool import"
chk "mount_script: the onetime swap is not attached or mounted" no "$T/mount-bios.sh" "vtbd1p2"
chk "umount_script: the attached list is read back for the detach" \
    eval 'umount_script "$T/mount-bios-u" /mnt/src >/dev/null 2>&1; umount_script "$T/bios.json" /mnt/src | grep -qF "geli detach"'

# The boot-pool layout: zroot's provider is keyed by both, its key file in
# bootpool behind the /boot link, which no fstab entry names and the pool on
# the provider hides: geli_keycopy names it, the source phase copies it, and
# the mount script attaches with the copy before any pool is imported.
chk "geli_keycopy: the boot-pool layout's p4 and its key file" \
    eval '[[ $(geli_keycopy "$T/bootpool.json") == "vtbd0p4 /boot/encryption.key" ]]'
chk "geli_keycopy: nothing for the -ufs guest (its key file on the mounted UFS root)" \
    eval '[[ -z $(geli_keycopy "$T/ufs.json") && -z $(geli_keycopy "$T/both.json") ]]'
chk "geli_keycopy: nothing for a passphrase provider" eval '[[ -z $(geli_keycopy "$T/bios.json") ]]'
mount_script "$T/bootpool.json" 1 /mnt/src > "$T/mount-bootpool.sh" 2>&1
chk "mount_script: the boot-pool layout's p4 attached with the passphrase and the key file's copy" \
    hasx "$T/mount-bootpool.sh" "[ -c /dev/vtbd1p4.eli ] || geli attach -r -j $GELI_KEY -k $GELI_DIR/kf-vtbd0p4-0 /dev/vtbd1p4"
chk "mount_script: never the key file's path in the tree it can't read yet" no "$T/mount-bootpool.sh" "/mnt/src/boot/encryption.key"
chk "mount_script: the attach comes before the first import" \
    before "$T/mount-bootpool.sh" "geli attach" "zpool import"
chk "mount_script: both pools imported read-only" \
    eval 'hasx "$T/mount-bootpool.sh" "zpool import -f -N -o readonly=on -R /mnt/src 5551" &&
          hasx "$T/mount-bootpool.sh" "zpool import -f -N -o readonly=on -R /mnt/src 7772"'
chk "mount_script: nothing left waiting for a key file" no "$T/mount-bootpool.sh" "mounts nothing that holds the key file|not on one file system"
chk "mount_script: the boot-pool script parses" bash -n "$T/mount-bootpool.sh"
chk "geli_holds_pool: the boot-pool layout's p4 holds zroot" geli_holds_pool "$T/bootpool.json" vtbd0p4
chk "geli_holds_pool: the -bios guest's p3 (a content object, not a list) too" geli_holds_pool "$T/bios.json" vtbd0p3
chk "geli_holds_pool: not the -ufs guest's /data provider" eval '! geli_holds_pool "$T/ufs.json" vtbd0p4'
chk "geli_holds_pool: not a partition with no GELI" eval '! geli_holds_pool "$T/bootpool.json" vtbd0p2'

# ---- geli_slot1_script ------------------------------------------------

geli_slot1_script "$T/ufs.json" 1 > "$T/slot1.sh" 2>&1
chk "geli_slot1_script: slot 1 tried on p3, read-only, with slot 1's file alone" \
    hasx "$T/slot1.sh" "if geli attach -r -n 1 -j $GELI_KEY1 /dev/vtbd1p3; then"
chk "geli_slot1_script: slot 0's passphrase is never given to -n 1" \
    no "$T/slot1.sh" "\-j $GELI_KEY "
chk "geli_slot1_script: an attached provider is detached first" \
    hasx "$T/slot1.sh" "[ ! -c /dev/vtbd1p3.eli ] || geli detach /dev/vtbd1p3.eli || echo 'HT1-GELI-SLOT1 vtbd0p3 busy'"
chk "geli_slot1_script: it detaches again and says ok" \
    hasx "$T/slot1.sh" "  geli detach /dev/vtbd1p3.eli && echo 'HT1-GELI-SLOT1 vtbd0p3 ok' || echo 'HT1-GELI-SLOT1 vtbd0p3 no-detach'"
chk "geli_slot1_script: and no, where it won't open" hasx "$T/slot1.sh" "  echo 'HT1-GELI-SLOT1 vtbd0p3 no'"
chk "geli_slot1_script: nothing for p4, whose slot 1 isn't in use" no "$T/slot1.sh" "vtbd0p4|vtbd1p4"
geli_slot1_script "$T/bios.json" 1 > "$T/slot1-bios.sh" 2>&1
chk "geli_slot1_script: no command at all where no slot 1 is in use" \
    eval '[[ $(grep -c . "$T/slot1-bios.sh") == 0 ]] && [[ -z $(geli_slot1_script "$T/bios.json" 1) ]]'
# The script runs as a shell script, whatever it would do to a real provider.
chk "geli_slot1_script: what it writes parses as a shell script" bash -n "$T/slot1.sh"
chk "mount_script: what it writes parses as a shell script" eval 'bash -n "$T/mount-ufs.sh" && bash -n "$T/mount-bios.sh"'

# ---- the verify's other readers ---------------------------------------

chk "geli_fstab_mp: p4's mount point" eval '[[ $(geli_fstab_mp "$T/ufs.json" vtbd0p4) == /data ]]'
chk "geli_fstab_mp: p3's is the root" eval '[[ $(geli_fstab_mp "$T/ufs.json" vtbd0p3) == / ]]'
chk "geli_fstab_mp: a swap on a provider has none (the -bios guest's p2)" \
    eval '[[ -z $(geli_fstab_mp "$T/bios.json" vtbd0p2) ]]'
chk "geli_fstab_mp: a partition fstab doesn't name has none" \
    eval '[[ -z $(geli_fstab_mp "$T/ufs.json" vtbd0p9) ]]'
chk "onetime_swaps: the -bios guest's p2" eval '[[ $(onetime_swaps "$T/bios.json") == vtbd0p2 ]]'
chk "onetime_swaps: the -ufs guest's plain swap is not one" eval '[[ -z $(onetime_swaps "$T/ufs.json") ]]'
chk "geli_files_list: paths relative to the mount point, and their SHA-256" \
    eval '[[ $(geli_files_list /mnt/src/data) == "cd /mnt/src/data && find . -type f -exec sha256 -r {} + | LC_ALL=C sort" ]]'

# ---- the rescuer's boot -----------------------------------------------
# log_panicked on consoles as they were, and resc_up with vm_up, sshk and
# ht_qemus stubbed: a "VM" is its console file, and sshd answers once BOOTS
# boots were made (UP_AT), which is what vm_wait asks.

printf '%s\r\n' "Building databases: dev, utmp, utmpx." "[   2.3630987] panic: cpu1: time has not advanced in 1501 heartbeats" > "$T/nb-panic.log"
printf '%s\r\n' "Setting sysctl variables:" "ddb.onpanic: 1 -> 0" "savecore: reboot after panic: page fault" "Nov 18 07:05:33 netbsd11 poweroff: powered off by root" > "$T/nb-fine.log"
printf '%s\n' "panic[cpu1]/thread=fffffe0003c0bc20: BAD TRAP: type=e" > "$T/il-panic.log"
printf '%s\n' "Fatal trap 12: page fault while in kernel mode" "panic: page fault" > "$T/fb-panic.log"
chk "log_panicked: NetBSD's heartbeat panic, after its timestamp" log_panicked "$T/nb-panic.log"
chk "log_panicked: illumos' panic[cpuN]/thread=" log_panicked "$T/il-panic.log"
chk "log_panicked: FreeBSD's panic: at a line's start" log_panicked "$T/fb-panic.log"
chk "log_panicked: not ddb.onpanic, savecore's or a poweroff" eval '! log_panicked "$T/nb-fine.log"'
chk "log_panicked: not a console that isn't there" eval '! log_panicked "$T/none.log"'
printf '%s\r\n' "PANIC: vm_page_fault: unhandled page fault in kernel space" "Welcome to Kernel Debugging Land..." "Thread 1 \"main thread\" running on CPU 0" > "$T/hk-panic.log"
printf '%s\n' "KERN: Welcome to Haiku" "kdl: not the debugger's banner" > "$T/hk-fine.log"
chk "log_panicked: Haiku's kernel debugger" log_panicked "$T/hk-panic.log"
chk "log_panicked: not a Haiku boot that didn't enter it" eval '! log_panicked "$T/hk-fine.log"'
chk "wait_why: 2 is a panic" eval '[[ $(wait_why 2) == *"kernel panicked"* ]]'
chk "wait_why: 1 is no SSH" eval '[[ $(wait_why 1) == "no SSH" ]]'

R=$T/run BOOTS=0 UP_AT=1 PANICS=0 HT_NOTE=""
mkdir -p "$R"
sleep() { :; }
# shellcheck disable=SC2329,SC2317  # called by the functions eval'd above
vm_up() { BOOTS=$((BOOTS + 1)); echo "$BOOTS $CONSOLE_KEY $*" >> "$R/ups"
    if ((BOOTS <= PANICS)); then cp "$T/nb-panic.log" "$2"; else cp "$T/nb-fine.log" "$2"; fi; }
# shellcheck disable=SC2329,SC2317
sshk() { ((BOOTS >= UP_AT)); }
# shellcheck disable=SC2329,SC2317
ht_qemus() { :; }
# shellcheck disable=SC2329,SC2317
ht_note() { HT_NOTE+="${HT_NOTE:+; }$*"; }
CONSOLE_KEY=k1 resc_up key "$R/img" "$R/c.log" --memory 3072 > "$T/resc1.out" 2>&1; rc=$?
chk "resc_up: one boot where sshd answers" eval '((rc == 0 && BOOTS == 1)) && [[ ! -e $R/c.log.panic-1 && -z $HT_NOTE ]]'
chk "resc_up: vm_up gets the image, the console, the options and CONSOLE_KEY" hasx "$R/ups" "1 k1 $R/img $R/c.log --memory 3072"
rm -f "$R/ups"; BOOTS=0 UP_AT=2 PANICS=1 HT_NOTE=""
CONSOLE_KEY=k2 resc_up key "$R/img" "$R/c.log" --memory 3072 > "$T/resc2.out" 2>&1; rc=$?
chk "resc_up: a panic at boot boots it again, and that one answers" eval '((rc == 0 && BOOTS == 2))'
chk "resc_up: the same vm_up both times" eval '[[ $(cut -d" " -f2- "$R/ups" | sort -u | grep -c .) == 1 ]]'
chk "resc_up: the panicked console kept as LOG.panic-1" log_panicked "$R/c.log.panic-1"
chk "resc_up: the second boot's console at LOG" eval '! log_panicked "$R/c.log"'
chk "resc_up: a note with the panic's line" eval '[[ $HT_NOTE == *"panicked at boot"*"time has not advanced in 1501 heartbeats"* ]]'
rm -f "$R/ups" "$R/c.log.panic-1"; BOOTS=0 UP_AT=9 PANICS=9 HT_NOTE=""
CONSOLE_KEY= resc_up key "$R/img" "$R/c.log" > "$T/resc3.out" 2>&1; rc=$?
chk "resc_up: a panic on the second boot too is a failure (2), with no third" eval '((rc == 2 && BOOTS == 2))'
chk "resc_up: and says so" has "$T/resc3.out" "panicked at boot again"

# An image rescuer: img-boot.py says in LOG.vm-run that no sshd will come,
# and the rebuild's own lines (cut out) end the wait and give that line.
IMGWHY="img-boot: console-rescue FAIL: only the console's fallback menu came up; no sshd started"
rebuild_boot=$(awk '/^        IMG_BOOT=1 resc_up /{on=1; print "if true; then"} on{print} on && /vm_down "\$rkey"; return; }$/{exit}' "$BSD")
img_rebuild() ( # SAID-AT WHAT: WHAT comes in the 'N'th sleep; report and "waited N" to stdout
    at=$1 what=$2 n=0 rkey=key IMG=1 try=t ifw=() s_decoy=() all_dst=() rfw=()
    mkdir -p "$R/logs"
    sleep() { n=$((n + 1)); [[ $n != "$at" ]] || echo "$what" >> "$R/logs/rescuer-serial.log.vm-run"; }
    vm_up() { cp "$T/nb-fine.log" "$2"; : > "$2.vm-run"; }
    sshk() { return 255; }; ht_qemus() { echo 999999999; }
    bad() { echo "FAIL $*"; }; vm_down() { echo down; }
    kill() { echo "kill $*"; }
    eval "boot() { $rebuild_boot
echo up; }"
    boot; echo "waited $n"
)
chk "the rebuild's rescuer lines were found" eval '[[ $rebuild_boot == *"rescuer boots"* ]]'
img_rebuild 2 "$IMGWHY" > "$T/img1.out" 2>&1
chk "rebuild: an image whose bko-rescue never came up: no more wait, and the FAIL says why" eval '[[ $(cat "$T/img1.out") == "FAIL rescuer boots: $IMGWHY
kill 999999999
down
waited 2" ]]'
img_rebuild 2 "note: console-rescue not checked" > "$T/img2.out" 2>&1
chk "rebuild: another silent image rescuer: the whole wait, and no kill" eval '[[ $(cat "$T/img2.out") == "FAIL rescuer boots
down
waited 120" ]]'
printf '%s\n' "$IMGWHY" > "$T/nb-panic.log.vm-run"; sshk() { return 255; }
vm_wait key "$T/nb-panic.log"; rc=$?; sshk() { ((BOOTS >= UP_AT)); }
chk "vm_wait: a panicked image is a panic still, booted again" eval '((rc == 2))'

# A NetBSD rescuer boots with one vCPU (heartbeat(9), resc_up): --cpus 1
# last, after the rescuer guest's own options, so vm-run's last --cpus is 1;
# no other platform's rescuer gets it, and the source's and the restored
# disk's boots, which aren't resc_up's, keep their CPUs.
# shellcheck disable=SC2034
PLAT=netbsd
rm -f "$R/ups" "$R/c.log.panic-1"; BOOTS=0 UP_AT=1 PANICS=0 HT_NOTE=""
CONSOLE_KEY=k1 resc_up key "$R/img" "$R/c.log" --memory 3072 --disk-serials bkoresc,a > "$T/resc4.out" 2>&1; rc=$?
chk "resc_up: a NetBSD rescuer boots with --cpus 1, last" eval '((rc == 0)) && hasx "$R/ups" "1 k1 $R/img $R/c.log --memory 3072 --disk-serials bkoresc,a --cpus 1"'
rm -f "$R/ups"; BOOTS=0 UP_AT=1 PANICS=0 HT_NOTE=""
CONSOLE_KEY= resc_up key "$R/img" "$R/c.log" --cpus 4 --memory 3072 > /dev/null 2>&1
chk "resc_up: a NetBSD rescuer guest's own --cpus is overridden by the last --cpus 1" eval '[[ $(tr " " "\n" < "$R/ups" | grep -A1 -x -- --cpus | tail -n 1) == 1 ]]'
rm -f "$R/ups"; BOOTS=0 UP_AT=2 PANICS=1 HT_NOTE=""
CONSOLE_KEY=k2 resc_up key "$R/img" "$R/c.log" --memory 3072 > /dev/null 2>&1; rc=$?
chk "resc_up: a NetBSD rescuer's second boot after a panic: --cpus 1 again, once" eval '((rc == 0 && BOOTS == 2)) && [[ $(grep -c -- " --memory 3072 --cpus 1$" "$R/ups") == 2 && $(grep -o -- --cpus "$R/ups" | grep -c .) == 2 ]]'
rm -f "$R/ups" "$R/c.log.panic-1"; BOOTS=0 UP_AT=1 PANICS=0 HT_NOTE=""
# shellcheck disable=SC2034
PLAT=freebsd
CONSOLE_KEY=k1 resc_up key "$R/img" "$R/c.log" --memory 3072 > /dev/null 2>&1
chk "resc_up: a FreeBSD rescuer gets no --cpus" eval 'hasx "$R/ups" "1 k1 $R/img $R/c.log --memory 3072" && no "$R/ups" "[-]-cpus"'
rm -f "$R/ups"; BOOTS=0
# The script's boots as it makes them: the source's and the restored disk's
# by vm_up itself, with no --cpus (so a NetBSD source keeps its own), and
# resc_up's line the one --cpus in the script's code.
grep -vE '^\s*#' "$BSD" > "$T/bsd-code"
grep -E 'logs/(source|restored)-serial\.log' "$T/bsd-code" | grep -E 'vm_up|resc_up' > "$T/guest-boots"
chk "the source's and the restored disk's boots: vm_up, not resc_up" eval '[[ $(grep -c . "$T/guest-boots") == 2 ]] && ! grep -q resc_up "$T/guest-boots"'
chk "the source's and the restored disk's boots: no --cpus" no "$T/guest-boots" "[-]-cpus"
# (Fixed strings, as the lines are written.)
one_cpus() { [[ $(grep -c -- --cpus "$T/bsd-code") == 1 ]] && grep -qxF '    [[ $PLAT == netbsd ]] && set -- "$@" --cpus 1' "$T/bsd-code"; }
chk "ht1-bsd.sh: resc_up's NetBSD line is its one --cpus" one_cpus
# vm_up hands vm-run its options just before the image (each of its three
# ways), and vm-run's last --cpus is QEMU's -smp.
sed -n '/^vm_up() {/,/^}$/p' "$BSD" | grep -F '"$T/vm-run" ' > "$T/vm-up-runs"
vm_up_last() { [[ $(grep -c . "$T/vm-up-runs") == 3 && $(grep -cF '"$@" "$image" <' "$T/vm-up-runs") == 3 ]]; }
chk "vm_up: vm-run gets resc_up's options last, before the image" vm_up_last
VMRUN=$HERE/../vm-run
smp_last() {
    grep -qxF '        --cpus) cpus=$2; shift 2 ;;' "$VMRUN" &&
        grep -qF -- '-enable-kvm -cpu host -smp "$cpus" ' "$VMRUN" &&
        [[ $(grep -cE '(^|[^[:alnum:]_])cpus=' "$VMRUN") == 2 ]]
}
chk "vm-run: --cpus sets cpus (the last one wins), the one other is its 2, and -smp is cpus" smp_last

# vm_wait with the console (the source's, the restored disk's, Haiku's
# restart): a panic on it ends the wait at once (2), and without one, or
# without LOG, it waits its whole 120 tries (1).
BOOTS=0 UP_AT=1
vm_wait key "$T/nb-panic.log"; rc=$?
chk "vm_wait: a panicked console is 2" eval '((rc == 2))'
NPOLL=0
# shellcheck disable=SC2329,SC2317
sshk() { NPOLL=$((NPOLL + 1)); ((BOOTS >= UP_AT)); }
vm_wait key "$T/nb-fine.log"; rc=$?
chk "vm_wait: a console with no panic waits it out (1)" eval '((rc == 1 && NPOLL == 120))'
NPOLL=0; vm_wait key; rc=$?
chk "vm_wait: no LOG waits it out (1)" eval '((rc == 1 && NPOLL == 120))'
BOOTS=1; vm_wait key "$T/nb-panic.log"; rc=$?
chk "vm_wait: SSH answering is 0, whatever the console" eval '((rc == 0))'

# backup_failed: the rebuild and the verify after a backup with no
# repository are a note, not FAILs of their own.
# shellcheck disable=SC2329,SC2317
say() { echo "$*" >> "$R/report.txt"; }
: > "$R/report.txt"
BACKUP_STATE=failed
chk "backup_failed: after a failed backup, 0" backup_failed rebuild
chk "backup_failed: and a note line, no FAIL" eval '[[ $(cat "$R/report.txt") == "note: rebuild not run: the backup failed (its FAIL lines above)" ]]'
: > "$R/report.txt"
BACKUP_STATE=ok
chk "backup_failed: after a backup that made the repository, 1" eval '! backup_failed rebuild'
BACKUP_STATE=""
chk "backup_failed: with no backup phase in this run, 1" eval '! backup_failed verify'
chk "backup_failed: and says nothing then" eval '[[ ! -s $R/report.txt ]]'

# put: ssh (stubbed, as timeout) with sshk's ConnectTimeout, once more on
# ssh's own 255 only.
PORT=2690 GUSER=root SSH_CTO=30 SSH_RCS=() NSSH=0
# shellcheck disable=SC2329,SC2317
timeout() { shift; "$@"; }
# shellcheck disable=SC2329,SC2317
ssh() { NSSH=$((NSSH + 1)); echo "$*" > "$R/ssh-args"; cat > /dev/null; return "${SSH_RCS[NSSH - 1]:-0}"; }
echo x > "$T/f"
SSH_RCS=(255 0) NSSH=0; put key "$T/f" /root/f 2>"$T/put.err"; rc=$?
chk "put: a 255 is tried once more, and that one counts" eval '((rc == 0 && NSSH == 2))'
chk "put: and says so" has "$T/put.err" "ssh failed \(255\), once more"
chk "put: ConnectTimeout=SSH_CTO" has "$R/ssh-args" " ConnectTimeout=30 "
SSH_RCS=(1) NSSH=0; put key "$T/f" /root/f 2>/dev/null; rc=$?
chk "put: the remote's own failure isn't tried again" eval '((rc == 1 && NSSH == 1))'
SSH_RCS=(255 255 0) NSSH=0; put key "$T/f" /root/f 2>/dev/null; rc=$?
chk "put: two 255s are a 255, with no third" eval '((rc == 255 && NSSH == 2))'

# ask: an answer is whole or it is none.  sshk stubbed as a guest whose sh is
# this machine's, with the stub tools of $T/stubs first and LC_ALL=C (the cases
# know the order a guest's sort gives; en_US.UTF-8's is another): ANS says how each try
# goes ("" whole; "late": whole, but with stderr, ssh's other channel, after all
# of stdout, and the login shell's own word on it; "cut N": its first N lines,
# then ssh's 255; "lost": 255 and nothing; "slow": cut by timeout, 124).
STUBS=$T/stubs; mkdir -p "$STUBS"
guest_sshk() {
    # shellcheck disable=SC2329,SC2317
    sshk() { local a=${ANS[NASK]-}; NASK=$((NASK + 1))
        case $a in
            "") printf '%s\n' "$2" | PATH=$STUBS:$PATH LC_ALL=C sh -s ;;
            late) printf '%s\n' "$2" | PATH=$STUBS:$PATH LC_ALL=C sh -s 2> "$T/late.err"; a=$?; { cat "$T/late.err"; echo "login: no home"; } >&2; return $a ;;
            cut*) printf '%s\n' "$2" | PATH=$STUBS:$PATH LC_ALL=C sh -s 2>/dev/null | head -n "${a#cut }"; return 255 ;;
            slow) echo "half a li"; return 124 ;;
            *) return 255 ;;
        esac
    }
}
ANS=() NASK=0
guest_sshk
aq() { NASK=0; ASK_RC=x ASK_WHY=x; ask key "$@" 2> "$T/ask.err"; }
aq 'echo a; echo; echo b' "$T/ask.out"; rc=$?
chk "ask: a whole answer is the script's output and its status, the first time" eval '((rc == 0 && NASK == 1)) && [[ $ASK_RC == 0 && $(cat "$T/ask.out"; echo .) == $'"'"'a\n\nb\n.'"'"' ]]'
aq 'echo "HT1-END 0 or so"; echo a; exit 7' "$T/ask.out"; rc=$?
chk "ask: a script that exits has its own status in ASK_RC" eval '((rc == 0)) && [[ $ASK_RC == 7 && $(tail -n 1 "$T/ask.out") == a ]]'
aq 'printf "no newline"' "$T/ask.out"; rc=$?
chk "ask: a last line with no newline is whole too" eval '((rc == 0)) && [[ $ASK_RC == 0 && $(cat "$T/ask.out") == "no newline" ]]'
aq 'true' "$T/ask.out"; rc=$?
chk "ask: a script with nothing to say is whole, and OUT empty" eval '((rc == 0)) && [[ $ASK_RC == 0 && ! -s $T/ask.out ]]'
aq 'cat; echo after' "$T/ask.out"; rc=$?
chk "ask: a script that reads its stdin doesn't eat the end's line" eval '((rc == 0)) && [[ $(cat "$T/ask.out") == after ]]'
aq 'echo out; echo err >&2' "$T/ask.out" "$T/ask.e2"; rc=$?
chk "ask: with ERR, stderr is there and not in OUT" eval '[[ $(cat "$T/ask.out") == out && $(cat "$T/ask.e2") == err ]]'
ANS=(late); aq 'echo out; echo "tool: gave up" >&2; exit 1' "$T/ask.out"; rc=$?
chk "ask: a tool's last message is no cut answer though ssh brings stderr last: whole, the first time" eval '((rc == 0 && NASK == 1)) && [[ $ASK_RC == 1 && $(tail -n 2 "$T/ask.out" | tr "\n" "|") == "out|tool: gave up|" ]]'
chk "ask: what else came on ssh's stderr is in OUT too, before the answer" eval '[[ $(head -n 1 "$T/ask.out") == "login: no home" ]] && [[ -z $(ls "$T" | grep "^ask\.out\.") ]]'
# shellcheck disable=SC2016  # (the guest's shell's)
ANS=(late); aq 'echo out; kill -9 $(sh -c '"'echo \$PPID'"')' "$T/ask.out"; rc=$?
chk "ask: nor is what the guest's shell says of a killed one" eval '((rc == 0 && NASK == 1)) && [[ $ASK_RC == 137 ]] && hasx "$T/ask.out" out'
ANS=(late); aq 'echo out; echo err >&2' "$T/ask.out" "$T/ask.e2"; rc=$?
chk "ask: with ERR, a late stderr is all there" eval '((rc == 0 && NASK == 1)) && [[ $(cat "$T/ask.out") == out && $(tr "\n" "|" < "$T/ask.e2") == "err|login: no home|" ]]'
ANS=(lost "cut 1" ""); aq 'echo a; echo b' "$T/ask.out"; rc=$?
chk "ask: no answer, then one cut half way: asked a third time, said on stderr" eval '((rc == 0 && NASK == 3)) && [[ $(tr "\n" " " < "$T/ask.out") == "a b " ]] && has "$T/ask.err" "^ht1-bsd: no whole answer for ask.out \(ssh exit 255\), try 3 of 3$"'
ANS=("cut 1" "cut 1" "cut 2"); aq 'echo a; echo b' "$T/ask.out"; rc=$?
chk "ask: three cut ones are none: 1, OUT empty, ASK_WHY" eval '((rc == 1 && NASK == 3)) && [[ ! -s $T/ask.out && $ASK_WHY == "no whole answer from the guest in 3 tries (ssh exit 255, 2 lines, cut)" ]]'
ANS=(slow slow slow); aq 'echo a' "$T/ask.out"; rc=$?
chk "ask: so are three timeouts" eval '((rc == 1)) && [[ ! -s $T/ask.out && $ASK_WHY == *"(ssh exit 124, 1 lines, cut)" ]]'

# The boot state and the health, the source's and the restored system's: each
# answer whole, or a harness FAIL (HARN), never a PASS nor the restore's FAIL.
# (BOOTSTATE is the driver's own, over a stub of each system's service tool.)
# shellcheck disable=SC2034
gkey=key
say_verdicts() {
    # shellcheck disable=SC2329,SC2317
    ok() { say "PASS $*"; }
    # shellcheck disable=SC2329,SC2317
    bad() { say "FAIL $*"; }
    # shellcheck disable=SC2329,SC2317
    harness() { say "HARN $*"; }
}
say_verdicts
bootstate_of() { local G=$1; eval "$(sed -n -e '/^GPATH=/,/^esac$/p' -e '/^# t2-only: haiku-sshd$/,/^# t2-only-end$/p' "$BSD")"; printf '%s' "$BOOTSTATE"; }
stub() { printf '#!/bin/sh\n%s\n' "$2" > "$STUBS/$1"; chmod 755 "$STUBS/$1"; }
flag() { : > "$T/$1"; }
unflag() { local x; for x in "$@"; do rm -f "${T:?}/$x"; done; }
for x in a b; do stub "svc-$x" "[ -e $T/down-$x ] && echo '$x is not running.' || echo '$x is running as pid 1.'"; done
stub service "[ ! -e $T/noservice ] || exit 1; echo $STUBS/svc-a; echo $STUBS/svc-b"
stub rcctl "[ ! -e $T/noservice ] || exit 1; case \$2 in on) echo a; echo b ;; failed) [ ! -e $T/down-a ] || { echo a; exit 1; } ;; esac"
stub pgrep "exit 1"
stub svcs "[ ! -e $T/noservice ] || exit 1; case \$3 in state) echo online ;; *) echo 'online svc:/b'; [ ! -e $T/down-a ] || echo 'maintenance svc:/a' ;; esac"
stub ps "echo /usr/bin/s6-svscan"
stub s6-rc "[ ! -e $T/noservice ] || exit 1; case \$1 in -a) echo b ;; -da) [ ! -e $T/down-a ] || echo a ;; esac"
mkdir -p "$R/logs"
HEALTH_OK='echo "2 fstab mounts mounted"; echo "load log kept"; exit 0'
HEALTH=$HEALTH_OK
norep() { rm -f "${R:?}/report.txt"; NASK=0; }
src_state() { local x; for x in source restored; do rm -f "${R:?}/logs/$x-bootstate.txt" "${R:?}/logs/$x-health.txt"; done; norep; source_state 2>/dev/null; }
dst_state() { norep; restored_state 2>/dev/null; }
rep() { cat "$R/report.txt" 2>/dev/null; }
for x in freebsd15 netbsd11 alpinebsd openbsd8 dragonfly6 omnios60; do
    BOOTSTATE=$(bootstate_of "$x"); ANS=(); unflag down-a noservice
    want=a; [[ $x == omnios60 ]] && want=svc:/a; [[ $x =~ ^(freebsd|netbsd|dragonfly) ]] && want=svc-a
    HEALTH='echo "2 fstab mounts mounted"; echo "FAIL /var/log/bko-holt/load.log missing"; exit 1'; src_state; HEALTH=$HEALTH_OK
    chk "$x: a source with nothing down: its state read, and it is empty" eval '[[ -z $(rep) && -f $R/logs/source-bootstate.txt && ! -s $R/logs/source-bootstate.txt ]]'
    dst_state
    chk "$x: the same restored: PASS" eval '[[ $(rep) == "PASS boot state as the source'"'"'s (0 services down on both)"$'"'\n'"'"PASS health: 2 fstab mounts mounted, load log kept" ]]'
    flag down-a; dst_state
    chk "$x: a service that didn't come up on the restored system is a FAIL" eval '[[ $(rep) == "FAIL boot state: source , restored down $want "* ]]'
    flag noservice; dst_state
    chk "$x: one whose service tool lists nothing is a FAIL, not \"none down\"" eval '[[ $(rep) == "FAIL boot state: the restored system'"'"'s: exit 1: "* ]]'
    BOOTSTATE="echo '$x: not found' >&2; $BOOTSTATE"; ANS=(late late late); dst_state; BOOTSTATE=$(bootstate_of "$x"); ANS=()
    chk "$x: so with a message of the tool's that ssh brings last, not the harness's" eval '[[ $(rep | head -n 1) == "FAIL boot state: the restored system'"'"'s: exit 1: "*" no service"* ]]'
    src_state
    chk "$x: and on the source the harness's, with no state to compare with" eval '[[ $(rep) == "HARN boot state: the source'"'"'s: exit 1: "* && ! -e $R/logs/source-bootstate.txt ]]'
done
unflag down-a noservice
# Haiku's: launch_daemon's services and the teams (haiku6's own words for
# them, colours and all); three readings alike with the desktop in them.
stub sleep "echo x >> $T/sleeps; [ ! -e $T/late ] || [ \$(grep -c x $T/sleeps) -lt 3 ] || rm -f $T/no-desktop $T/late"
stub launch_roster "[ ! -e $T/noservice ] || exit 1; printf '%b\n' 'Name Type State Enabled' '\\033[1mx-vnd.be-post service \\033[0mstopped yes' 'x-vnd.be-tskb service running yes' 'x-vnd.haiku-installer job stopped yes' 'x-vnd.be-psrv service stopped yes'
[ -e $T/notified ] && echo 'x-vnd.haiku-notification_server service running yes' || echo 'x-vnd.haiku-notification_server service stopped yes'
[ -e $T/down-a ] && echo 'x-vnd.haiku-media_server service stopped yes' || echo 'x-vnd.haiku-media_server service running yes'"
stub ps "[ \$# = 0 ] || exec /bin/ps \"\$@\"
echo 'Team                                                  Id #Threads  Gid  Uid '
echo 'kernel_team                                            1       35    0    0 '
echo '/boot/system/servers/launch_daemon user               57        2    0    0 '
echo \"/packages/openssh-10/.self/lib/openssh/sshd-session -D -R   \$\$        1    0    0 \"
[ -e $T/no-desktop ] || { echo '/boot/system/Deskbar                                 111        6    0    0 '; echo \"/boot/system/Tracker                                 \$\$        9    0    0 \"; }
[ ! -e $T/notified ] || echo '/boot/system/servers/notification_server             312        2    0    0 '
[ -e $T/down-a ] || echo '/boot/system/servers/media_server                     64        4    0    0 '
[ -e $T/user-sshd ] && echo '/bin/sshd                                            120        1    0    0 ' || echo '/boot/system/bin/sshd -D                             120        1    0    0 '
echo '/bin/ps                                              223        1    0    0 '"
BOOTSTATE=$(bootstate_of haiku6); rm -f "${T:?}/sleeps"; src_state; dst_state
chk "haiku6: its services and teams, not what runs on demand nor its own session" eval '[[ $(tr "\n" "|" < "$R/logs/source-bootstate.txt") == "down x-vnd.be-post|up /boot/system/Deskbar|up /boot/system/Tracker|up /boot/system/bin/sshd -D|up /boot/system/servers/launch_daemon user|up /boot/system/servers/media_server|" ]]'
chk "haiku6: the same restored: PASS, after three readings alike each" eval '[[ $(rep | head -n 1) == "PASS boot state as the source'"'"'s (1 services down on both, 5 teams up)" && $(grep -c x "$T/sleeps") == 4 ]]'
flag user-sshd; dst_state
chk "haiku6: the listener that the UserBootscript started is sshd as well" eval '[[ $(rep | head -n 1) == "PASS boot state as the source'"'"'s (1 services down on both, 5 teams up)" ]]'
unflag user-sshd; flag notified; dst_state
chk "haiku6: a notification server started on demand is no difference" eval '[[ $(rep | head -n 1) == "PASS boot state as "* ]]'
unflag notified; flag down-a; dst_state
chk "haiku6: a service that didn't come up: FAIL, only what differs" eval '[[ $(rep | head -n 1) == "FAIL boot state: source up /boot/system/servers/media_server , restored down x-vnd.haiku-media_server " ]]'
unflag down-a; flag no-desktop; rm -f "${T:?}/sleeps"; dst_state
chk "haiku6: a desktop that never comes up: waited for, then FAIL" eval '[[ $(rep | head -n 1) == "FAIL boot state: source up /boot/system/Deskbar up /boot/system/Tracker , restored " && $(grep -c x "$T/sleeps") == 24 ]]'
flag late; rm -f "${T:?}/sleeps"; dst_state
chk "haiku6: one that comes up late: PASS" eval '[[ $(rep | head -n 1) == "PASS boot state as "* && ! -e $T/no-desktop ]]'
unflag late no-desktop; flag noservice; dst_state
chk "haiku6: no launch_daemon to ask: FAIL" eval '[[ $(rep | head -n 1) == "FAIL boot state: the restored system'"'"'s: exit 1: "* ]]'
unflag noservice; rm -f "${STUBS:?}/sleep" "${STUBS:?}/ps"
unflag down-a noservice
BOOTSTATE=$(bootstate_of openbsd8)
src_state; ANS=(lost lost lost); dst_state
chk "the restored boot state never read: a harness FAIL, though the source's is as empty" eval '[[ $(rep) == "HARN boot state: the restored system'"'"'s: no whole answer from the guest in 3 tries"*"PASS health: "* ]]'
flag down-a; ANS=(); src_state; ANS=("cut 1" "cut 1" "cut 1"); dst_state
chk "  cut before its end, what it says being the source's: the same" eval '[[ $(rep | head -n 1) == "HARN boot state: the restored system'"'"'s: "* ]]'
ANS=(lost lost lost); src_state; ANS=(); dst_state
chk "the source's never read: the restored system's isn't compared, a harness FAIL" eval '[[ $(rep | head -n 1) == "HARN boot state: not compared: the source'"'"'s was never read" ]]'
unflag down-a
src_state; ANS=("" "cut 1" lost "cut 2"); dst_state
chk "a health check cut half way: a harness FAIL, not \"health: 2 fstab mounts mounted\"" eval '[[ $(rep | tail -n 1) == "HARN health: the restored system'"'"'s: no whole answer"* ]]'
ANS=("" lost ""); dst_state
chk "  lost once and then whole: PASS" eval '[[ $(rep | tail -n 1) == "PASS health: 2 fstab mounts mounted, load log kept" ]]'
HEALTH='echo "2 fstab mounts mounted"; exit 0; echo "load log kept"'; ANS=(); dst_state
chk "  one that ended before its last question: FAIL" eval '[[ $(rep | tail -n 1) == "FAIL health: the check ended early (exit 0): 2 fstab mounts mounted" ]]'
HEALTH='echo "FAIL no swap"; echo "FAIL load log missing"; exit 1'; src_state; dst_state
chk "  load's log missing is no excuse of the source's own (Haiku's words for it too)" eval '[[ $(rep | tail -n 1) == "FAIL health: FAIL load log missing "* ]]'
HEALTH='echo "FAIL no swap"; echo "load log kept"; exit 1'; dst_state
chk "  a FAIL the source has too: PASS" eval '[[ $(rep | tail -n 1) == "PASS health: load log kept" ]]'
rm -f "${R:?}/logs/source-health.txt"; dst_state
chk "  and with the source's health never read: a harness FAIL" eval '[[ $(rep | tail -n 1) == "HARN health: the source'"'"'s was never read"*"FAIL no swap"* ]]'

# The listings and their comparison.  list_tree's own script, over a stub
# mtree (mt-rc: its exit) and this machine's awk.
PLAT=freebsd MTREE_KEYS=type,size
mkdir -p "$T/tree"
eval "$(declare -f list_attrs | sed '1s/list_attrs/list_attrs_here/')"
# shellcheck disable=SC2329,SC2317
list_attrs() { echo "echo '# HT1 kind of $1'"; }
stub mtree "case \$1 in -c) printf '%s\\n' '. type=dir \\' '    size=0' 's type=socket size=0' 'f type=file size=1' ;; esac; exit \$(cat $T/mt-rc)"
echo 0 > "$T/mt-rc"; ANS=(); aq "$(list_tree "$T/tree")" "$T/l" "$T/l.err"
chk "list_tree: mtree -c's spec, long lines joined, no sockets, and list_attrs' lines" eval '[[ $(tr -s " " < "$T/l") == ". type=dir size=0"$'"'\n'"'"f type=file size=1"$'"'\n'"'"# HT1 kind of ." ]] && ! list_err "$T/l" "$T/l.err"'
echo 1 > "$T/mt-rc"; aq "$(list_tree "$T/tree")" "$T/l" "$T/l.err"; echo "mtree: ./x: Input/output error" > "$T/l.err"
chk "list_tree: an mtree -c that gave up says so, though the pipe's status is awk's" eval '[[ $ASK_RC == 0 && $(list_err "$T/l" "$T/l.err") == "mtree -c: exit 1: mtree: ./x: Input/output error" ]]'
PLAT=haiku
stub find 'case "$*" in *sha256sum*) echo "abc  ./f"; exit $(cat '"$T"'/mt-rc) ;; *"! -type d"*) echo "f 644 0 0 1 1.0  ./f" ;; *) echo "d 755 0 0 1.0 ." ;; esac'
aq "$(list_tree "$T/tree")" "$T/l"
chk "list_tree: so does a find or sha256sum that failed (Haiku, illumos)" eval '[[ $(list_err "$T/l" /dev/null) == "find or sha256sum failed" ]]'
echo 0 > "$T/mt-rc"; aq "$(list_tree "$T/tree")" "$T/l"
chk "list_tree: and a whole one is sorted, with no such line" eval '[[ $(tr "\n" "|" < "$T/l") == "# HT1 kind of .|abc  ./f|d 755 0 0 1.0 .|f 644 0 0 1 1.0  ./f|" ]] && ! list_err "$T/l" /dev/null'

# tree_compare, in a subshell of its own stubs' names put back after.
# (cd /mnt/dst: this machine has none.)
# shellcheck disable=SC2034
rkey=key RH=/root PUTRC=0
# shellcheck disable=SC2329,SC2317
put() { return "$PUTRC"; }
eval "$(declare -f sshk | sed '1s/sshk/sshk_here/')"
# shellcheck disable=SC2329,SC2317
sshk() { sshk_here "$1" "${2//\/mnt\/dst/$T/tree}"; }
tc() { norep; tree_compare 2>/dev/null; }
cmpis() { [[ $(tr '\n' '|' < "$R/logs/fsmeta-compare.txt") == "$1" ]]; }
PLAT=freebsd; echo ". type=dir" > "$R/src.listing"; : > "$R/logs/fsmeta-src.log"
mt() { stub mtree "printf '%s\\n' $1; exit $2"; }
mt "'var/log:' '	modification time (a, b)' 'extra: var/log/bko-holt'" 2; ANS=(); tc; rc=$?
chk "tree_compare: mtree's report (exit 2: something differs) is for the count" eval '((rc == 0)) && [[ -z $(rep) ]] && cmpis "var/log:|	modification time (a, b)|extra: var/log/bko-holt|"'
ANS=("cut 1" "cut 1" "cut 1"); tc; rc=$?
chk "tree_compare: a report cut half way is no agreement: a harness FAIL" eval '((rc == 1)) && [[ $(rep) == "HARN mtree: not compared: no whole answer from the guest in 3 tries"* ]]'
ANS=(lost "cut 2" ""); tc; rc=$?
chk "tree_compare: tried again, and then whole" eval '((rc == 0)) && [[ -z $(rep) ]]'
ANS=(); mt "'extra: var/log/bko-holt' 'mtree: ./usr/lib/x: Input/output error'" 1; tc; rc=$?
chk "tree_compare: an mtree that gave up (exit 1) is a FAIL that says so" eval '((rc == 1)) && [[ $(rep) == "FAIL mtree: it didn'"'"'t finish: exit 1 after 2 lines: mtree: ./usr/lib/x: Input/output error" ]]'
stub mtree "echo 'mtree: ./usr/lib/x: Input/output error' >&2; echo 'extra: var/log/bko-holt'; exit 1"; ANS=(late late late); tc; rc=$?
chk "tree_compare: the same on stderr, before the report's last lines (a pipe's buffer) and last over ssh" eval '((rc == 1)) && [[ $(rep) == "FAIL mtree: it didn'"'"'t finish: exit 1 after 3 lines: mtree: ./usr/lib/x: Input/output error" ]]'
ANS=(); stub mtree "exit 0"; tc; rc=$?
chk "tree_compare: an mtree with nothing to say never saw load's own log: FAIL" eval '((rc == 1)) && [[ $(rep) == "FAIL mtree: the comparison doesn'"'"'t name load'"'"'s own log"*": 0 lines" ]]'
PUTRC=255; tc; rc=$?
chk "tree_compare: the source's listing not in the rescuer: a harness FAIL" eval '((rc == 1)) && [[ $(rep) == "HARN mtree: not compared: the source'"'"'s listing into the rescuer: ssh exit 255" ]]'
PUTRC=0; : > "$R/src.listing"; tc; rc=$?
chk "tree_compare: no listing of the source: a harness FAIL (the backup's line says whose fault)" eval '((rc == 1)) && [[ $(rep) == "HARN mtree: not compared: no listing of the source'"'"'s files (the backup'"'"'s)" ]]'
printf '%s\n' ". type=dir" "HT1-LIST-ERR mtree -c: exit 1" > "$R/src.listing"; tc; rc=$?
chk "tree_compare: nor one its own tool didn't finish" eval '((rc == 1)) && [[ $(rep) == "HARN mtree: not compared: the listing of the source'"'"'s files isn'"'"'t whole: mtree -c: exit 1" ]]'
# Haiku: the listing of the restored tree, and this machine's diff.
PLAT=haiku
# shellcheck disable=SC2329,SC2317
list_tree() { echo "cat $T/dst"; }
printf '%s\n' "abc  ./f" "f 644 0 0 1 1.0  ./f" > "$R/src.listing"
{ cat "$R/src.listing"; echo "d 755 0 0 1.0 ./system/var/log/bko-holt"; } > "$T/dst"
tc; rc=$?
chk "tree_compare: Haiku's listings compared" eval '((rc == 0)) && cmpis "extra: d 755 0 0 1.0 ./system/var/log/bko-holt|"'
ANS=(lost lost lost); tc; rc=$?
chk "tree_compare: Haiku's restored listing never read: a harness FAIL, not 2 files missing" eval '((rc == 1)) && [[ $(rep) == "HARN mtree: not compared: the listing of the restored files in the rescuer: no whole answer"* ]]'
ANS=(); cp "$R/src.listing" "$T/dst"; tc; rc=$?
chk "tree_compare: two listings alike, load's log in neither: FAIL" eval '((rc == 1)) && [[ $(rep) == "FAIL mtree: the comparison doesn'"'"'t name load'"'"'s own log"* ]]'
echo "HT1-LIST-ERR find or sha256sum failed" >> "$T/dst"; tc; rc=$?
chk "tree_compare: a restored tree its tools couldn't read whole: FAIL" eval '((rc == 1)) && [[ $(rep) == "FAIL mtree: not compared: the listing of the restored files in the rescuer: find or sha256sum failed"* ]]'
# illumos: list_tree_watched's 255 is no answer, its 124 a stall that is the run's to report.
# shellcheck disable=SC2329,SC2317
be_tree_judge() { say "BEs judged"; }
# shellcheck disable=SC2329,SC2317,SC2034
list_tree_watched() { cp "$T/dst" "$3"; LIST_WHY="why $LWRC"; return "$LWRC"; }
PLAT=illumos; printf '%s\n' "abc  ./f" "f 644 0 0 1 1.0  ./f" "d 755 0 0 1.0 ./var/log/bko-holt" > "$T/dst"
LWRC=255; tc; rc=$?
chk "tree_compare: illumos, a listing that never came back: a harness FAIL" eval '((rc == 1)) && [[ $(rep) == "HARN mtree: not compared: the listing of the restored files in the rescuer: why 255" ]]'
LWRC=124; tc; rc=$?
chk "tree_compare: illumos, a stalled one: FAIL, as it was" eval '((rc == 1)) && [[ $(rep) == "FAIL mtree: not compared: the listing of the restored files in the rescuer: why 124" ]]'
LWRC=1; tc; rc=$?
chk "tree_compare: illumos, one that failed: FAIL" eval '((rc == 1)) && [[ $(rep) == "FAIL mtree: not compared: "*": exit 1: "* ]]'
LWRC=0; tc; rc=$?
chk "tree_compare: illumos, a whole one compared, the boot environments' part last" eval '((rc == 0)) && [[ $(rep) == "BEs judged" ]] && cmpis "extra: d 755 0 0 1.0 ./var/log/bko-holt|"'
# The backup's listing of the source (the driver's own lines, cut out): none that is
# whole is the harness's, whoever's fault, and there is no half of one to compare with.
source_listing=$(awk '/^    local lrc/{on=1} on{print} on && /^    umount_script /{exit}' "$BSD" | sed '$d')
eval "source_list() { $source_listing
}"
sl() { norep; echo stale > "$R/src.listing"; source_list 2>/dev/null; }
slis() { [[ $(rep) == "$1" && $(cat "$R/src.listing") == "${2-}" ]]; }
chk "the backup's listing lines were found" eval '[[ $source_listing == *"the listing of the source"* ]]'
PLAT=freebsd
list_tree() { echo "cat $T/dst"; }
echo ". type=dir" > "$T/dst"; sl
chk "the source's listing: whole, and nothing said" slis "" ". type=dir"
printf '%s\n' ". type=dir" "HT1-LIST-ERR getfacl" > "$T/dst"; sl
chk "the source's listing: a tool of it that failed: a harness FAIL, and no listing" slis "HARN the listing of the source's files: getfacl"
norep; tree_compare 2>/dev/null
chk "  and the verify's is the harness's too" eval '[[ $(rep) == "HARN mtree: not compared: no listing of the source"* ]]'
list_tree() { echo "echo half; echo 'sh: Killed' >&2; exit 137"; }; sl
chk "the source's listing: ended early: the same" slis "HARN the listing of the source's files: exit 137: sh: Killed"
list_tree() { echo true; }; sl
chk "the source's listing: empty: the same" slis "HARN the listing of the source's files: empty (logs/fsmeta-src.log)"
ANS=(lost "cut 1" lost); sl; ANS=()
chk "the source's listing: never whole: the same" eval '[[ $(rep) == "HARN the listing of the source'"'"'s files: no whole answer from the guest in 3 tries"* && ! -s $R/src.listing ]]'
PLAT=illumos; echo "d 755 0 0 1.0 ." > "$T/dst"
for LWRC in 124 1 255; do
    sl
    chk "the source's listing: illumos' watched one, exit $LWRC: the same" eval '[[ $(rep) == "HARN the listing of the source'"'"'s files: "*"why $LWRC"* && ! -s $R/src.listing ]]'
done
list_tree() { echo "cat $T/dst"; }

# The ACLs, extended attributes and links.  list_attrs' own scripts, over stub
# tools that print what each system's do (freebsd15, alpinebsd's rescuer,
# omnios60 and haiku6, 2026-12-23).
TB=$'\t'
eval "$(declare -f list_attrs_here | sed '1s/list_attrs_here/list_attrs/')"
mkdir -p "$T/haiku"; cp "$HERE/../haiku/attrs.py" "$T/haiku/"   # (T is the driver's testvm/)
stub find 'case "$*" in
*" -acl "*getfacl*) printf "%s\n" "# file: ./a b" "# owner: 0" "# group: 0" "            user:1:rw------------:-------:allow" "            owner@:rw-p--aARWcCos:-------:allow" "" "# file: ./d" "# owner: 0" "# group: 0" "        everyone@:r-----a-R-c--s:fd-----:allow" ;;
*"lsextattr -h user"*) printf ".\t\n./a b\tone\ttwo\n./l\t\n" ;;
*"lsextattr -h system"*) printf ".\t\n./s\tsys\n" ;;
*" -links "*) printf "%s\t%s\n" ./z 5:7 ./b 5:9 ./a 5:7 ./c 5:7 ./only 5:8 ;;
*) echo "?? $*" ;; esac; exit $(cat '"$T"'/mt-rc)'
stub getextattr '[ ! -e '"$T"'/unread ] || exit 1; echo "$4 $5	"; echo "   000   76 20 31                                           v 1"'
at() { local G=$1 PLAT=$2; aq "$(list_attrs "$T/tree")" "$T/l" "$T/l.err"; }
X1=$(printf '%s' "$(PATH=$STUBS:$PATH getextattr -h -q -x user one "./a b")" | cksum)
want_x() { printf '# HT1 %s\t%s\t%s %s\n' "$1" "$2" "$3" "$(printf '%s' "$(PATH=$STUBS:$PATH getextattr -h -q -x "$1" "$3" "$2")" | cksum)"; }
echo 0 > "$T/mt-rc"; at freebsd15 freebsd
{ printf '# HT1 acl\t./a b\tuser:1:rw------------:-------:allow,owner@:rw-p--aARWcCos:-------:allow\n# HT1 acl\t./d\teveryone@:r-----a-R-c--s:fd-----:allow\n'; want_x system ./s sys; want_x user "./a b" one; want_x user "./a b" two; } > "$T/want"
chk "list_attrs: FreeBSD's ACLs and the extended attributes of both namespaces, one line each" eval '[[ -n $X1 && $ASK_RC == 0 ]] && cmp -s "$T/l" "$T/want"'
at alpinebsd netbsd
chk "list_attrs: AlpineBSD's extended attributes, by NetBSD's tools (no ACLs)" eval 'cmp -s "$T/l" <(grep -v "^# HT1 acl" "$T/want")'
for x in netbsd11:netbsd openbsd8:openbsd dragonfly6:dragonfly; do
    chk "list_attrs: nothing for ${x%:*}, which has none" eval '[[ -z $(G=${x%:*} PLAT=${x#*:} list_attrs /) ]]'
done
echo 1 > "$T/mt-rc"; at freebsd15 freebsd
chk "list_attrs: a getfacl or lsextattr that failed says so" eval '[[ $(grep -c "^HT1-LIST-ERR " "$T/l") == 3 && $(list_err "$T/l" /dev/null) == getfacl ]]'
echo 0 > "$T/mt-rc"; flag unread; at freebsd15 freebsd; unflag unread
chk "list_attrs: so does a value that couldn't be read" eval '[[ $(list_err "$T/l" /dev/null) == "getextattr system sys ./s" ]]'
# (illumos' own find, ls and cksum are named by their paths, and the first find is GNU's.)
stub il-find 'case "$*" in *-acl*) echo ./f ;; *-xattr*) echo ./x ;; *"ls -d/c"*) printf "%s\n" "drwxr-xr-x  27 root     sys           39 Oct 22 16:53 ." "		{A------m----}" "-rw-r--r--   1 root     root           8 Dec 24 00:12 ./a b" "		{AH-S---m----}" "crw-------   1 root     sys      13,  0 Dec 24 00:12 ./t" "		{}" ;; esac; exit $(cat '"$T"'/mt-rc)'
stub il-ls 'case $1 in -dV) printf "%s\n" "-rw-r--r--+  1 root     root           8 Dec 24 00:12 ./f" "        user:daemon:rw------------:-------:allow" "             owner@:rw-p--aARWcCos:-------:allow" ;; -ln) echo "-rw-r--r--   1 0        0             12 Dec 24 00:12 $2" ;; esac'
stub runat 'mkdir -p '"$T"'/xa && cd '"$T"'/xa && : > SUNWattr_ro && : > SUNWattr_rw && echo planted > n && sh -c "$2"'
stub il-cksum 'exec cksum'
eval "$(declare -f sshk | sed '1s/sshk/sshk_il/')"
# shellcheck disable=SC2329,SC2317
sshk() { sshk_il "$1" "$(sed 's#/usr/bin/\(find\|ls\|cksum\)#il-\1#g; s#/usr/bin/find#il-find#g; s#/usr/bin/ls#il-ls#g; s#/usr/bin/cksum#il-cksum#g' <<<"$2")"; }
at omnios60 illumos
printf '# HT1 %s\t%s\t%s\n' acl ./f "user:daemon:rw------------:-------:allow,owner@:rw-p--aARWcCos:-------:allow" dos "./a b" "{AH-S---m----}" link ./c ./a link ./z ./a xattr ./x "n -rw-r--r-- 0 0 $(echo planted | cksum)" > "$T/want"
chk "list_attrs: illumos' ACLs, named attributes (none of the system's own), DOS attributes but a new file's, and links by the first name" eval '[[ $ASK_RC == 0 ]] && cmp -s "$T/l" "$T/want"'
echo 1 > "$T/mt-rc"; at omnios60 illumos
chk "list_attrs: each of illumos' finds that failed says so" eval '[[ $(grep -c "^HT1-LIST-ERR " "$T/l") == 4 ]]'
PY3=$(command -v python3)
stub python3 'case $1 in -) cat > '"$T"'/attrs.py; echo "{\"path\": \"a b\", \"attrs\": {\"BEOS:TYPE\": [\"4d494d53\", 11, \"aa\"], \"ht1:n\": [\"4c4f4e47\", 4, \"bb\"]}}"; echo "{\"path\": \"fifo\", \"attrs\": null}"; exit $(cat '"$T"'/mt-rc) ;; esac; exec '"$PY3"' "$@"'
echo 0 > "$T/mt-rc"; at haiku6 haiku
chk "list_attrs: Haiku's typed attributes, by the attrs.py it takes along" eval '[[ $(cat "$T/l") == "# HT1 attr${TB}a b${TB}BEOS:TYPE 4d494d53 11 aa"$'"'\n'"'"# HT1 attr${TB}a b${TB}ht1:n 4c4f4e47 4 bb" ]] && cmp -s "$T/attrs.py" "$HERE/../haiku/attrs.py"'
echo 1 > "$T/mt-rc"; at haiku6 haiku
chk "list_attrs: an attrs.py that failed says so" eval '[[ $(list_err "$T/l" /dev/null) == attrs.py ]]'
rm -f "${STUBS:?}/python3" "${STUBS:?}/find"
echo 0 > "$T/mt-rc"
# attrs_planted: each kind planted, or said to be none.
kinds_of() { local G=$1; eval "$(sed -n '/^GPATH=/,/^esac$/p' "$BSD")"; echo "${ATTR_KINDS[*]}"; }
chk "ATTR_KINDS: what each system is asked for" eval '[[ $(for x in freebsd15 ghostbsd26 netbsd11 alpinebsd openbsd8 dragonfly6 omnios60 oi2610 haiku6; do kinds_of "$x"; done | tr "\n" "|") == "acl user system|acl user system||user system|||acl xattr dos link|acl xattr dos link|attr|" ]]'
for x in freebsd15 alpinebsd omnios60 haiku6; do
    chk "attrs_plant_sh: $x's plants each of its kinds" eval '[[ -z $(for k in $(kinds_of $x); do G=$x PLAT=$(G=$x; eval "$(sed -n "/^GPATH=/,/^esac\$/p" "$BSD")"; echo $PLAT) attrs_plant_sh | grep -qE "HT1-PLANTED ($k|.f)\"" || echo "$k"; done) ]]'
done
pl() { norep; attrs_planted "$R/logs/source-attrs.txt" "$@" 2>/dev/null; }
ATTR_KINDS=(acl user); ANS=()
pl key 'echo HT1-PLANTED user; echo "HT1-NONE acl: a UFS with neither"'; rc=$?
chk "attrs_planted: planted, or none with its reason: 0" eval '((rc == 0)) && [[ -z $(rep) ]]'
pl key 'echo HT1-PLANTED user; echo "setfacl: acl: Operation not supported"'; rc=$?
chk "attrs_planted: a kind the tool refused is a harness FAIL with what it said" eval '((rc == 1)) && [[ $(rep) == "HARN attributes: no acl planted in the source: setfacl: acl: Operation not supported" ]]'
ANS=(lost lost lost); pl key 'echo x'; rc=$?
chk "attrs_planted: no answer is one too, and leaves no list" eval '((rc == 1)) && [[ $(rep) == "HARN attributes: not planted in the source: no whole answer"* && ! -e $R/logs/source-attrs.txt ]]'
ANS=(); pl; rc=$?
chk "attrs_planted: a verify whose source phase planted nothing" eval '((rc == 1)) && [[ $(rep) == "HARN attributes: no acl user planted in the source: logs/source-attrs.txt isn'"'"'t there"* ]]'
# AlpineBSD's: in the rescuer, the source mounted read-write by the mount
# script's own lines, unmounted before and after.
# shellcheck disable=SC2329,SC2317
umount_script() { echo "echo UMOUNT >> $T/order"; }
echo 'set -e; mkdir -p /mnt/src; mount -r -t ffs NAME=A /mnt/src' > "$R/logs/backup-mount.sh"
stub mount "echo \"\$*\" >> $T/order"; stub setextattr "echo \"\$2 in \$PWD\" >> $T/order"
eval "$(declare -f sshk_here | sed '1s/sshk_here/sshk_src/')"
# shellcheck disable=SC2329,SC2317
sshk() { sshk_src "$1" "${2//\/mnt\/src/$T/tree}"; }
mkdir -p "$T/tree/root"; ATTR_KINDS=(user system); rm -f "${T:?}/order"
G=alpinebsd PLAT=netbsd; norep; attrs_plant_resc 2>/dev/null; rc=$?
chk "attrs_plant_resc: AlpineBSD's planted in its source mounted read-write, and unmounted" eval '((rc == 0)) && [[ -z $(rep) && $(tr "\n" "|" < "$T/order") == "UMOUNT|-t ffs NAME=A $T/tree|ht1.user in "*"/tree/root/ht1-attrs|ht1.system in "*"/tree/root/ht1-attrs|UMOUNT|" ]]'
rm -f "${T:?}/order"; G=freebsd15 PLAT=freebsd; attrs_plant_resc
chk "attrs_plant_resc: nothing for the others" eval '[[ ! -e $T/order ]]'
unset -f umount_script
# attrs_compare: the source's listing against the restored tree's.
sshk() { sshk_here "$1" "${2//\/mnt\/dst/$T/tree}"; }
# shellcheck disable=SC2329,SC2317
list_attrs() { echo "cat $T/dst"; }
HT() { printf '# HT1 %s\t%s\t%s\n' "$@"; }
ac() { norep; attrs_compare 2>/dev/null; }
ATTR_KINDS=(acl user system)
printf '%s\n' "HT1-PLANTED acl" "HT1-PLANTED user" "HT1-PLANTED system" > "$R/logs/source-attrs.txt"
HT acl ./root/ht1-attrs/acl A system ./root/ht1-attrs/system "n 1 2" user ./root/ht1-attrs/user "n 3 4" user ./usr/x "m 5 6" > "$T/src"
{ echo ". type=dir"; cat "$T/src"; } > "$R/src.listing"; cp "$T/src" "$T/dst"; ac
chk "attrs_compare: the same on both: PASS, with what they are" eval '[[ $(rep) == "PASS attributes: the source'"'"'s 4 are the restored tree'"'"'s (1 acl, 1 system, 2 user)" ]]'
HT acl ./root/ht1-attrs/acl B system ./root/ht1-attrs/system "n 1 2" user ./root/ht1-attrs/user "n 3 4" > "$T/dst"; ac
chk "attrs_compare: an ACL that changed and an attribute that is gone: FAIL, each named" eval '[[ $(rep) == "FAIL attributes: 3 differences: missing: acl ./root/ht1-attrs/acl A missing: user ./usr/x m 5 6 extra: acl ./root/ht1-attrs/acl B "* || $(rep) == "FAIL attributes: 3 differences: "* ]] && [[ $(sort "$R/logs/attrs-compare.txt" | tr "\n" "|") == "extra: acl ./root/ht1-attrs/acl B|missing: acl ./root/ht1-attrs/acl A|missing: user ./usr/x m 5 6|" ]]'
: > "$T/dst"; ac
chk "attrs_compare: a restore that brought none back: FAIL" eval '[[ $(rep) == "FAIL attributes: 4 differences: "* ]]'
ANS=(lost "cut 1" "cut 2"); cp "$T/src" "$T/dst"; ac
chk "attrs_compare: the restored tree's listing never whole: a harness FAIL" eval '[[ $(rep) == "HARN attributes: not compared: the restored ones'"'"' listing: no whole answer"* ]]'
ANS=(); echo "HT1-LIST-ERR getfacl" >> "$T/dst"; ac
chk "attrs_compare: a tool that failed on the restored tree: FAIL" eval '[[ $(rep) == "FAIL attributes: not compared: the restored ones'"'"' listing: getfacl" ]]'
echo ". type=dir" > "$R/src.listing"; : > "$T/dst"; ac
chk "attrs_compare: a source whose listing found none of the planted ones: a harness FAIL, not 0 of 0" eval '[[ $(rep) == "HARN attributes: the source'"'"'s listing doesn'"'"'t have the acl planted in it" ]]'
printf '%s\n' "HT1-NONE acl: a UFS with neither" "HT1-PLANTED user" "HT1-PLANTED system" > "$R/logs/source-attrs.txt"
grep -v "HT1 acl" "$T/src" > "$R/src.listing"; cp "$R/src.listing" "$T/dst"; ac
chk "attrs_compare: a kind the source's root can't hold isn't asked for" eval '[[ $(rep) == "PASS attributes: the source'"'"'s 3 are the restored tree'"'"'s (1 system, 2 user)" ]]'
ATTR_KINDS=(); ac
chk "attrs_compare: nothing said for a system that has none" eval '[[ -z $(rep) ]]'
# (illumos and Haiku: out of the listings tree_compare had, which leaves them to it.)
PLAT=haiku ATTR_KINDS=(attr); echo "HT1-PLANTED attr" > "$R/logs/source-attrs.txt"
{ HT attr home/ht1-attrs/attr "n 1"; echo "abc  ./f"; } > "$R/src.listing"
{ HT attr home/ht1-attrs/attr "n 2"; echo "abc  ./f"; echo "d 755 0 0 1.0 ./system/var/log/bko-holt"; } > "$T/dst"
tc; rc=$?
chk "tree_compare: the attributes' lines aren't its own to count" eval '((rc == 0)) && cmpis "extra: d 755 0 0 1.0 ./system/var/log/bko-holt|"'
ac
chk "attrs_compare: they are its, from the listing the tree's comparison read" eval '[[ $(rep) == "FAIL attributes: 2 differences: missing: attr home/ht1-attrs/attr n 1 extra: attr home/ht1-attrs/attr n 2 " ]]'
# (The functions as the driver has them, for what follows.)
unset -f be_tree_judge ok bad harness; eval "$src"; ANS=()
norep
chk "ht1-bsd.sh: the state checks and the comparison are the driver's own" eval '[[ $(grep -cE "^    (source_state|restored_state)\$" "$BSD") == 2 ]] && grep -qE "^ +if tree_compare; then\$" "$BSD" && grep -qE "^ +attrs_compare\$" "$BSD"'
chk "ht1-bsd.sh, ht1-illumos-be.sh: no boot state or health read but through ask" eval '! grep -hE "sshk .*(BOOTSTATE|HEALTH)" "$BSD" "$HERE/ht1-illumos-be.sh"'

# list_tree_watched: the illumos listing under a watchdog
# (t2h-20261127T1312-9ca9: omnios58-mirror's verify listing hung, the
# rescuer idle, until the job's 30-minute stall).  sshk stubbed as the
# rescuer: the start, the polls (POLLS, one a poll, the last one again
# when they run out; "" an ssh that got no answer), the diag, the fetch.
# (The polls run in a command substitution: their count goes in a file.)
# shellcheck disable=SC2034
PLAT=illumos
POLLS=() NPOLLS=0 STARTED=0 DIAGS=0
# shellcheck disable=SC2329,SC2317
sshk() { local c=$2
    case $c in
        *"nohup /bin/sh /tmp/ht1-list.sh"*) STARTED=$((STARTED + 1)); echo "$c" > "$T/start.sh"; echo started ;;
        "/bin/sh /tmp/ht1-list.poll "*) echo x >> "$T/npolls"; local i; i=$(($(wc -l < "$T/npolls") - 1)); ((i < ${#POLLS[@]})) || i=$((${#POLLS[@]} - 1)); [[ -n ${POLLS[i]} ]] || return 255; echo "${POLLS[i]}" ;;
        "/bin/sh /tmp/ht1-list.diag") DIAGS=$((DIAGS + 1)); echo "== mdb -k: 0t4242::pid2proc"; echo "zio_wait+0x5d"; echo "${LOSTKICK:-}" ;;
        "cat /tmp/ht1-list.err"*) echo "f 644 0 0 1 1.0  ./a" ;;
        *) return 1 ;;
    esac
}
export HT_LIST_POLL_SEC=0
lw() { local r; : > "$T/npolls"; list_tree_watched key /mnt/dst "$T/lw.out" "$T/lw.err" "$T/lw-stall.txt"; r=$?; NPOLLS=$(wc -l < "$T/npolls"); return $r; }
rm -f "$T/lw-stall.txt"
POLLS=("run cpu=0:00,0:00, nread=10" "run cpu=0:01,0:00, nread=20" "done 0") NPOLLS=0 HT_LIST_STALL_SEC=5 HT_LIST_MAX_SEC=60; lw; rc=$?
chk "list_tree_watched: a listing that finishes is its exit status (0)" eval '((rc == 0 && NPOLLS == 3))'
chk "list_tree_watched: and its output read back" hasx "$T/lw.out" "f 644 0 0 1 1.0  ./a"
chk "list_tree_watched: and no stall report" eval '[[ ! -e $T/lw-stall.txt ]]'
chk "list_tree_watched: the rescuer runs list_tree's listing of DIR by itself" eval 'grep -qF "( cd /mnt/dst && { find . " "$T/start.sh" && grep -qF "> /tmp/ht1-list.out 2> /tmp/ht1-list.err" "$T/start.sh"'
chk "list_tree_watched: its exit status kept as the rescuer's \$?, after this start's token" eval 'grep -qE "^echo \"[0-9]+\.1\.[0-9]+ \\\$\?\" > /tmp/ht1-list.rc.t; mv /tmp/ht1-list.rc.t /tmp/ht1-list.rc\$" "$T/start.sh"'
POLLS=("done 2") NPOLLS=0; lw; rc=$?
chk "list_tree_watched: a listing that failed is its exit status (2)" eval '((rc == 2))'
# shellcheck disable=SC2034  # (read by the eval'd checks and list_tree_watched)
t0=$SECONDS
# shellcheck disable=SC2034  # (read by the eval'd checks and list_tree_watched)
POLLS=("run cpu=0:00,0:00, nread=10" "run cpu=0:01,0:00, nread=12") NPOLLS=0 DIAGS=0 HT_LIST_STALL_SEC=2 HT_LIST_MAX_SEC=60 LIST_WHY=""; lw; rc=$?
chk "list_tree_watched: a hung listing is 124 after HT_LIST_STALL_SEC, not the hour's limit" eval '((rc == 124 && SECONDS - t0 < 10))'
chk "list_tree_watched: LIST_WHY names the stall and where its state is" eval '[[ $LIST_WHY == "no progress for "[0-9]*" s (run cpu=0:01,0:00, nread=12), the rescuer'"'"'s state in lw-stall.txt" ]]'
chk "list_tree_watched: the rescuer's state (stacks) in DIAG, once" eval '((DIAGS == 1)) && has "$T/lw-stall.txt" "^ht1-bsd: the listing of /mnt/dst: no progress for " && hasx "$T/lw-stall.txt" "zio_wait+0x5d"'
LOSTKICK="HT1-LOSTKICK vioblk#1 bkodisk-0: avail idx 2fea, used idx 2fe9 until a read of the disk notified it again (used idx 2ff9 after)"
POLLS=("run cpu=0:00, nread=10") HT_LIST_STALL_SEC=2; lw; rc=$?
chk "list_tree_watched: a lost virtio notify the diag found is in LIST_WHY" eval '((rc == 124)) && [[ $LIST_WHY == *", the rescuer'"'"'s state in lw-stall.txt; the rescuer'"'"'s virtio queue lost a notify (illumos): vioblk#1 bkodisk-0: avail idx 2fea, used idx 2fe9 until a read of the disk notified it again (used idx 2ff9 after)" ]]'
# shellcheck disable=SC2034  # (read by list_tree_watched)
RESC_KV=omnios-r151060-0123456789
POLLS=("run cpu=0:00, nread=10") HT_LIST_STALL_SEC=2; lw; rc=$?
chk "list_tree_watched: and the rescuer's kernel (rescuer_kernel's uname -v) with it" eval '((rc == 124)) && [[ $LIST_WHY == *"; the rescuer'"'"'s virtio queue lost a notify (illumos, rescuer omnios-r151060-0123456789): vioblk#1 bkodisk-0: "* ]]'
RESC_KV=""
LOSTKICK=""
POLLS=("") NPOLLS=0 HT_LIST_STALL_SEC=2; lw; rc=$?
chk "list_tree_watched: a rescuer that never answers is 124 too, and says so" eval '((rc == 124)) && [[ $LIST_WHY == *"(no answer from the rescuer)"* ]]'
n=0; POLLS=(); for n in $(seq 1 400); do POLLS+=("run cpu=0:0$n, nread=$n"); done
# shellcheck disable=SC2034  # (read by the eval'd checks and list_tree_watched)
NPOLLS=0 HT_LIST_STALL_SEC=30 HT_LIST_MAX_SEC=2; lw; rc=$?
chk "list_tree_watched: one that keeps going past HT_LIST_MAX_SEC is 125" eval '((rc == 125)) && [[ $LIST_WHY == "still running after "* ]]'
# shellcheck disable=SC2329,SC2317
sshk() { return 255; }
lw; rc=$?
chk "list_tree_watched: one that can't be started is 255, and says so" eval '((rc == 255)) && [[ $LIST_WHY == "it could not be started in the rescuer" ]]'
chk "list_poll_sh: done with the status of its own token only" eval 'list_poll_sh > "$T/poll.sh"; d=$T/poll; mkdir "$d"; sed "s|/tmp/ht1-list|$d/l|g" "$T/poll.sh" > "$d/p.sh"; echo "tok1 3" > "$d/l.rc"; [[ $(sh "$d/p.sh" tok1) == "done 3" && $(sh "$d/p.sh" tok2) == "run "* ]]'
chk "list_poll_sh: else the listing's CPU and the pools' reads but rpool's" eval 'list_poll_sh | grep -qF "kstat -p -m zfs -c disk -s nread" && list_poll_sh | grep -qF ":rpool:nread"'
chk "list_diag_sh: kernel stacks (mdb, no pstack or pfiles: they hang on a process in zio_wait) before the pool commands" eval 'list_diag_sh > "$T/diag.sh" && before "$T/diag.sh" "::findstack -v" "zpool status" && before "$T/diag.sh" "::stacks -m zfs" "zpool status" && no "$T/diag.sh" "^ *(pstack|pfiles) "'
chk "list_diag_sh: the queues read before the disks are, and after" eval 'before "$T/diag.sh" "vq > /tmp/ht1-list.vq0" "dd if=" && before "$T/diag.sh" "dd if=" "vq > /tmp/ht1-list.vq1"'
# Its verdict, on the queues t2h-20261127T1312-9ca9's repro found.
grep "^awk 'NR == FNR" "$T/diag.sh" | sed 's|/tmp/ht1-list.vq0 /tmp/ht1-list.vq1|"$1" "$2"|' > "$T/verdict.sh"
printf '%s\n' "vioblk#0 bkoresc: in flight 0, avail idx 1edf, used flags/idx 0 1edf" "vioblk#1 bkodisk-0: in flight 0x1, avail idx 2fea, used flags/idx 0 2fe9" "vioblk#2 bkodisk-1: in flight 0, avail idx 6c8a, used flags/idx 0 6c8a" > "$T/vq0"
printf '%s\n' "vioblk#0 bkoresc: in flight 0, avail idx 1ee0, used flags/idx 0 1ee0" "vioblk#1 bkodisk-0: in flight 3, avail idx 2ffc, used flags/idx 0 2ff9" "vioblk#2 bkodisk-1: in flight 0, avail idx 6c8b, used flags/idx 0 6c8b" > "$T/vq1"
chk "list_diag_sh: a queue a read released is HT1-LOSTKICK, the others aren't" eval '[[ $(sh "$T/verdict.sh" "$T/vq0" "$T/vq1") == "HT1-LOSTKICK vioblk#1 bkodisk-0: avail idx 2fea, used idx 2fe9 until a read of the disk notified it again (used idx 2ff9 after)" ]]'
printf '%s\n' "vioblk#1 bkodisk-0: in flight 1, avail idx 2fea, used flags/idx 0 2fe9" > "$T/vq1b"
chk "list_diag_sh: one the read didn't release isn't" eval '[[ -z $(sh "$T/verdict.sh" "$T/vq0" "$T/vq1b") ]]'
printf '%s\n' "vioblk#1 bkodisk-0: in flight 1, avail idx 2fea, used flags/idx 1 2fe9" > "$T/vq0c"
chk "list_diag_sh: nor one whose device asked for no notify (used flags 1)" eval '[[ -z $(sh "$T/verdict.sh" "$T/vq0c" "$T/vq1") ]]'
chk "list_diag_sh, list_poll_sh: sh that parses" eval 'list_diag_sh | sh -n && list_poll_sh | sh -n'
# The illumos listings of the backup and the verify go through it.
chk "ht1-bsd.sh: the backup's illumos listing under the watchdog" grep -qF 'list_tree_watched "$rkey" /mnt/src "$R/src.listing" "$R/logs/fsmeta-src.log" "$R/logs/backup-list-stall.txt"' "$BSD"
chk "ht1-bsd.sh: the verify's illumos listing under the watchdog" grep -qF 'list_tree_watched "$rkey" /mnt/dst "$R/dst.listing" "$R/logs/fsmeta-dst.log" "$R/logs/verify-list-stall.txt"' "$BSD"
unset HT_LIST_POLL_SEC HT_LIST_STALL_SEC HT_LIST_MAX_SEC

# rescuer_kernel: the illumos rescuer's uname -v logged, and an OmniOS older
# than r151060 (no illumos 18322: the lost kick) refused as a harness FAIL
# (rescuer_ready's RR_WHY).  sshk stubbed as a rescuer whose uname -v is KV.
mkdir -p "$R/logs"
# shellcheck disable=SC2329,SC2317
sshk() { [[ $2 == "uname -v" ]] || return 1; [[ -n $KV ]] || return 255; printf '%s\r\n' "$KV"; }
# shellcheck disable=SC2034  # (read by rescuer_kernel)
rk() { rm -f "$R/logs/rescuer-kernel.txt"; RR_WHY="" RESC_KV="" rkey=key; KV=$1; rescuer_kernel; }
rk omnios-r151058-0b1fd3e0a8; rc=$?
chk "rescuer_kernel: r151058 (no illumos 18322) is refused" eval '((rc == 1)) && [[ $RR_WHY == "its kernel omnios-r151058-0b1fd3e0a8 is older than r151060, without illumos 18322"* ]]'
chk "rescuer_kernel: and its uname -v is in logs/rescuer-kernel.txt" hasx "$R/logs/rescuer-kernel.txt" "rescuer_kernel: uname -v: omnios-r151058-0b1fd3e0a8"
rk omnios-r151054-aaaaaaaaaa; rc=$?
chk "rescuer_kernel: so is any older OmniOS (r151054 LTS)" eval '((rc == 1))'
rk omnios-r151060-1c6de3a1d4; rc=$?
chk "rescuer_kernel: r151060 passes, uname -v logged and kept for LIST_WHY" eval '((rc == 0)) && [[ -z $RR_WHY && $RESC_KV == omnios-r151060-1c6de3a1d4 ]] && hasx "$R/logs/rescuer-kernel.txt" "rescuer_kernel: uname -v: omnios-r151060-1c6de3a1d4"'
rk omnios-r151062-ffffffffff; rc=$?
chk "rescuer_kernel: and a newer one" eval '((rc == 0))'
rk illumos-0123456789; rc=$?
chk "rescuer_kernel: a kernel that isn't OmniOS's passes" eval '((rc == 0))'
rk ""; rc=$?
chk "rescuer_kernel: no answer passes (the disk check is next), and says so" eval '((rc == 0)) && hasx "$R/logs/rescuer-kernel.txt" "rescuer_kernel: uname -v: (no answer)"'
chk "ht1-bsd.sh: rescuer_ready runs rescuer_kernel for illumos, before the disks" grep -qxF '        rescuer_kernel || return 1' "$BSD"
chk "ht1-bsd.sh: the illumos rescuer is omnios60" grep -qE '^ +PLAT=illumos RG=omnios60 ' "$BSD"

# rescuer_fma (HT1-RESCUERFMA): the illumos rescuer's fault manager kept in
# logs/rebuild-fma.txt, and a note when its console showed a ZFS fault.
# sshk stubbed: it logs the script it was given and answers as fmdump would.
# shellcheck disable=SC2329,SC2317
sshk() { printf '%s\n' "$2" > "$R/fma-script"; echo "TIME CLASS"; echo "Dec 12 11:10:56.1 ereport.fs.zfs.io"; }
fma() { rm -f "$R/report.txt" "$R/logs/rebuild-fma.txt" "$R/fma-script"; PLAT=$1 rescuer_fma key; }
printf 'omnios60 console login: \nSUNW-MSG-ID: ZFS-8000-FD, TYPE: Fault, VER: 1, SEVERITY: Major\nEVENT-TIME: x\nSUNW-MSG-ID: ZFS-8000-FD, TYPE: Fault, VER: 1, SEVERITY: Major\n' > "$R/logs/rescuer-serial.log"
fma illumos
chk "rescuer_fma: the rescuer's answer is in logs/rebuild-fma.txt" hasx "$R/logs/rebuild-fma.txt" "Dec 12 11:10:56.1 ereport.fs.zfs.io"
chk "rescuer_fma: it asks fmdump -eV for ZFS's reports, fmadm, the error kstats and the pools" eval 'for w in "fmdump -eV -c '"'"'ereport.fs.zfs.*'"'"'" "fmadm faulty" "kstat -p -c device_error" "kstat -p -m vioblk" "::memstat" "zpool status -v"; do grep -qF -- "$w" "$R/fma-script" || exit 1; done'
chk "rescuer_fma: two FD faults on the console: one note that counts them" eval '[[ $(cat "$R/report.txt") == "note: the rescuer'"'"'s fault manager diagnosed a ZFS fault during the rebuild (ZFS-8000-FD x2): "* ]]'
chk "rescuer_fma: a note, never a FAIL (the restored pool's health is judged in the verify phase)" eval '! grep -q "^FAIL" "$R/report.txt"'
printf 'omnios60 console login: \n' > "$R/logs/rescuer-serial.log"
fma illumos
chk "rescuer_fma: a quiet console: kept all the same, no note" eval '[[ -s $R/logs/rebuild-fma.txt && ! -e $R/report.txt ]]'
printf 'SUNW-MSG-ID: ZFS-8000-FD, TYPE: Fault\nSUNW-MSG-ID: ZFS-8000-GH, TYPE: Fault\n' > "$R/logs/rescuer-serial.log"
fma illumos
chk "rescuer_fma: two kinds, each counted" eval 'grep -qF "(ZFS-8000-FD x1, ZFS-8000-GH x1)" "$R/report.txt"'
fma freebsd
chk "rescuer_fma: not illumos: nothing asked, nothing kept" eval '[[ ! -e $R/fma-script && ! -e $R/logs/rebuild-fma.txt && ! -e $R/report.txt ]]'
rm -f "$R/logs/rescuer-serial.log"
chk "ht1-bsd.sh: phase_rebuild calls rescuer_fma right after it keeps load.log" eval 'grep -A1 -F "> \"\$R/logs/rebuild-load.log\"" "$BSD" | grep -qx " *rescuer_fma \"\$rkey\""'

# ---- illumos' inactive boot environments (ht1-illumos-be.sh) ----------
# (A file of functions only, so it is sourced.)  The layout: oi-1 booted with
# its /var, an older BE and its inherited /var (a colon in the name), and an
# OmniOS-like legacy one, older still.
# shellcheck source=ht1-illumos-be.sh
. "$HERE/ht1-illumos-be.sh"
# shellcheck disable=SC2034  # (read by the functions sourced and eval'd)
RN=(c0t0d0 c1t0d0 c2t0d0) RH=/root BOOTSTATE=BOOTSTATE
mk_be() { # FILE [no: an older holt's dump, with no backup_sources]
    python3 - "$1" "${2:-}" <<'PY'
import json, sys
O = "/var/run/bko-be/"
def src(path, ds, command=True):
    m = {"device": ds, "fstype": "zfs", "options": "ro,nodevices,nosetuid,noexec"}
    if command:
        m["command"] = ["bko-holt", "zfs-mount", "-r", ds, path]
    return {"path": path, "from": None, "device": None, "fstype": "zfs", "source": ds, "subvol": None, "mount": m}
def ds(name, mp, canmount="noauto", mounted="no"):
    return {"name": name, "type": "filesystem", "mountpoint": mp, "canmount": canmount, "mounted": mounted}
d = {"os": {"family": "illumos"},
     "boot": {"boot_environments": "oi-1;u1;NR;/;9;static;30\noi-2026:11:14;u2;;;9;static;20\nomnios;u3;;;9;static;10\n"},
     "storage": {"disks": [{"name": "c1t0d0", "partitions": [{"name": "c1t0d0s0", "content": {"type": "zfs_member"}}]}],
                 "fstab": [],
                 "zfs": {"tools": {
                     "imported_pools": [{"name": "rpool", "properties": {"guid": "1", "bootfs": "rpool/ROOT/oi-1"}, "vdevs": {}}],
                     "datasets": [ds("rpool", "/rpool", "on", "yes"), ds("rpool/ROOT/oi-1", "/", mounted="yes"), ds("rpool/ROOT/oi-1/var", "/var", mounted="yes"),
                                  ds("rpool/ROOT/oi-2026:11:14", "/"), ds("rpool/ROOT/oi-2026:11:14/var", "/var"), ds("rpool/ROOT/omnios", "legacy")]}}}}
if sys.argv[2] != "no":
    # (The live mounts have no hint, and are no BE's.)
    d["storage"]["backup_sources"] = [
        {"path": "/", "from": "/", "device": None, "fstype": "zfs", "source": "rpool/ROOT/oi-1", "subvol": None},
        src(O + "oi-2026:11:14/var", "rpool/ROOT/oi-2026:11:14/var"), src(O + "oi-2026:11:14", "rpool/ROOT/oi-2026:11:14"),
        src(O + "omnios", "rpool/ROOT/omnios", False)]
json.dump(d, open(sys.argv[1], "w"))
PY
}
mk_be "$T/be.json"; mk_be "$T/be-old.json" no
chk "be_py names: the BEs with a source, in order" \
    eval '[[ $(be_py names "$T/be.json" | cut -f1 | tr "\n" " ") == "oi-2026:11:14 omnios " ]]'
chk "be_py names: none in an older dump" eval '[[ -z $(be_py names "$T/be-old.json") ]]'
chk "be_py oldest: by beadm's creation time" \
    eval '[[ $(be_py oldest "$T/be.json") == "omnios"$'"'\t'"'"rpool/ROOT/omnios" ]]'
chk "be_py oldest: nothing in an older dump" eval '[[ -z $(be_py oldest "$T/be-old.json") ]]'

mount_script "$T/be.json" 1 /mnt/src > "$T/mount-be.sh" 2>&1
V=/mnt/src/var/run
chk "mount_script: illumos, what it writes parses as a shell script" sh -n "$T/mount-be.sh"
chk "mount_script: a tmpfs at /var/run, not a ZFS dataset" hasx "$T/mount-be.sh" "mount -F tmpfs swap $V"
chk "  no mount of a dataset named swap" no "$T/mount-be.sh" "zfs swap"
chk "  root:sys, 755" eval 'hasx "$T/mount-be.sh" "chown root:sys $V" && hasx "$T/mount-be.sh" "chmod 755 $V"'
chk "  after the booted system's datasets" before "$T/mount-be.sh" "^zfs mount -a" "^mount -F tmpfs"
chk "  and its own /var" before "$T/mount-be.sh" "^zfs mount -O ht1src/ROOT/oi-1/var" "^mount -F tmpfs"
chk "  the directory under it listed before it is hidden" before "$T/mount-be.sh" "^find $V -printf 'HT1-VARRUN " "^mount -F tmpfs"
chk "mount_script: the BEs' directories" hasx "$T/mount-be.sh" "mkdir -p $V/bko-be/oi-2026:11:14 $V/bko-be/omnios"
chk "  GNU touch, deepest first, to 1970" eval \
    '[[ $(grep "touch -d" "$T/mount-be.sh" | tr "\n" "|") == "/usr/gnu/bin/touch -d @0 $V/bko-be/oi-2026:11:14|/usr/gnu/bin/touch -d @0 $V/bko-be/omnios|/usr/gnu/bin/touch -d @0 $V/bko-be|/usr/gnu/bin/touch -d @0 $V|" ]]'
chk "  every one before the first mount on them" before "$T/mount-be.sh" "touch -d @0 $V\$" "zfs-mount|mount -F zfs"
chk "mount_script: a / BE by the dump's command, read-only, by this script's pool" \
    hasx "$T/mount-be.sh" "/root/bko-holt zfs-mount -r ht1src/ROOT/oi-2026:11:14 $V/bko-be/oi-2026:11:14"
chk "  its inherited /var after it" before "$T/mount-be.sh" "zfs-mount -r .*:14 $V/bko-be/oi-2026:11:14\$" "zfs-mount -r .*:14/var $V/bko-be/oi-2026:11:14/var\$"
chk "mount_script: a legacy BE by mount -F zfs, with the dump's options" \
    hasx "$T/mount-be.sh" "mount -F zfs -o ro,nodevices,nosetuid,noexec ht1src/ROOT/omnios $V/bko-be/omnios"
mount_script "$T/be-old.json" 1 /mnt/src > "$T/mount-be-old.sh" 2>&1
chk "mount_script: an older dump's script has no tmpfs and no BE" no "$T/mount-be-old.sh" "tmpfs|bko-be|zfs-mount|HT1-VARRUN"
chk "  and is the new one's less those lines" eval \
    'diff <(grep -vE "/var/run|^echo .HT1-BE " "$T/mount-be.sh") "$T/mount-be-old.sh"'
sed 's/"rpool\/ROOT\/omnios"/"tank\/ROOT\/omnios"/g' "$T/be.json" > "$T/be-tank.json"
mount_script "$T/be-tank.json" 1 /mnt/src > "$T/mount-be-tank.sh" 2>&1
chk "mount_script: a BE of a pool this script doesn't import stops it" has "$T/mount-be-tank.sh" "boot environment tank/ROOT/omnios: not in rpool.*; exit 1$"
# shellcheck disable=SC2034
PLAT=freebsd
chk "mount_script: another system's has none of it, whatever its dump says" eval '! mount_script "$T/be.json" 1 /mnt/src | grep -qE "tmpfs|bko-be"'
# shellcheck disable=SC2034
PLAT=illumos

# umount_script run for real on a mnttab of the BEs' mounts, with umount
# stubbed: a tmpfs refuses -f, everything else takes it.
printf 'x\t%s\tzfs\tdev=1\t1\n' /mnt/src /mnt/src/var /mnt/src/var/run /mnt/src/var/run/bko-be/oi-2026:11:14 /mnt/src/var/run/bko-be/oi-2026:11:14/var /mnt/src/var/run/bko-be/omnios /mnt/src2 / > "$T/mnttab"
umount_script "$T/be.json" /mnt/src > "$T/umount-be.sh" 2>&1
{ echo 'umount() { if [ "$1" = -f ]; then [ "$2" != /mnt/src/var/run ] || return 1; shift; fi; echo "$1"; }'
  sed -n "s#/etc/mnttab#$T/mnttab#p" "$T/umount-be.sh"; } > "$T/umount-run.sh"
chk "umount_script: all of them, the deepest first, the tmpfs after its BEs without -f" eval \
    '[[ $(bash "$T/umount-run.sh" | tr "\n" " ") == "/mnt/src/var/run/bko-be/omnios /mnt/src/var/run/bko-be/oi-2026:11:14/var /mnt/src/var/run/bko-be/oi-2026:11:14 /mnt/src/var/run /mnt/src/var /mnt/src " ]]'
chk "umount_script: then the pool's export" has "$T/umount-be.sh" "^zpool export -f ht1src"

# The checks, as the driver calls them: ok, bad and say in the report.
# shellcheck disable=SC2329,SC2317
ok() { say "PASS $*"; }
# shellcheck disable=SC2329,SC2317
bad() { say "FAIL $*"; }
mkdir -p "$R/dumps" "$R/logs"
report() { cat "$R/report.txt"; }
fresh() { : > "$R/report.txt"; }
cp "$T/be-old.json" "$R/dumps/src.json"; fresh
# shellcheck disable=SC2329,SC2317
be_stub_put() { put() { echo "put $*" >> "$R/report.txt"; }; }; be_stub_put
# shellcheck disable=SC2329,SC2317
sshk() { echo "sshk $*" >> "$R/report.txt"; }
# shellcheck disable=SC2329,SC2317
vm_up() { echo "vm_up $*" >> "$R/report.txt"; }
be_all() { be_holt_put k; be_varrun_check source "$T/f"; be_varrun_check restored "$T/f"; be_tree_judge; be_judge; be_boot_source; be_boot_restored; }
chk "an older dump: nothing is put, mounted, judged or booted, nothing said" eval 'be_all && [[ ! -s $R/report.txt ]]'
cp "$T/be.json" "$R/dumps/src.json"
# shellcheck disable=SC2034
HOLT=/h/bko-holt
fresh; be_holt_put rk
chk "be_holt_put: bko-holt into the rescuer" eval '[[ $(report) == "put rk /h/bko-holt /root/bko-holt" ]]'

printf '%s\n' "x" "HT1-VARRUN d 755 0 3 0.0000000000 " "HT1-BE 2" > "$T/vr-good"
printf '%s\n' "HT1-VARRUN d 755 0 3 0.0000000000 " "HT1-VARRUN d 755 0 0 5.0 bko-be" > "$T/vr-left"
printf '%s\n' "HT1-VARRUN d 755 0 3 1795816513.5000000000 " > "$T/vr-time"
printf '%s\n' "HT1-VARRUN d 700 0 0 0.0000000000 " > "$T/vr-mode"
fresh; be_varrun_check restored "$T/vr-good"
chk "be_varrun_check: the restored one as the backup's, empty: PASS" eval '[[ $(report) == "PASS the restored /var/run, under its tmpfs: empty"* ]]'
for v in left time mode; do
    fresh; be_varrun_check restored "$T/vr-$v"
    chk "be_varrun_check: not with $v wrong" eval '[[ $(report) == "FAIL the restored /var/run"* ]]'
done
fresh; be_varrun_check restored "$T/f"
chk "be_varrun_check: nor with no directory there" eval '[[ $(report) == "FAIL "*"no such directory"* ]]'
fresh; be_varrun_check source "$T/vr-time"
chk "be_varrun_check: the source's own time and mode are its own" eval '[[ ! -s $R/report.txt ]]'
be_varrun_check source "$T/vr-left"
chk "be_varrun_check: what a source has in it is a note, never a FAIL" eval '[[ $(report) == "note: the source'"'"'s /var/run under its tmpfs"*bko-be* ]]'

# be_tree_judge over listings as list_tree writes them.  (H: a SHA-256.)
H=$(printf 'a%.0s' $(seq 64))
B=./var/run/bko-be
be_listing() {
    printf '%s\n' "$H  ./etc/passwd" "$H  $B/oi-2026:11:14/etc/passwd" "$H  $B/oi-2026:11:14/var/log/x y" "$H  $B/omnios/boot_archive" \
        "d 755 0 0 1.0 ." "d 755 0 3 0.0 ./var/run" "d 755 0 0 0.0 $B" "d 755 0 0 1.0 $B/oi-2026:11:14" "d 755 0 0 1.0 $B/oi-2026:11:14/var" "d 755 0 0 1.0 $B/oi-2026:11:14/etc/versions" "d 755 0 0 1.0 $B/omnios" \
        "f 644 0 0 9 1.0  ./etc/passwd" "f 644 0 0 9 1.0  $B/oi-2026:11:14/etc/passwd" "f 644 0 0 9 1.0  $B/oi-2026:11:14/var/log/x y" "f 644 0 0 9 1.0  $B/omnios/boot_archive" \
        "l 777 0 0 4 1.0 usr/bin ./bin" "l 777 0 0 4 1.0 $B/omnios ./etc/link"
}
be_compare() { diff "$R/src.listing" "$R/dst.listing" | sed -n 's/^< /missing: /p; s/^> /extra: /p' > "$R/logs/fsmeta-compare.txt"; }
be_listing > "$R/src.listing"; be_listing > "$R/dst.listing"; be_compare
fresh; be_tree_judge
chk "be_tree_judge: a PASS for each BE, with its files" eval \
    '[[ $(report) == "PASS mtree: boot environment oi-2026:11:14: its files agree, every one of them (2 files)"$'"'\n'"'"PASS mtree: boot environment omnios: its files agree, every one of them (1 files)" ]]'
# The booted system's lines stay for the driver's own count; a BE's are its
# own, what EXTRA_BOOT_RE excuses in the booted system too.
be_listing | sed -e "s#^d 755 0 0 1.0 $B/oi-2026:11:14/etc/versions#d 755 0 0 2.0 $B/oi-2026:11:14/etc/versions#" -e "s#^l 777 0 0 4 1.0 $B/omnios ./etc/link#l 777 0 0 4 1.0 $B/oi-1 ./etc/link#" -e "s#^d 755 0 3 0.0#d 755 0 3 7.0#" > "$R/dst.listing"; be_compare
fresh; be_tree_judge
chk "be_tree_judge: a BE's changed etc/versions is a FAIL" eval '[[ $(report | head -n 1) == "FAIL mtree: boot environment oi-2026:11:14: 2 differences: "*etc/versions*"(logs/fsmeta-compare-be.txt)" ]]'
chk "  the other BE's is a PASS still" eval '[[ $(report | tail -n 1) == "PASS mtree: boot environment omnios: "* ]]'
chk "  its lines go to fsmeta-compare-be.txt, out of fsmeta-compare.txt" eval \
    '[[ $(grep -c . "$R/logs/fsmeta-compare-be.txt") == 2 && $(grep -c "etc/versions" "$R/logs/fsmeta-compare-be.txt") == 2 ]] && no "$R/logs/fsmeta-compare.txt" "etc/versions"'
chk "  a link elsewhere whose target is a BE's path isn't a BE's, nor /var/run itself" eval \
    '[[ $(grep -c "./etc/link" "$R/logs/fsmeta-compare.txt") == 2 && $(grep -c "./var/run\$" "$R/logs/fsmeta-compare.txt") == 2 && $(grep -c . "$R/logs/fsmeta-compare.txt") == 4 ]]'
be_listing | grep -v "$B/omnios" > "$R/dst.listing"; be_compare
fresh; be_tree_judge
chk "be_tree_judge: a BE that came back empty is a FAIL" eval '[[ $(report | tail -n 1) == "FAIL mtree: boot environment omnios: 3 differences: "* ]]'
# (A BE the backup's mount left empty is in neither listing: no difference.)
be_listing | grep -v "$B/oi-2026:11:14/var/" > "$R/src.listing"; cp "$R/src.listing" "$R/dst.listing"; be_compare
fresh; be_tree_judge
chk "be_tree_judge: a BE whose /var wasn't mounted for the backup is a FAIL" eval \
    '[[ $(report | head -n 1) == "FAIL mtree: boot environment oi-2026:11:14: the source'"'"'s listing has nothing under /var/run/bko-be/oi-2026:11:14/var: it wasn'"'"'t backed up"* ]]'
rm -f "$R/logs/fsmeta-compare.txt"; fresh; be_tree_judge
chk "be_tree_judge: no comparison to read is a FAIL" eval '[[ $(report) == "FAIL mtree: boot environments: not compared"* ]]'

# be_judge: judge.py bes over the two dumps.
cp "$T/be.json" "$R/dumps/restored.json"; fresh
python3 - "$R/dumps/src.json" "$R/dumps/restored.json" <<'PY'
import json, sys
for p in sys.argv[1:]:
    d = json.load(open(p)); d["storage"]["mounts"] = [{"target": "/", "source": "rpool/ROOT/oi-1", "fstype": "zfs"}]
    json.dump(d, open(p, "w"))
PY
be_judge
chk "be_judge: two dumps alike pass" eval '[[ $(report) == "PASS the boot environments'"'"' datasets (judge.py bes): 3 boot environments (oi-1, oi-2026:11:14, omnios)"* ]]'
sed -i.bak 's#rpool/ROOT/omnios", "type": "filesystem", "mountpoint": "legacy"#rpool/ROOT/omnios", "type": "filesystem", "mountpoint": "/"#' "$R/dumps/restored.json"
fresh; be_judge
chk "be_judge: a BE's other mountpoint is a FAIL that names it" eval '[[ $(report) == "FAIL "*"DIFF rpool/ROOT/omnios: mountpoint legacy -> /"* ]]'

# The boot check: sshk stubbed as a guest (GUESTS: what it boots from after
# the reboot, "" if it never comes back; BEADM its beadm's exit status).
VMDOWN=0 BEADM=0
# shellcheck disable=SC2329,SC2317
sshk() { local c=$2
    case $c in
        "beadm activate 'omnios'") return "$BEADM" ;;
        "beadm list -H"*) printf '%s\n' "flags oi-1 N" "flags omnios R" "bootfs rpool/ROOT/omnios" ;;
        "kstat -p unix:0:system_misc:boot_time") [[ -f $T/rebooted ]] || { printf 'unix:0:system_misc:boot_time\t100\r\n'; return 0; }
            [[ -n $GUESTS ]] || return 255
            printf 'unix:0:system_misc:boot_time\t200\r\n' ;;
        "nohup /usr/sbin/shutdown -y -i6 -g0 < /dev/null > /dev/null 2>&1 &") : > "$T/rebooted" ;;
        *"uname -v"*) printf '%s\n' "root $GUESTS" "uname omnios-r1" ;;
        *$'\n'BOOTSTATE$'\n'*HT1-END*) [[ $DOWN != lost ]] || return 255; printf '%s' "$DOWN"; printf '\nHT1-END 0\n' ;;
        *) echo "unexpected: $c" >> "$T/unexpected" ;;
    esac
}
# shellcheck disable=SC2329,SC2317
vm_down() { VMDOWN=$((VMDOWN + 1)); }
# shellcheck disable=SC2329,SC2317
vm_up() { printf '%s\n' "$*" > "$T/be-up"; : > "$2"; }
# shellcheck disable=SC2329,SC2317
be_stub_wait() { vm_wait() { return "$UPRC"; }; }; be_stub_wait
# shellcheck disable=SC2034
SRC=$R/src-0.qcow2 gkey=key fw=(--uefi) s_guest=(--disk-serials a) src_more=() UPRC=0 DOWN=$'down svc:/a\n'
be_src() { rm -f "$T/rebooted"; fresh; GUESTS=$1; VMDOWN=0; be_boot_source; }
be_dst() { rm -f "$T/rebooted"; fresh; GUESTS=$1; be_boot_restored; }
BS=$R/logs/be-boot-source.txt
be_src rpool/ROOT/omnios
chk "be_boot_source: the source again, --snapshot, its disks as in the first boot" eval '[[ $(cat "$T/be-up") == "$SRC $R/logs/source-be-serial.log --snapshot --uefi --disk-serials a" ]]'
chk "  the oldest BE booted is the baseline, a note only" eval '[[ $(report) == "note: the source boots its oldest inactive boot environment omnios"* ]] && [[ $VMDOWN == 1 ]]'
chk "  what it saw" eval '[[ $(tr "\n" "|" < "$BS") == "flags oi-1 N|flags omnios R|bootfs rpool/ROOT/omnios|root rpool/ROOT/omnios|uname omnios-r1|down svc:/a|booted yes|" ]]'
be_dst rpool/ROOT/omnios
chk "be_boot_restored: as on the source: PASS" eval '[[ $(report) == "PASS old boot environment activated and booted (omnios): / is rpool/ROOT/omnios, omnios-r1,"*"(1 services down on both)" ]]'
DOWN=$'down svc:/a\ndown svc:/b\n'; be_dst rpool/ROOT/omnios
chk "be_boot_restored: another service down is a FAIL" eval '[[ $(report) == "FAIL old boot environment activated and booted (omnios): not as on the source: "*svc:/b* ]]'
DOWN=$'down svc:/a\n'; be_dst rpool/ROOT/oi-1
chk "be_boot_restored: the other BE came up: FAIL" eval '[[ $(report) == "FAIL "*"/ is rpool/ROOT/oi-1, not rpool/ROOT/omnios"* ]]'
be_dst ""
chk "be_boot_restored: no SSH after the reboot: FAIL" eval '[[ $(report) == "FAIL "*"no SSH after the restored disk'"'"'s reboot"* ]]'
BEADM=1; be_dst rpool/ROOT/omnios
chk "be_boot_restored: beadm refused: FAIL" eval '[[ $(report) == "FAIL "*"beadm activate on the restored disk"* ]]'
JPASS=1 be_dst rpool/ROOT/omnios
chk "be_boot_restored: not again in the json pass" eval '[[ ! -s $R/report.txt ]]'
be_src rpool/ROOT/omnios
chk "be_boot_source: beadm refused on the source is a note" eval '[[ $(report) == "note: harness: "*"beadm activate"* && $(cat "$BS") == "activated no" ]]'
BEADM=0; be_dst rpool/ROOT/omnios
chk "be_boot_restored: then it isn't tried" eval '[[ $(report) == "note: harness: the old boot environment omnios isn'"'"'t tried"* ]]'
be_src ""
chk "be_boot_source: no SSH after its reboot is a note, with the flags kept" eval '[[ $(report) == "note: harness: "*"no SSH"* && $(tail -n 1 "$BS") == "booted no" ]]'
be_dst ""
chk "be_boot_restored: then the flags and bootfs alone" eval '[[ $(report) == "PASS old boot environment activated (omnios): beadm'"'"'s flags and bootfs as on the source"* && ! -e $T/rebooted ]]'
UPRC=1; be_src rpool/ROOT/omnios
chk "be_boot_source: a source that doesn't come up again: a note, no baseline" eval '[[ $(report) == "note: harness: "*"its second boot: no SSH"* && ! -e $BS && $VMDOWN == 1 ]]'
UPRC=0; be_dst rpool/ROOT/omnios
chk "be_boot_restored: with no baseline the BE by itself" eval '[[ $(report) == "PASS old boot environment activated and booted (omnios): "*"no baseline of the source"* ]]'
# shellcheck disable=SC2329,SC2317
harness() { say "HARN $*"; }
be_src rpool/ROOT/omnios; DOWN=lost; be_dst rpool/ROOT/omnios 2>/dev/null
chk "be_boot_restored: its services never read: a harness FAIL, not the source's" eval '[[ $(report) == "HARN old boot environment activated and booted (omnios): / is rpool/ROOT/omnios; not compared with the source: the services down: no whole answer"* ]]'
be_src rpool/ROOT/omnios 2>/dev/null; DOWN=$'down svc:/a\n'; be_dst rpool/ROOT/omnios
chk "be_boot_restored: nor the source's: the same" eval '[[ $(report) == "HARN old boot environment activated and booted (omnios): "*"not compared with the source: "* ]]'
be_src rpool/ROOT/omnios
chk "the boot check runs nothing else in the guest" eval '[[ ! -e $T/unexpected ]]'

# HT_BE_MODE: an activation awaiting its reboot.  The dump: oi-1 booted, the
# bootfs the oldest BE.
# shellcheck disable=SC2329,SC2317
harness() { say "FAIL $*"; }
chk "be_mode_ok: pending and pending-bare, and none" eval 'be_mode_ok && HT_BE_MODE=pending be_mode_ok && HT_BE_MODE=pending-bare be_mode_ok'
chk "  nothing else, and not with json" eval '! HT_BE_MODE=x be_mode_ok 2>/dev/null && ! HT_BE_MODE=pending JSON_RUN=1 be_mode_ok 2>/dev/null'
chk "be_py pending: none when the bootfs is booted" eval '[[ -z $(be_py pending "$R/dumps/src.json") ]]'
python3 - "$T/be.json" "$T/be-pend.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
d["storage"]["mounts"] = [{"target": "/", "source": "rpool/ROOT/oi-1", "fstype": "zfs"}]
d["storage"]["zfs"]["tools"]["imported_pools"][0]["properties"]["bootfs"] = "rpool/ROOT/omnios"
json.dump(d, open(sys.argv[2], "w"))
PY
chk "be_py pending: the bootfs, and the booted one" eval '[[ $(be_py pending "$T/be-pend.json") == "rpool/ROOT/omnios"$'"'\t'"'"rpool/ROOT/oi-1" ]]'
# The mount script mounts the booted one at MP, with its /var, not the bootfs.
mount_script "$T/be-pend.json" 1 /mnt/src > "$T/mount-pend.sh" 2>&1
chk "mount_script: an activation pending: the same mounts as without it" diff "$T/mount-be.sh" "$T/mount-pend.sh"
HT_BE_MODE=pending-bare mount_script "$T/be-pend.json" 1 /mnt/src > "$T/mount-bare.sh" 2>&1
chk "mount_script: pending-bare: none of the BEs' mounts" diff "$T/mount-be-old.sh" "$T/mount-bare.sh"
chk "be_pend: nothing without HT_BE_MODE" eval 'fresh; be_pend && [[ ! -s $R/report.txt ]]'
LIST=$'oi-1;u1;NR;/;9;static;30\r\noi-2026:11:14;u2;;;9;static;20\r\nomnios;u3;;;9;static;10\r'
# shellcheck disable=SC2329,SC2317
sshk() { local c=$2
    case $c in
        "beadm list -H") printf '%s\n' "$LIST" ;;
        "beadm activate 'omnios'") return "$BEADM" ;;
        *"zpool get -H -o value bootfs 'rpool'"*) echo "bootfs $GUESTS" ;;
        *"uname -v"*) printf '%s\n' "root $GUESTS" "uname omnios-r1" ;;
        *$'\n'BOOTSTATE$'\n'*HT1-END*) [[ $DOWN != lost ]] || return 255; printf '%s' "$DOWN"; printf '\nHT1-END 0\n' ;;
        /tmp/bko-holt) cat "$R/dumps/src.json" ;;
        *) echo "unexpected: $c" >> "$T/unexpected" ;;
    esac
}
BEADM=0; fresh
chk "be_pend: the oldest inactive one is activated" eval 'HT_BE_MODE=pending be_pend && [[ $(report) == "note: HT_BE_MODE=pending: omnios activated on the source, and not rebooted into" ]]'
BEADM=1; fresh
chk "be_pend: beadm's refusal is a FAIL" eval '! HT_BE_MODE=pending be_pend && [[ $(report) == "FAIL "*"beadm activate omnios"* ]]'
LIST='oi-1;u1;NR;/;9;static;30'; fresh
chk "be_pend: no inactive BE is a FAIL" eval '! HT_BE_MODE=pending be_pend && [[ $(report) == "FAIL "*"no inactive boot environment"* ]]'
cp "$T/be-pend.json" "$R/dumps/src.json"; BEADM=0 UPRC=0 DOWN=$'down svc:/a\n'
printf 'down svc:/a\n' > "$R/logs/source-bootstate.txt"
pend_src() { fresh; GUESTS=$1; rm -f "$BS"; HT_BE_MODE=pending be_boot_source; }
pend_dst() { fresh; GUESTS=$2; printf '%s\n' "$3" > "$R/logs/rebuild-boot.err"; HT_BE_MODE=$1 be_pending_restored; }
pend_src rpool/ROOT/omnios
chk "pending: the baseline is the source's own next boot" eval '[[ $(tr "\n" "|" < "$BS") == "root rpool/ROOT/omnios|uname omnios-r1|down svc:/a|" && ! -s $R/report.txt ]]'
pend_dst pending rpool/ROOT/omnios ""
chk "pending: the restored disk boots the activated one: PASS, the datasets too" eval '[[ $(grep -c ^PASS "$R/report.txt") == 3 && $(grep -c ^FAIL "$R/report.txt") == 0 ]] && has "$R/report.txt" "^PASS the boot environments. datasets"'
pend_dst pending rpool/ROOT/oi-1 ""
chk "  the booted one: FAIL" has "$R/report.txt" "^FAIL activation pending on the source: the restored disk: / is rpool/ROOT/oi-1, bootfs rpool/ROOT/oi-1, want rpool/ROOT/omnios"
pend_dst pending rpool/ROOT/omnios "bko-holt load: boot: warning: boot environment omnios came back empty: x"
chk "  a warning of a whole backup: FAIL" has "$R/report.txt" "^FAIL activation pending on the source: load warns of a whole backup"
DOWN=$'down svc:/b\n'; pend_dst pending rpool/ROOT/omnios ""
chk "  another service down: FAIL" has "$R/report.txt" "^FAIL activation pending on the source: its services aren't the source's"
DOWN=$'down svc:/a\n'
WARN="bko-holt load: boot: warning: boot environment omnios (rpool/ROOT/omnios), activated on the source, didn't come back whole: the bootfs of pool rpool stays rpool/ROOT/oi-1
bko-holt load: boot: warning: boot environment omnios came back empty: the backup holds nothing at /var/run/bko-be/omnios"
pend_dst pending-bare rpool/ROOT/oi-1 "$WARN"
chk "pending-bare: the restored disk boots the booted one, load warned: PASS" eval '[[ $(grep -c ^PASS "$R/report.txt") == 4 && $(grep -c ^FAIL "$R/report.txt") == 0 ]]'
pend_dst pending-bare rpool/ROOT/oi-1 ""
chk "  load didn't warn: FAIL, twice" eval '[[ $(grep -c "^FAIL .*load doesn.t warn" "$R/report.txt") == 2 ]]'
pend_dst pending-bare rpool/ROOT/omnios "$WARN"
chk "  the empty BE is the bootfs: FAIL" has "$R/report.txt" "^FAIL activation pending on the source: the restored disk: / is rpool/ROOT/omnios"
fresh; HT_BE_MODE=pending-bare be_boot_source
HT_BE_MODE=pending-bare be_holt_put k; HT_BE_MODE=pending-bare be_tree_judge; HT_BE_MODE=pending-bare be_varrun_check restored "$T/vr-left"
chk "pending-bare: no baseline, no bko-holt put, no BE's own checks" eval '[[ ! -s $R/report.txt ]]'
cp "$T/be.json" "$R/dumps/src.json"
pend_dst pending rpool/ROOT/oi-1 ""
chk "pending: a dump that shows no activation is a FAIL" eval '[[ $(report) == "FAIL activation pending on the source: its dump has none"* ]]'
chk "HT_BE_MODE: nothing else is run in the guest" eval '[[ ! -e $T/unexpected ]]'
# The driver's calls, each for illumos alone (no other system sources the file).
chk "ht1-bsd.sh: sources ht1-illumos-be.sh for illumos only" eval '[[ $(grep -cF ". \"\$HERE/ht1-illumos-be.sh\"" "$T/bsd-code") == 1 ]] && grep -B1 -F ". \"\$HERE/ht1-illumos-be.sh\"" "$T/bsd-code" | grep -qxF "if [[ \$PLAT == illumos ]]; then"'
chk "ht1-bsd.sh: every call is illumos'" eval '! grep -E "\bbe_[a-z_]+( |\$|\))" "$T/bsd-code" | grep -vE "PLAT (!=|==) illumos"'
chk "ht1-bsd.sh: be_tree_judge right after the illumos comparison, before the count" eval 'grep -A1 -F "name load'"'"'s own log" "$T/bsd-code" | grep -qx "    \[\[ \$PLAT != illumos \]\] || be_tree_judge" && before "$T/bsd-code" "be_tree_judge\$" "local diffs; diffs="'

# ---- BOOT_STAGE_RE: the entries the boot stage writes, nothing below them ---------
eval "$(grep '^BOOT_STAGE_RE=' "$BSD")"
bsre() { grep -vE "$BOOT_STAGE_RE" <<<"$1"; }   # what of mtree's lines is still a difference
chk "BOOT_STAGE_RE: the boot stage's own entries are excused, in mtree's three forms" eval '[[ -z $(bsre "var/log: 
extra: var/log/bko-holt
missing: ./boot/zfs/zpool.cache
boot/zfs/zpool.cache: 
bootpool/boot/zfs/zpool.cache: 
etc/zfs/zpool.cache: 
boot/zfs: 
extra: ./bootpool/boot/zfs
.sujournal: ") ]]'
chk "BOOT_STAGE_RE: load's log directory is open below" eval '[[ -z $(bsre "extra: var/log/bko-holt/load.log
var/log/bko-holt/run/x: ") ]]'
below="missing: var/log/messages
var/log/auth.log: 
extra: boot/zfs/other.cache
missing: ./etc/zfs/exports
etc/zfs/compatibility.d/x: 
missing: bootpool/boot/zfs/x
var/log/bko-holt2: "
chk "BOOT_STAGE_RE: a file below an excused directory isn't" eval '[[ $(bsre "$below") == "$below" ]]'

# ---- HT_VARIANT=rescue: load status after bko-rescue's restore ---------
# Close exports the pools: format's "not made yet" is a note only when every dataset it names
# is of a pool assemble finds missing (rt14x's freebsd15); anything else is held to it.
st() {  # ASSEMBLE FORMAT: a status text with those rows (status's own spacing)
    printf '# bko-holt load status for /root/layout.json (target tree /mnt/bko-target)\npartition  done          \nassemble   %s\nformat     %s\nclose      done          \nnext: nothing; every stage is done\n' "$1" "$2" > "$T/st.txt"
}
st "not done       (missing: pool zroot)" "not done       (not made yet: zroot/ROOT, zroot/ROOT/default, zroot/var/log)"
chk "rescue_status_exported: an exported pool's datasets alone: a note" rescue_status_exported "$T/st.txt"
st "not done       (missing: pool zroot, pool data)" "not done       (not made yet: data/x, zroot/ROOT)"
chk "rescue_status_exported: two exported pools' datasets: a note" rescue_status_exported "$T/st.txt"
st "not done       (missing: pool zroot)" "not done       (not made yet: zroot/ROOT, tank/home)"
chk "rescue_status_exported: a dataset of a pool assemble doesn't miss: held to it" eval '! rescue_status_exported "$T/st.txt"'
st "nothing to do " "not done       (not made yet: zroot/ROOT)"
chk "rescue_status_exported: no pool missing: held to it" eval '! rescue_status_exported "$T/st.txt"'
st "not done       (missing: pool zroot)" "not done       (failed: /dev/vtbd1p2)"
chk "rescue_status_exported: format not done for another reason: held to it" eval '! rescue_status_exported "$T/st.txt"'
st "not done       (missing: md0, pool zroot)" "not done       (not made yet: zroot/ROOT)"
chk "rescue_status_exported: an array missing beside the pool, its dataset only: a note" rescue_status_exported "$T/st.txt"
chk "ht1-bsd.sh: the rescue status check calls it for format alone" eval 'grep -qF "if [[ \$st == format ]] && rescue_status_exported \"\$sf\"; then" "$BSD"'

# ---- the one-command rebuild: format's row after close, with containers closed ----
eval "$(sed -n '/^ht_status_closed() {/,/^}$/p' "$HERE/ht1-lib.sh")"
closed() { ht_status_closed "$T/st.txt"; }
st "not done       (missing: /dev/mapper/crypt_root)" "partly         (not made yet: /dev/mapper/crypt_root (btrfs))"
chk "ht_status_closed: the btrfs in a closed LUKS container (pikaos4-luks)" closed
st "not done       (missing: /dev/mapper/cryptroot, /dev/mapper/vg0-root, /dev/md/0)" "partly         (not made yet: /dev/md/0 (ext4), /dev/mapper/vg0-root (ext4))"
chk "ht_status_closed: an array and a volume in LUKS" closed
st "not done       (missing: /dev/vtbd1p3.eli, pool zroot)" "partly         (not made yet: zroot/ROOT, zroot/ROOT/default)"
chk "ht_status_closed: the datasets of an exported pool on GELI" closed
st "not done       (missing: /dev/mapper/crypt_root)" "partly         (not made yet: /dev/vdb2 (ext4), /dev/mapper/crypt_root (btrfs))"
chk "ht_status_closed: /boot outside the container isn't made: it counts" eval '! closed'
st "not done       (missing: /dev/mapper/crypt_root)" "partly         (not made yet: /dev/mapper/crypt_root2 (btrfs))"
chk "ht_status_closed: another container's: it counts" eval '! closed'
st "not done       (missing: pool zroot)" "partly         (not made yet: zroot2/x)"
chk "ht_status_closed: another pool's: it counts" eval '! closed'
st "done          " "partly         (not made yet: /dev/mapper/crypt_root (btrfs))"
chk "ht_status_closed: the container is open: it counts" eval '! closed'
st "not done       (missing: /dev/mapper/crypt_root)" "partly         (this session's format stage stopped or failed before its end)"
chk "ht_status_closed: format stopped: it counts" eval '! closed'
chk "ht1.sh, ht1-bsd.sh: the status checks after close call it, for format alone" eval '[[ $(grep -cF "{ [[ \$st == format ]] && ht_status_closed " "$HERE/ht1.sh") == 2 && $(grep -cF "{ [[ \$st == format ]] && ht_status_closed " "$BSD") == 1 ]]'

# ---- MidnightBSD, HT_GUEST_DIR, and compare/freebsd/rescue.sh ----------
# The drivers' own lines, taken out as the functions above are: ht1.sh's dispatch, ht1-bsd.sh's
# platforms and its HT_GUEST_DIR block, with bash's exec a function that says what it would run.

HT1=$HERE/ht1.sh
sed -n '/^# Systems other than Linux have their own driver/,/^esac$/p' "$HT1" > "$T/dispatch.sh"
goes() { G=$1 RUN=r1 bash -c 'f=$1; shift; exec() { echo "${1##*/} ${*:2}"; exit 0; }; . "$f"; echo linux' "$HT1" "$T/dispatch.sh" verify; }
chk "ht1.sh: both MidnightBSD guests go to ht1-bsd.sh, with their arguments" \
    eval '[[ $(goes midnightbsd41) == "ht1-bsd.sh midnightbsd41 r1 verify" && $(goes midnightbsd41-zfs) == "ht1-bsd.sh midnightbsd41-zfs r1 verify" ]]'
chk "ht1.sh: the others go where they went" \
    eval '[[ $(goes freebsd15) == "ht1-bsd.sh freebsd15 r1 verify" && $(goes haiku6) == "ht1-bsd.sh haiku6 r1 verify" && $(goes debian13) == linux ]]'

sed -n '/^SERVICE_STATE=/,/^esac$/p' "$BSD" > "$T/platforms.sh"
plat() { G=$1 bash -uc '. "$1"; echo "$PLAT|$RG|$DISK|$RAWSFX|$BOOTSTATE|${ATTR_KINDS[*]}"' - "$T/platforms.sh" 2>&1; }
chk "ht1-bsd.sh: MidnightBSD is run as FreeBSD is, in freebsd15-ufs" \
    eval '[[ $(plat midnightbsd41) == "freebsd|freebsd15-ufs|vtbd||"*"|acl user system" && $(plat midnightbsd41) == "$(plat freebsd15)" && $(plat midnightbsd41-zfs) == "$(plat freebsd15)" ]]'
chk "ht1-bsd.sh: a name of none is still refused" eval '[[ $(plat plan9) == "ht1-bsd: no rescuer for plan9 yet" ]]'

sed -n '/^gdir=\$W/p; /^# t2-only: guest-dir$/,/^# t2-only-end$/p' "$BSD" > "$T/guestdir.sh"
gd() { # GUEST HT_GUEST_DIR
    G=$1 HT_GUEST_DIR=$2 W=/w bash -uc 'ht_note() { echo "note: $*"; }; . "$1"; echo "$gdir $gkey"' - "$T/guestdir.sh" 2>&1; }
mkdir -p "$T/vms/midnightbsd41-zfs" "$T/vms/nokey" "$T/vms/noimg"
touch "$T"/vms/midnightbsd41-zfs/{midnightbsd41.qcow2,id_ed25519} "$T/vms/nokey/nokey.qcow2" "$T/vms/noimg/id_ed25519"
chk "HT_GUEST_DIR: unset, the guest is in vms, with no note" eval '[[ $(gd freebsd15 "") == "/w/vms/freebsd15 /w/vms/freebsd15/id_ed25519" ]]'
chk "HT_GUEST_DIR: a folder named after the guest, its image under another name, a slash at the end" \
    eval '[[ $(gd midnightbsd41-zfs "$T/vms/midnightbsd41-zfs/" | tail -n 1) == "$T/vms/midnightbsd41-zfs $T/vms/midnightbsd41-zfs/id_ed25519" ]]'
chk "  and the report's note says so" eval 'grep -qxF "note: set for debugging or tests: HT_GUEST_DIR=$T/vms/midnightbsd41-zfs" <<<"$(gd midnightbsd41-zfs "$T/vms/midnightbsd41-zfs")"'
gdno() { local o; o=$(gd "$@") && return 1; [[ $o == "ht1-bsd: HT_GUEST_DIR=$2: an absolute path"* ]]; }
chk "HT_GUEST_DIR: another guest's folder is refused" gdno midnightbsd41 "$T/vms/midnightbsd41-zfs"
chk "HT_GUEST_DIR: a folder with no key, or no image, is refused" eval 'gdno nokey "$T/vms/nokey" && gdno noimg "$T/vms/noimg"'
chk "HT_GUEST_DIR: a relative path is refused" eval '(cd "$T/vms" && gdno midnightbsd41-zfs midnightbsd41-zfs)'

# The layouts of the two guests' real dumps (2026-12-27), shortened.
mk_mnbsd() { # FILE ufs|zfs
    python3 - "$@" <<'PY'
import json, sys
out, kind = sys.argv[1:]
B, S, Z, U = "85d5e45e-237c-", "85d5e45b-237c-", "85d5e45d-237c-", "0394ef8b-237e-"
types = [S, B, U] if kind == "ufs" else [B, S, Z]
root = {"type": "ufs", "usage": "filesystem"} if kind == "ufs" else {"type": "zfs_member", "usage": "filesystem", "pool_name": "zroot"}
sw = "vtbd0p1" if kind == "ufs" else "vtbd0p2"
fstab = [{"spec": "/dev/" + sw, "file": "none", "type": "swap", "options": "sw", "resolves_to": sw}]
zfs = {"pools_from_labels": [], "zpool_cache": None, "tools": None}
if kind == "ufs":
    fstab.insert(0, {"spec": "/dev/vtbd0p3", "file": "/", "type": "ufs", "options": "rw", "resolves_to": "vtbd0p3"})
else:
    zfs["tools"] = {"imported_pools": [{"name": "zroot", "properties": {"guid": "4141", "bootfs": "zroot/ROOT/default"}, "vdevs": {}}],
                    "datasets": [{"name": "zroot/ROOT/default", "mountpoint": "/", "mounted": "yes", "canmount": "noauto"}]}
json.dump({"os": {"family": "freebsd", "id": "midnightbsd"}, "storage": {"zfs": zfs, "fstab": fstab,
    "disks": [{"name": "vtbd0", "size_bytes": 16 << 30, "partitions": [
        {"name": "vtbd0p%d" % n, "number": n, "type": t + "11e1-b4b3-e89a8f7fc3a7", "content": root if n == 3 else None}
        for n, t in enumerate(types, 1)]}],
    "swaps": [{"device": sw, "size_bytes": 2 << 30}]}}, open(out, "w"))
PY
}
mk_mnbsd "$T/mnu.json" ufs; mk_mnbsd "$T/mnz.json" zfs
# (The cases above left another system's.)
# shellcheck disable=SC2034
PLAT=freebsd RN=(vtbd0 vtbd1 vtbd2)
mount_script "$T/mnu.json" 1 /mnt/src > "$T/mount-mnu.sh" 2>&1
mount_script "$T/mnz.json" 1 /mnt/src > "$T/mount-mnz.sh" 2>&1
chk "mount_script: midnightbsd41's UFS root, read-only, and neither its swap nor its boot partition" \
    eval 'has "$T/mount-mnu.sh" "; mount -r -t ufs /dev/vtbd1p3 /mnt/src\$" && no "$T/mount-mnu.sh" "vtbd1p[12]|geli attach"'
chk "mount_script: midnightbsd41-zfs's zroot, read-only by its GUID" \
    eval 'hasx "$T/mount-mnz.sh" "zpool import -f -N -o readonly=on -R /mnt/src 4141" && no "$T/mount-mnz.sh" "vtbd1p[12]|geli attach"'
chk "mount_script: both parse" eval 'bash -n "$T/mount-mnu.sh" && bash -n "$T/mount-mnz.sh"'

# compare/freebsd/rescue.sh whole, by sh, its fixed paths moved under a directory of the run's
# own (RS) and every FreeBSD program a stub that logs its command line.  $RS/layout is what
# gpart shows, "TYPE-SHOWN RAW-GUID" for each partition (the shape as on the guests).
mkdir -p "$T/rsbin"
cat > "$T/rsbin/stub" <<'SH'
#!/bin/sh
p=${0##*/}; echo "$p $*" >> "$RS/log"
raw=; case " $* " in *" -rp "*) raw=1 ;; esac
case "$p $*" in
"gpart show vtbd2") exit 1 ;;
"gpart show"*) echo "=>  40  33554352  vtbd1  GPT  (16G)"; n=0
    while read -r shown guid; do n=$((n + 1)); [ -z "$raw" ] || shown=$guid
        echo "  $((n * 4096))  1024  vtbd1p$n  $shown  (512K)"; done < "$RS/layout" ;;
"gpart backup"*) echo "GPT 128"; n=0; while read -r shown guid; do n=$((n + 1)); echo "$n $shown $((n * 4096)) 1024"; done < "$RS/layout" ;;
"gpart restore"*) cat > "$RS/restored" ;;
"dumpfs -m"*) echo "newfs -O 2 -U -s 8192 $2 " ;;
"tunefs -p"*) echo "tunefs: POSIX.1e ACLs: (-a)  enabled" >&2 ;;
"zdb -l"*) printf "    name: 'zroot'\n        ashift: 12\n" ;;
"zpool get -H -o property,value all"*) [ -z "${NOFEAT:-}" ] || { printf 'size\t16G\n'; exit 0; }
    printf 'size\t16G\nfeature@async_destroy\tenabled\nfeature@lz4_compress\tactive\nfeature@zstd_compress\tenabled\nfeature@raidz_expansion\tdisabled\n' ;;
"zpool get -H -o value bootfs"*) echo zroot/ROOT/default ;;
"zpool get -H -o value guid"*) echo 777 ;;
"zfs list -H"*) printf 'zroot\nzroot/ROOT\n' ;;
"zfs get"*) printf 'zroot\tmountpoint\t%s/mnt/src/zroot\tlocal\n' "$RS" ;;
esac
SH
chmod +x "$T/rsbin/stub"
for f in gpart dumpfs tunefs newfs mount umount zdb zpool zfs mtree restic; do ln -s stub "$T/rsbin/$f"; done
rs_run() { # LAYOUT-LINE...: a new RS; its exit in $RS/rc, the commands in $RS/log
    RS=$(mktemp -d "$T/rs.XXXXXX") || exit 2
    mkdir -p "$RS/here" "$RS/mnt/src/boot" "$RS/root" "$RS/tmp"
    sed -e "s#/mnt/#$RS/mnt/#g" -e "s#/root/#$RS/root/#g" -e "s#=/tmp/#=$RS/tmp/#g" "$HERE/../compare/freebsd/rescue.sh" > "$RS/here/rescue.sh"
    echo : > "$RS/here/torture.sh"
    echo 'mkdir -p "$2"; for f in acls extattrs hardlinks births sparse; do : > "$2/$f.txt"; done' > "$RS/here/fsmeta.sh"
    for f in pmbr gptboot gptzfsboot; do echo "own $f" > "$RS/mnt/src/boot/$f"; done
    printf '%s\n' "$@" > "$RS/layout"
    RS=$RS PATH=$T/rsbin:$PATH sh "$RS/here/rescue.sh" "$T/rsbin/restic" > "$RS/out" 2>&1; echo $? > "$RS/rc"
}
rsok() { [[ $(cat "$RS/rc") == 0 ]] && grep -qx "== done" "$RS/out"; }
MB=85d5e45e-237c-11e1-b4b3-e89a8f7fc3a7 MS=85d5e45b-237c-11e1-b4b3-e89a8f7fc3a7
MZ=85d5e45d-237c-11e1-b4b3-e89a8f7fc3a7 MU=0394ef8b-237e-11e1-b4b3-e89a8f7fc3a7
FB=83bd6b9d-7f41-11dc-be0b-001560b84f0f FU=516e7cb6-6ecf-11d6-8ff8-00022d09712b FZ=516e7cba-6ecf-11d6-8ff8-00022d09712b
rs_run "!$MS $MS" "!$MB $MB" "!$MU $MU"
chk "rescue.sh: midnightbsd41, whose types gpart shows as raw GUIDs, goes through" rsok
chk "  the target gets those types as gpart backup gave them" eval 'grep -q "^2 !$MB " "$RS/restored" && grep -q "^3 !$MU " "$RS/restored"'
chk "  and pmbr and gptboot from the source's /boot, in its boot partition" \
    eval 'hasx "$RS/log" "gpart bootcode -b $RS/tmp/bko-rescue-boot/pmbr -p $RS/tmp/bko-rescue-boot/gptboot -i 2 vtbd2" && [[ $(cat "$RS/tmp/bko-rescue-boot/gptboot") == "own gptboot" ]]'
chk "  and a UFS with the source's settings" eval 'has "$RS/log" "^newfs -O 2 -U -s 8192 /dev/vtbd2p3" && hasx "$RS/log" "tunefs -a enable /dev/vtbd2p3"'
rs_run "mnbsd-boot $MB" "mnbsd-swap $MS" "mnbsd-zfs ${MZ^^}"
chk "rescue.sh: midnightbsd41-zfs, whose types gpart names, goes through (a GUID in either case)" rsok
chk "  gptzfsboot from the source's /boot, partition 1" \
    hasx "$RS/log" "gpart bootcode -b $RS/tmp/bko-rescue-boot/pmbr -p $RS/tmp/bko-rescue-boot/gptzfsboot -i 1 vtbd2"
chk "  and a pool with the source's features alone" \
    has "$RS/log" "^zpool create -f -d -o feature@async_destroy=enabled -o feature@lz4_compress=enabled -o feature@zstd_compress=enabled -o altroot=.* zroot /dev/vtbd2p3\$"
NOFEAT=1 rs_run "mnbsd-boot $MB" "mnbsd-swap $MS" "mnbsd-zfs $MZ"
chk "rescue.sh: a MidnightBSD pool whose features can't be read stops it before the target is touched" \
    eval '[[ $(cat "$RS/rc") == 1 ]] && has "$RS/out" "lists no feature of zroot in use" && no "$RS/log" "gpart restore|bootcode|zpool create"'
rs_run "freebsd-boot $FB" "freebsd-swap -" "freebsd-zfs $FZ"
chk "rescue.sh: a FreeBSD ZFS source as before: this system's boot code, and no feature options" \
    eval 'rsok && hasx "$RS/log" "gpart bootcode -b /boot/pmbr -p /boot/gptzfsboot -i 1 vtbd2" && has "$RS/log" "^zpool create -f -o altroot=" && no "$RS/log" "feature@|show -rp|property,value all" && [[ ! -e $RS/tmp/bko-rescue-boot ]]'
rs_run "freebsd-boot $FB" "freebsd-ufs $FU"
chk "rescue.sh: a FreeBSD UFS source as before" \
    eval 'rsok && hasx "$RS/log" "gpart bootcode -b /boot/pmbr -p /boot/gptboot -i 1 vtbd2" && no "$RS/log" "show -rp"'
rs_run "efi -" "freebsd-ufs $FU"
chk "rescue.sh: a source with neither boot partition is refused, nothing written" \
    eval '[[ $(cat "$RS/rc") == 1 ]] && has "$RS/out" "no freebsd-boot or mnbsd-boot partition" && no "$RS/log" "restore|newfs|bootcode"'

# ---- dragonfly6-uefi's ESP (the dfly-esp blocks) -------------------------
# A GPT as DragonFly numbers it, from 0: vbd0s0 the ESP, vbd0s1 the slice.  The
# rescuer's own disk is vbd0, the source's vbd1.  The rescuer is a sh here
# whose mount, umount, stat and sha256 are stubs, the ESP a folder and its
# mount a link to that.  A device that is mounted isn't mounted twice (EBUSY).
# $E/drop: how many times ssh drops right after the mount, the listing dead.
E=$T/esp; mkdir -p "$E/bin" "$E/dumps" "$E/logs" "$E/fs/efi/boot" "$E/m"
mk_esp() { # FILE [TYPE of vbd0s0]
    python3 - "$1" "${2:-c12a7328-f81f-11d2-ba4b-00a0c93ec93b}" <<'PY'
import json, sys
json.dump({"storage": {"disks": [{"name": "vbd0", "partitions": [
    {"name": "vbd0s0", "type": sys.argv[2]},
    {"name": "vbd0s1", "type": "3d48ce54-1d16-11dc-8696-01301bb8a9f5"}]}]}}, open(sys.argv[1], "w"))
PY
}
cat > "$E/bin/mount" <<'SH'
#!/bin/sh
echo "mount $*" >> "$ESP/log"; [ ! -e "$ESP/nomount" ] || { echo "mount_msdos: $4: Invalid argument" >&2; exit 1; }
for m; do :; done
if [ -L "$m" ] || [ -e "$ESP/elsewhere" ]; then echo "mount_msdos: $4: Device busy" >&2; exit 1; fi
rmdir "$m" && ln -s "$ESP/fs" "$m" || exit 1
[ ! -e "$ESP/drop" ] || kill -9 "$PPID"
SH
cat > "$E/bin/umount" <<'SH'
#!/bin/sh
echo "umount $*" >> "$ESP/log"
[ -L "$1" ] || { echo "umount: $1: not currently mounted" >&2; exit 1; }
rm "$1" && mkdir "$1"
SH
printf '#!/bin/sh\nwc -c < "$3" | tr -d " "\n' > "$E/bin/stat"
printf '#!/bin/sh\npython3 -c "import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],chr(114)+chr(98)).read()).hexdigest())" "$2"\n' > "$E/bin/sha256"
chmod +x "$E"/bin/*
echo loader > "$E/fs/efi/boot/bootx64.efi"
esp_run() ( # WHAT ARGS...: it, with a run's globals; what it said in $E/said
    # shellcheck disable=SC2034
    R=$E RN=(vbd0 vbd1 vbd2) rkey=key; : > "$E/said"; : > "$E/log"
    ok() { echo "PASS $*" >> "$E/said"; }
    bad() { echo "FAIL $*" >> "$E/said"; }
    harness() { echo "HARN $*" >> "$E/said"; }
    sleep() { :; }
    sshk() {
        local s=${2//\/tmp\/ht1-esp/$E/m} n
        [[ ! -e $E/gone ]] || return 255
        [[ -e $E/drop ]] || { ESP=$E PATH=$E/bin:$PATH sh -c "$s"; return; }
        ESP=$E PATH=$E/bin:$PATH sh -c "$s" > /dev/null 2>&1
        n=$(($(cat "$E/drop") - 1)); if ((n > 0)); then echo "$n" > "$E/drop"; else rm "$E/drop"; fi
        return 255
    }
    "$@"
)
mk_esp "$E/dumps/src.json"
chk "ESP: the source's is listed" esp_run esp_list "$E/logs/esp-src.txt"
chk "  from the second disk's s0, read-only, and unmounted again" \
    eval 'hasx "$E/log" "mount -r -t msdos /dev/vbd1s0 $E/m" && [[ $(tail -n 1 "$E/log") == "umount $E/m" && ! -L $E/m ]]'
chk "  its loader by name, size and SHA-256" has "$E/logs/esp-src.txt" '^\./efi/boot/bootx64\.efi 7 [0-9a-f]{64}$'
esp_run esp_compare
chk "ESP: the same files are a PASS that ht_always' line matches" has "$E/said" "^PASS the ESP's files: the source's 1 on the restored one"
echo loadeR > "$E/fs/efi/boot/bootx64.efi"; esp_run esp_compare
chk "ESP: a changed byte is a FAIL" eval 'has "$E/said" "^FAIL the ESP.s files differ" && no "$E/said" PASS'
echo loader > "$E/fs/efi/boot/bootx64.efi"; echo x > "$E/fs/more"; esp_run esp_compare
chk "  and so is a file more" eval 'has "$E/said" "^FAIL the ESP.s files differ: > ./more" && no "$E/said" PASS'
rm "$E/fs/more"; mv "$E/fs/efi/boot/bootx64.efi" "$E/away"; esp_run esp_compare
chk "  and an ESP with no loader" eval 'has "$E/said" "^FAIL the ESP.s files: exit 0, 0 files listed \(logs/" && no "$E/said" PASS'
mv "$E/away" "$E/fs/efi/boot/bootx64.efi"; touch "$E/nomount"; esp_run esp_compare; rm "$E/nomount"
chk "  and one that doesn't mount" eval 'has "$E/said" "^FAIL the ESP.s files: exit 1, 0 files listed: mount_msdos: .*Invalid argument" && no "$E/said" PASS'
echo 1 > "$E/drop"; esp_run esp_compare
chk "ESP: ssh drops after the mount: the next try unmounts what it left, and lists" \
    eval 'has "$E/said" "^PASS the ESP.s files" && no "$E/said" "FAIL|HARN" && [[ $(grep -c "^mount " "$E/log") == 2 && ! -L $E/m ]]'
echo 3 > "$E/drop"; esp_run esp_compare
chk "  and at each of the 3 tries: the harness's" eval 'has "$E/said" "^HARN the ESP.s files: no whole answer" && no "$E/said" "PASS|FAIL"'
[[ ! -L $E/m ]] || { rm "$E/m"; mkdir "$E/m"; }; rm -f "$E/drop"
touch "$E/elsewhere"; esp_run esp_compare; rm "$E/elsewhere"
chk "  one that the system mounted elsewhere is left so, a FAIL" \
    eval 'has "$E/said" "^FAIL the ESP.s files: exit 1, .*Device busy" && no "$E/said" PASS && ! grep "^umount" "$E/log" | grep -qvxF "umount $E/m"'
touch "$E/gone"; esp_run esp_compare; rm "$E/gone"
chk "ESP: a rescuer that doesn't answer is the harness's" eval 'has "$E/said" "^HARN the ESP.s files: no whole answer" && no "$E/said" "PASS|FAIL"'
rm "$E/logs/esp-src.txt"; esp_run esp_compare
chk "  and so is a source that was never listed" eval 'has "$E/said" "^HARN the ESP.s files: not compared" && no "$E/said" "PASS|FAIL"'
mk_esp "$E/dumps/src.json" 3d48ce54-1d16-11dc-8696-01301bb8a9f5; esp_run esp_list "$E/logs/esp-src.txt"
chk "ESP: a layout with none is a FAIL" hasx "$E/said" "FAIL the ESP's files: the layout has no EFI system partition"

if ((nfail == 0)); then echo "ht1-bsd-test: all $ncase cases ok"; exit 0; fi
echo "ht1-bsd-test: $nfail of $ncase cases FAIL"
exit 1
