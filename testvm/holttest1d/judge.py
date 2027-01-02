#!/usr/bin/env python3
"""Compare two bko-holt dumps of one machine: the source's, and the restored
copy's after it booted.  Prints one DIFF line per field that differs, and
exits 1 if any field outside IGNORED differs.

Usage: judge.py [--expect] [--new-uuids] [--removable] [--nvram-kept] [--disk-ports] [--reformat MOUNT=TYPE]...
                [--steamos-preboot DST-ORIGINS.json] [--steamos-source SRC-ORIGINS.json]
                [--plan LOAD-PLAN.txt]
                [--grow BYTES | --fit BYTES [--fit-pct PCT | --fit-lv] | --degraded] SRC.json DST.json
       judge.py fs FSMETA.py SRC-META.json DST-META.json [--no-atime] [--new-uuids] [--drifted] [--reformat MOUNT=TYPE]...
               [--swap-files-of SRC.json] [--tinyhat-booted [--tinyhat-grow]] [--tinyhat-dump SRC.json]
               [--kdelinux VERSION|newest] [--gnomeos] [--easyos-dump SRC.json]
               [--steamos-origins SRC-ORIGINS.json DST-ORIGINS.json] [--plan LOAD-PLAN.txt]
       judge.py esp DIR
       judge.py bes SRC.json DST.json
       judge.py zbm SRC.json DST.json SRC-META.json DST-META.json
       judge.py zbm-boot STATE.txt SERIAL.log DATASET KVER PROMPTS
       judge.py qubes SRC.json DST.json SRC-RAW.txt DST-RAW.txt
       judge.py qubes-check SRC-CHECK.log DST-CHECK.log
       judge.py kdelinux-others STATE.txt | kdelinux-oneshot VERSION
       judge.py kdelinux-baseline VERSION=STATE.txt...
       judge.py kdelinux-boot SRC-STATE.txt DST-STATE.txt VERSION
       judge.py gnomeos-others STATE.txt | gnomeos-oneshot VERSION [BOOTCTL-LIST.json]
       judge.py gnomeos-tpm RAW.txt | gnomeos-policy TPM-POLICY.txt
       judge.py gnomeos-baseline VERSION=STATE.txt...
       judge.py gnomeos-boot SRC-STATE.txt DST-STATE.txt VERSION
       judge.py steamos-slots STATE.txt | steamos-origins TREE [SRC.json]
       judge.py steamos-baseline SLOT=STATE.txt...
       judge.py steamos-boot SRC-STATE.txt DST-STATE.txt SLOT
       judge.py rawparts SRC.json DST.json
       judge.py snaps LAYOUT.json SRC-SNAPS.txt DST-SNAPS.txt
       judge.py parrot SRC.txt DST.txt
       judge.py --fit-plan BYTES [--fit-pct PCT | --fit-lv] LAYOUT.json

The fs form judges fsmeta.py's records of the source and the restored disk:
every path must match but what load's boot stage writes by design (BOOT_STAGE).
The esp form judges a Proxmox source's ESPs, which proxmox-boot-tool rebuilds
(judge_esp).  The bes form judges a TrueNAS source's boot-pool or an illumos
source's root pool (judge_bes), the zbm form a ZFSBootMenu source's boot environments, images and pool
properties, from both dumps and both fsmeta records (judge_zbm), the zbm-boot form
the passphrase prompts of one boot of a BE (judge_zbm_boot).  The qubes
form judges a Qubes OS source's thin snapshots, pools and raw volumes
(judge_qubes), the qubes-check form the restored disk's bko-qubes-check.service
lines against the source's (judge_qubes_check): ht1-offline.sh's, Q7 of
docs/design/qubes.md.  The kdelinux-* forms are ht1.sh's for a KDE Linux
source's two-version boot (judge_kdelinux, KDELINUX_BOOT_KEYS): the versions to
boot by set-oneshot after the default (others, newest first), the command
(oneshot), the source's boots of each (baseline), and a restored boot held to
the source's boot of that version (boot).  The gnomeos-* forms are the same
for a GNOME OS source (judge_gnomeos, GNOMEOS_BOOT_KEYS: cells a and b of
docs/design/gnome-os.md's HoltTest1), and gnomeos-policy sums up a TPM
policy record (cells c and d).  The steamos-* forms are ht1.sh's for a
SteamOS source (judge_steamos, STEAMOS_BOOT_KEYS; S7 of docs/design/steamos.md):
the booted slot and the other (slots), the source's boots of both (baseline), a
restored boot held to the source's of that slot (boot), and what each /etc
overlay origin names in a mounted tree (origins), for the fs form.  The rawparts form holds the restored dump's
raw GPT partitions (GN3) to the source's: each one's SHA-256 and size, an
empty slot's GPT entry only (rawpart_diffs).  The parrot form holds a
Parrot OS 7 restore's boot chain record (ht1.sh's PARROT_BOOT, parrot-boot.sh)
to the source's: the LUKS1 key slots, the initrds, /boot's flags and
compression property, GRUB's cryptomount, the ESP, the console's prompts
(judge_parrot); the key slots' known difference is a KNOWN line, not a DIFF.

--plan FILE is the plan that load printed for the restore (`load --only plan`).
Its notes say which btrfs snapshots get another ID here, and which; each must
have that one, and every other subvolume its own (shared_snapshot_ids;
snapper_ids for snapper's snapshots, whose IDs aren't compared with no plan).  In the
fs form it says whether load makes snapshots after boot (boot_stage_holds).

--row LAYOUT.json is the dump that load was given, where that isn't SRC.json:
ht1.sh's HT_TOP_ROW adds the row that says the backup has a btrfs's top level
(docs/design/unreached-subvolumes.md).  What a row covers must come back: none
of Timeshift's snapshots is left out (timeshift_left_out), and no subvolume
that had files is empty (emptied_subvolumes).  Whether it comes back as a
snapshot follows the plan's rule R2 (row_kin, row_parents).  With `fs ... --top
LAYOUT.json SRC-META DST-META`, the records compared are the top level's,
without what the row leaves out, and those two are the systems' own: no rule of
the boot stage or of a distribution holds there, a snapshot's file may have its
live copy's holes (snapshot_holes_why), and an empty folder that stands for a
nested subvolume any time (stub_why).  The snaps form holds what ht1.sh's SNAPS
said on the two systems to that row: the snapshots share their extents, with the
live system too (judge_snaps).

--grow BYTES is for a restore onto disks BYTES bigger than the source's: a
disk's size, GPT's last usable LBA and backup header, and the protective MBR's
partition may then differ by exactly that much, and nothing else may.

--fit BYTES is for a restore onto disks BYTES bigger, or smaller when BYTES is
negative, with `load --fit-largest PCT`, which fits the layout by contracting
or expanding the largest partition of each disk.  Besides --grow's fields, that
partition's size, the start of the partitions after it, and the numbers that
follow from the new size (block counts, a filesystem's geometry, LUKS's and
LVM's sizes) may differ, each by the amount judge.py works out for itself the
way load does; nothing else may.  A disk that was resized and whose partitions
were not is a DIFF too, so the mode can't pass a run that fitted nothing.
--fit-pct PCT is load's own PCT, which caps how far a partition may expand.
--fit-lv is load's `--fit SRC=fill-lv` (holt-json.md's open question 37):
with a bigger target, where the largest partition holds LVM (or LVM inside
LUKS), the PV's new extents all go to one linear LV, the one of / (else the
largest), whose dm device, LUKS and filesystem grow with it.

--degraded is for a source dumped with a RAID member's disk detached, and
restored onto one disk fewer: each dump must show an md array with an empty
slot, and the same arrays with the same slots empty.

--expect is BackShot2's (docs/design/backshot2.md, "Oracles"): SRC.json is
then the drifted layout the case asked load to build (its edits applied to
the source's dump), not a dump of a running machine, and the restored dump
must match it.  The few fields a drifted layout can't predict are EXPECT_IGNORED
(the topology's words, a partition's kernel device number).

BackShot2's option sweep (B9) adds what each of load's flags changes on purpose:
--new-uuids    every identifier is new: each source identifier must map to one
               new value, the same wherever it appears, and differ from the old
               one; the fs form allows fstab, crypttab and the boot settings
               that name them
--removable    load also installed the ESP's removable-media loader: EFI/BOOT/
               files on the ESP may be new or rewritten
--reformat MOUNT=TYPE
               load's --reformat (docs/design/reformat.md): the filesystem at
               MOUNT is TYPE now, with its UUID and label; its geometry, its
               btrfs record and the subvolume mounts folded into MOUNT are
               the change's, and fstab, the mounts and the root's kernel
               command lines must be as load rewrites them (reformat_expect).
               The fs form allows the files the rewrite edits, mke2fs's
               lost+found, btrfs's inode flags gone, the snapshots left out,
               and XFS's copies of the ACLs (reformat_why); onto btrfs, with
               --swap-files-of the source's dump, its swap files' no-copy-on-
               write flag, which load's rewrite sets as it makes them again
--tinyhat-dump SRC.json
               (fs form) a Tiny Hat source's dump: its arch.cfg
               (boot.tinyhat.boot.arch_cfg.arch) says which GRUB loader the
               ESP must have in the source's record (TINYHAT_LOADER: the
               32-bit image's EFI/BOOT/BOOTIA32.EFI for i686); without it, or
               with no arch there, x86_64's BOOTX64.EFI
--kdelinux VERSION|newest
               (fs form) the records are of a KDE Linux btrfs top level (kdelinux_path): the
               booted VERSION's etc_VERSION.mstack/rw/data is judged as etc/, @system/boot as
               boot/, other @system/X as X, a UKI without its counter; KDELINUX_KEPT's files
               must be the source's bytes
--gnomeos      (fs form) the source is GNOME OS (GNOMEOS_SOURCE's comment; its rules
               apply to any record that has GNOMEOS_SOURCE's files, and with the flag
               a record without them is refused): the whole ESP at boot/ must be the
               source's bytes, a UKI's counter rename aside, and the staged raw
               images at .bko-holt/rawpart may be missing from the restored record
--steamos-origins SRC-ORIGINS.json DST-ORIGINS.json
               (fs form) steamos-origins' records of the source's and the restored
               tree, which a SteamOS source's record (STEAMOS_SOURCE's comment; its
               rules apply to any record that has that file) can't be judged without:
               every trusted.overlay.origin in both /etc uppers must name in the
               restored tree what it named in the source's (steamos_origins_judge)
--steamos-preboot DST-ORIGINS.json
               (dump form) steamos-origins' record of the restored tree, made
               before its first boot: an /etc entry of the booted slot that
               the source's dump paired and the restored one's doesn't, or
               pairs with another lower file, is the restored system's own
               doing (cupsd rotating a file) when that record has it, naming
               its own lower file, and a replaced file can look so (at most
               STEAMOS_CHANGED_MAX of them, never all: steamos_dump_judge)
--steamos-source SRC-ORIGINS.json
               (dump form, with --steamos-preboot) steamos-origins' record of
               the source's disk, made after its shutdown: such an entry that
               the source itself changed after its dump (this record has no
               origin there, or another than the dump's) is excused when the
               restored tree's record is the same there.  A record of either
               option that is missing or can't be read excuses nothing
--nvram-kept   tier 2's boots shared one NVRAM with the rescuer: the firmware's
               own boot entries (no HD() path: its disks, network, shell), the
               entries on a disk the machine doesn't have (the rescuer's own:
               its shim's fallback adds one), and the boot order and current
               entry (and the loader's evidence, which follows from it; its
               name, shim and packages still count) are the rescue session's; the entries on the machine's
               disks (HD(), a partition the dump found) are compared, as a set
--disk-ports   tier 2's restored boot put each disk behind a PCIe root port of
               its own (vm-run --disk-ports), where the source's boot had it on
               pcie.0: a /dev/disk/by-path/ link may name another PCI address
               (pci-DDDD:BB:SS.F, virtio-pci-...), one new address for each old
               one, if all after the address is the source's (-partN,
               -part/by-partuuid/UUID ...); the same links, as many, else a DIFF

IGNORED lists what may differ between two boots of the same machine, or can't
be kept by a restore, each with why.  judge.py prints which of them did differ,
so the list can't grow without anyone seeing it.
"""

import base64
import copy
import functools
import hashlib
import json
import re
import sys


def load_json(path):
    """A record, plain JSON or zstd- or gzip-compressed, by its magic whatever
    its name: fsmeta.py writes its records .zst (load_record, which this
    mirrors), a pass keeps them so, and an older run's are plain."""
    with open(path, "rb") as f:
        magic = f.read(4)
        f.seek(0)
        if magic[:2] == b"\x1f\x8b":
            import gzip
            with gzip.open(f) as g:
                return json.load(g)
        if magic != b"\x28\xb5\x2f\xfd":
            return json.load(f)
    try:
        from compression import zstd  # Python 3.14
    except ImportError:  # the hosts' 3.13: the zstd command, streamed
        import subprocess
        p = subprocess.Popen(["zstd", "-dcq", "--", str(path)], stdout=subprocess.PIPE)
        try:
            data = json.load(p.stdout)
        finally:
            p.stdout.close()
            rc = p.wait()
        if rc != 0:
            raise OSError(f"zstd -d {path}: exit {rc}")
        return data
    with zstd.open(path) as f:
        return json.load(f)


# Field-path patterns (dot-separated, list indexes as numbers) and why
# they may differ.
IGNORED = [
    (r"^generated$", "when the dump was made"),
    (r"^tool\.(version$|features\.)", "the bko-holt build"),
    (r"(^|\.)(used_bytes|available_bytes|free_blocks|free_inodes|bytes_used)$", "usage changes as the machine runs"),
    (r"(^|\.)(mkfs_time|creation_time|update_time|generation|events)$", "when a filesystem or array was made or last written"),
    (r"^storage\.btrfs\.\d+\.(subvolumes\.\d+|default_subvolume)\.gen$", "a btrfs subvolume's last-written generation"),
    (r"^storage\.btrfs\.\d+\.(subvolumes\.\d+\.)?space($|\.)", "how much the subvolumes hold: usage changes as the machine runs, and a restored file shares less"),
    (r"^storage\.zfs\.tools\.(datasets\.\d+\.space|space_why)($|\.)", "how much the datasets hold: usage changes as the machine runs"),
    (r"^storage\.btrfs\.\d+\.qgroups\.\d+\.(referenced|exclusive)$", "usage changes as the machine runs (and a restored snapshot shares nothing with its origin)"),
    (r"^storage\.disks\.\d+\.boot_code\.post_mbr_gap\.nonzero_sectors_in_first_mib$", "core.img's size: the modules grub-install embeds depend on the GRUB build and the devices it finds"),
    (r"^storage\.btrfs\.\d+\.subvolumes\.\d+\.uuid$", "btrfs subvolume UUIDs can't be set: `btrfs subvolume create` makes new ones"),
    (r"^storage\.btrfs\.\d+\.subvolumes\.\d+\.parent_uuid:set$", "a snapshot's origin's UUID is new too (whether it is a snapshot is compared)"),
    (r"^storage\.(disks\.\d+\.partitions\.\d+\.content|zfs\.pools_from_labels\.\d+)\.hostname$", "a ZFS label names the host that last wrote it (in an initramfs that hasn't set the hostname yet, localhost)"),
    (r"^boot\.esps\.\d+\.contents\.files\.\d+\.size$", "the boot stage rebuilds the initramfs images, and Pop!_OS's kernelstub copies them and the kernels to the ESP"),
    (r"^boot\.proxmox_boot\.esps\.\d+\.contents\.files\.\d+\.size$", "the boot stage rebuilds the initramfs images, and proxmox-boot-tool refresh copies them to each ESP (judge.py esp holds every file's bytes to the source's)"),
    (r"^storage\.disks\.\d+\.boot_code\.first_bytes$", "grub-install keeps the MBR's BPB area (bytes 3-89) from whatever was there before; the kind and core.img fields are compared"),
    (r"(^|\.)state$", "a mounted filesystem's clean flag"),
    (r"(^|\.)(last_mounted_on)$", "ext4 records where it was last mounted; the restore mounted it under /mnt/bko-target"),
    (r"^warnings$", "compared separately"),
    (r"^restore_refused(\.|$)", "the warnings that say load refuses the dump, again"),
    (r"(^|\.)(sync_action|degraded)$", "md's background state"),
    (r"^storage\.loop_devices\.", "loop devices are attached at run time (snaps), in no fixed order"),
    (r"^storage\.mounts\.\d+\.(devno|size_bytes)$", "a mount's device number and size are the running system's (ZFS's change at each boot)"),
    (r"^time\.(measured_at|utc_offset_seconds|abbreviation)$", "when the dump was made, and the zone's offset and name then (summer or winter time); the zone and its rule are compared (RT10l)"),
    (r"^storage\.disks\.\d+\.partitions\.\d+\.content\.device_uuid$", "an md member's own Device UUID: mdadm --create can't set it"),
    (r"\.content\.internal_uuid$", "bcachefs's internal UUID: bcachefs format sets only the user-visible one"),
    (r"\.content\.u64s$", "the bcachefs superblock's size, which grows with what the kernel records in it"),
    (r"\.esp_image(_format)?\.", "an ESP nothing mounts, kept byte for byte for load to write back, and its image's format (checksum, bytes stored, clusters in use: of the same bytes): its loader rewrites it as the system runs (AlpineBSD's)"),
    (r"\.(local_)?properties\.bootsize$", "illumos' zpool create -B property: load writes the ESP as the source's instead"),
    (r"^_illumos\.", "illumos: a pool's GUID can't be set (zpool reguid takes no -g there), and a clone (a boot environment) comes back as a plain dataset with files of its own, its origin snapshot not being backed up (judge.py bes holds the rest)"),
    (r"\.uuid:ufs$", "UFS's UUID (fs_id), HAMMER2's and RedoxFS's: their newfs makes a new one and takes none"),
    (r"\.links\.\d+:member$", "a by-uuid link of a filesystem's member UUID (bcachefs's), which can't be set"),
    (r"^storage\.lvm\.volume_groups\.\d+\.creation_host$", "LVM records the last host to write the VG's metadata (its seqno is compared: lvm_seqno_why)"),
    (r"^storage\.lvm\.volume_groups\.\d+\.physical_volumes\.\d+\.device_hint$", "LVM's hint is the PV's path when the metadata was last written"),
    (r"(^|[.:])(top_guid|vdev_guid|metaslab_array|txg|alloc_space|vdev_zap_leaf|vdev_zap_top|vdev_zap_root)$", "ZFS vdev GUIDs and pool history can't be kept (the design's Identity section)"),
    (r"^storage\.zfs\.(pools_from_labels|tools\.imported_pools)\.\d+\.(top_level_vdevs|vdevs)\..*\.guid$", "ZFS vdev GUIDs can't be kept"),
    (r"^storage\.zfs\.tools\.datasets\.\d+\.(used|available|referenced|usedbysnapshots)$", "usage changes as the machine runs, and snapshots aren't restored"),
    (r"^storage\.zfs\.tools\.imported_pools\.\d+\.(allocated|free)$", "a pool's space in use changes as the machine runs (its size is compared; RT10m)"),
    (r"^storage\.zfs\.pools_from_labels\.\d+\.top_level_vdevs\..*\.(DTL|whole_disk)$", "a vdev label's DTL object number, and whole_disk=0, which newer OpenZFS leaves out"),
    (r"^storage\.zfs\.zpool_cache\.[^.]+\.vdev_tree\.", "the boot stage writes zpool.cache for the new pool (the source's may be stale); the pool's vdev tree is compared from zpool status"),
    (r"^storage\.zfs\.zpool_cache\.[^.]+\.(hostid|hostname|txg|vdev_tree\..*\.(guid|path|metaslab_array))$", "the rescue system wrote zpool.cache: its host, its names for the vdevs, and their new GUIDs (ZFS finds vdevs by GUID)"),
    (r"^boot\.kernels\.installed\.\d+\.initrd_bytes$", "load's boot stage rebuilds every initramfs (update-initramfs -k all)"),
    (r"^boot\.truenas\.bes\.\d+\.(origin|clones)(\.|$)", "TrueNAS: a boot environment's clones come back as plain datasets, their origin snapshots not being backed up (the spec's Decision 4; judge.py bes holds the rest)"),
    (r"^boot\.zfsbootmenu\.bes\.\d+\.origin$", "ZFSBootMenu: a clone boot environment comes back as a plain dataset, its origin snapshot not being backed up (docs/design/zfsbootmenu.md, Decision 3a; judge.py zbm holds the rest)"),
    (r"^storage\.luks_headers(\.|$)", "the LUKS2 headers the source's dump was asked to keep (--keep-luks-header: aeon's and deepin's, for load to restore); the restored system's dump isn't asked (deepin's is, so its note in the warnings compares), and the header files are the run's: the containers themselves (UUID, keyslots, tokens) are compared"),
    (r"^boot\.easyos\.session\.(upper_entries|whiteouts|other_devices|tempwork_entries(\.\d+)?)$", "EasyOS: the session's counts are the running system's overlay upper and work directory, which change as it runs (judge.py fs holds the restored session's files to the source's)"),
]

# With --expect (BackShot2): what a drifted layout can't predict.
EXPECT_IGNORED = [
    (r"^storage\.topology\.", "the topology's words: the dump writes them from fields compared on their own"),
    (r"^storage\.disks\.\d+\.partitions\.\d+\.devno$", "a partition's device number is the kernel's (past 15 partitions, an extended number)"),
]

# What --new-uuids rewrites on the restored system, for the fs form.
NEW_UUIDS_FILES = (r"^etc/(fstab|crypttab|mdadm\.conf|mdadm/mdadm\.conf|default/grub|kernel/cmdline|initramfs-tools/conf\.d/resume)$",
                   r"^boot/(grub2?/grubenv|efi/EFI/[^/]+/grub\.cfg)$")

# Identifier fields: what --new-uuids changes.
ID_FIELD = re.compile(r"(^|\.)(uuid|disk_guid|disk_signature|hash_seed|luks_uuid|vg_uuid|lv_uuid|id|dm_uuid)$")


# t2-only: luksunread
# (No Test2 cell passes --luks-defaults, so none keys these blocks, and
# without the flag they do nothing.)
# --luks-defaults DEV: DEV's LUKS2 container was made with cryptsetup's
# defaults (load --accept-luks-defaults: the dump it was made from couldn't
# read the header's metadata).  What may differ in its content, by name; its
# UUID, label, data offset, sector size, header and keyslot area sizes, flags,
# requirements and its number of keyslots are compared as ever.
LUKS_DEFAULTS = [
    (r"^(segments\.\d+\.encryption|keyslots\.\d+\.(cipher|key_bits))$", "the cipher and key size"),
    (r"^keyslots\.\d+\.kdf(_(hash|time|memory|cpus|iterations))?$", "the keyslots' KDF and its cost"),
    (r"^tokens\.\d+(\.|$)", "the tokens"),
]


def luks_contents(d, dev, path=""):
    """The flattened paths of the LUKS2 contents of the devices named DEV in D."""
    out = []
    if isinstance(d, dict):
        c = d.get("content")
        if d.get("name") == dev and isinstance(c, dict) and c.get("type") == "crypto_LUKS" and str(c.get("version")) == "2":
            out.append(f"{path}.content." if path else "content.")
        for k, x in d.items():
            out += luks_contents(x, dev, f"{path}.{k}" if path else k)
    elif isinstance(d, list):
        for i, x in enumerate(d):
            out += luks_contents(x, dev, f"{path}.{i}" if path else str(i))
    return out


def luks_defaults_why(k, made):
    """Why field K may differ in a container of MADE ({content path: DEV})."""
    for at, dev in made.items():
        if k.startswith(at):
            for p, what in LUKS_DEFAULTS:
                if re.search(p, k[len(at):]):
                    return f"--luks-defaults {dev}: {what}, cryptsetup's defaults as load --accept-luks-defaults said"
    return None


# t2-only-end
def id_map(a, b):
    """{old: new} from the flattened source A and restored B, for --new-uuids:
    each identifier field's value at the same place.  Problems: an old value
    mapped two ways, or kept."""
    m, bad = {}, []
    for k, va in a.items():
        if not k.startswith("storage.") or not ID_FIELD.search(k) or not isinstance(va, str) or not va:
            continue
        vb = b.get(k)
        if not isinstance(vb, str):
            continue
        if va == vb:
            bad.append(f"{k}: kept {va} under --new-uuids")
        elif m.setdefault(va, vb) != vb:
            bad.append(f"{k}: {va} became both {m[va]} and {vb}")
    return m, bad


def remap(a, m):
    """A's string values with every old identifier replaced by its new one."""
    if not m:
        return a
    pat = re.compile("|".join(re.escape(k) for k in sorted(m, key=len, reverse=True)))
    return {k: (pat.sub(lambda x: m[x.group(0)], v) if isinstance(v, str) else v) for k, v in a.items()}


def drop_removable(d):
    """--removable: the ESPs' EFI/BOOT/ files left out of the comparison."""
    for e in (d.get("boot") or {}).get("esps") or []:
        fs = (e.get("contents") or {}).get("files")
        if isinstance(fs, list):
            e["contents"]["files"] = [f for f in fs if not str(f.get("path", "")).upper().startswith("EFI/BOOT/")]
            for f in e["contents"]["files"]:
                if str(f.get("same_as", "")).upper().startswith("EFI/BOOT/"):
                    f.pop("same_as")


def floppy_one_side(src, dst):
    """An empty floppy drive (fdN: QEMU's i440fx floppy controller) in one
    dump's storage.other_devices and not the other's, left out of that dump,
    with a note; None when there is none. Whether the guest's floppy module
    gets the controller is a race at boot: udev loads parport_pc at the same
    time, and its Super-I/O probe holds 0x3f0-0x3f2 for a moment, so floppy's
    request_region(0x3f2) can fail ("floppy0: Floppy io-port 0x03f2 in use")
    and no fd0 appears (t2h-20261214T1638-d6b1 pclinuxos-bios+reformat-ext4's
    source boot; 2 of the guest's 5 logged boots). Nothing a restore writes
    makes a floppy drive. A floppy in both dumps is compared; one that holds
    anything (content, partitions, a mount, a holder) is never left out."""
    def floppies(d):
        devs = (d.get("storage") or {}).get("other_devices")
        return devs if isinstance(devs, list) else []

    def empty_floppy(e):
        return (isinstance(e, dict) and e.get("kind") == "floppy" and re.fullmatch(r"fd\d+", str(e.get("name")))
                and e.get("content") is None and not e.get("partitions") and not e.get("mounted_at") and not e.get("holders"))

    notes = []
    for d, o, side in ((src, dst, "the source"), (dst, src, "the restored system")):
        others = {e.get("name") for e in floppies(o) if isinstance(e, dict)}
        gone = [e for e in floppies(d) if empty_floppy(e) and e.get("name") not in others]
        if gone:
            d["storage"]["other_devices"] = [e for e in floppies(d) if not any(e is g for g in gone)]
            notes.append(f"{', '.join(e['name'] for e in gone)} on {side} only")
    if not notes:
        return None
    return ("an empty floppy drive one boot's floppy module didn't get (its request for the controller's ports races "
            "parport_pc's Super-I/O probe), left out: " + "; ".join(notes))


# --disk-ports: a by-path link's leading PCI address, and what follows it.
BY_PATH_PCI = re.compile(r"^/dev/disk/by-path/((?:virtio-)?pci-)([0-9a-f]{4}:[0-9a-f]{2}:[0-9a-f]{2}\.[0-7])((?:-.*)?)$")


def disk_port_move(k, va, vb):
    """--disk-ports: (old, new) PCI address when field K is a links entry under
    /dev/disk/by-path/ whose values VA and VB differ in that address alone
    (the same pci- or virtio-pci- form, the same rest); None otherwise."""
    if not re.search(r"(^|\.)links\.\d+$", k) or not (isinstance(va, str) and isinstance(vb, str)):
        return None
    ma, mb = BY_PATH_PCI.match(va), BY_PATH_PCI.match(vb)
    if not (ma and mb) or ma.group(1) != mb.group(1) or ma.group(3) != mb.group(3) or ma.group(2) == mb.group(2):
        return None
    return ma.group(2), mb.group(2)


def disk_port_problems(moves):
    """--disk-ports: the moves {(old, new)} that aren't one new address for each old one."""
    out = []
    for i, what in ((0, "moved to"), (1, "moved from")):
        seen = {}
        for m in moves:
            seen.setdefault(m[i], set()).add(m[1 - i])
        out += [f"by-path address {x} {what} {', '.join(sorted(ys))}" for x, ys in sorted(seen.items()) if len(ys) > 1]
    return out


def nvram_kept(d):
    """--nvram-kept: only the boot entries on the machine's disks, as a set; the rest is the rescue session's."""
    efi = (d.get("boot") or {}).get("efi")
    if not isinstance(efi, dict):
        return
    ents = [e for e in efi.get("entries") or [] if any("HD(" in str(p) for p in e.get("device_path") or [])
            and ((e.get("partition") or {}).get("device") or not isinstance(e.get("partition"), dict))]
    efi["entries"] = sorted(({k: v for k, v in e.items() if k not in ("number", "in_boot_order")} for e in ents),
                            key=lambda e: json.dumps(e, sort_keys=True))
    for k in ("boot_order", "boot_current", "boot_next"):
        efi.pop(k, None)
    # The loader's evidence is the rescue session's too: its "firmware booted
    # FILE" is BootCurrent's file, and the lines after it follow from that
    # (with no LoaderInfo, "an ESP holds grubx64.efi" only when the booted file
    # named no loader).  Tier 2's source boots a blank NVRAM by the fallback
    # path (shim's fallback then adds the machine's entry), the restored machine
    # by the entry load made (--removable without --no-nvram: bs2a-20261130-1342
    # elementary8, bs2all-20261128-101037 ubuntu26-uefi).  What it decides
    # (name, via_shim, the packages) is still compared.
    ld = d["boot"].get("loader")
    if isinstance(ld, dict):
        ld.pop("evidence", None)


def fallback_boot(src, dst):
    """A restored disk's first boot on a blank NVRAM, by the removable path:
    shim's fallback (fallback.efi, fbBOOT.efi) adds the machine's entry, puts
    it first in the boot order and, with no TPM, starts it without a reset,
    so BootCurrent stays the firmware's own entry for the disk.  A source
    rebooted since its own first boot (MicroOS's prep) booted through that
    entry.  Only when the restored boot order's first entry is byte for byte
    the one the source booted, the restored BootCurrent is no file on a disk
    and a restored ESP holds shim's fallback: BootCurrent and the loader's
    evidence, which follows from it, are dropped from both, and the note
    saying so is returned (else None).  The entries and the order are
    compared as ever."""
    def current(efi, n):
        return next((e for e in efi.get("entries") or [] if e.get("number") == n), None)
    es, ed = ((d.get("boot") or {}).get("efi") for d in (src, dst))
    if not isinstance(es, dict) or not isinstance(ed, dict) or es.get("boot_current") == ed.get("boot_current"):
        return None
    s, d = current(es, es.get("boot_current")), current(ed, ed.get("boot_current"))
    first = current(ed, (ed.get("boot_order") or [None])[0])
    if not (s and d and first and s.get("file") and s.get("load_option_hex")):
        return None
    if first.get("load_option_hex") != s["load_option_hex"] or d.get("file") or any("HD(" in str(p) for p in d.get("device_path") or []):
        return None
    files = (str(f.get("path")) for e in dst["boot"].get("esps") or [] for f in (e.get("contents") or {}).get("files") or [])
    if not any(re.fullmatch(r"(?i)efi/boot/(fallback|fb[a-z0-9]+)\.efi", f) for f in files):
        return None
    for x in (src, dst):
        x["boot"]["efi"].pop("boot_current", None)
        if isinstance(x["boot"].get("loader"), dict):
            x["boot"]["loader"].pop("evidence", None)
    return (f"the restored disk's first boot went by the removable path ({d.get('description')}): shim's fallback added "
            f"\"{s.get('description')}\", the entry the source booted, first in the boot order, and started it without a reset "
            "(BootCurrent and the loader's evidence not compared)")

# t2-only: bs2


# (BackShot2's only: no Test2 cell passes --no-nvram, so no cell keys this
# block, and without the flag it does nothing.)
FALLBACK_EFI = re.compile(r"(?i)efi/boot/(fallback|fb[a-z0-9]+)\.efi")


def blank_nvram(src, dst):
    """--no-nvram (BackShot2's, bs2-host apply): the restored boot's NVRAM held no
    entry of the machine's (tier 1: each boot a fresh store; a tier 2 case's
    --no-nvram: load wrote none), so the source's entries on its disks come back
    only by shim's fallback on the removable path (fallback_boot()).  With no
    such fallback at EFI/BOOT on a restored ESP (deepin25: fbx64.efi is in
    EFI/deepin alone, so EFI/BOOT's shim starts GRUB and adds nothing; its source
    boots the install's store, --guest-vars, through "deepin": bs2a-20261216-0758,
    46 DIFFs), the source's entries on its disks that the restored NVRAM lacks
    (by description and file) are left out of the source's dump, and their
    numbers with them: each dump's entries are compared without number and
    in_boot_order, its boot order, BootNext and BootCurrent as the entries'
    descriptions; when the source booted through an entry left out, BootCurrent
    and the loader evidence's "firmware booted" line (which follows from it) are
    left out of both.  The other entries, their order, what the evidence
    decides (name, shim, packages) and the ESPs' files still count.  Returns the
    note saying so, or None (a fallback there, or nothing missing: as ever)."""
    es, ed = ((d.get("boot") or {}).get("efi") for d in (src, dst))
    if not isinstance(es, dict) or not isinstance(ed, dict):
        return None

    def on_disk(e):   # (nvram_kept()'s: an HD() path, on a partition the dump found)
        return (any("HD(" in str(p) for p in e.get("device_path") or [])
                and ((e.get("partition") or {}).get("device") or not isinstance(e.get("partition"), dict)))
    have = {(e.get("description"), e.get("file")) for e in ed.get("entries") or []}
    gone = [e for e in es.get("entries") or [] if on_disk(e) and (e.get("description"), e.get("file")) not in have]
    if not gone:
        return None
    files = [str(f.get("path")) for e in dst["boot"].get("esps") or [] for f in (e.get("contents") or {}).get("files") or []]
    if not files or any(FALLBACK_EFI.fullmatch(f) for f in files):
        return None
    nums = {e.get("number") for e in gone}
    booted = es.get("boot_current") in nums
    for d, efi, drop in ((src, es, nums), (dst, ed, set())):
        name = {e.get("number"): e.get("description") for e in efi.get("entries") or []}
        if isinstance(efi.get("boot_order"), list):
            efi["boot_order"] = [name.get(n, n) for n in efi["boot_order"] if n not in drop]
        for k in ("boot_next", "boot_current"):
            if k not in efi:
                continue
            if efi[k] in drop or (k == "boot_current" and booted):
                efi.pop(k)
            else:
                efi[k] = name.get(efi[k], efi[k])
        efi["entries"] = [{k: v for k, v in e.items() if k not in ("number", "in_boot_order")}
                          for e in efi.get("entries") or [] if not any(e is g for g in gone)]
        ld = d["boot"].get("loader")
        if booted and isinstance(ld, dict) and isinstance(ld.get("evidence"), list):
            ld["evidence"] = [x for x in ld["evidence"] if not str(x).startswith("firmware booted ")]
    what = ", ".join(f"\"{e.get('description')}\" ({e.get('file') or 'no file'})" for e in gone)
    return (f"--no-nvram: the restored boot's NVRAM had no entry of the machine's, and no restored ESP holds shim's "
            f"fallback at EFI/BOOT to make one: the source's {what} left out, the entries and the boot order compared "
            "without their numbers" + (", BootCurrent and the loader's \"firmware booted\" not compared" if booted else ""))


# FreeBSD's dump keeps `efibootmgr -v`'s text (boot.efibootmgr, holt/src/other/freebsd.rs),
# no boot.efi: an entry's line ("+Boot0001* DESCRIPTION PATH"; + the current one), with
# indented lines after it (the device the path maps to), and the BootCurrent, BootNext
# and BootOrder lines.
EFIBOOTMGR_ENTRY = re.compile(r"^[ +]Boot[0-9A-Fa-f]{4}(?=[* ])")
EFIBOOTMGR_SESSION = re.compile(r"^Boot(Current|Next|Order)\s*:")


def nvram_kept_text(d):
    """--nvram-kept on FreeBSD's boot.efibootmgr text (BackShot2's tier 2 on
    freebsd15-geli and freebsd15-geli-ufs): nvram_kept()'s rule on the text.
    The firmware's own entries (no HD() path: its disks, network, shell) and
    BootCurrent, BootNext and BootOrder are the rescue session's, so they go;
    the entries with an HD() path are compared, as a set, without their
    numbers and the current entry's +.  The rest (Boot to FW, Timeout, the
    Unreferenced Variables heading) as it is.  OVMF names the disk it boots
    by its PCI path, which --disk-ports puts behind a root port:
    bs2a-20261221-1707's freebsd15-geli-f51e8d6e9d60aeb2 and
    freebsd15-geli-ufs-f4caff3570481537, the source's "UEFI Misc Device
    PciRoot(0x0)/Pci(0x3,0x0)" restored as ".../Pci(0x3,0x0)/Pci(0x0,0x0)"
    (load wrote no entry: --no-nvram)."""
    b = d.get("boot")
    if not isinstance(b, dict) or not isinstance(b.get("efibootmgr"), str):
        return
    keep, ents, cur = [], [], None
    for line in b["efibootmgr"].splitlines():
        if EFIBOOTMGR_ENTRY.match(line):
            cur = [line[9:]]
            ents.append(cur)
        elif cur is not None and line[:1].isspace() and line.strip():
            cur.append(line.strip())
        else:
            cur = None
            if not EFIBOOTMGR_SESSION.match(line):
                keep.append(line)
    on_disk = sorted({"\n".join(e) for e in ents if any("HD(" in x for x in e)})
    b["efibootmgr"] = "\n".join(keep + ["(--nvram-kept: the entries on the machine's disks, as a set)"] + on_disk)
# t2-only-end


# GRUB 2.16's 31_efi_bootnext: a top-level menu entry "DESCRIPTION (EFI
# BootNext)" for each Boot#### entry in the NVRAM of the machine grub-mkconfig
# runs on.  The restored grub.cfg is load's boot stage's, in the rescue
# session: the rescue VM's NVRAM, its disks and its own entries
# (holt:gentoo-systemd, t2h-20261209T1130-42b0 on chopin: "UEFI Misc Device
# 2", "Ubuntu").  A title in a submenu (">") isn't one.
GRUB_BOOTNEXT = re.compile(r"^[^>]* \(EFI BootNext\)$")


def grub_bootnext(src, dst):
    """GRUB's EFI BootNext entries left out of both dumps' grub_cfg.entries
    (the NVRAM's own entries are boot.efi's, compared as ever); the note
    saying so when the two differed in them, else None."""
    left = []
    for d in (src, dst):
        g = ((d.get("boot") or {}).get("grub") or {}).get("grub_cfg")
        ents = g.get("entries") if isinstance(g, dict) else None
        if not isinstance(ents, list):
            left.append([])
            continue
        left.append([e for e in ents if isinstance(e, str) and GRUB_BOOTNEXT.match(e)])
        g["entries"] = [e for e in ents if not (isinstance(e, str) and GRUB_BOOTNEXT.match(e))]
    if left[0] == left[1]:
        return None
    return (f"GRUB's EFI BootNext entries (31_efi_bootnext) not compared ({len(left[0])} on the source, {len(left[1])} restored): "
            "grub-mkconfig makes one for each boot entry in the NVRAM it runs on, the restored one in load's boot stage, in the rescue session")

# Fields added to the dump on 2026-11-05: a source dumped before then lacks them.
# An imported pool's size (RT10m, 2026-12-07): a source dumped by an older
# bko-holt lacks it; properties.size, compared, says the same.  A FAT's
# boot-sector geometry (the review of F5, 2026-12-16): compared where the
# source's dump has it.  Which slot crypttab's key file opens (2026-12-25): a
# source dumped before then lacks it, or one with too little memory free for
# the test.  One the restored system lacks is a difference still: its key file
# may open nothing.
NEW_FIELDS = [r"^boot\.grub\.dir$", r"^boot\.grub\.grub_cfg\.lang$", r"\.content\.logical_block_size$",
              r"^storage\.zfs\.tools\.imported_pools\.\d+\.size$",
              r"^storage\.zfs\.tools\.datasets\.\d+\.objects$",  # 2026-12-28, an unmounted one's
              r"\.content\.(heads|sectors_per_track)$", r"\.content\.crypttab_key_file\."]

# Paths (relative to /) load's boot stage writes, and the kinds of difference
# each may show.  Anything else that differs is the restore's fault.
# (A file the boot stage writes gets the SELinux policy's label for its path,
# system_u, where the source's had the user that last wrote it.)
_WRITTEN = {"content", "mtime", "mtime (dirs)", "atime", "atime (dirs)", "extra", "selinux"}
_DIR_TIMES = {"mtime (dirs)", "atime (dirs)"}
GRUB_PLATFORM = r"(?:i386-pc|(?:x86_64|i386|arm64)-efi)"
GRUB_WHY = "grub-install and update-grub rewrite /boot/grub (Fedora's /boot/grub2)"
BOOT_STAGE = [
    # In /boot/grub and /boot/grub2 only the files the two write, each held by
    # boot_stage_holds to what they put there: GRUB's user.cfg (its password),
    # custom.cfg, device.map, another theme or font are the restore's (script
    # audit issue 12).  grubenv: grub-install makes one where there is none;
    # its bytes only --reformat changes (REFORMAT_FILES).
    (r"^boot/grub2?(/(fonts|locale|themes(/starfield)?|" + GRUB_PLATFORM + r"))?$", _DIR_TIMES | {"extra"}, GRUB_WHY),
    (r"^boot/grub2?/(grub\.cfg|fonts/unicode\.pf2|themes/starfield/[^/]+)$", _WRITTEN, GRUB_WHY),
    (r"^boot/grub2?/(locale/[^/]+\.mo|" + GRUB_PLATFORM + r"/[^/]+)$", _WRITTEN | {"missing"}, GRUB_WHY),
    (r"^boot/grub2?/grubenv$", {"mtime", "atime", "extra"}, GRUB_WHY),
    (r"^boot/grub2/install\.sh$", {"content", "mtime", "atime"}, "load names the new disk, by its /dev/disk/by-id name, in drakx's install.sh (Mageia, PCLinuxOS)"),
    # Not where load makes snapshots after boot: it keeps the backup's menu for
    # those (boot_stage_holds).
    (r"^boot/grub2?/grub-btrfs\.cfg$", _WRITTEN | {"missing"}, "update-grub's 41_snapshots-btrfs lists the snapshots made before boot again, or takes its menu away where load left them out (BigLinux's Timeshift)"),
    (r"^boot/loader(/entries(/[^/]+)?)?$", _WRITTEN, "grub2-mkconfig rewrites Fedora's BLS entries' options lines"),
    (r"^boot/(initrd\.img-[^/]+|initramfs-[^/]+|initrd-[^/]+)$", _WRITTEN, "the boot stage rebuilds every initramfs (Alpine's have no .img; openSUSE's are initrd-VERSION)"),
    # Garuda: load runs dracut-rebuild, whose dracut-install-garuda does
    # rm -f, dd and chmod 0644 on /boot/vmlinuz-PKGBASE before the images
    # (garuda, GA4's ga4-2): the same bytes in a new file, so only its times
    # move.  Content, mode and owner still count.
    (r"^boot/vmlinuz-[^/]+$", {"mtime", "atime"}, "Garuda's dracut-rebuild (garuda-dracut-support) copies each kernel to /boot again with dd before building its images"),
    # PikaOS: load runs `booster build` per kernel; its .dpkg-bak and .bak
    # copies it leaves alone.
    (r"^boot/booster\.img-(?![^/]*\.(dpkg-)?bak$)[^/]+$", _WRITTEN, "booster build rebuilds each kernel's booster.img (PikaOS)"),
    (r"^boot$", {"mtime (dirs)", "atime (dirs)"}, "update-initramfs replaces the initrds"),
    # Limine (CachyOS): limine-mkinitcpio-hook copies each initramfs that
    # mkinitcpio -P rebuilds into /boot/MACHINE-ID/KERNEL/, where
    # limine.conf boots it.  The kernel beside it stays the source's.
    (r"^boot/[0-9a-f]{32}/[^/]+/initramfs$", _WRITTEN, "limine-mkinitcpio-hook copies the rebuilt initramfs into /boot/MACHINE-ID/KERNEL/ (CachyOS's Limine)"),
    (r"^boot/[0-9a-f]{32}/[^/]+$", {"mtime (dirs)", "atime (dirs)"}, "limine-mkinitcpio-hook replaces the initramfs in its directory"),
    (r"^var/log/bko-holt(/|$)", _WRITTEN, "load's own log, copied in by the boot stage"),
    (r"^etc/zfs/zpool\.cache$", _WRITTEN, "the boot stage writes the new pool's zpool.cache"),
    (r"^var/log$", {"mtime (dirs)", "atime (dirs)"}, "var/log/bko-holt made"),
    (r"^var/lib/initramfs-tools(/|$)", _WRITTEN, "update-initramfs records the kernels it built for"),
    (r"^var/lib/dracut(/|$)", _WRITTEN, "dracut's console-setup module, run by the boot stage's initramfs rebuild"),
    # AnduinOS (a5-1, a5-2): the source's own dracut run left the module's
    # mktemp file behind; the boot stage's run makes the directory afresh.
    (r"^var/lib/dracut/console-setup-dir/etc/console-setup/tmpkbd\.[A-Za-z0-9]+$", {"missing", "extra"}, "dracut's console-setup module leaves its temporary tmpkbd.XXXXXX behind, and its run in the boot stage remakes the directory"),
    # (The ESPs' loaders: esp_stage, by what the source has there.)
    (r"^boot/efi/EFI/ubuntu/grub(/grub\.cfg)?$", _WRITTEN - {"extra"}, "elementary's update-grub writes distinst's second grub.cfg, on the ESP, again"),
    (r"^etc/kernel/entry-token$", _WRITTEN, "bootctl install writes the entry token (all it writes in /etc/kernel; install.conf it only reads)"),
    (r"^etc/kernel$", {"mtime (dirs)", "atime (dirs)"}, "bootctl install replaces etc/kernel/entry-token"),
    # Proxmox: `proxmox-boot-tool init` adds each ESP's line, and load writes
    # the file back as dumped; its bytes still count.
    (r"^etc/kernel/proxmox-boot-uuids$", {"mtime", "atime"}, "load writes proxmox-boot-uuids back as dumped after proxmox-boot-tool init"),
    (r"^etc/apt/apt\.conf\.d/76pveconf$", {"mtime", "atime"}, "Proxmox's kernel postinst hook (proxmox-auto-removal), run by proxmox-boot-tool, writes its list of kernels apt keeps again"),
    (r"^etc/apt/apt\.conf\.d$", {"mtime (dirs)", "atime (dirs)"}, "proxmox-auto-removal replaces 76pveconf"),
    (r"^var/tmp/espmounts$", {"mtime (dirs)", "atime (dirs)"}, "proxmox-boot-tool mounts each ESP under /var/tmp/espmounts/ID while it works"),
    (r"^(boot/)?efi/[0-9a-f]{32}/[^/]+/initrd$", _WRITTEN, "dracut --regenerate-all rebuilds a Type 1 entry's initrd, on the ESP under the machine id (EndeavourOS)"),
    (r"^(boot/)?efi/[0-9a-f]{32}/[^/]+$", {"mtime (dirs)", "atime (dirs)"}, "dracut replaces the initrd in its directory"),
    (r"^(tmp|var/tmp)$", {"mtime (dirs)", "atime (dirs)"}, "update-initramfs and update-grub work in temporary directories"),
    (r"^var/lib/os-prober(/|$)", _WRITTEN, "update-grub runs os-prober (GRUB_DISABLE_OS_PROBER=false)"),
    (r"^(var/log/kernelstub\.log|etc/kernelstub/configuration)$", _WRITTEN, "Pop!_OS's kernelstub, run after update-initramfs, logs and rewrites its configuration"),
    (r"^boot/efi/(loader/entries(/Pop_OS-[^/]+\.conf)?|EFI/Pop_OS-[^/]+(/(cmdline|initrd\.img(-previous)?|vmlinuz(-previous)?\.efi))?)$", _WRITTEN, "Pop!_OS's kernelstub copies the kernels and initrds to the ESP and rewrites systemd-boot's entries"),
    (r"^usr/lib/modules/[^/]+(/modules\.[^/]+)?$", _WRITTEN, "depmod, run by the initramfs rebuild (Pop!_OS), rewrites modules.*"),
    (r"^boot(/EFI/Linux(/omarchy[^/]*\.efi)?|/limine\.conf(\.old)?)$", _WRITTEN, "Omarchy's mkinitcpio hook rebuilds the unified kernel image and Limine's entries"),
    (r"^boot(/|$)", {"selinux"}, "the boot stage relabels /boot (setfiles): the policy's labels, where the source's can be stale (tumbleweed's update left its new kernel's files modules_object_t)"),   # (none where it had none: label_gained)
    # Qubes OS (ht1-offline.sh's backup): the raw volumes' images go in the
    # backup under /.bko-holt/raw, which load writes into their LVs instead.
    (r"^\.bko-holt(/raw)?$", {"missing", "extra", "mtime (dirs)", "atime (dirs)"}, "the backup's raw-volume directory (/.bko-holt/raw: Qubes's vm-* images, docs/design/qubes.md), which load restores into the LVs, not as files"),
    # The kept LUKS2 headers' copies (holt-json.md's open question 12): load
    # leaves them and their directory out of the restore, and /.bko-holt
    # with no raw volume under it, so neither side should have them; a
    # source backed up with its mount point there has the bare directory.
    (r"^\.bko-holt/luks-headers$", {"missing", "extra", "mtime (dirs)", "atime (dirs)"}, "the backup's directory of the kept LUKS2 headers (/.bko-holt/luks-headers, holt-json.md's open question 12), which load fetches with bko-holt luks-headers and leaves out of the restored tree"),
]
# The ESP load installs a boot loader on, and the loaders by which the source
# shows it: GRUB's in its bootloader-id's directory, systemd-boot's.
ESP_LOADER = re.compile(r"^(boot/efi|efi|boot)/EFI/([^/]+)/(grub|systemd-boot)(?:x64|aa64|ia32)\.efi$")
ESP_GRUB_FILES = r"(?i:(?:boot|shim|grub|mm|fb)(?:x64|aa64|ia32)\.efi|boot(?:x64|aa64|ia32)\.csv|grub\.cfg)"
ESP_GRUB_WHY = "grub-install writes the source's own loaders on the ESP, and load renews their fallback copy"
ESP_BOOTCTL_WHY = "bootctl install puts systemd-boot on the ESP again and makes EFI/Linux and loader/keys"


def esp_stage(before, drifted=False):
    """BOOT_STAGE's rules for the source BEFORE's ESP (at /boot/efi, /efi or
    /boot; script audit issue 12): what grub-install writes in the source's
    own bootloader-id directory and in EFI/BOOT, or bootctl install there and
    in EFI/systemd and loader/.  None where load runs neither: GRUB 2 through
    shim (/boot/grub2: Fedora, Rocky, openSUSE), systemd-boot through shim,
    NixOS and Guix, Limine; a second ESP isn't written either
    (debian13-stack's /boot/efi2).  DRIFTED (--drifted: BackShot2's case, its
    partitions perhaps numbered otherwise, load given --removable): what load
    itself then does to NixOS's or Guix's loader.  boot_stage_holds judges
    the bytes."""
    found = [(m, p) for p, m in ((p, ESP_LOADER.match(p)) for p in before) if m]
    if "nix/store" in before or "gnu/store" in before:
        return [r for m, p in found if drifted and m.group(2).lower() != "boot" for r in (
            (rf"^{re.escape(p)}$", {"content"} if "gnu/store" in before else set(), "load sets the partition number in the prefix of Guix's GRUB (bko-holt grub-prefix)"),
            (rf"^{m.group(1)}/EFI(?:/(?i:boot(?:/boot(?:x64|aa64|ia32)\.efi)?))?$", _WRITTEN - {"mtime"}, "load's fallback copy of the store system's loader (--removable's, or its prefix set too)"))]
    grubs = [(m, p) for m, p in found if m.group(3) == "grub"] if any(re.match(r"boot/grub/[^/]+-efi$", p) for p in before) else []
    if len({m.group(1, 2) for m, _ in grubs if m.group(2).lower() != "boot"}) > 1:
        # Another system's GRUB beside this one's, whose bytes are its own packages'.
        made = set().union(*boot_copies(before)[1].values())
        own = [(m, p) for m, p in grubs if before[p].get("sha256") in made]
        grubs = own if any(m.group(2).lower() != "boot" for m, _ in own) else grubs
    out = []
    for esp in sorted({m.group(1) for m, _ in grubs}):
        ids = "|".join(sorted({re.escape(m.group(2)) for m, _ in grubs if m.group(1) == esp}))
        out += [(rf"^{esp}/EFI$", _DIR_TIMES, ESP_GRUB_WHY),
                (rf"^{esp}/EFI/(?:{ids}|(?i:boot))(?:/{ESP_GRUB_FILES})?$", _WRITTEN, ESP_GRUB_WHY)]
    for esp in sorted({m.group(1) for m, p in found if m.group(3) == "systemd-boot" and m.group(2) == "systemd"
                       and not any(f"{p.rsplit('/', 1)[0]}/shim{a}.efi" in before for a in ("", "x64", "aa64"))}):
        out += [(rf"^{esp}/(?:EFI(?:/(?i:boot)|/systemd|/Linux)?|loader(?:/keys)?)$", _DIR_TIMES | {"extra"}, ESP_BOOTCTL_WHY),
                (rf"^{esp}/EFI/(?:(?i:boot/boot(?:x64|aa64|ia32)\.efi)|systemd/systemd-boot(?:x64|aa64|ia32)\.efi)$", _WRITTEN, ESP_BOOTCTL_WHY),
                (rf"^{esp}/loader/random-seed$", _WRITTEN, "bootctl install writes a new random seed on the ESP")]
    return out


# The packages' own files that grub-install copies into /boot/grub, by their
# name there; what it makes there itself; and the EFI binaries it, bootctl and
# load copy to the ESP (shim, the signed GRUB, systemd-boot).
GRUB_PACKAGED = re.compile(r"^(?:usr|(?:nix|gnu)/store/[^/]+)/(?:share|lib(?:64|exec)?)/(?:grub2?/(?:(" + GRUB_PLATFORM + r"/[^/]+|themes/starfield/[^/]+)|(unicode\.pf2))"
                           r"|locale[^/]*/([^/]+)/LC_MESSAGES/grub2?\.mo)$")
GRUB_MADE = re.compile(r"^" + GRUB_PLATFORM + r"/(?:core\.(?:img|efi)|grub\.efi|load\.cfg)$")
EFI_PACKAGED = re.compile(r"(?i)^(?:(?:usr|(?:nix|gnu)/store)/(?:.*/)?[^/]+\.(?:efi|csv)[^/]*|boot/grub2?/[^/]+-efi/(?:core|grub)\.efi)$")


def boot_copies(rec):
    """What the boot tools copy, in the record REC: {name below /boot/grub:
    its packages' sha256s}, and the same of the EFI binaries, by their names
    in lower case (core.efi by its platform's directory too)."""
    grub, efi = {}, {}
    for p, e in rec.items():
        if e.get("type") != "file":
            continue
        m = GRUB_PACKAGED.match(p)
        if m:
            grub.setdefault(m.group(1) or (f"fonts/{m.group(2)}" if m.group(2) else f"locale/{m.group(3)}.mo"), set()).add(e.get("sha256"))
        elif e.get("size") and EFI_PACKAGED.match(p):
            efi.setdefault("/".join(p.lower().split("/")[-2 if p.startswith("boot/") else -1:]), set()).add(e.get("sha256"))
    return grub, efi


def loader_bytes(kind, arch, efi):
    """The sha256s the boot tools may give the loader KIND + ARCH + ".efi"
    (shimx64.efi, systemd-bootaa64.efi) on the ESP, of boot_copies' EFI: its
    own package's, the signed one's alone where there is one, as Debian's and
    Ubuntu's grub-install and bootctl take it.  GRUB with no signed one is
    the core.efi that grub-install made, beside an old shim too."""
    own = [n for n in efi if n.startswith(f"{kind}{arch}.")]
    signed = [n for n in own if "signed" in n]
    if kind == "grub" and not signed:
        own = [f"{({'x64': 'x86_64', 'aa64': 'arm64', 'ia32': 'i386'})[arch]}-efi/{f}.efi" for f in ("core", "grub")]
    return set().union(*(efi.get(n, ()) for n in signed or own))


def ubuntu_csv(arch, e, efi):
    """Whether the record E can be the BOOT*.CSV of Ubuntu's grub-install
    (its shim package alone has shim*.efi.signed.latest).  Debian's copies
    the package's; Ubuntu's writes "shimx64.efi,NAME,,This is the boot entry
    for NAME" in UTF-16, NAME being GRUB_DISTRIBUTOR's value of the day, so
    a source renamed since its last grub-install gets other bytes.  No
    record says NAME: the text's size, for one of 1 to 64 characters, is
    what can be held (the other architectures' shim*.efi makes another)."""
    name, rest = divmod((e.get("size") or 0) - 2 * len(f"shim{arch}.efi,,,This is the boot entry for \n"), 4)
    return f"shim{arch}.efi.signed.latest" in efi and not rest and 1 <= name <= 64


def loader_holds(p, before, after, efi):
    """Whether the loader P on the ESP has in AFTER the bytes of what its
    name says (loader_bytes, from boot_copies(AFTER)'s EFI).  EFI/BOOT's
    boot*.efi is systemd-boot's copy where bootctl installs it; with GRUB it
    is shim, or GRUB itself where the source's was (Linux Lite's and Sparky's
    installer copies GRUB there, their shim in its own directory) or where
    grub-install lacks shim or a signed GRUB (Kali, Arch)."""
    name, sha = p.rsplit("/", 1)[1].lower(), (after.get(p) or {}).get("sha256")
    m = re.match(r"(.+?)(x64|aa64|ia32)\.efi$", name)
    if not m:   # BOOTX64.CSV
        return sha in efi.get(name, ()) or ubuntu_csv(name[4:-4], after.get(p) or {}, efi)
    kind, arch = m.groups()
    if kind != "boot":
        return sha in loader_bytes(kind, arch, efi)
    there = {(x.group(3), e.get("sha256")) for q, e in before.items() for x in [ESP_LOADER.match(q)] if x and p.startswith(f"{x.group(1)}/EFI/")}
    kinds = {k for k, _ in there}
    if "grub" in kinds:
        kinds.add("shim")
        if ("grub", (before.get(p) or {}).get("sha256")) not in there and all(
                any(n.startswith(f"{k}{arch}.") and "signed" in n for n in efi) for k in ("shim", "grub")):
            kinds.remove("grub")
    return any(sha in loader_bytes(k, arch, efi) for k in kinds)


def selinux_type(e):
    """The type in the SELinux label of the record E (fsmeta.py's hex), or None."""
    try:
        return bytes.fromhex((e.get("xattrs") or {}).get("security.selinux") or "").rstrip(b"\0").decode().split(":")[2]
    except (IndexError, TypeError, ValueError):
        return None


def label_gained(kind, p, before, after):
    """Whether P, in /boot or /etc/kernel, had no SELinux label on the source and has one
    now.  Load gives it none, also where its boot stage made the file again
    (`bko-holt no-label`; the user, 2026-12-27; Qubes OS's dom0, HoltTest1
    qf7a), so no rule excuses it."""
    label = "security.selinux"
    return kind == "selinux" and bool(re.match(r"(boot|etc/kernel)(/|$)", p)) and p in before \
        and label not in (before[p].get("xattrs") or {}) and label in ((after.get(p) or {}).get("xattrs") or {})


def boot_stage_holds(kind, p, before, after, copies, late=None):
    """Whether P, whose difference KIND a BOOT_STAGE rule excuses, is in the
    restored record AFTER as the tool named there leaves it (script audit
    issue 12); COPIES() is boot_copies(AFTER).  LATE: whether load's plan makes
    btrfs snapshots after boot (plan_is_late), None with no plan.  Its mode and
    owner no rule excuses.  Asked of /boot and the ESPs only."""
    if not re.match(r"(boot|efi)(/|$)", p):
        return True
    b, a = before.get(p) or {}, after.get(p) or {}
    if kind == "selinux":
        # setfiles gives the policy's type (never none, or unlabeled_t); a
        # tool that wrote the file again, the source's type, another user.
        # (What had no label: label_gained.)
        t = selinux_type(a)
        return t in ("boot_t", "system_map_t") or t not in (None, "unlabeled_t") and t == selinux_type(b)
    name = re.sub(r"^boot/grub2?/", "", p)
    if name == "grub-btrfs.cfg" and kind in ("content", "mtime", "extra", "missing"):
        # Load leaves the backup's menu as it is where it makes snapshots after
        # boot (docs/design/live-first.md, "Boot menu").  With no plan
        # (bko-rescue's restore), a snapper snapshot that came back says so.  (An
        # empty .snapshots/N/snapshot is a --reformat's, which leaves them out.)
        back = any(IN_SLOT.search(q) for q in before.keys() & after.keys())
        if (back if late is None else late) or kind == "missing" and back:
            return False
    if kind not in ("content", "extra", "missing"):
        return True
    if kind == "extra" and ((a.get("uid"), a.get("gid")) != (0, 0) or a.get("type") != "symlink" and a.get("mode", 0) & 0o022
                            or selinux_type(after.get(p.rpartition("/")[0]) or {}) and selinux_type(a) in (None, "unlabeled_t")):
        return False
    if a.get("type") == "dir":
        return True
    if p.startswith("boot/loader/entries/"):
        # Without Fedora's grub2-mkconfig an entry came back with the ESP at
        # /boot: load rewrites only Chimera's (gen-systemd-boot), with the
        # same bytes.
        return "boot/grub2/grub.cfg" in before
    if name == "grub-btrfs.cfg":
        return "etc/grub.d/41_snapshots-btrfs" in after
    if name == "install.sh":
        return "boot/grub2/i386-pc" in before
    if kind == "missing":
        # A module or a translation the restored system's GRUB package has no
        # more (its platform's others are there).
        plat = name.split("/")[0] + "/"
        return not GRUB_MADE.match(name) and name not in copies()[0] and (plat == "locale/" or any(n.startswith(plat) for n in copies()[0]))
    if re.match(r"(fonts|locale|themes|" + GRUB_PLATFORM + r")/", name) and not GRUB_MADE.match(name):
        return a.get("sha256") in copies()[0].get(name, ())
    m = re.match(r"boot/efi/EFI/Pop_OS-[^/]+/(initrd\.img|vmlinuz)", p)
    if m:
        return any(e.get("sha256") == a.get("sha256") for q, e in after.items() if q.startswith(f"boot/{m.group(1)}-"))
    if "nix/store" in before or "gnu/store" in before:   # (esp_stage's, with --drifted)
        return a.get("size") == b.get("size") if not re.search(r"(?i)/EFI/BOOT/", p) else any(
            e.get("sha256") == a.get("sha256") for q, e in after.items() if q != p and ESP_LOADER.match(q))
    if re.search(r"/EFI/(?!Linux/)[^/]+/[^/]+\.(?i:efi|csv)$", p):
        return loader_holds(p, before, after, copies()[1])
    return True


# pacman's keyring where the boot stage runs pacman: limine-mkinitcpio-hook
# asks `pacman -Q` which kernels there are, pacman checks its databases'
# signatures, and gpg, once the trust database's "next check" date has passed
# (the day a key or signature in it expires), checks every key again: it writes
# trustdb.gpg, and pubring.gpg once more with the same bytes, the old one kept
# as pubring.gpg~.  The first pacman of the source itself would do the same.
# (cachyos-zfs, 2026-12-31: due 09:34 UTC that day in the guest of 2026-11-13;
# a newer guest image passed, so it looked like a flake.)
PACMAN_GPG = "etc/pacman.d/gnupg"


def pacman_gpg_why(kind, p, before, after):
    """Why P's difference KIND is gpg's own check of pacman's trust database
    in the boot stage, or None.  Only with all it leaves: a newer trustdb.gpg
    of whole records (40 bytes each), no shorter than the source's, and
    pubring.gpg with the source's bytes; a pubring.gpg~ that isn't the
    source's has the bytes and time of the source's pubring.gpg.  A mode or an
    owner is never excused."""
    ring, old, trust = (f"{PACMAN_GPG}/{n}" for n in ("pubring.gpg", "pubring.gpg~", "trustdb.gpg"))
    if kind not in {PACMAN_GPG: {"mtime (dirs)"}, ring: {"mtime"}, old: {"content", "mtime"}, trust: {"content", "mtime"}}.get(p, ()) \
            or "usr/bin/limine-mkinitcpio" not in before:
        return None
    (rb, ra), (ob, oa), (tb, ta) = ((before.get(x) or {}, after.get(x) or {}) for x in (ring, old, trust))
    if not all(e.get("type") == "file" and e.get("sha256") for e in (rb, ra, tb, ta)):
        return None
    if ra["sha256"] != rb["sha256"] or ta["sha256"] == tb["sha256"] or ta["mtime"] <= tb["mtime"] \
            or ta["size"] < tb["size"] or ta["size"] % 40:
        return None
    kept = [(e.get("sha256"), e.get("mtime")) for e in (ob, oa)]
    if kept[0] != kept[1] and kept[1] != (rb["sha256"], rb["mtime"]):
        return None
    return "gpg checks pacman's trust database again once its date has passed, as limine-mkinitcpio-hook runs pacman"


# A rEFInd source (PikaOS: EFI/refind, or "BOOTX64 mode"'s EFI/BOOT alone),
# and what load must leave as the restore made it there.
REFIND_SOURCE = r"(?i)^boot/(refind_linux\.conf|efi/EFI/[^/]+/refind(_x64\.efi|\.conf))$"
REFIND_KEPT = r"(?i)^boot/(refind_linux\.conf|efi/EFI/(refind|BOOT)(/.*)?)$"
# An AnduinOS source (2.0.5's anduinos-grub: GRUB signed on the machine with
# its own MOK, behind Ubuntu's shim; docs/design/anduinos.md): load keeps the
# restored ESP and runs no x86_64-efi grub-install, so shim, MokManager and
# the MOK-signed GRUB, in EFI/AnduinOS and in the fallback EFI/BOOT, must be
# byte for byte the source's.  EFI/AnduinOS's three must be in the source's
# record; EFI/BOOT's are held to it where the source has them (an install
# that wasn't "erase disk" has no fallback copies).
ANDUINOS_SOURCE = r"^boot/efi/EFI/AnduinOS/shimx64\.efi$"
ANDUINOS_KEPT = r"^boot/efi/EFI/(AnduinOS/(shimx64|grubx64|mmx64)\.efi|BOOT/(BOOTX64\.EFI|grubx64\.efi|mmx64\.efi))$"
ANDUINOS_REQUIRED = ("boot/efi/EFI/AnduinOS/shimx64.efi", "boot/efi/EFI/AnduinOS/grubx64.efi", "boot/efi/EFI/AnduinOS/mmx64.efi")
# An ABRoot source (Vanilla OS 3: docs/design/vanillaos.md, V4 and V7): load
# regenerates nothing (no initramfs, grub-install, update-grub or chroot), so
# the master grub.cfg and grub.cfg.future, each root's abroot.cfg, kernel,
# initramfs, config and System.map in the init LV (boot/init/LABEL/), and the
# ESP's EFI/vanilla and EFI/BOOT (the guest's fallback copy) must be byte for
# byte the source's: no ESP or /boot rule excuses them.  The master
# grub.cfg, shim and GRUB in EFI/vanilla, and a kernel and an initramfs
# beside each abroot.cfg must be in the source's record.
ABROOT_SOURCE = r"^boot/init/[^/]+/abroot\.cfg$"
ABROOT_KEPT = r"^boot/(grub/grub\.cfg(\.future)?|init/[^/]+/(abroot\.cfg|(vmlinuz|initrd\.img|config|System\.map)-[^/]+)|efi/EFI/(vanilla|BOOT)(/[^/]+)?)$"
ABROOT_REQUIRED = ("boot/grub/grub.cfg", "boot/efi/EFI/vanilla/shimx64.efi", "boot/efi/EFI/vanilla/grubx64.efi")
# A Solus source (4.9, clr-boot-manager; docs/design/solus.md, S5): the ESP
# is /boot itself (out of fstab: vm-mount mounts it there, ht1.sh runs
# `clr-boot-manager mount-boot` for the dumps), and load's boot stage makes
# only the NVRAM entry: no bootctl, no clr-boot-manager, no initramfs.  So
# the whole ESP must be byte for byte the source's: shim (bootloaderx64.efi
# and the EFI/BOOT fallback), systemd-boot (grubx64.efi), MokManager, the
# kernels and initrds, loader/ and Solus's MOK certificate.  None of the
# Chimera (boot/EFI/BOOT, boot/loader/random-seed) or Fedora (boot/loader)
# rules may excuse them.  A source is one with CBM's shim on the ESP or a
# Solus kernel in /usr/lib64/kernel; SOLUS_REQUIRED and a kernel, an initrd
# and an entry must be in its record.
SOLUS_SOURCE = r"^(boot/EFI/com\.solus-project/bootloaderx64\.efi|usr/lib64/kernel/com\.solus-project\.[^/]+)$"
SOLUS_KEPT = r"^boot/((EFI|loader)(/.*)?|solus-enroll-me\.cer)$"
SOLUS_REQUIRED = ("boot/EFI/com.solus-project/bootloaderx64.efi", "boot/EFI/com.solus-project/grubx64.efi",
                  "boot/EFI/com.solus-project/mmx64.efi", "boot/EFI/BOOT/BOOTX64.EFI", "boot/loader/loader.conf",
                  "boot/solus-enroll-me.cer")
SOLUS_GLOBS = ((r"^boot/EFI/com\.solus-project/kernel-com\.solus-project\.[^/]+$", "boot/EFI/com.solus-project/kernel-com.solus-project.*"),
               (r"^boot/EFI/com\.solus-project/initrd-com\.solus-project\.[^/]+$", "boot/EFI/com.solus-project/initrd-com.solus-project.*"),
               (r"^boot/loader/entries/Solus-[^/]+\.conf$", "boot/loader/entries/Solus-*.conf"))
# An openSUSE source booting GRUB 2 through shim from its ESP at /boot/efi
# (Leap 16: docs/design/leap16.md, L5): load's /boot/grub2 UEFI arm (the
# Fedora arm: no grub2-install, no shim-install) keeps the restored ESP and
# remakes only /boot/grub2/grub.cfg, then the NVRAM entry.  So every file in
# EFI/opensuse (SUSE's signed shim, GRUB and MokManager, boot.csv) and in
# the fallback EFI/boot must be byte for byte the source's: no ESP rule
# excuses them.  The grub.cfg stub there changes only with --reformat
# (REFORMAT_FILES).
# EFI/opensuse's shim, GRUB and MokManager and EFI/boot/bootx64.efi must be
# in the source's record.  (A transactional source, MicroOS, has its own
# rules: TU_STAGE excuses nothing there.)
OPENSUSE_SOURCE = r"^boot/efi/EFI/opensuse/shim\.efi$"
OPENSUSE_KEPT = r"^boot/efi/EFI/(opensuse/(?!grub\.cfg$)|boot/)[^/]+$"
OPENSUSE_REQUIRED = ("boot/efi/EFI/opensuse/shim.efi", "boot/efi/EFI/opensuse/grub.efi", "boot/efi/EFI/opensuse/MokManager.efi",
                     "boot/efi/EFI/boot/bootx64.efi")
# A KDE Linux source (docs/design/kde-linux.md, K7): vm-mount's tree is the
# btrfs top level, not a system root: kde-linux_V.erofs and .caibx, the
# /etc layers in etc.mstack.v/, @system (the installer's root: etc, .etc.EPOCH,
# the ESP at @system/boot) and nothing else at the top.  `judge.py fs
# --kdelinux V` (V the booted version, or "newest") maps those paths to a
# system root's first (kdelinux_path: etc.mstack.v/etc_V.mstack/rw/data/X is
# etc/X, @system/boot/X is boot/X, @system/X is X; the other layers,
# @system/etc and @system/.etc.EPOCH keep their top-level names), and
# strips the counter of each UKI and of its addon directory (a boot's rename:
# kde-linux_V+3.efi is kde-linux_V.efi), so the bytes are still judged.
# Load runs no bootctl, no mkinitcpio and no ukify, so the loaders, every UKI
# and addon, the images, every /etc layer's data (the booted one is etc/
# here), origin-for_* and @system/etc must be byte for byte the source's;
# no BOOT_STAGE rule (Omarchy's EFI/Linux, Chimera's ESP at /boot, bootctl's
# random seed) excuses them.  The booted version's UKI and image, the
# loaders and loader.conf, and @system/etc/machine-id (the marker; nothing
# regenerates it) must be in the source's record.
KDELINUX_UKI = re.compile(r"^(boot/EFI/Linux/kde-linux_\d+)\+\d+(?:-\d+)?(\.efi(?:\.extra\.d(?:/.*)?)?)$")
KDELINUX_DATA = re.compile(r"^etc\.mstack\.v/etc_(\d+)\.mstack/rw/data(/.*)?$")
KDELINUX_KEPT = (r"^(boot/(EFI/(BOOT/BOOTX64\.EFI|systemd/systemd-bootx64\.efi)|loader/(loader\.conf|addons(/[^/]+)?)"
                 r"|EFI/Linux/kde-linux_\d+\.efi(\.extra\.d(/.*)?)?)"
                 r"|kde-linux_\d+\.erofs(\.caibx)?"
                 r"|etc\.mstack\.v/(origin-for_[^/]+|etc_\d+\.mstack/rw/data(/.*)?)"
                 r"|@system/(etc|\.etc\.\d+)(/.*)?"
                 r"|etc(/.*)?)$")
KDELINUX_STAGE = [
    (r"^boot/EFI/Linux$", {"mtime (dirs)", "atime (dirs)"}, "a boot's counter renames (systemd-boot, systemd-bless-boot) move the UKIs' directory's times"),
    (r"^boot/loader$", {"mtime (dirs)", "atime (dirs)"}, "systemd-boot makes the random seed again (temp file, then rename)"),
    (r"^(boot/loader|var/lib/systemd)/random-seed$", {"content", "mtime", "atime"}, "systemd-boot and systemd-random-seed.service write a new random seed each boot (presence only is judged)"),
    (r"^var/lib/systemd$", {"mtime (dirs)", "atime (dirs)"}, "systemd-random-seed.service replaces random-seed"),
    (r"^var/log/bko-holt(/|$)", _WRITTEN, "load's own log, copied in by the boot stage"),
    (r"^var/log/journal(/.*)?$", _WRITTEN, "the journal: each boot appends to it and rotates it"),
    (r"^var/log$", {"mtime (dirs)", "atime (dirs)"}, "var/log/bko-holt and the journal made"),
]
KDELINUX_REQUIRED = ("boot/EFI/BOOT/BOOTX64.EFI", "boot/EFI/systemd/systemd-bootx64.efi", "boot/loader/loader.conf", "@system/etc/machine-id")


def kdelinux_path(p, booted, strip=True):
    """The path a KDE Linux tree's P (relative to the btrfs top level) is
    judged as (see KDELINUX_KEPT's comment), BOOTED the booted version.  The
    counter is taken off a UKI's name and its addon directory's only with
    STRIP.  Pure, for judge.py fs and bs1-manifest."""
    m = KDELINUX_DATA.match(p)
    if m and m.group(1) == booted:
        return "etc" + (m.group(2) or "")
    if p.startswith("@system/") and not re.match(r"^@system/(etc|\.etc\.\d+)(/|$)", p):
        p = p[len("@system/"):]
    if strip:
        m = KDELINUX_UKI.match(p)
        if m:
            p = m.group(1) + m.group(2)
    return p


def kdelinux_booted(rec):
    """The newest version in the tree RECORD with an image file and an /etc layer's data, or None."""
    vs = [m.group(1) for p in rec if (m := re.match(r"^etc\.mstack\.v/etc_(\d+)\.mstack/rw/data$", p))
          and f"kde-linux_{m.group(1)}.erofs" in rec]
    return max(vs, key=int) if vs else None


def kdelinux_record(rec, booted):
    """RECORD (a fsmeta record of a KDE Linux top level) with its paths
    mapped by kdelinux_path, and its hard-link groups.  Where two UKIs (or
    addon directories) would lose the same name to the counter's removal,
    they keep their own.  ValueError if two paths still map to one."""
    mapped = {p: kdelinux_path(p, booted) for p in rec}
    taken = {}
    for p, q in mapped.items():
        taken.setdefault(q, []).append(p)
    names = {p: (kdelinux_path(p, booted, strip=False) if len(taken[q]) > 1 else q) for p, q in mapped.items()}
    seen = {}
    for p, q in names.items():
        if seen.setdefault(q, p) != p:
            raise ValueError(f"{seen[q]} and {p} are both judged as {q}")
    out = {}
    for p, e in rec.items():
        if e.get("links"):
            e = dict(e, links=sorted(names.get(x) or kdelinux_path(x, booted) for x in e["links"]))
        out[names[p]] = e
    return out


def kdelinux_missing(before, booted):
    """What the source's (mapped) record BEFORE lacks that a KDE Linux restore is judged on."""
    want = list(KDELINUX_REQUIRED) + [f"boot/EFI/Linux/kde-linux_{booted}.efi", f"kde-linux_{booted}.erofs"]
    return [p for p in want if before.get(p, {}).get("type") != "file"]


# A KDE Linux boot's state, as ht1.sh's KDELINUX_STATE prints it: one
# "KEY VALUE" line each, IMAGE_VERSION (os-release), /usr's mount (type and
# source: the erofs file, no loop device), /etc/bko-version (the build's,
# one per version's /etc layer), /proc/cmdline and the versions that have
# both an image file and a UKI.  ht1.sh boots the source's default and each
# other version (bootctl set-oneshot), then the restored disk alone the same
# way; `judge.py kdelinux-boot` holds each restored boot to the source's
# boot of that version (K7, docs/design/kde-linux.md "Tests").
KDELINUX_BOOT_KEYS = ("image_version", "usr", "bko-version", "cmdline", "versions")
KDELINUX_VERSION = re.compile(r"^\d+$")


def kdelinux_state(text):
    """A KDE Linux boot's state (KDELINUX_STATE's lines) as KEY -> VALUE; the first of a key wins."""
    out = {}
    for line in text.splitlines():
        k, _, v = line.partition(" ")
        if k in KDELINUX_BOOT_KEYS:
            out.setdefault(k, v.strip())
    return out


def kdelinux_others(state):
    """The versions other than the booted one that STATE lists as bootable,
    newest first: the order ht1.sh boots them in by set-oneshot.
    ValueError when STATE has no booted version or doesn't list it."""
    booted = state.get("image_version", "")
    vs = state.get("versions", "").split()
    if not KDELINUX_VERSION.match(booted):
        raise ValueError(f"no IMAGE_VERSION in the boot's state ({booted or 'none'})")
    bad = [v for v in vs if not KDELINUX_VERSION.match(v)]
    if bad:
        raise ValueError(f"versions that aren't a KDE Linux version: {' '.join(bad)}")
    if booted not in vs:
        raise ValueError(f"the booted {booted} isn't among the versions with an image and a UKI ({' '.join(vs) or 'none'})")
    return sorted((v for v in set(vs) if v != booted), key=int, reverse=True)


def kdelinux_oneshot(version):
    """The command that boots VERSION's UKI once (systemd-boot's entry ID is
    the UKI's file name without its boot counter).  ValueError for anything
    but a version's digits: it goes into a shell over SSH."""
    if not KDELINUX_VERSION.match(str(version)):
        raise ValueError(f"not a KDE Linux version: {version!r}")
    return f"bootctl set-oneshot kde-linux_{version}.efi"


def kdelinux_boot_diffs(src, dst, version):
    """What makes the restored boot DST (a state) not the source's boot SRC
    of VERSION: SRC itself must be VERSION's boot (its IMAGE_VERSION, /usr
    on kde-linux_VERSION.erofs), and every KDELINUX_BOOT_KEYS value the same."""
    out = []
    if src.get("image_version") != version:
        out.append(f"the source's boot of {version} says IMAGE_VERSION {src.get('image_version') or 'none'}")
    if not src.get("usr", "").endswith(f"/kde-linux_{version}.erofs"):
        out.append(f"the source's boot of {version} has /usr on {src.get('usr') or 'nothing'}, not kde-linux_{version}.erofs")
    for k in KDELINUX_BOOT_KEYS:
        if k not in src:
            out.append(f"{k}: missing on the source's boot")
        elif k not in dst:
            out.append(f"{k}: missing on the restored boot")
        elif src[k] != dst[k]:
            out.append(f"{k}: {src[k]!r} -> {dst[k]!r}")
    return out


def kdelinux_baseline(states):
    """What is wrong with the source's boots STATES (version -> state, the
    default's and each one set-oneshot booted): each must be its version's
    (kdelinux_boot_diffs against itself), list the same versions, and have an
    /etc/bko-version of its own (each version's /etc layer, not another's)."""
    out = []
    for v, s in sorted(states.items()):
        out += kdelinux_boot_diffs(s, s, v)
    if len({s.get("versions") for s in states.values()}) > 1:
        out.append("the boots list different versions: " + "; ".join(f"{v}: {s.get('versions')}" for v, s in sorted(states.items())))
    seen = {}
    for v, s in sorted(states.items()):
        b = s.get("bko-version")
        if b in seen:
            out.append(f"{seen[b]} and {v} both have /etc/bko-version {b!r}")
        seen.setdefault(b, v)
    return out


def judge_kdelinux(args):
    """judge.py kdelinux-others STATE | kdelinux-oneshot VERSION |
    kdelinux-baseline VERSION=STATE... | kdelinux-boot SOURCE_STATE RESTORED_STATE VERSION."""
    def read(p):
        with open(p) as f:
            return kdelinux_state(f.read())
    what = args[0]
    try:
        if what == "kdelinux-others":
            for v in kdelinux_others(read(args[1])):
                print(v)
            sys.exit(0)
        if what == "kdelinux-oneshot":
            print(kdelinux_oneshot(args[1]))
            sys.exit(0)
    except ValueError as e:
        sys.exit(f"judge.py {what}: {e}")
    if what == "kdelinux-baseline":
        bad = kdelinux_baseline({a.split("=", 1)[0]: read(a.split("=", 1)[1]) for a in args[1:]})
        for b in bad:
            print(f"DIFF {b}")
        print(f"{len(bad)} problems; {len(args) - 1} boots: " + ", ".join(a.split("=", 1)[0] for a in args[1:]))
        sys.exit(1 if bad else 0)
    if what == "kdelinux-boot":
        bad = kdelinux_boot_diffs(read(args[1]), read(args[2]), args[3])
        for b in bad:
            print(f"DIFF {b}")
        print(f"{len(bad)} differences; {args[3]}: " + ", ".join(KDELINUX_BOOT_KEYS))
        sys.exit(1 if bad else 0)
    sys.exit(f"judge.py: no such form {what}")


def renamed_record(rec, fn):
    """RECORD (a fsmeta record) with each path P renamed FN(P), its hard-link
    groups too; where two paths would take one name (a UKI with a counter
    beside one without), both keep their own."""
    mapped = {p: fn(p) for p in rec}
    taken = {}
    for p, q in mapped.items():
        taken.setdefault(q, []).append(p)
    names = {p: (q if len(taken[q]) == 1 else p) for p, q in mapped.items()}
    out = {}
    for p, e in rec.items():
        if e.get("links"):
            e = dict(e, links=sorted(names.get(x) or fn(x) for x in e["links"]))
        out[names[p]] = e
    return out


# A GNOME OS source (gnomeos51, gnomeos51-tpm; docs/design/gnome-os.md, GN7):
# vm-mount's GNOME OS tree, as ht1.sh mounts it (VM_MOUNT_GNOMEOS_USR=no), is
# the root's btrfs top level with the ESP at boot/ and /usr not mounted.  The
# /usr slots are raw partitions: ht1.sh stages their images (bko-holt
# rawpart-stage) and binds them at .bko-holt/rawpart/ for the backup, and
# load writes them back to their partitions and leaves .bko-holt out of the
# restored tree (GN3, GN4).  `judge.py fs` on such a source (GNOMEOS_SOURCE
# in its record; --gnomeos says it must be one): those images and their
# directory may be missing from the restored record, nothing else extra; the
# whole ESP (shim, systemd-boot, the UKIs, loader/'s keys, credentials,
# random-seed, entries.srel and boot-secret-mixin) must be byte for byte the
# source's, with no BOOT_STAGE rule to excuse it: load runs no bootctl, no
# ukify and no initramfs, and its boot stage writes only load's log and the
# atimes back.  A UKI's boot counter (gnomeos_V+L-D.efi) is taken off its name
# in both records (gnomeos_path; its bytes are still judged), and only when a
# UKI was so renamed may the UKIs' directory's times move.  The source's
# record must have GNOMEOS_REQUIRED, a UKI and a staged image.  The raw
# partitions' bytes are judged on the dumps (`judge.py rawparts`), the boots
# by the gnomeos-* forms.
GNOMEOS_SOURCE = r"^boot/EFI/(org\.gnome\.os/shimx64\.efi|Linux/gnomeos_[^/]+\.efi)$"
GNOMEOS_KEPT = r"^boot(/.*)?$"
GNOMEOS_REQUIRED = ("boot/EFI/org.gnome.os/shimx64.efi", "boot/EFI/systemd/systemd-bootx64.efi", "etc/machine-id")
GNOMEOS_UKI_PATH = re.compile(r"^(boot/EFI/Linux/gnomeos_[^/+]+)\+\d+(?:-\d+)?(\.efi(?:\.extra\.d(?:/.*)?)?)$")
GNOMEOS_IMAGE = re.compile(r"^\.bko-holt/rawpart/[0-9A-Za-z-]+\.img$")
GNOMEOS_STAGE = [
    (r"^\.bko-holt/rawpart(/[0-9A-Za-z-]+\.img)?$", {"missing"},
     "the raw partitions' images, staged for the backup at /.bko-holt/rawpart (bko-holt rawpart-stage): load writes them back to "
     "their partitions, not as files, and leaves /.bko-holt out (their bytes: judge.py rawparts, on the dumps)"),
    (r"^\.bko-holt$", {"missing"}, "/.bko-holt, made in the source for the raw images' mount point: load leaves it out of the restore"),
]
GNOMEOS_RENAMED = (r"^boot/EFI/Linux$", {"mtime (dirs)", "atime (dirs)"},
                   "a UKI's boot counter renamed (systemd-boot, systemd-bless-boot) moves the UKIs' directory's times")


def gnomeos_path(p):
    """The path a GNOME OS tree's P is judged as: a UKI (and its addon
    directory) without its boot counter, gnomeos_V+L-D.efi as gnomeos_V.efi."""
    m = GNOMEOS_UKI_PATH.match(p)
    return m.group(1) + m.group(2) if m else p


def gnomeos_missing(before):
    """What the source's record BEFORE lacks that a GNOME OS restore is judged on."""
    out = [p for p in GNOMEOS_REQUIRED if before.get(p, {}).get("type") != "file"]
    if not any(re.match(r"^boot/EFI/Linux/gnomeos_[^/]+\.efi$", p) and e.get("type") == "file" for p, e in before.items()):
        out.append("boot/EFI/Linux/gnomeos_*.efi")
    if not any(GNOMEOS_IMAGE.match(p) and e.get("type") == "file" for p, e in before.items()):
        out.append(".bko-holt/rawpart/*.img (the staged raw partitions: ht1.sh's gnomeos_stage)")
    return out


GNOMEOS_SWAP_SIZE = re.compile(r"^(boot\.sysupdate\.gnomeos\.swap_files\.\d+|storage\.swaps\.\d+)\.size_bytes$")


def gnomeos_swap_files(d):
    """{loop device: backing file} of a flattened dump's
    boot.sysupdate.gnomeos.swap_files ({} for a dump that isn't GNOME OS's)."""
    out, i = {}, 0
    while f"boot.sysupdate.gnomeos.swap_files.{i}.device" in d:
        dev, f = d[f"boot.sysupdate.gnomeos.swap_files.{i}.device"], d.get(f"boot.sysupdate.gnomeos.swap_files.{i}.file")
        if isinstance(dev, str) and dev and isinstance(f, str) and f:
            out[dev] = f
        i += 1
    return out


def gnomeos_swap_why(k, a, b):
    """The dumps' form: why field K of the flattened dumps A (source) and B
    (restored) may differ, when it is the size of GNOME OS's swap file; None
    for any other field.  51.1-66 remakes /swap/default-swap at every boot,
    sized from that boot's RAM, and swaps on it through a loop device
    (gnome-os.md "What GN6 found"), so each live dump sees the size its own
    boot made (gn7a gnomeos51: 32768 bytes more on the restored boot of the
    same 8 GiB guest).  Only size_bytes, of a swap both dumps'
    boot.sysupdate.gnomeos.swap_files name as the same loop device and
    backing file: that entry's, and storage.swaps' entry for that loop
    device.  The rest of the swap is compared as ever; the file's bytes are
    judge.py fs's, the loop devices IGNORED's."""
    m = GNOMEOS_SWAP_SIZE.match(k)
    if not m or not all(isinstance(d.get(k), int) and not isinstance(d.get(k), bool) for d in (a, b)):
        return None
    files = gnomeos_swap_files(a)
    if not files or files != gnomeos_swap_files(b):
        return None
    p, dev = m.group(1), a.get(m.group(1) + ".device")
    if dev not in files or any(d.get(p + ".device") != dev for d in (a, b)):
        return None
    if p.startswith("storage.") and any(d.get(p + ".file") != f"/dev/{dev}" for d in (a, b)):
        return None
    if p.startswith("boot.") and any(d.get(p + ".file") != files[dev] for d in (a, b)):
        return None
    return ("GNOME OS remakes its swap file at every boot, sized from that boot's RAM (/swap/default-swap on a loop device: "
            "gnome-os.md, GN6), so its size is each boot's own; judge.py fs holds the restored file to the source's bytes")


# The smallest part of the source's size a remade initrd may have
# (gentoo_bls_initrd_why).
GENTOO_BLS_INITRD_MIN = 0.75


def gentoo_bls_initrd_why(k, src, dst):
    """The dumps' form: why field K of the dumps SRC and DST may differ, when
    it is the size of an initrd load remade on the ESP in Gentoo's bls layout
    (installkernel's, with systemd-boot); None for any other field.  dracut
    runs in the rescue chroot, so the image also takes in modules the rescue
    system had loaded (gentoo-sdboot, 2026-12-26: 65 KB more in 20 MB, mostly
    dm-multipath.ko and binfmt_misc.ko); the user accepted that on 2026-12-27
    (docs/design/gentoo-finish.md).

    Only for an entry load remakes, by the test of load/gentoo_bls.rs's
    gentoo_bls(), in both dumps: systemd-boot, layout bls, generator dracut,
    the entry's token the machine's (its entry token, else its machine ID),
    an initrd, and the kernel's modules installed.  Every other image comes
    back as it was, so its size is compared.  The rest of boot.gentoo.bls
    must be the same in both, entry by entry: a swapped or missing kernel
    can't hide behind a size.

    Both sizes must be there and above 0, and the restored one at least
    GENTOO_BLS_INITRD_MIN of the source's.  The same dracut configuration and
    modules make the restored image, so one that lost a quarter has lost
    something it needs.  There is no upper bound: what the rescue system has
    loaded only adds to the image."""
    m = re.fullmatch(r"boot\.gentoo\.bls\.kernels\.(\d+)\.initrd_bytes", k)
    if not m:
        return None
    kernels, rest = [], []
    for d in (src, dst):
        boot = d.get("boot") or {}
        initramfs, bls = boot.get("initramfs") or {}, (boot.get("gentoo") or {}).get("bls")
        if not bls or (boot.get("loader") or {}).get("name") != "systemd-boot" or initramfs.get("generator") != "dracut" \
                or (initramfs.get("installkernel") or {}).get("layout") != "bls":
            return None
        kernels.append(bls.get("kernels") or [])
        rest.append({**bls, "kernels": [{f: v for f, v in e.items() if f != "initrd_bytes"} for e in kernels[-1]]})
    if rest[0] != rest[1]:
        return None
    e = kernels[0][int(m.group(1))]
    token = rest[0].get("entry_token") or rest[0].get("machine_id")
    if not token or e.get("token") != token or not e.get("initrd") or e.get("modules_installed") is not True:
        return None
    va, vb = (ks[int(m.group(1))].get("initrd_bytes") for ks in kernels)
    if any(type(v) is not int or v <= 0 for v in (va, vb)) or vb < va * GENTOO_BLS_INITRD_MIN:
        return None
    return ("Gentoo's bls layout: load remakes this machine's initrds on the ESP with dracut in the rescue chroot, "
            "which adds modules the rescue system had loaded (gentoo-finish.md, GF5)")


# OpenRC's udev-trigger (Gentoo's; Artix carries it to dinit as
# /usr/lib/dinit/udev-trigger) writes /run/udev/rules.d/61-dev-root-link.rules
# at each boot, a SYMLINK+="root" for the device / is on, after udevd has
# started, and then runs `udevadm trigger` with no `udevadm control --reload`.
# udevd (systemd 262's udev-manager.c, manager_reload) looks for changed rules
# at most every 3 s, when it starts on queued events: an event that reached it
# less than 3 s before the file was written leaves the trigger's events on
# the old rules, and that boot has no /dev/root.  HoltTest2 artix-dinit
# t2h-20261214T1426-4f5b clementi: the source's boot had it, the restored
# boot (the same files: fsmeta 0 differences) lacked it; both boots of the
# cell's two earlier runs had it.  load writes nothing under /run, and what
# / is mounted from is compared in storage.mounts.
DEV_ROOT_LINKS = re.compile(r"^(storage\..+)\.links\.\d+$")


def dev_root_link_why(k, a, b):
    """The dumps' form: why field K of the flattened dumps A (source) and B
    (restored) may differ, when it is a links entry of the device mounted at
    / in both and the two link lists differ by /dev/root alone, which one
    boot's udev made and the other's didn't (DEV_ROOT_LINKS's comment); None
    otherwise."""
    m = DEV_ROOT_LINKS.match(k)
    if not m:
        return None
    p = m.group(1)
    if not all("/" in [v for x, v in d.items() if re.fullmatch(re.escape(p) + r"\.mounted_at\.\d+", x)] for d in (a, b)):
        return None
    la, lb = ([v for x, v in d.items() if re.fullmatch(re.escape(p) + r"\.links\.\d+", x)] for d in (a, b))
    if ("/dev/root" in la) == ("/dev/root" in lb):
        return None
    if sorted(x for x in la if x != "/dev/root") != sorted(x for x in lb if x != "/dev/root"):
        return None
    return ("/dev/root is udev's link from a rule OpenRC's udev-trigger (Artix's dinit too) writes under /run at each boot, "
            "racing udevd's 3-second rules check: one boot of the same files had it, the other didn't; nothing load restores")


# A GNOME OS boot's state, as ht1.sh's GNOMEOS_STATE prints it: one "KEY
# VALUE" line each, IMAGE_VERSION (/usr/lib/os-release), /usr's slot (its
# dm-verity device's slaves, "GPTNAME=PARTUUID" each, sorted), the command
# line's usrhash=, systemd-boot's LoaderEntrySelected, the UKIs on the ESP
# and /proc/cmdline.  ht1.sh boots the source's default and each other
# version (bootctl set-oneshot), then the restored disk alone the same way;
# `judge.py gnomeos-boot` holds each restored boot to the source's boot of
# that version (GN7: cells a and b).
GNOMEOS_BOOT_KEYS = ("image_version", "usr", "usrhash", "entry", "ukis", "cmdline")
GNOMEOS_VERSION = re.compile(r"^[0-9A-Za-z][0-9A-Za-z._~^-]*$")
GNOMEOS_UKI = re.compile(r"^gnomeos_([0-9A-Za-z][0-9A-Za-z._~^-]*?)(?:\+\d+(?:-\d+)?)?\.efi$")


def gnomeos_state(text):
    """A GNOME OS boot's state (GNOMEOS_STATE's lines) as KEY -> VALUE; the first of a key wins."""
    out = {}
    for line in text.splitlines():
        k, _, v = line.partition(" ")
        if k in GNOMEOS_BOOT_KEYS:
            out.setdefault(k, v.strip())
    return out


def gnomeos_version_key(v):
    """A version's sort key, newest last: its digit runs as numbers, other runs as text (51.1 < 51.1-66 < 51.2)."""
    return [(0, int(x), "") if x.isdigit() else (1, 0, x) for x in re.findall(r"\d+|[A-Za-z]+", v)]


def gnomeos_versions(state):
    """The versions with a UKI on the ESP (STATE's ukis), each once."""
    out = []
    for u in state.get("ukis", "").split():
        m = GNOMEOS_UKI.match(u)
        if not m:
            raise ValueError(f"a UKI that isn't gnomeos_VERSION.efi: {u}")
        if m.group(1) not in out:
            out.append(m.group(1))
    return out


def gnomeos_others(state):
    """The versions other than the booted one that have a UKI, newest first:
    the order ht1.sh boots them in by set-oneshot.  ValueError when STATE has
    no booted version or no UKI of it."""
    booted = state.get("image_version", "")
    if not GNOMEOS_VERSION.match(booted) or booted == "none":
        raise ValueError(f"no IMAGE_VERSION in the boot's state ({booted or 'none'})")
    vs = gnomeos_versions(state)
    if booted not in vs:
        raise ValueError(f"the booted {booted} has no UKI on the ESP ({state.get('ukis') or 'none'})")
    return sorted((v for v in vs if v != booted), key=gnomeos_version_key, reverse=True)


def gnomeos_oneshot(version, entries=None):
    """The command that boots VERSION's UKI once.  systemd-boot's entry ID is
    the UKI's file name without its boot counter, and a UKI of several
    profiles (GNOME OS 51's main and "Safe mode") is an entry each, the ones
    after the first with "@PROFILE" after it: with ENTRIES (`bootctl list
    --json=short`'s list) the ID is the one listed for VERSION's UKI's first
    profile, else gnomeos_VERSION.efi.  ValueError for anything but a
    version's characters, or an ID of others: it goes into a shell over SSH."""
    if not GNOMEOS_VERSION.match(str(version)):
        raise ValueError(f"not a GNOME OS version: {version!r}")
    want = f"gnomeos_{version}.efi"
    if entries is None:
        return f"bootctl set-oneshot {want}"
    ids = [str(e.get("id") or "") for e in entries if isinstance(e, dict)]
    mine = [i for i in ids if gnomeos_entry(i) == want]
    if not mine:
        raise ValueError(f"bootctl list has no entry of {want} ({', '.join(ids) or 'no entries'})")
    first = sorted(mine, key=lambda i: ("@" in i and not i.endswith("@0"), mine.index(i)))[0]
    if not re.fullmatch(r"[0-9A-Za-z._~^+@-]+", first):
        raise ValueError(f"not an entry ID to hand a shell: {first!r}")
    return f"bootctl set-oneshot {first}"


def gnomeos_entry(entry):
    """A systemd-boot entry ID as its UKI's file name: no "@PROFILE", no boot counter."""
    e = str(entry or "").split("@", 1)[0]
    return re.sub(r"\+\d+(?:-\d+)?(\.efi)$", r"\1", e)


def gnomeos_roothash_uuids(h):
    """The DPS PARTUUIDs of a /usr slot whose root hash is H (64 hex digits):
    the data partition's is its first 128 bits, the verity partition's its
    last 128 (systemd-repart; GN4's gnomeos-check).  None for no root hash."""
    if not re.fullmatch(r"[0-9a-fA-F]{64}", h or ""):
        return None
    h = h.lower()
    f = lambda x: f"{x[:8]}-{x[8:12]}-{x[12:16]}-{x[16:20]}-{x[20:32]}"
    return f(h[:32]), f(h[32:])


def gnomeos_boot_diffs(src, dst, version):
    """What makes the restored boot DST (a state) not the source's boot SRC of
    VERSION: SRC itself must be VERSION's boot (its IMAGE_VERSION, its entry
    VERSION's UKI, /usr on gnomeos_usr_VERSION and gnomeos_usr_v_VERSION
    whose PARTUUIDs are the halves of its usrhash=), and every
    GNOMEOS_BOOT_KEYS value the same."""
    out = []
    if src.get("image_version") != version:
        out.append(f"the source's boot of {version} says IMAGE_VERSION {src.get('image_version') or 'none'}")
    m = GNOMEOS_UKI.match(gnomeos_entry(src.get("entry")))
    if not m or m.group(1) != version:
        out.append(f"the source's boot of {version} booted the entry {src.get('entry') or 'none'}, not gnomeos_{version}.efi")
    usr = dict(x.split("=", 1) for x in src.get("usr", "").split() if "=" in x)
    uu = gnomeos_roothash_uuids(src.get("usrhash"))
    if uu is None:
        out.append(f"the source's boot of {version} has no usrhash= on its command line ({src.get('usrhash') or 'none'})")
    elif (usr.get(f"gnomeos_usr_{version}", "").lower(), usr.get(f"gnomeos_usr_v_{version}", "").lower()) != uu or len(usr) != 2:
        out.append(f"the source's boot of {version} has /usr on {src.get('usr') or 'nothing'}, not gnomeos_usr_{version}={uu[0]} "
                   f"and gnomeos_usr_v_{version}={uu[1]} (its usrhash= halves)")
    for k in GNOMEOS_BOOT_KEYS:
        if k not in src:
            out.append(f"{k}: missing on the source's boot")
        elif k not in dst:
            out.append(f"{k}: missing on the restored boot")
        elif src[k] != dst[k]:
            out.append(f"{k}: {src[k]!r} -> {dst[k]!r}")
    return out


def gnomeos_baseline(states):
    """What is wrong with the source's boots STATES (version -> state, the
    default's and each one set-oneshot booted): each must be its version's
    (gnomeos_boot_diffs against itself), all must list the same UKIs, and no
    two may have one usrhash= (each version its own slot)."""
    out = []
    for v, s in sorted(states.items()):
        out += gnomeos_boot_diffs(s, s, v)
    if len({s.get("ukis") for s in states.values()}) > 1:
        out.append("the boots list different UKIs: " + "; ".join(f"{v}: {s.get('ukis')}" for v, s in sorted(states.items())))
    seen = {}
    for v, s in sorted(states.items()):
        h = s.get("usrhash")
        if h in seen:
            out.append(f"{seen[h]} and {v} both booted usrhash={h}")
        seen.setdefault(h, v)
    return out


GNOMEOS_TPM_KEYS = re.compile(r"^(type|keyslots|tpm2[-_](pcrs|pcr-bank|pcrlock|pubkey[-_]pcrs|pin|primary-alg|policy-hash))$")


def gnomeos_pcrs_in(v):
    """The PCR numbers a JSON value names: each "pcr" (or "PCR") of an object anywhere in it."""
    out = set()
    stack = [v]
    while stack:
        x = stack.pop()
        if isinstance(x, dict):
            for k, y in x.items():
                if k.lower() == "pcr" and isinstance(y, int) and not isinstance(y, bool):
                    out.add(y)
                else:
                    stack.append(y)
        elif isinstance(x, list):
            stack.extend(x)
    return sorted(out)


def gnomeos_tpm_record(raw):
    """A TPM policy record from ht1.sh's GNOMEOS_TPM output RAW (its "== luks",
    "== pcrlock-json", "== credentials" and "== predict" sections): the
    LUKS2 header's token types; the systemd-tpm2 token's policy fields
    (GNOMEOS_TPM_KEYS, never its sealed blob); the PCRs pcrlock.json names
    and its SHA-256 (not its contents: an NV index's PIN, encrypted); the
    ESP's credentials, SHA-256 each; the PCRs systemd-pcrlock predict
    names.  Lines "KEY VALUE", as gnomeos_policy reads them.  A header may
    follow the last section's text on its line: a command whose output lacks
    a final newline (cryptsetup luksDump --dump-json-metadata's JSON, gn7a's
    "}== enroll"); that text stays the last section's."""
    import hashlib
    sec, cur = {}, None
    for line in raw.splitlines(keepends=True):
        m = re.match(r"^(.*?)== (luks|enroll|pcrlock-json|credentials|predict)\s*$", line)
        if m:
            if cur and m.group(1):
                sec[cur] += m.group(1) + "\n"
            cur = m.group(2)
            sec.setdefault(cur, "")
            continue
        if cur:
            sec[cur] += line
    out = []
    def loads(t):
        try:
            return json.loads(t)
        except ValueError:
            return None
    luks = loads(sec.get("luks", ""))
    toks = [t for t in (luks.get("tokens") or {}).values() if isinstance(t, dict)] if isinstance(luks, dict) else []
    # (Without cryptsetup: the token types systemd-cryptenroll's list of
    # slots implies, "SLOT TYPE" lines: recovery, tpm2, fido2, pkcs11.)
    enrolled = sorted(f"systemd-{m.group(1)}" for m in re.finditer(r"(?m)^\s*\d+\s+(recovery|tpm2|fido2|pkcs11)\s*$", sec.get("enroll", "")))
    if isinstance(luks, dict):
        out.append("tokens " + " ".join(sorted(str(t.get("type")) for t in toks)))
    elif enrolled:
        out.append("tokens " + " ".join(enrolled))
    else:
        out.append("tokens unread (no LUKS2 JSON from cryptsetup luksDump --dump-json-metadata, nor systemd-cryptenroll's list)")
    for t in toks:
        if t.get("type") == "systemd-tpm2":
            out.append("tpm2-token " + json.dumps({k: v for k, v in sorted(t.items()) if GNOMEOS_TPM_KEYS.match(k)}, sort_keys=True))
    lock = loads(sec.get("pcrlock-json", ""))
    if lock is None:
        out.append(f"pcrlock-json none ({' '.join(sec.get('pcrlock-json', '').split())[:200] or 'no section'})")
    else:
        out.append("pcrlock-json-pcrs " + json.dumps(gnomeos_pcrs_in(lock)))
        out.append("pcrlock-json-sha256 " + hashlib.sha256(sec["pcrlock-json"].encode()).hexdigest())
    for line in sec.get("credentials", "").splitlines():
        m = re.match(r"^([0-9a-f]{64})\s+\*?(\S+)$", line)
        if m:
            out.append(f"credential {m.group(2).rsplit('/', 1)[-1]} {m.group(1)}")
    if not any(x.startswith("credential ") for x in out):
        out.append(f"credentials none ({' '.join(sec.get('credentials', '').split())[:200] or 'no section'})")
    pred = loads(sec.get("predict", ""))
    out.append("predict-pcrs " + (json.dumps(gnomeos_pcrs_in(pred)) if pred is not None
                                  else f"not read ({' '.join(sec.get('predict', '').split())[:200] or 'no section'})"))
    return out


def gnomeos_policy(text):
    """One line from a TPM policy record (ht1.sh's GNOMEOS_TPM_PY): the PCRs
    each part of the systemd-tpm2 token's policy binds, and whether PCR 5
    (the GPT, which a grown root changes) is among them.  The token's keys
    are taken with "-" or "_" (systemd writes tpm2-pcrs, tpm2_pcrlock and
    tpm2_pubkey_pcrs), pcrlock.json's PCRs as the recorder found them."""
    tok = lock = pred = None
    for line in text.splitlines():
        k, _, v = line.partition(" ")
        try:
            if k == "tpm2-token" and tok is None:
                tok = {a.replace("_", "-"): b for a, b in json.loads(v).items()}
            elif k == "pcrlock-json-pcrs" and lock is None:
                lock = json.loads(v)
            elif k == "predict-pcrs" and pred is None and v.startswith("["):
                pred = json.loads(v)
        except (ValueError, AttributeError):
            pass
    if tok is None:
        return "no systemd-tpm2 token recorded"
    fmt = lambda xs: " ".join(str(x) for x in xs) if xs else "none"
    pcrs, signed, uses = tok.get("tpm2-pcrs") or [], tok.get("tpm2-pubkey-pcrs") or [], bool(tok.get("tpm2-pcrlock"))
    held = set(pcrs) | set(signed) | (set(lock or []) if uses else set())
    if uses and lock is None:
        five = "may be in the policy (pcrlock.json's PCRs unread)" if 5 not in held else "is in the policy"
    else:
        five = "is in the policy" if 5 in held else "is not in the policy"
    return (f"PCR 5 {five}: the token binds PCRs {fmt(pcrs)}, a signed policy over {fmt(signed)}, pcrlock {str(uses).lower()}"
            f"{' with pcrlock.json' + chr(39) + 's PCRs ' + fmt(lock) if uses and lock is not None else ''}"
            f"; systemd-pcrlock predict: {fmt(pred) if pred is not None else 'not read'}")


def judge_gnomeos(args):
    """judge.py gnomeos-others STATE | gnomeos-oneshot VERSION [BOOTCTL-LIST.json] |
    gnomeos-baseline VERSION=STATE... | gnomeos-boot SOURCE_STATE RESTORED_STATE VERSION |
    gnomeos-tpm RAW.txt | gnomeos-policy TPM-POLICY.txt."""
    def read(p):
        with open(p) as f:
            return gnomeos_state(f.read())
    what = args[0]
    try:
        if what == "gnomeos-others":
            for v in gnomeos_others(read(args[1])):
                print(v)
            sys.exit(0)
        if what == "gnomeos-oneshot":
            entries = None
            if len(args) > 2:
                with open(args[2]) as f:
                    entries = json.load(f)
                if not isinstance(entries, list):
                    raise ValueError(f"{args[2]}: not bootctl list --json's list")
            print(gnomeos_oneshot(args[1], entries))
            sys.exit(0)
    except (ValueError, OSError) as e:
        sys.exit(f"judge.py {what}: {e}")
    if what == "gnomeos-baseline":
        bad = gnomeos_baseline({a.split("=", 1)[0]: read(a.split("=", 1)[1]) for a in args[1:]})
        for b in bad:
            print(f"DIFF {b}")
        print(f"{len(bad)} problems; {len(args) - 1} boots: " + ", ".join(a.split("=", 1)[0] for a in args[1:]))
        sys.exit(1 if bad else 0)
    if what == "gnomeos-boot":
        bad = gnomeos_boot_diffs(read(args[1]), read(args[2]), args[3])
        for b in bad:
            print(f"DIFF {b}")
        print(f"{len(bad)} differences; {args[3]}: " + ", ".join(GNOMEOS_BOOT_KEYS))
        sys.exit(1 if bad else 0)
    if what == "gnomeos-tpm":
        with open(args[1], errors="replace") as f:
            print("\n".join(gnomeos_tpm_record(f.read())))
        sys.exit(0)
    if what == "gnomeos-policy":
        with open(args[1]) as f:
            print(gnomeos_policy(f.read()))
        sys.exit(0)
    sys.exit(f"judge.py: no such form {what}")


# A SteamOS 3 source (docs/design/steamos.md, S7): vm-mount's tree is the
# booted slot's rootfs at /, its var at var, its efi at efi, the ESP at esp,
# home at home, and the other slot's three at var/mnt, var/mnt/var and
# var/mnt/efi.  The rules are bs1-manifest's STEAMOS_* (BackShot1's), as
# regular expressions; judge-test.py holds the two to one another.
#   - STEAMOS_KEPT: both rootfs trees whole (steamos_strict there: all but
#     var/, home/, efi/ and esp/, and under var/mnt/ all but var/ and efi/),
#     each efi's GRUB and partsets, and steamcl, its fallback copy, its
#     version and its flag files on the ESP (vfat: case aside).  Nothing
#     excuses a difference there but btrfs's own no-compress mark
#     (steamos_flags_why), and what judge_fs excuses of every archiver (a
#     socket, a link no archiver remakes): that is the test that load
#     regenerated nothing (no initramfs, grub-install, update-grub or chroot).
#   - STEAMOS_EXPECTED: all else that may differ, the rest of var, home, efi
#     and esp being held to the source's record too.  The record is made
#     before the restored disk boots, so bs1-manifest's per-boot churn (its
#     STEAMOS_EXPECTED, STEAMOS_CONF_KEYS) has no place here: only what load
#     itself writes, its STEAMOS_ADDED.
#   - the /etc overlays' trusted.overlay.origin, which load rewrites to the
#     restored lower's file handles: judged by what each names in its own
#     tree, not excused (steamos_origins_judge).
#   - STEAMOS_REQUIRED and STEAMOS_GLOBS: what the source's record must have,
#     so that a tree mounted without a slot or an ESP can't pass.
STEAMOS_SOURCE = "usr/lib/steamos-atomupd/client.conf"
STEAMOS_KEPT = (r"^(?!(var|home|efi|esp)(/|$))"
                r"|^var/mnt(?!/(var|efi)(/|$))(/|$)"
                r"|^(var/mnt/)?efi/(?i:EFI/steamos/(grubx64\.efi|grub\.cfg)|SteamOS/partsets/.+)$"
                r"|^esp/(?i:efi/boot/bootx64\.efi|efi/steamos/(steamcl\.efi|steamcl-(version|restricted|verbose|menu|nvram-debug)))$")
STEAMOS_EXPECTED = [
    (r"^home/\.steamos/offload/var/log/bko-holt(/[^/]+)?$", {"extra"},
     "load's own log (/var/log/bko-holt): /var/log is home's .steamos/offload/var/log on SteamOS"),
    (r"^home/\.steamos/offload/var/log$", {"mtime (dirs)", "atime (dirs)"}, "load makes its log's directory there"),
]
STEAMOS_REQUIRED = (STEAMOS_SOURCE, "var/mnt/" + STEAMOS_SOURCE)
# (A regex, case aside where vfat's, and what it is called in the report.)
STEAMOS_GLOBS = tuple((r, name) for top in ("", "var/mnt/") for r, name in (
    (rf"^{top}boot/vmlinuz-[^/]+$", f"{top}boot/vmlinuz-*"),
    (rf"^{top}boot/initramfs-[^/]+\.img$", f"{top}boot/initramfs-*.img"),
    (rf"^{top}efi/(?i:EFI/steamos/grubx64\.efi)$", f"{top}efi/EFI/steamos/grubx64.efi"),
    (rf"^{top}efi/(?i:EFI/steamos/grub\.cfg)$", f"{top}efi/EFI/steamos/grub.cfg"),
    *((rf"^{top}efi/(?i:SteamOS/partsets/{p})$", f"{top}efi/SteamOS/partsets/{p}") for p in ("all", "self", "other", "shared", "A", "B")))) + (
    (r"^esp/(?i:efi/steamos/steamcl\.efi)$", "esp/efi/steamos/steamcl.efi"),
    (r"^esp/(?i:efi/boot/bootx64\.efi)$", "esp/efi/boot/bootx64.efi"),
    (r"^esp/(?i:SteamOS/conf/A\.conf)$", "esp/SteamOS/conf/A.conf"),
    (r"^esp/(?i:SteamOS/conf/B\.conf)$", "esp/SteamOS/conf/B.conf"))
STEAMOS_ORIGIN = "trusted.overlay.origin"


def steamos_is(before):
    """Whether the record BEFORE is of a SteamOS 3 tree (STEAMOS_SOURCE)."""
    return before.get(STEAMOS_SOURCE, {}).get("type") == "file"


def steamos_flags_why(kind, p, before, after):
    """Why the inode flags of P, a file of a SteamOS rootfs, may differ: its
    records BEFORE and AFTER show btrfs's no-compress mark (m, FS_NOCOMP_FL)
    on one side and c (FS_COMPR_FL) on the other, no other flag, and the
    same btrfs.compression property.  None for anything else.  The kernel
    (btrfs_inode_flags_to_fsflags) shows m in c's place, and sets it itself
    on a file whose data didn't compress, unless compress-force is on: Valve's
    images have it on 609 files of both slots (firmware already zstd's), all
    with the property, and load writes both rootfs with compress-force=zstd."""
    b, a = before.get(p) or {}, after.get(p) or {}
    prop = (b.get("xattrs") or {}).get("btrfs.compression")
    if kind != "inode flags" or not (b.get("type") == a.get("type") == "file" and b.get("btrfs") and a.get("btrfs")):
        return None
    if not prop or prop != (a.get("xattrs") or {}).get("btrfs.compression"):
        return None
    if {x.get("flags", 0) & ~0x1000 for x in (b, a)} != {0x400, 0x4}:
        return None
    return ("btrfs's own no-compress mark, shown in place of c: its heuristic sets it where data didn't compress, and load writes both rootfs "
            "with compress-force=zstd, which sets none; the file's compression property is the same")


def steamos_missing(before):
    """What a SteamOS source's record lacks of STEAMOS_REQUIRED and
    STEAMOS_GLOBS, and of each slot's manifest (its /etc one, a file or a
    link to it)."""
    out = [p for p in STEAMOS_REQUIRED if before.get(p, {}).get("type") != "file"]
    out += [p for p in ("etc/steamos-atomupd/manifest.json", "var/mnt/etc/steamos-atomupd/manifest.json")
            if before.get(p, {}).get("type") not in ("file", "symlink")]
    return out + [name for r, name in STEAMOS_GLOBS if not any(re.search(r, p) and m.get("type") == "file" for p, m in before.items())]


@functools.cache
def bs1_manifest():
    """BackShot1's bs1-manifest as a module (testvm/realworld/backshot1/, a
    script with no .py): its overlay origin marks and their rules, which
    load's own checks were reviewed against (docs/design/steamos.md)."""
    import importlib.machinery
    import importlib.util
    import os
    p = os.path.join(os.path.dirname(os.path.realpath(__file__)), "..", "realworld", "backshot1", "bs1-manifest")
    loader = importlib.machinery.SourceFileLoader("bs1_manifest", os.path.normpath(p))
    m = importlib.util.module_from_spec(importlib.util.spec_from_loader("bs1_manifest", loader))
    keep, sys.dont_write_bytecode = sys.dont_write_bytecode, True   # (no bs1-manifestc beside it)
    try:
        loader.exec_module(m)
    finally:
        sys.dont_write_bytecode = keep
    return m


def steamos_origins(tree, layout=None):
    """{path: [origin in hex, its mark]} for both slots' /etc upper roots and
    every entry below them with a trusted.overlay.origin in TREE (vm-mount's,
    read as root): what it names there (bs1-manifest's ovl_origin_mark and
    ovl_entry_mark; LAYOUT, the source's dump, tells an entry copied up after
    the dump from one it saw).  An upper root with none: ["", "none"]."""
    import os
    bm = bs1_manifest()
    ctx = bm.OvlCtx(bm.ovl_layout_pairs(layout), bm.ovl_layout_seen(layout))

    def value(p):
        try:
            return os.getxattr(p, STEAMOS_ORIGIN, follow_symlinks=False).hex()
        except OSError:
            return ""

    def fail(e):
        raise e
    out = {}
    for top, lower in bm.STEAMOS_UPPER_ROOTS.items():
        root, etc = os.path.join(tree, top), os.path.join(tree, lower)
        if not os.path.isdir(root) or not os.path.isdir(etc):
            raise ValueError(f"no {top if not os.path.isdir(root) else lower} in {tree}")
        out[top] = [value(root), bm.ovl_origin_mark(root, etc, etc)]
        for d, dirs, files in os.walk(root, onerror=fail):
            for n in dirs + files:
                p = os.path.join(d, n)
                v = value(p)
                if v:
                    rel = os.path.relpath(p, tree)
                    out[rel] = [v, bm.ovl_entry_mark(tree, rel, ctx) or "unmarked"]
    return out


def steamos_origins_judge(before, after, so, do):
    """(bad, ok): the /etc overlays' origins, SO and DO steamos_origins's of
    the source and the restored tree, BEFORE and AFTER their fsmeta records.
    BAD: {path: why}; OK: {path: why}, the paths whose only trusted.*
    difference may be that origin.  Every origin in either is judged, the
    unchanged too (one kept byte for byte names another inode, or none, once
    the restore has made them all anew):
      - an upper root must name its own tree's lower /etc on both sides
        (else the slot's overlay doesn't mount: ESTALE), or have no origin
        on both;
      - an entry must name its own lower file on both sides, load's rewrite
        (bs1-manifest's steamos_origin_rewritten), or be one load had no
        proof to rewrite by, kept, that names nothing now
        (steamos_origin_kept), or have the same origin and mark.
    The origins must also be the records', so that neither is of another
    tree."""
    bm = bs1_manifest()
    roots = set(bm.STEAMOS_UPPER_ROOTS)
    bad, ok = {}, {}

    def row(v, mark):
        pairs = "-" if not v else f"{STEAMOS_ORIGIN}={base64.b64encode(bytes.fromhex(v)).decode()}"
        return [""] * 6 + [bm.with_mark(pairs, mark)]

    def recorded(rec):
        return {p: e["xattrs"][STEAMOS_ORIGIN] for p, e in rec.items()
                if any(p == t or p.startswith(t + "/") for t in roots) and (e.get("xattrs") or {}).get(STEAMOS_ORIGIN)}
    for who, o, rec in (("source", so, recorded(before)), ("restored", do, recorded(after))):
        for p in sorted(roots - set(o)):
            bad[p] = f"the {who} tree's origins have no such upper root"
        for p in sorted(p for p in set(rec) | set(o) if rec.get(p, "") != (o.get(p) or [""])[0]):
            bad.setdefault(p, f"its {who} origin isn't the {who} record's")
    for p in sorted((set(so) | set(do)) - set(bad)):
        if p not in so or p not in do:
            bad[p] = f"an origin on the {'source' if p in so else 'restored tree'} alone"
            continue
        (va, ma), (vb, mb) = so[p], do[p]
        if p in roots:
            if ma == mb == "none":
                ok[p] = "no origin, as on the source"
            elif ma == mb and ma in bm.OVL_LOWER_MARKS:
                ok[p] = "names the restored lower /etc, as the source's named its own (load's rewrite)"
            else:
                bad[p] = f"an upper root's origin: names {ma!r} on the source, {mb!r} restored"
        elif (va, ma) == (vb, mb):
            ok[p] = "the same origin, naming the same"
        elif bm.steamos_origin_kept(p, row(va, ma), row(vb, mb)):
            ok[p] = "kept, and names no inode now (the kernel's \"origin unknown\"): one the dump had no pair for"
        elif bm.steamos_origin_rewritten(p, row(va, ma), row(vb, mb)):
            ok[p] = "names its own restored lower file, as the source's did (load's rewrite)"
        else:
            bad[p] = f"names {ma!r} on the source, {mb!r} restored"
    return bad, ok


# Why a restored dump may have left a copied-up entry unpaired (holt's
# ovlorigin.rs, Why::code) once the running system put another file in its
# place: the new file came with another file's origin, or one whose lower
# file or path isn't there.  The other codes (lookup-failed, other-uuid,
# other-flags, not-ovl-fb) are a lower that can't be read or isn't the one
# the origin names, or a damaged origin: no file's replacement gives them.
STEAMOS_REPLACED_WHY = ("other-file", "no-lower-file", "other-type", "no-lower-path")
# How many of the booted slot's paired entries the restored system may have
# changed between its boot and its dump.  Three: the files cupsd rotates that
# the guest's dump pairs (cups/classes.conf, printers.conf and
# subscriptions.conf.O, of 17 entries; most others are directories, which
# nothing replaces).  More is an overlay or a dump gone wrong.
STEAMOS_CHANGED_MAX = 3


def steamos_record(path):
    """steamos-origins' record at PATH; None, said in a line, when it is
    missing or isn't one (it then excuses nothing)."""
    try:
        rec = load_json(path)
        if isinstance(rec, dict):
            return rec
        why = "not a JSON object"
    except (OSError, ValueError, EOFError) as e:
        why = str(e)
    print(f"no record of the /etc overlays' origins, so it excuses nothing: {path}: {why}")
    return None


def steamos_record_row(rec, path=None):
    """[origin in hex, its mark] in REC (steamos_origins' record, or None) of
    PATH (a dump's etc_origins path, or its "hex:" form) below the booted
    slot's /etc upper, or of that upper root itself; None when REC has none."""
    import os
    top = next(iter(bs1_manifest().STEAMOS_UPPER_ROOTS))
    if path is not None and path.startswith("hex:"):
        path = os.fsdecode(bytes.fromhex(path[len("hex:"):]))
    return (rec or {}).get(top if path is None else f"{top}/{path}")


def steamos_names_lower(row):
    """Whether ROW (steamos_record_row's) has an origin that names its own lower file."""
    return isinstance(row, list) and len(row) == 2 and bool(row[0]) and row[1] in bs1_manifest().OVL_LOWER_MARKS


def steamos_stale(pairs, disk, preboot):
    """Those of PAIRS ({path: origin}, the source's dump's for the booted
    slot) that the source changed after its dump and the restore has as the
    source's disk had them: DISK (steamos_origins' record of the source's
    disk after its shutdown) has no origin there, or another, and PREBOOT
    (the restored tree's before its first boot) has the same row, or none,
    too.  Nothing unless both records can tell "no origin" from "not read":
    each has the upper root's origin, naming its lower /etc, and DISK has at
    least one pair as the dump does (so it is of that slot)."""
    if not all(steamos_names_lower(steamos_record_row(r)) for r in (disk, preboot)):
        return set()
    rows = {p: steamos_record_row(disk, p) for p, o in pairs.items() if o}
    has = {p: r[0] for p, r in rows.items() if isinstance(r, list) and len(r) == 2}
    if not any(has[p] == pairs[p] for p in has):
        return set()
    return {p for p, r in rows.items() if (r is None or p in has and has[p] != pairs[p]) and r == steamos_record_row(preboot, p)}


def steamos_dump_judge(src, dst, preboot=None, disk=None):
    """(bad, notes): the two dumps' boot.steamos fields that can't be the
    same, judged and taken out of both, the rest left for the comparison of
    every field:
      - the booted slot's boot record: boot-count and boot-time, and the time
        in its comment, are each boot's (steamcl and bootconf boot-ok); its
        words, boot-attempts, boot-other and the rest are compared, as is the
        other slot's whole record, which no boot of this one writes;
      - slots[].etc_handle and etc_origins[].origin: file handles of inodes
        the restore made anew (judge.py fs judges what each names); the paths
        and their lower paths must be the source's, but for entries the
        booted slot copied up after the source's dump, and for paired ones of
        the booted slot that are gone or replaced in the restored dump (left
        unpaired there only for a STEAMOS_REPLACED_WHY):
          - that the source changed after its dump, by DISK, its disk's
            origins after its shutdown, and PREBOOT, the restored tree's
            before its first boot (steamos_stale);
          - that the restored system changed between its boot and its dump:
            PREBOOT has them naming their own lower file.  At most
            STEAMOS_CHANGED_MAX entries may have changed so, and not all;
      - when the dump's walk started, and compsize's sizes (how the kernel's
        zstd and the extents fell out as load wrote the rootfs, whose files
        judge.py fs compares)."""
    s, d = ((x.get("boot") or {}).get("steamos") for x in (src, dst))
    if not isinstance(s, dict) or not isinstance(d, dict):
        return [], []
    bad, notes = [], []
    me = s.get("self")
    cs, cd = (((x.get("esp") or {}).get("confs") or {}).get(me) for x in (s, d))
    if isinstance(cs, dict) and isinstance(cd, dict) and me == d.get("self"):
        for k in ("boot-count", "boot-time"):
            if cs.get(k) and cd.get(k) and cs[k] != cd[k]:
                notes.append(f"{me}.conf's {k}: {cs[k]} -> {cd[k]}")
                cs[k] = cd[k] = "(each boot's own)"
        for c in (cs, cd):
            if isinstance(c.get("comment"), str):
                c["comment"] = re.sub(r"^\[\d{4}-\d\d-\d\d \d\d:\d\d:\d\d [+-]\d{4}\] ", "[TIME] ", c["comment"])

    def slots(x):
        return {y.get("slot"): y for y in x.get("slots") or [] if isinstance(y, dict)}

    def paths(items, field):
        return {str(i.get("path") or f"hex:{i.get('path_hex')}"): i.get(field) or i.get(f"{field}_hex") for i in items if isinstance(i, dict)}
    for name in sorted(set(slots(s)) & set(slots(d)), key=str):
        a, b = slots(s)[name], slots(d)[name]
        for k in ("etc_handle", "etc_origins_walk_started"):
            if a.get(k) and b.get(k) and a[k] != b[k]:
                notes.append(f"slot {name}'s {k}, anew")
                a[k] = b[k] = "(anew)"
        ca, cb = a.get("compsize"), b.get("compsize")
        if isinstance(ca, dict) and isinstance(cb, dict) and set(ca) == set(cb) and ca != cb:
            notes.append(f"slot {name}'s compsize: {ca.get('disk_bytes')} -> {cb.get('disk_bytes')} bytes on disk, of {ca.get('referenced_bytes')} -> {cb.get('referenced_bytes')}")
            a["compsize"] = b["compsize"] = "(how the extents fell out)"
        la, lb = a.get("etc_origins"), b.get("etc_origins")
        ua, ub = a.get("etc_origins_seen_unpaired"), b.get("etc_origins_seen_unpaired")
        if not all(isinstance(x, list) for x in (la, lb, ua, ub)):
            continue
        pa, pb = paths(la, "lower"), paths(lb, "lower")
        na, nb = paths(ua, "why"), paths(ub, "why")
        changed = [p for p in sorted(pa) if pa[p] != pb.get(p)]
        stale, since = [], []
        if name == me == d.get("self"):
            found = steamos_stale(paths(la, "origin"), disk, preboot)
            may = [p for p in changed if p not in nb or nb[p] in STEAMOS_REPLACED_WHY]
            stale = [p for p in may if p in found]
            since = [p for p in may if p not in found and steamos_names_lower(steamos_record_row(preboot, p))]
            # (The stale ones aside: the disks' records show those.)
            n, of = len(changed) - len(stale), len(pa) - len(stale)
            if since and (n > STEAMOS_CHANGED_MAX or n == of):
                bad.append(f"slot {name}: {n} of {of} paired /etc entries gone or replaced, more than the restored system's own doing "
                           f"(at most {STEAMOS_CHANGED_MAX}, and not all)")
                since = []
        if stale:
            notes.append(f"slot {name}: {len(stale)} paired /etc entries the source changed after its dump (its disk's record), "
                         f"restored as its disk had them: {', '.join(stale)}")
        if since:
            notes.append(f"slot {name}: {len(since)} paired /etc entries restored right (the record before the restored disk's first boot), "
                         f"gone or replaced since by the restored system: {', '.join(since)}")
        for p in sorted(set(pa) - set(since) - set(stale)):
            if p not in pb:
                bad.append(f"slot {name}: /etc's copied-up {p} was paired with its lower file on the source, and isn't restored"
                           + (f" (it has an origin there, unpaired: {nb[p]})" if p in nb else ""))
            elif pa[p] != pb[p]:
                bad.append(f"slot {name}: /etc's copied-up {p}: its lower file {pa[p]} -> {pb[p]}")
        new = sorted((set(pb) | set(nb)) - set(pa) - set(na))
        if new and name == me:
            notes.append(f"slot {name}: {len(new)} /etc entries copied up since the source's dump: {', '.join(new[:6])}")
        elif new:
            bad.append(f"slot {name}: {len(new)} /etc entries with an origin the source's dump hadn't, and it hasn't booted since: {', '.join(new[:6])}")
        for p in sorted(set(na) - set(nb)):
            bad.append(f"slot {name}: /etc's copied-up {p} had an origin with no pair on the source ({na[p]}), and is {'paired' if p in pb else 'gone'} restored")
        notes.append(f"slot {name}: {len(pa) - len(since) - len(stale)} /etc origins paired with the source's lower files, as restored")
        for x in (a, b):
            for k in ("etc_origins", "etc_origins_seen_unpaired", "etc_origins_unpaired"):
                x.pop(k, None)
    return bad, notes


# A SteamOS boot's state, as ht1.sh's STEAMOS_STATE prints it: one "KEY
# VALUE" line each.  slot (bootconf's this-image), root (/'s GPT name and
# PARTUUID), ro (its btrfs ro property), build (manifest.json's buildid,
# version and variant), bko-slot (the guest's own mark in each slot's /etc),
# boot-unit (the unit that marks the boot good, its Result), boot-attempts
# (the slot's record on the ESP after it), cmdline, and "file:PATH SHA256" for
# GRUB and the partsets on the slot's /efi and steamcl's files on /esp.  ht1.sh boots
# the source's default slot, the other by `--reboot-other` and the default
# again, then the restored disk the same way, each in one QEMU;
# `judge.py steamos-boot` holds each restored boot to the source's of that slot.
STEAMOS_BOOT_KEYS = ("slot", "root", "ro", "build", "bko-slot", "boot-unit", "boot-attempts", "cmdline")
STEAMOS_BOOT_FILES = ("file:/efi/EFI/steamos/grub.cfg", "file:/efi/EFI/steamos/grubx64.efi", "file:/efi/SteamOS/partsets/all",
                      "file:/efi/SteamOS/partsets/self", "file:/efi/SteamOS/partsets/other",
                      "file:/esp/efi/steamos/steamcl.efi", "file:/esp/efi/boot/bootx64.efi")


def steamos_state(text):
    """A SteamOS boot's state (STEAMOS_STATE's lines) as KEY -> VALUE; the first of a key wins."""
    out = {}
    for line in text.splitlines():
        k, _, v = line.partition(" ")
        if k in STEAMOS_BOOT_KEYS or k.startswith("file:/"):
            out.setdefault(k, v.strip())
    return out


def steamos_boot_bad(s, slot):
    """What makes the state S no good boot of SLOT, whatever it is compared with."""
    out = [f"{k}: missing" for k in STEAMOS_BOOT_KEYS if not s.get(k)]
    out += [f"{k}: {s.get(k) or 'missing'}" for k in STEAMOS_BOOT_FILES if not re.fullmatch(r"[0-9a-f]{64}", s.get(k, ""))]
    if s.get("slot") != slot:
        out.append(f"this-image says {s.get('slot') or 'nothing'}, not {slot}")
    if not re.fullmatch(rf"rootfs-{re.escape(slot)} [0-9a-f-]{{36}}", s.get("root", "")):
        out.append(f"/ is on {s.get('root') or 'nothing'}, not rootfs-{slot}")
    if s.get("ro") != "true":
        out.append(f"/'s btrfs ro property is {s.get('ro') or 'unread'}, not true")
    if not re.fullmatch(r"(holo|steamos)-boot\.service success", s.get("boot-unit", "")):
        out.append(f"the boot wasn't marked good: {s.get('boot-unit') or 'no unit'}")
    if s.get("boot-attempts") != "0":
        out.append(f"boot-attempts is {s.get('boot-attempts') or 'unread'}, not 0")
    if not re.fullmatch(r"[0-9][0-9.]* \S+ \S+", s.get("build", "")):
        out.append(f"build {s.get('build') or 'unread'}: not a buildid, a version and a variant")
    return out


def steamos_slots(state):
    """(the booted slot, the other) of STATE.  ValueError when it names none."""
    s = state.get("slot", "")
    if s not in ("A", "B"):
        raise ValueError(f"no slot in the boot's state (this-image: {s or 'nothing'})")
    return s, "B" if s == "A" else "A"


def steamos_boot_diffs(src, dst, slot):
    """What makes the restored boot DST (a state) not the source's boot SRC
    of SLOT: each must be a good boot of SLOT, and every value the same."""
    out = [f"the source's boot of {slot}: {b}" for b in steamos_boot_bad(src, slot)]
    out += [f"the restored boot of {slot}: {b}" for b in steamos_boot_bad(dst, slot)]
    for k in sorted(set(src) | set(dst), key=lambda k: (k.startswith("file:"), k)):
        if src.get(k) != dst.get(k):
            out.append(f"{k}: {src.get(k, '<absent>')!r} -> {dst.get(k, '<absent>')!r}")
    return out


def steamos_baseline(states):
    """What is wrong with the source's boots STATES (slot -> state): each a
    good boot of its slot, both slots there, and with a root, a build, a
    /etc/bko-slot and a command line of its own (so that a restored boot of
    one can't pass for the other), and one steamcl."""
    out = [f"{slot}: {b}" for slot, s in sorted(states.items()) for b in steamos_boot_bad(s, slot)]
    if sorted(states) != ["A", "B"]:
        out.append(f"the source booted {' and '.join(sorted(states)) or 'nothing'}, not both A and B")
        return out
    a, b = states["A"], states["B"]
    for k in ("root", "build", "bko-slot", "cmdline"):
        if a.get(k) == b.get(k):
            out.append(f"both slots have {k} {a.get(k)!r}")
    for k in sorted(k for k in set(a) | set(b) if k.startswith("file:/esp/") and a.get(k) != b.get(k)):
        out.append(f"{k}: {a.get(k, '<absent>')!r} in A's boot, {b.get(k, '<absent>')!r} in B's")
    return out


def judge_steamos(args):
    """judge.py steamos-slots STATE | steamos-baseline SLOT=STATE... |
    steamos-boot SOURCE_STATE RESTORED_STATE SLOT | steamos-origins TREE [SRC.json]."""
    def read(p):
        with open(p, errors="replace") as f:
            return steamos_state(f.read())
    what = args[0]
    if what == "steamos-slots":
        try:
            print(*steamos_slots(read(args[1])))
        except (ValueError, OSError) as e:
            sys.exit(f"judge.py {what}: {e}")
        sys.exit(0)
    if what == "steamos-origins":
        try:
            json.dump(steamos_origins(args[1], load_json(args[2]) if len(args) > 2 else None), sys.stdout, indent=0, sort_keys=True)
        except (ValueError, OSError) as e:
            sys.exit(f"judge.py {what}: {e}")
        print()
        sys.exit(0)
    if what == "steamos-baseline":
        bad = steamos_baseline({a.split("=", 1)[0]: read(a.split("=", 1)[1]) for a in args[1:]})
        for b in bad:
            print(f"DIFF {b}")
        print(f"{len(bad)} problems; {len(args) - 1} boots: " + ", ".join(a.split("=", 1)[0] for a in args[1:]))
        sys.exit(1 if bad else 0)
    if what == "steamos-boot":
        bad = steamos_boot_diffs(read(args[1]), read(args[2]), args[3])
        for b in bad:
            print(f"DIFF {b}")
        print(f"{len(bad)} differences; {args[3]}: " + ", ".join(STEAMOS_BOOT_KEYS) + ", GRUB, the partsets and steamcl")
        sys.exit(1 if bad else 0)
    sys.exit(f"judge.py: no such form {what}")


def rawpart_rows(d):
    """A dump's raw partitions (GN3's storage.disks[].partitions[].raw_partition),
    by PARTUUID (lower case): (partition, GPT name, type, raw_partition)."""
    out = {}
    for disk in (d.get("storage") or {}).get("disks") or []:
        for p in disk.get("partitions") or []:
            r = p.get("raw_partition")
            if isinstance(r, dict):
                out[str(p.get("uuid") or "").lower()] = (p.get("name"), p.get("partlabel"), str(p.get("type") or "").lower(), r)
    return out


def rawpart_diffs(src, dst):
    """The raw partitions of the dumps SRC and DST (judge.py rawparts): each of
    the source's must be in the restored dump under its PARTUUID, with its GPT
    name, type and partition, and raw_partition's image, size_bytes, empty and
    sha256 the source's: a slot's bytes as they were.  An empty slot (R6) is
    its GPT entry only: no image and no SHA-256 on either side.  Returns
    (differences, the byte-identical ones' names, the empty slots' names)."""
    a, b = rawpart_rows(src), rawpart_rows(dst)
    out, same, empty = [], [], []
    if not a:
        out.append("the source's dump has no raw partition")
    for u, (name, label, typ, r) in sorted(a.items(), key=lambda x: str(x[1][0])):
        if u not in b:
            out.append(f"{name} ({label}, {u}): no raw partition of that PARTUUID in the restored dump")
            continue
        dname, dlabel, dtyp, s = b[u]
        for k, x, y in (("partition", name, dname), ("GPT name", label, dlabel), ("type", typ, dtyp)):
            if x != y:
                out.append(f"{name} ({u}): its {k} {x!r} -> {y!r}")
        for k in ("image", "size_bytes", "empty", "sha256"):
            if r.get(k) != s.get(k):
                out.append(f"{name} ({label}): raw_partition.{k} {r.get(k)!r} -> {s.get(k)!r}")
        if r.get("empty") is True:
            if r.get("image") is not None or r.get("sha256") is not None:
                out.append(f"{name} ({label}): an empty slot with an image or a SHA-256 in the source's dump")
            empty.append(label or name)
        elif not re.fullmatch(r"[0-9a-fA-F]{64}", str(r.get("sha256") or "")):
            out.append(f"{name} ({label}): no SHA-256 in the source's dump ({r.get('sha256')!r}): its bytes can't be judged")
        elif not isinstance(r.get("size_bytes"), int) or r["size_bytes"] <= 0:
            out.append(f"{name} ({label}): no size in the source's dump ({r.get('size_bytes')!r})")
        else:
            same.append(label or name)
    for u in sorted(set(b) - set(a)):
        out.append(f"{b[u][0]} ({b[u][1]}, {u}): a raw partition the source's dump hasn't")
    return out, same, empty


def judge_rawparts(src_path, dst_path):
    """judge.py rawparts SRC.json DST.json: rawpart_diffs, a DIFF line each, exit 1 on any."""
    bad, same, empty = rawpart_diffs(load_json(src_path), load_json(dst_path))
    for x in bad:
        print(f"DIFF {x}")
    print(f"{len(bad)} differences; {len(same)} raw partitions byte for byte the source's (SHA-256 and size): {', '.join(same) or 'none'}"
          f"; {len(empty)} empty slots, their GPT entries only{': ' + ', '.join(empty) if empty else ''}")
    sys.exit(1 if bad else 0)


# A Mageia source booting GRUB 2 without shim from its ESP at /boot/EFI
# (mageia10: docs/design/mageia.md, F6): load runs grub2-install, dracut and
# grub2-mkconfig, so on the ESP EFI/mageia/grubx64.efi is written again, and
# EFI/BOOT/BOOTX64.EFI only where it was a copy of it (load's cp of the new
# one): it must then have the restored grubx64.efi's bytes, and the source's
# otherwise.  The rest of the ESP must be the source's: DrakX's EFI/mageia
# has no grub.cfg stub.  Of /boot/grub2, which BOOT_STAGE excuses, grubenv's
# bytes must be the source's too: grub2-install and grub2-mkconfig leave it
# alone (its times may move).  These are Mageia's own rules, not BOOT_STAGE's,
# so that an ESP at /boot (Chimera's, Solus's) keeps its own.  A source is
# one with /etc/mageia-release or an EFI/mageia there; one without
# MAGEIA_REQUIRED counts, but for BIOS GRUB (boot/grub2/i386-pc, no ESP).
MAGEIA_SOURCE = r"^(etc/mageia-release|boot/EFI/EFI/mageia(/.*)?)$"
MAGEIA_KEPT = r"^boot/EFI/(?!EFI(/mageia(/grubx64\.efi)?)?$).+$"
MAGEIA_GRUB = "boot/EFI/EFI/mageia/grubx64.efi"
MAGEIA_REQUIRED = (MAGEIA_GRUB,)
MAGEIA_FALLBACK = r"^boot/EFI/EFI/(?i:boot/bootx64\.efi)$"
MAGEIA_GRUBENV = "boot/grub2/grubenv"
MAGEIA_GRUBENV_HELD = {"content", "missing", "extra"}
MAGEIA_STAGE = [
    (r"^boot/EFI/EFI(/mageia)?$", {"mtime (dirs)", "atime (dirs)"}, "grub2-install writes EFI/mageia in the ESP at /boot/EFI (Mageia)"),
    (r"^boot/EFI/EFI/mageia/grubx64\.efi$", _WRITTEN - {"extra"}, "grub2-install writes GRUB in the ESP at /boot/EFI (Mageia)"),
]
MAGEIA_COPY_WHY = "load renews GRUB's fallback copy, EFI/BOOT/BOOTX64.EFI, after grub2-install in the ESP at /boot/EFI (Mageia)"


def mageia_copies(before):
    """The fallback loaders that were byte copies of EFI/mageia/grubx64.efi
    on the source: the ones load copies the new grubx64.efi over."""
    g = before.get(MAGEIA_GRUB) or {}
    if g.get("type") != "file":
        return set()
    return {p for p, m in before.items() if re.search(MAGEIA_FALLBACK, p) and m.get("type") == "file"
            and (m.get("size"), m.get("sha256")) == (g.get("size"), g.get("sha256"))}


# A ZFSBootMenu source (void-zbm: docs/design/zfsbootmenu.md): load installs
# no loader (its zfsbootmenu arm: the ESP's images come back with the
# restore, and the NVRAM entries are made by label), so EFI/ZBM (zbm,
# zfsbootmenu) and its images must be byte for byte the source's: no ESP
# rule excuses them.  (The inactive boot environments' /boot, under
# run/bko-be/NAME, no rule excuses anyway; judge.py zbm checks their
# kernels and initramfs files are there.)
ZBM_SOURCE = r"(?i)^(boot/efi|efi|boot)/EFI/(zbm|zfsbootmenu)/[^/]+\.efi$"
ZBM_KEPT = r"(?i)^(boot/efi|efi|boot)/EFI/(zbm|zfsbootmenu)(/.*)?$"
# A PCLinuxOS source (docs/design/pclinuxos.md, HoltTest1): GRUB 2 without
# shim, the ESP at /boot/EFI, Red Hat's mkinitrd.  Load runs mkinitrd for each
# kernel, grub2-install and grub2-mkconfig, so of what BOOT_STAGE excuses only
# /boot/initrd-K.img, /boot/grub2 (grub.cfg, install.sh, the platform's
# modules, BIOS's core.img) and load's log move; and on the ESP
# EFI/pclinuxos/grubx64.efi is written again, and EFI/BOOT/BOOTX64.EFI only
# where it was a copy of it on the source (load's cp of the new one): it must
# then have the restored grubx64.efi's bytes.  BOOT_STAGE has no rule for an
# ESP at /boot/EFI, so PCLOS_STAGE's are the only excuses there and the rest
# of the ESP is the source's.  Held though BOOT_STAGE excuses /boot/grub2:
# grubenv's bytes (grub2-install and grub2-mkconfig leave it alone, and with
# GRUB_DEFAULT=saved it names the kernel that boots), but not where the file
# systems' UUIDs change, which its saved_entry holds.  No excuse for
# rc.sysinit's /etc/issue, random-seed and the like: both records are made of
# disks at rest, before the restored one boots.
PCLOS_SOURCE = "etc/pclinuxos-release"
PCLOS_GRUB = "boot/EFI/EFI/pclinuxos/grubx64.efi"
PCLOS_FALLBACK = r"^boot/EFI/EFI/(?i:boot/bootx64\.efi)$"
PCLOS_GRUBENV = "boot/grub2/grubenv"
PCLOS_STAGE = [
    (r"^boot/EFI/EFI(/pclinuxos)?$", {"mtime (dirs)", "atime (dirs)"}, "grub2-install writes EFI/pclinuxos in the ESP at /boot/EFI (PCLinuxOS)"),
    (r"^boot/EFI/EFI/pclinuxos/grubx64\.efi$", _WRITTEN - {"extra"}, "grub2-install writes GRUB in the ESP at /boot/EFI (PCLinuxOS)"),
]
PCLOS_COPY_WHY = "load renews GRUB's fallback copy, EFI/BOOT/BOOTX64.EFI, after grub2-install in the ESP at /boot/EFI (PCLinuxOS)"


def pclos_rules(before, after, ids_kept=True):
    """(boot-stage rules, {what: paths} that are real differences, line) of a
    PCLinuxOS source: PCLOS_STAGE, with a rule for each fallback copy of GRUB
    load renewed (the restored grubx64.efi's bytes); a fallback copy with
    other bytes, GRUB missing from a UEFI source's record, and grubenv not the
    source's, where IDS_KEPT."""
    real, renewed = {}, []
    same = lambda a, b: (a.get("type"), a.get("size"), a.get("sha256")) == ("file", b.get("size"), b.get("sha256"))  # noqa: E731
    bg, ag = before.get(PCLOS_GRUB) or {}, after.get(PCLOS_GRUB) or {}
    uefi = "boot/EFI/EFI/BOOT" in before or "boot/EFI/EFI/pclinuxos" in before
    if uefi and bg.get("type") != "file":
        real["not in the source's record (PCLinuxOS's GRUB on the ESP)"] = [PCLOS_GRUB]
    for p, m in sorted(before.items()):
        if not re.search(PCLOS_FALLBACK, p) or bg.get("type") != "file" or not same(m, bg):
            continue
        a = after.get(p) or {}
        if a.get("type") != "file":
            continue   # (missing, or its type: a difference of its own)
        if same(a, ag):
            renewed.append(p)
        else:
            real.setdefault("not the restored grubx64.efi's bytes (PCLinuxOS's fallback loader, a copy of it on the source)", []).append(p)
    be, ae = before.get(PCLOS_GRUBENV), after.get(PCLOS_GRUBENV)
    if ids_kept and be and (not ae or not same(ae, be)):
        real["not the source's bytes (PCLinuxOS's grubenv, its saved_entry)"] = [PCLOS_GRUBENV]
    stage = PCLOS_STAGE + [(f"^{re.escape(p)}$", {"content", "mtime", "atime"}, PCLOS_COPY_WHY) for p in renewed]
    line = (f"PCLinuxOS: the ESP at /boot/EFI held to the source's but {PCLOS_GRUB.removeprefix('boot/EFI/')} and {len(renewed)} renewed fallback copies of it; "
            f"{PCLOS_GRUBENV} {'held' if ids_kept else 'not held (the UUIDs change)'}")
    return stage, real, line


# LILO (slackware15: docs/design/slackware.md, S6): load writes a copy of
# /etc/lilo.conf with root= by name at the end of append=
# (lilo.conf.bko-holt: lilo stores root as the rescue kernel's device
# number), runs lilo -C on it, and removes it.  lilo writes the map (the
# restored kernels' sectors), and a backup of the MBR it replaces as
# /boot/boot.MMmm, named by the disk's device number in the rescue system,
# when there is none of that name (the source's is kept).  So /etc/lilo.conf
# is the source's (no rule excuses it), and the copy must not be left
# behind.  A source is one with /etc/lilo.conf and lilo's /boot/map.
LILO_SOURCE = ("etc/lilo.conf", "boot/map")
LILO_COPY = "etc/lilo.conf.bko-holt"
LILO_STAGE = [
    (r"^boot/map$", _WRITTEN - {"extra"}, "lilo writes its map: the restored kernels' sectors"),
    (r"^boot/boot\.[0-9a-f]{4}$", {"extra"}, "lilo backs up the MBR it replaces as /boot/boot.MMmm, named by the disk's device number in the rescue system"),
    (r"^etc$", {"mtime (dirs)", "atime (dirs)"}, "load writes etc/lilo.conf.bko-holt for lilo -C, then removes it"),
]
# mkinitrd (Slackware's generic kernel, slackware15-uefi): load runs the
# source's mkinitrd command again (the command generator's, in the dump),
# which remakes its tree in /boot/initrd-tree (-c clears it) and
# /boot/initrd.gz.  A source is one with /etc/slackware-version.
MKINITRD_STAGE = [
    (r"^boot/initrd\.gz$", _WRITTEN - {"extra"}, "load runs the source's mkinitrd command again: /boot/initrd.gz"),
    (r"^boot/initrd-tree(/.*)?$", _WRITTEN | {"missing", "mtime (symlinks)"}, "mkinitrd remakes its tree, /boot/initrd-tree (its -c clears it first; its library links too)"),
]
# ELILO (slackware15-uefi, S6): load installs nothing, so elilo.efi,
# elilo.conf and the kernel in EFI/Slackware and the fallback EFI/BOOT
# (BOOTX64.EFI) come back with the ESP and must be the source's bytes, which
# grub-install's ESP rule may not excuse.  It copies the remade
# /boot/initrd.gz over each ESP initrd.gz that was a copy of it on the source
# (cp, touch -r): such a one must have the restored /boot/initrd.gz's bytes;
# one that wasn't is held to the source's.  A source is one with an
# elilo.efi or elilo.conf in an ESP directory at /boot/efi; EFI/Slackware's
# four (and BOOTX64.EFI where EFI/BOOT has an elilo.conf) must be in its
# record.
ELILO_SOURCE = r"(?i)^boot/efi/EFI/[^/]+/elilo\.(efi|conf)$"
ELILO_KEPT = r"(?i)^boot/efi/EFI(/(Slackware|BOOT)(/[^/]+)?)?$"
ELILO_INITRD = r"(?i)^boot/efi/EFI/(Slackware|BOOT)/initrd\.gz$"
ELILO_REQUIRED = ("boot/efi/EFI/Slackware/elilo.efi", "boot/efi/EFI/Slackware/elilo.conf", "boot/efi/EFI/Slackware/vmlinuz",
                  "boot/efi/EFI/Slackware/initrd.gz")


def elilo_missing(before):
    """What an ELILO source's record lacks of ELILO_REQUIRED, and of
    EFI/BOOT/BOOTX64.EFI beside an EFI/BOOT/elilo.conf (vfat: by any case)."""
    files = {p.lower() for p, m in before.items() if m.get("type") == "file"}
    want = list(ELILO_REQUIRED)
    if "boot/efi/efi/boot/elilo.conf" in files:
        want.append("boot/efi/EFI/BOOT/BOOTX64.EFI")
    return [p for p in want if p.lower() not in files]


def elilo_initrd_copies(before):
    """The ESP initrd.gz files that were byte copies of /boot/initrd.gz on
    the source: the ones load copies the remade image over."""
    b = before.get("boot/initrd.gz") or {}
    if b.get("type") != "file":
        return set()
    return {p for p, m in before.items() if re.search(ELILO_INITRD, p) and m.get("type") == "file"
            and (m.get("size"), m.get("sha256")) == (b.get("size"), b.get("sha256"))}


# A transactional-update source (openSUSE MicroOS; docs/design/aeon.md, the
# transactional arm): load regenerates nothing in a snapshot (no
# grub2-mkconfig, grub2-install, shim-install, dracut, sdbootutil or relabel
# of the root), so no boot-stage rule excuses anything there: the ESP, every
# slot's /boot and /usr, grub.cfg and the initrds must be byte for byte the
# source's.  What load writes is its own log and health-check.state's
# LAST_WORKING_BTRFS_ID, rewritten to the restored ID of its
# LAST_WORKING_SNAPSHOT (ht1-tu.sh holds the rest of the file to the
# source's, and the ID to the restored subvolume's).
TU_SOURCE = r"^usr/sbin/tukit$"
TU_STAGE = [
    (r"^var/log/bko-holt(/|$)", _WRITTEN, "load's own log, copied in by the boot stage"),
    (r"^var/log$", {"mtime (dirs)", "atime (dirs)"}, "var/log/bko-holt made"),
    (r"^var/lib/misc/health-check\.state$", _WRITTEN, "the boot stage rewrites health-checker's LAST_WORKING_BTRFS_ID to the restored ID of its LAST_WORKING_SNAPSHOT (ht1-tu.sh checks the file)"),
    (r"^var/lib/misc$", {"mtime (dirs)", "atime (dirs)"}, "health-check.state rewritten"),
]
TU_HELD = r"^(boot|usr)(/|$)|^\.snapshots/\d+/snapshot/(boot|usr)(/|$)"
# An Ubuntu Core source (docs/design/ubuntu-core.md, U6): vm-mount's tree has
# the four roles under run/mnt/ (ubuntu-seed, ubuntu-boot, ubuntu-save, and
# ubuntu-data at run/mnt/data, whose system-data/ holds the writable paths:
# the running system's /var/log is run/mnt/data/system-data/var/log).
# Load's snapcore boot stage regenerates nothing (no grub-install, no
# initramfs, no NVRAM entry): it writes the boot areas back as dumped and
# copies its own log in, so no other boot-stage rule applies.  Everything on
# ubuntu-seed and ubuntu-boot, every .snap, modeenv and state.json must be
# byte for byte the source's, and SNAPCORE_REQUIRED must be in the source's
# record (with a .snap in the seed's snaps/ and in snapd's, and a kernel.efi
# on ubuntu-boot), so that a record missing a role can't pass by having
# nothing to compare.
SNAPCORE_SOURCE = "run/mnt/data/system-data/var/lib/snapd/modeenv"   # (load's snapcore::MARKER)
SNAPCORE_STAGE = [
    (r"^run/mnt/data/system-data/var/log/bko-holt(/|$)", _WRITTEN, "load's own log, copied in by the snapcore boot stage (Ubuntu Core's /var/log is ubuntu-data's system-data/var/log)"),
    (r"^run/mnt/data/system-data/var/log$", {"mtime (dirs)", "atime (dirs)"}, "system-data/var/log/bko-holt made"),
]
# A deepin 25 source (docs/design/deepin.md; load's deepin boot stage,
# holt/src/load/deepin.rs): the stage regenerates nothing (kernels,
# initramfs, grub.cfg, shim and GRUB come back as dumped) and writes only its
# log, to /persistent/var/log/bko-holt (the running system's /var/log/bko-holt:
# /var is /persistent/var bound there).  So no generic boot-stage rule
# applies: what load writes is that log and the directory it is made in.
DEEPIN_SOURCE = "persistent/ostree/data/status.list"   # (load's deepin::MARKER)
DEEPIN_STAGE = [
    (r"^persistent/var/log/bko-holt(/|$)", _WRITTEN, "load's own log, copied in by the deepin boot stage (deepin's /var is /persistent/var)"),
    (r"^persistent/var/log$", {"mtime (dirs)", "atime (dirs)"}, "persistent/var/log/bko-holt made"),
]
SNAPCORE_HELD = r"^run/mnt/(ubuntu-seed|ubuntu-boot)(/|$)|\.snap$|^run/mnt/data/system-data/var/lib/snapd/(modeenv|state\.json)$"
SNAPCORE_REQUIRED = (SNAPCORE_SOURCE, "run/mnt/data/system-data/var/lib/snapd/state.json",
                     "run/mnt/ubuntu-seed/EFI/ubuntu/grubenv", "run/mnt/ubuntu-seed/EFI/boot/bootx64.efi",
                     "run/mnt/ubuntu-boot/EFI/ubuntu/grubenv", "run/mnt/ubuntu-boot/EFI/ubuntu/grub.cfg")
SNAPCORE_GLOBS = [(r"^run/mnt/ubuntu-seed/snaps/[^/]+\.snap$", "run/mnt/ubuntu-seed/snaps/*.snap"),
                  (r"^run/mnt/data/system-data/var/lib/snapd/snaps/[^/]+\.snap$", "run/mnt/data/system-data/var/lib/snapd/snaps/*.snap"),
                  (r"^run/mnt/ubuntu-boot/EFI/ubuntu/[^/]+\.snap/kernel\.efi$", "run/mnt/ubuntu-boot/EFI/ubuntu/*.snap/kernel.efi")]


# A Tiny Hat source (docs/design/tinyhat.md, TH6): vm-mount's tree has the
# ESP at run/tinyhat/esp, TINYHAT (p2) at run/tinyhat/boot and THDATA (p3) at
# persist.  Load's tinyhat boot stage regenerates nothing either: it writes
# the boot areas back and copies its log into THDATA's state/bko-holt (the
# running system's /var/lib/tinyhat/bko-holt).  So p1, p2 and THDATA are held
# file by file to the source's, and TINYHAT_REQUIRED must be in the source's
# record, with one root-<time>/upper on THDATA.
TINYHAT_SOURCE = "run/tinyhat/boot/tinyhat/root.sfs"   # (load's tinyhat marker)
TINYHAT_STAGE = [
    (r"^persist/state/bko-holt(/|$)", _WRITTEN, "load's own log, copied into THDATA's state/bko-holt (Tiny Hat's /var/lib/tinyhat/bko-holt) by the tinyhat boot stage"),
    (r"^persist/state$", {"mtime (dirs)", "atime (dirs)"}, "state/bko-holt made"),
]
TINYHAT_REQUIRED = (TINYHAT_SOURCE, "run/tinyhat/boot/boot/vmlinuz", "run/tinyhat/boot/boot/grub/grub.cfg",
                    "run/tinyhat/esp/tinyhat/grubenv")
# The ESP's GRUB loader by arch.cfg's architecture (the source's dump:
# --tinyhat-dump): the 32-bit image has BOOTIA32.EFI and no BOOTX64.EFI
# (docs/design/tinyhat.md, TH9).  The x86_64 one when the dump isn't given.
TINYHAT_LOADER = {"x86_64": "run/tinyhat/esp/EFI/BOOT/BOOTX64.EFI", "i686": "run/tinyhat/esp/EFI/BOOT/BOOTIA32.EFI"}
# judge.py fs --tinyhat-booted: the restored disk after Tiny Hat booted it
# (ht1.sh's tinyhat_verify), against the source's record before its backup:
# what any boot of Tiny Hat changes (settled in TH6 from the source's own
# boots and the restored disk's).  `R` is THDATA's root-<time> (the upper and
# work of the overlay at /).  The journal is volatile (/run/log/journal), and
# timesyncd never runs (timesync/ stays empty), so neither shows here.
# Dropbear's host key, made once at the build's first boot, gets no excuse.
TH_R = r"^persist/root-\d+"
TINYHAT_BOOTED = [
    (r"^run/tinyhat/esp/tinyhat/grubenv$", {"content", "mtime", "atime"}, "GRUB's save_env writes th_mode into grubenv at every boot"),
    (TH_R + r"/upper/(etc|var)$", {"mtime (dirs)", "atime (dirs)"}, "a boot replaces files in the upper's etc and var"),
    (TH_R + r"/upper/var/lib/lastlog/lastlog2\.db$", _WRITTEN, "a login (the harness's SSH) updates lastlog2.db"),
    (TH_R + r"/upper/var/lib/systemd/random-seed$", _WRITTEN, "systemd-random-seed refreshes the seed at every boot"),
    (TH_R + r"/upper/var/lib/systemd/catalog/database$", _WRITTEN, "journalctl --update-catalog rebuilds the catalog database at every boot"),
    (TH_R + r"/upper/var/lib/(lastlog|systemd/catalog)$", {"mtime (dirs)", "atime (dirs)"}, "lastlog2.db and the catalog database are replaced in their directories"),
    (TH_R + r"/upper/var/log/wtmp$", _WRITTEN, "every boot and login is logged in wtmp"),
    (TH_R + r"/upper/var/tmp(/systemd-private-[^/]+(/.*)?)?$", _WRITTEN | {"missing", "mtime (dirs)", "atime (dirs)", "mode", "owner"}, "systemd's PrivateTmp directories, made and removed by each boot's services"),
    (TH_R + r"/work(/work(/.*)?)?$", _WRITTEN | {"missing", "mtime (dirs)", "atime (dirs)", "hard links"}, "overlayfs's work directory, which it empties and uses at every mount"),
    (r"^persist/pacman-gnupg(/S\.[^/]+)?$", _WRITTEN | {"missing", "type"}, "gpg-agent's sockets, made again by the boot's socket units in THDATA's pacman-gnupg (bound over /etc/pacman.d/gnupg)"),
    (TH_R + r"/upper/", {"atime", "atime (dirs)", "atime (symlinks)"}, "reads through the overlay at / (relatime, its upper on THDATA, which the initramfs mounted) set the atime of an upper file whose atime is older than its ctime (every restored file's: a ctime can't be restored) or a day old"),
]
# --tinyhat-grow (cell c, `bigger`): Tiny Hat's grow at the first boot
# leaves a mark for xfs_growfs at the next mount, which removes it.
# The grow boot unmounts THDATA, grows it and mounts it again, and for that
# while the binds over /etc/pacman.d/gnupg and /var/lib/tinyhat are down:
# gpg-agent's socket units and tinyhat-crashlogs write into the upper's own
# directories there (hidden under the binds afterwards).  (Its reads set
# atimes as any boot's do: TINYHAT_BOOTED.)
TINYHAT_GROW = [
    (r"^persist$", {"mtime (dirs)", "atime (dirs)"}, "Tiny Hat's grow left /persist/.tinyhat-grow at the first boot and the next mount's xfs_growfs removed it"),
    (TH_R + r"/upper/etc/pacman\.d/gnupg(/S\.[^/]+)?$", _WRITTEN | {"missing"}, "the grow boot's gpg-agent sockets, made in the upper while THDATA's bind over /etc/pacman.d/gnupg was down"),
    (TH_R + r"/upper/var/lib/tinyhat(/crashlogs)?$", {"extra"}, "tinyhat-crashlogs ran in the grow boot while THDATA's bind over /var/lib/tinyhat was down"),
]


def tinyhat_arch(dump_path):
    """A Tiny Hat dump's arch.cfg architecture (boot.tinyhat.boot.arch_cfg.arch); x86_64 without a dump."""
    if not dump_path:
        return "x86_64"
    th = ((load_json(dump_path).get("boot") or {}).get("tinyhat") or {})
    return (((th.get("boot") or {}).get("arch_cfg") or {}).get("arch")) or "x86_64"


def tinyhat_missing(before, arch="x86_64"):
    """What a Tiny Hat source's record lacks of TINYHAT_REQUIRED, the ESP's
    loader for ARCH (TINYHAT_LOADER) and THDATA's root-<time>/upper."""
    if arch not in TINYHAT_LOADER:
        return [f"a loader for arch.cfg's {arch} (judge.py knows {', '.join(TINYHAT_LOADER)})"]
    out = [p for p in TINYHAT_REQUIRED + (TINYHAT_LOADER[arch],) if before.get(p, {}).get("type") != "file"]
    if not any(re.search(TH_R + r"/upper$", p) and m.get("type") == "dir" for p, m in before.items()):
        out.append("persist/root-*/upper")
    return out


# An EasyOS source (docs/design/easyos.md; HoltTest1's easyos): vm-mount's
# tree has the working partition (ext4) at mnt/NAME and the FAT, which EasyOS
# mounts nowhere, at run/easyos/esp.  Load's easyos boot stage regenerates
# nothing (no fstab, initramfs, loader or NVRAM entry): it writes the MBR's
# code and the gap back (ht1.sh's easyos_verify holds those) and copies its
# log beside the working directory (EasyOS's /mnt/NAME/bko-holt); the restore
# leaves .session/tempwork, overlayfs's work directory, empty.  So the FAT and
# the working partition are held file by file to the source's, with no
# BOOT_STAGE excuse (the session's overlay upper, its whiteouts and
# trusted.overlay.* xattrs among them); the kernel, the initrd, an sfs and
# the FAT's limine.conf and BOOTX64.EFI must be in the source's record, and
# the restored tempwork must be an empty directory.  Found by its record
# alone: a .session/session1 directory under mnt/NAME, and the FAT's
# limine.conf.
EASYOS_ESP = "run/easyos/esp"
EASYOS_UPPER = re.compile(r"^(mnt/[^/]+)/(.+)/\.session/session1$")
EASYOS_REQUIRED = ("vmlinuz", "initrd")
EASYOS_ESP_REQUIRED = ("limine.conf", "EFI/BOOT/BOOTX64.EFI")


def easyos_trees(before):
    """An EasyOS record's working directories, as (mnt/NAME, DIR) pairs:
    none unless the FAT's limine.conf is there too."""
    if before.get(f"{EASYOS_ESP}/limine.conf", {}).get("type") != "file":
        return []
    return sorted({m.groups() for p, e in before.items() if e.get("type") == "dir" for m in [EASYOS_UPPER.match(p)] if m})


def easyos_stage(trees):
    """What load writes in an EasyOS tree, and why (TREES: easyos_trees)."""
    out = []
    for wkg, d in trees:
        w, t = re.escape(wkg), re.escape(f"{wkg}/{d}/.session/tempwork")
        out += [
            (rf"^{w}/bko-holt(/|$)", _WRITTEN, "load's own log, copied beside the working directory (EasyOS's /mnt/<dev>/bko-holt) by the easyos boot stage"),
            (rf"^{w}$", {"mtime (dirs)", "atime (dirs)"}, "bko-holt/ made beside the working directory"),
            (rf"^{t}/.", {"missing"}, "load restores .session/tempwork empty: overlayfs's work directory, which EasyOS's initrd empties and overlayfs fills again at every mount"),
            (rf"^{t}$", {"mtime (dirs)", "atime (dirs)"}, "load restores .session/tempwork empty (its entries left out)"),
        ]
    return out


def easyos_missing(before, trees):
    """What an EasyOS source's record lacks of the kernel, the initrd, an sfs
    under sfs/ and the FAT's EASYOS_ESP_REQUIRED."""
    out = [f"{EASYOS_ESP}/{f}" for f in EASYOS_ESP_REQUIRED if before.get(f"{EASYOS_ESP}/{f}", {}).get("type") != "file"]
    for wkg, d in trees:
        out += [f"{wkg}/{d}/{f}" for f in EASYOS_REQUIRED if before.get(f"{wkg}/{d}/{f}", {}).get("type") != "file"]
        if not any(p.startswith(f"{wkg}/{d}/sfs/") and p.endswith(".sfs") and e.get("type") == "file" for p, e in before.items()):
            out.append(f"{wkg}/{d}/sfs/**/*.sfs")
    return out


def easyos_tempwork(after, trees):
    """What isn't as load leaves it in a restored EasyOS record: each
    .session/tempwork an empty directory."""
    out = []
    for wkg, d in trees:
        t = f"{wkg}/{d}/.session/tempwork"
        if after.get(t, {}).get("type") != "dir":
            out.append(t)
        out += sorted(p for p in after if p.startswith(t + "/"))
    return out


# A running EasyOS's flags (docs/design/easyos.md, deviation 11; the user's
# decision, 2026-12-12): for a dump of a running EasyOS (--easyos-dump's
# boot.easyos.live), load's boot stage puts the working directory's two
# running flags back as a clean shutdown leaves them: rc.sysinit's
# .fsckme.flg ("DEV,ext4,", DEV the working partition's name) removed, and
# xwin's .XLOADED "true" written "false" (5 bytes, no newline) in place,
# with its times, mode and owner, and the working directory's times, kept.
# So exactly those two changes are expected: .fsckme.flg missing where the
# source's held "DEV,ext4," (one asking for a check, REQUEST, is kept and
# held to the source's), and .XLOADED's content where the source's held
# "true".  Each must have happened: one still as the source had it is a
# difference.  An offline dump's flags (or a run without --easyos-dump) are
# held to the source's like every other file.
EASYOS_XLOADED_TRUE = hashlib.sha256(b"true").hexdigest()
EASYOS_XLOADED_FALSE = hashlib.sha256(b"false").hexdigest()


def easyos_dump(dump_path):
    """An EasyOS dump's (live, the working partition's names), for
    easyos_flags: (False, ()) without one or for an offline dump."""
    if not dump_path:
        return False, ()
    e = (load_json(dump_path).get("boot") or {}).get("easyos") or {}
    names = tuple(p["at"].removeprefix("/mnt/") for p in e.get("partitions") or []
                  if isinstance(p, dict) and p.get("role") == "wkg" and isinstance(p.get("at"), str))
    return e.get("live") is True, names


def easyos_flags(before, after, trees, live, names=()):
    """For a running EasyOS's dump (LIVE; NAMES: the dump's names of its
    working partition), load's reset of its running flags: (STAGE, WRONG,
    RESET), the expected changes as judge_fs's own-stage rules, the flags
    that aren't as the reset leaves them, and the flags it resets."""
    stage, wrong, reset = [], [], []
    if not live:
        return stage, wrong, reset
    for wkg, d in trees:
        f, x = f"{wkg}/{d}/.fsckme.flg", f"{wkg}/{d}/.XLOADED"
        plain = {hashlib.sha256(f"{n},ext4,".encode()).hexdigest() for n in (wkg.removeprefix("mnt/"),) + tuple(names)}
        b = before.get(f) or {}
        if b.get("type") == "file" and b.get("sha256") in plain:
            stage.append((rf"^{re.escape(f)}$", {"missing"}, "EasyOS, dumped running: load removes rc.sysinit's running flag .fsckme.flg, as a clean shutdown (rc.shutdown) does, so the restored first boot runs no e2fsck (the user's decision, 2026-12-12)"))
            reset.append(f)
            if f in after:
                wrong.append(f)
        b = before.get(x) or {}
        if b.get("type") == "file" and (b.get("size"), b.get("sha256")) == (4, EASYOS_XLOADED_TRUE):
            stage.append((rf"^{re.escape(x)}$", {"content"}, "EasyOS, dumped running: load writes xwin's running flag .XLOADED false, as X's clean exit does, in place, its times kept (the user's decision, 2026-12-12)"))
            reset.append(x)
            a = after.get(x) or {}
            if a.get("type") != "file" or (a.get("size"), a.get("sha256")) != (5, EASYOS_XLOADED_FALSE):
                wrong.append(x)
    return stage, wrong, reset


def xfs_attr_bit(src, dst):
    """A restored XFS whose superblock has the ATTR feature bit where the
    source's hasn't: the kernel sets it when the restore makes the first
    inode (xfs_init_new_inode gives every new inode an empty attribute fork
    while an LSM is loaded, Ubuntu's and Debian's kernels alike: TH6), on a
    source filled offline and only ever mounted read-only (Tiny Hat's
    TINYHAT).  Nothing else of the flags may differ: the restored list is
    put back to the source's, and a note says which filesystems."""
    out = []
    def walk(a, b, path):
        if isinstance(a, dict) and isinstance(b, dict):
            for k in a:
                if k in b:
                    walk(a[k], b[k], f"{path}.{k}" if path else k)
            fa, fb = a.get("version_flags"), b.get("version_flags")
            if a.get("type") == "xfs" and isinstance(fa, list) and isinstance(fb, list) \
                    and "attr" not in fa and [f for f in fb if f != "attr"] == fa and "attr" in fb:
                b["version_flags"] = list(fa)
                out.append(path)
        elif isinstance(a, list) and isinstance(b, list):
            for i, (x, y) in enumerate(zip(a, b)):
                walk(x, y, f"{path}.{i}")
    walk(src, dst, "")
    return out


# Tiny Hat's grow (docs/design/tinyhat.md, cell c): on a target bigger than
# the source (--grow, no --fit-largest), load keeps THDATA's size and Tiny
# Hat's tinyhat-persist grows it over the free space at the first boot
# (sfdisk -N on the mounted disk, then xfs_growfs), before the restored
# dump.  udev then has no by-partuuid links for the resized partition
# (/dev/disk/by-partuuid/ and by-path/...-part/by-partuuid/: the restored
# boot's `ls /dev/disk/by-partuuid` lacks 7417a700-03 while udevadm info has
# its PARTUUID), which the source, never grown, has.  tinyhat_grown says why field K may differ, or None.
def tinyhat_grown(k, va, vb, grow, a, b):
    t = "boot.tinyhat.partitions."
    data = next((a[k2[:-len("role")] + "device"] for k2 in a if k2.startswith(t) and k2.endswith(".role") and a[k2] == "data"), None)
    if not data:
        return None
    m = re.match(r"^(storage\.disks\.\d+\.partitions\.\d+)\.(size_bytes|sectors|links\.\d+)$", k)
    if m and a.get(m.group(1) + ".name") == data:
        ss = a.get(m.group(1).rsplit(".partitions.", 1)[0] + ".logical_sector_size", 512)
        if m.group(2) == "size_bytes" and isinstance(va, int) and isinstance(vb, int) and vb - va == grow:
            return "Tiny Hat grew THDATA over the bigger target at its first boot (tinyhat-persist: sfdisk -N, xfs_growfs)"
        if m.group(2) == "sectors" and isinstance(va, int) and isinstance(vb, int) and vb - va == grow // ss:
            return "Tiny Hat grew THDATA over the bigger target at its first boot (tinyhat-persist: sfdisk -N, xfs_growfs)"
        if m.group(2).startswith("links."):
            la = sorted(v for x, v in a.items() if x.startswith(m.group(1) + ".links."))
            lb = sorted(v for x, v in b.items() if x.startswith(m.group(1) + ".links."))
            if [x for x in la if "/by-partuuid/" not in x] == lb and len(la) > len(lb):
                return "udev made no by-partuuid links for THDATA after Tiny Hat resized it on the running disk (the source was never grown)"
    m = re.match(r"^boot\.tinyhat\.partitions\.\d+\.size_bytes$", k)
    if m and a.get(k[:-len("size_bytes")] + "role") == "data" and isinstance(va, int) and isinstance(vb, int) and vb - va == grow:
        return "THDATA's size in boot.tinyhat, grown by Tiny Hat as on storage"
    if k == "boot.tinyhat.data.size_bytes" and isinstance(va, int) and isinstance(vb, int) and 0 < vb - va <= grow:
        return "THDATA's filesystem size (statfs), grown by Tiny Hat's xfs_growfs with its partition"
    return None


def tinyhat_fitted(k, va, vb, a, b):
    """Under --fit: boot.tinyhat's copies of THDATA's size, which follow the
    fitted partition (judged on storage), or None."""
    if re.match(r"^boot\.tinyhat\.partitions\.\d+\.size_bytes$", k) and a.get(k[:-len("size_bytes")] + "role") == "data":
        dev = a.get(k[:-len("size_bytes")] + "device")
        p = next((x[:-len(".name")] for x, v in b.items() if x.startswith("storage.disks.") and x.endswith(".name") and v == dev and ".partitions." in x), None)
        if p and b.get(p + ".size_bytes") == vb:
            return "THDATA's size in boot.tinyhat: the fitted partition's (judged on storage)"
    if k == "boot.tinyhat.data.size_bytes" and isinstance(va, int) and isinstance(vb, int):
        return "THDATA's filesystem size (statfs), the fitted partition's filesystem (its geometry judged on storage)"
    return None


def snapcore_missing(before):
    """What an Ubuntu Core source's record lacks of SNAPCORE_REQUIRED and SNAPCORE_GLOBS."""
    out = [p for p in SNAPCORE_REQUIRED if before.get(p, {}).get("type") != "file"]
    return out + [g for r, g in SNAPCORE_GLOBS
                  if not any(re.search(r, p) and m.get("type") == "file" for p, m in before.items())]


def abroot_missing(before):
    """What an ABRoot source's record lacks of ABROOT_REQUIRED, and of a
    kernel and an initramfs in each init/LABEL/ that has an abroot.cfg."""
    out = [p for p in ABROOT_REQUIRED if before.get(p, {}).get("type") != "file"]
    for cfg in sorted(p for p in before if re.search(ABROOT_SOURCE, p)):
        d = cfg.rsplit("/", 1)[0]
        for kind in ("vmlinuz", "initrd.img"):
            if not any(p.startswith(f"{d}/{kind}-") and before[p].get("type") == "file" for p in before):
                out.append(f"{d}/{kind}-*")
    return out


def solus_missing(before):
    """What a Solus source's record lacks of SOLUS_REQUIRED, and of a kernel,
    an initrd and a loader entry on the ESP (SOLUS_GLOBS)."""
    out = [p for p in SOLUS_REQUIRED if before.get(p, {}).get("type") != "file"]
    out += [name for r, name in SOLUS_GLOBS if not any(re.search(r, p) and m.get("type") == "file" for p, m in before.items())]
    return out


# systemd-boot's boot counting (BLS, Aeon's sdbootutil entries): an entry
# `ID+LEFT-DONE.conf` is ID.conf with tries left; systemd-boot renames it at
# each boot of it and systemd-bless-boot drops the counter once a boot of it
# is good.  The restored machine's first boot boots the source's pending
# slot, whose entry (`+3` on the source) is then counted and blessed: the
# same entry.  So on a BLS source the ESP's entry names are compared with
# their counters taken off (the files' bytes as restored are judge.py fs's).
BLS_COUNTER = re.compile(r"\+\d+(-\d+)?(?=\.conf$)")


def bls_uncount(d):
    """Take the boot counters off D's BLS entry names (boot.esps' files and
    boot.systemd_boot.entries), each list re-sorted by name; -> how many."""
    n = 0
    boot = d.get("boot") or {}
    for e in boot.get("esps") or []:
        fs = (e.get("contents") or {}).get("files")
        if not isinstance(fs, list):
            continue
        for f in fs:
            for k in ("path", "same_as"):
                v = f.get(k)
                if isinstance(v, str) and v.startswith("loader/entries/") and BLS_COUNTER.search(v):
                    f[k] = BLS_COUNTER.sub("", v)
                    n += 1
        fs.sort(key=lambda f: str(f.get("path") or ""))
    sb = boot.get("systemd_boot") or {}
    ents = sb.get("entries") if isinstance(sb, dict) else None
    if isinstance(ents, list):
        for x in ents:
            v = x.get("file")
            if isinstance(v, str) and BLS_COUNTER.search(v):
                x["file"] = BLS_COUNTER.sub("", v)
                n += 1
        ents.sort(key=lambda x: str(x.get("file") or ""))
    return n


def transactional_judge(src, dst):
    """A transactional-update source (docs/design/aeon.md): boot.transactional
    taken off both dumps and judged here.  The restored machine must boot
    the source's default (its pending update, when one was pending), as its
    default, with nothing pending: a health-checker rollback on its first
    boot would boot another slot and still look like a working machine.
    health-checker's state (GRUB's) must then name that slot by its
    restored ID.  The slots' IDs are new (btrfs_by_path compares them by
    path), and transactional-update's own state moves as the machine boots.
    -> (problems, notes)."""
    ts = (src.get("boot") or {}).pop("transactional", None)
    td = (dst.get("boot") or {}).pop("transactional", None)
    if ts is None:
        return ([] if td is None else ["the restored system is transactional, the source wasn't"]), []
    if td is None:
        return ["the source is transactional (boot.transactional), the restored system isn't"], []
    bad, notes = [], []
    if ts.get("loader_mode") == "bls":
        ns, nd = bls_uncount(src), bls_uncount(dst)
        if ns or nd:
            notes.append(f"transactional-update: BLS entries compared without their boot counters ({ns} on the source, {nd} restored): systemd-boot counts a boot of an entry, and systemd-bless-boot drops the counter once one is good")
    for k in ("filesystem", "fstab_root_options", "tools", "etc", "loader_mode", "fde_seal_pcr_list"):
        if ts.get(k) != td.get(k):
            bad.append(f"{k}: {json.dumps(ts.get(k))} -> {json.dumps(td.get(k))}")
    path = lambda t, k: ((t.get(k) or {}).get("path"))
    want = path(ts, "default")
    if not want:
        bad.append("the source's dump has no default slot")
    if path(td, "booted") != want:
        bad.append(f"booted {path(td, 'booted')}, not the source's default {want}"
                   + (f" (the source booted {path(ts, 'booted')})" if path(ts, "booted") != want else ""))
    if path(td, "default") != want:
        bad.append(f"the default is {path(td, 'default')}, not the source's {want}")
    if td.get("pending_update"):
        bad.append("an update is pending on the restored system")
    hs, hd = ts.get("health_check_state"), td.get("health_check_state")
    if ts.get("loader_mode") == "grub" and hs:
        if not hd:
            bad.append("no health-check.state on the restored system")
        elif hd.get("last_working_snapshot") != want or hd.get("last_working_btrfs_id") != (td.get("default") or {}).get("id"):
            bad.append(f"health-check.state names {hd.get('last_working_snapshot')} ID {hd.get('last_working_btrfs_id')}, "
                       f"not the booted {want} ID {(td.get('default') or {}).get('id')}")
    # The source's next boot would have had its default at / (and its /etc
    # at /etc): the mounts, the subvolumes mounted and the backup's sources
    # say the restored machine's booted slot where the source's said its own.
    b = path(ts, "booted")
    if b and want and b != want and path(td, "booted") == want:
        old, new = "/" + b.strip("/"), "/" + want.strip("/")
        moved = 0
        st = src.get("storage") or {}
        rows = [(m, ("root", "super_options", "options")) for m in st.get("mounts") or []]
        rows += [(m, ("subvol",)) for m in st.get("backup_sources") or []]
        rows += [(m, ("subvol",)) for fs in st.get("btrfs") or [] for m in fs.get("mounted_subvolumes") or []]
        for m, keys in rows:
            for k in keys:
                v = m.get(k)
                if isinstance(v, str) and re.search(re.escape(old) + r"(/|,|$)", v):
                    m[k] = re.sub(re.escape(old) + r"(?=/|,|$)", new, v)
                    moved += 1
        if moved:
            notes.append(f"transactional-update: {moved} fields of the source's mounts, mounted subvolumes and backup sources read with its default {want} at / for its booted {b}, as its next boot would have had them")
    # transactional-update-sync-etc-state, at the first boot of a slot,
    # syncs its /etc from the slot before and deletes its etc.syncpoint
    # (the snapshot of that /etc it compares with): booted on the restored
    # machine, the pending slot's is gone, as it would be on the source.
    if want and path(td, "booted") == want:
        sp = want.strip("/") + "/etc/etc.syncpoint"
        for fs in (src.get("storage") or {}).get("btrfs") or []:
            have = lambda d: any(str(v.get("path") or "") == sp for f in (d.get("storage") or {}).get("btrfs") or [] for v in f.get("subvolumes") or [])
            if any(str(v.get("path") or "") == sp for v in fs.get("subvolumes") or []) and not have(dst):
                fs["subvolumes"] = [v for v in fs["subvolumes"] if str(v.get("path") or "") != sp]
                if isinstance(fs.get("qgroups"), list):
                    fs["qgroups"] = [q for q in fs["qgroups"] if str(q.get("path") or "") != sp]
                notes.append(f"transactional-update: {sp} consumed by the restored first boot's /etc sync (transactional-update-sync-etc-state deletes a slot's etc.syncpoint when it first boots), as the source's next boot would have")
    # A slot's subvolume ID in a mount's options follows the slots'.
    for d in (src, dst):
        for m in (d.get("storage") or {}).get("mounts") or []:
            for k in ("super_options", "options"):
                if isinstance(m.get(k), str) and re.search(r"/\.snapshots/\d+/snapshot", m[k]):
                    m[k] = re.sub(r"(^|,)subvolid=\d+", r"\1subvolid=<a slot's>", m[k])
    if not bad:
        notes.append(f"transactional-update: booted = default = the source's default {want}"
                     + (f" (pending there; the source booted {path(ts, 'booted')})" if ts.get("pending_update") else "")
                     + (f", health-checker's last good it (ID {hd.get('last_working_btrfs_id')}; the source's {hs.get('last_working_snapshot')} ID {hs.get('last_working_btrfs_id')})" if hs and hd else ""))
    if ts.get("transactional_update_state") != td.get("transactional_update_state"):
        notes.append("transactional-update's state moved as the restored machine booted (not compared): "
                     f"{json.dumps(ts.get('transactional_update_state'))[:160]} -> {json.dumps(td.get('transactional_update_state'))[:160]}")
    return bad, notes


def illumos_normalise(d):
    """illumos: what can't be kept moves to keys ending in :illumos, which
    IGNORED names; boot environments compared by name, flags and mount
    point; mount options without their device numbers."""
    if (d.get("os") or {}).get("family") != "illumos":
        return d
    import copy
    d = copy.deepcopy(d)
    st, extra = d.get("storage") or {}, {}
    for x in st.get("disks") or []:
        # illumos' loader stage1 (eb 3c 90) carries STAGE1_STAGE2_UUID at
        # 262..277, which installboot makes up afresh at every install.
        bc = x.get("boot_code") or {}
        if isinstance(bc.get("code_b64"), str):
            import base64
            code = bytearray(base64.b64decode(bc["code_b64"]))
            if code[:3] == b"\xeb\x3c\x90" and len(code) >= 278:
                extra[f"{x['name']}.stage2_uuid"] = code[262:278].hex()
                code[262:278] = bytes(16)
                bc["code_b64"] = base64.b64encode(bytes(code)).decode()
        for p in x.get("partitions") or []:
            c = p.get("content") or {}
            if c.get("type") == "zfs_member":
                for k in ("pool_guid", "uuid"):
                    if k in c:
                        extra[f"{x['name']}.{p['name']}.{k}"] = c.pop(k)
    z = st.get("zfs") or {}
    for i, p in enumerate(z.get("pools_from_labels") or []):
        extra[f"label{i}.pool_guid"] = p.pop("pool_guid", None)
    for n, c in (z.get("zpool_cache") or {}).items():
        if isinstance(c, dict):
            extra[f"cache.{n}.pool_guid"] = c.pop("pool_guid", None)
    for i, p in enumerate((z.get("tools") or {}).get("imported_pools") or []):
        extra[f"pool{i}.guid"] = (p.get("properties") or {}).pop("guid", None)
    for m in st.get("mounts") or []:
        if isinstance(m.get("options"), str):
            m["options"] = re.sub(r"(^|,)dev=[0-9a-f]+", "", m["options"])
    b = d.get("boot") or {}
    if isinstance(b.get("boot_environments"), str):
        b["boot_environments"] = sorted(";".join(l.split(";")[:4:3] + [l.split(";")[2]]) for l in b["boot_environments"].splitlines() if l)
    d["_illumos"] = {k: str(v) for k, v in extra.items()}
    return d


def illumos_clones(src, dst):
    """illumos: a clone of the source's that is a plain dataset on the
    restored machine (load makes a boot environment a full copy:
    docs/design/openindiana.md, FO3), its origin moved to _illumos.  Any
    other origin that differs, a clone where the source had none included,
    stays a difference.  Both dumps are illumos_normalise's."""
    if "_illumos" not in src or "_illumos" not in dst:
        return

    def datasets(d):
        return {x.get("name"): x for x in (((d.get("storage") or {}).get("zfs") or {}).get("tools") or {}).get("datasets") or []}
    restored = datasets(dst)
    for name, a in datasets(src).items():
        b = restored.get(name)
        if a.get("origin") and b is not None and not b.get("origin"):
            src["_illumos"][f"origin of {name}"] = str(a.pop("origin"))
            b.pop("origin", None)


SNAPPER_SLOT = re.compile(r"(^|/)\.snapshots/\d+/snapshot$")
# A subvolume nested in a snapper slot (a transactional-update slot's /etc,
# and the etc.syncpoint in it): made with its slot, as a snapshot of the
# slot before's (docs/design/aeon.md), so its ID, its parent's and whether
# it has an origin follow the slots'.
IN_SLOT = re.compile(r"(^|/)\.snapshots/\d+/snapshot/.")


def btrfs_by_path(d):
    """btrfs subvolumes and level-0 qgroups compared by path, not in ID
    order: load makes snapper's snapshots after the restore, as snapshots of
    one another (docs/design/btrfs-snapshots.md), and one made after a
    subvolume that comes later on the source gets a later ID.  A snapper
    snapshot's ID, its qgroup's, and whether it has an origin (each is a
    snapshot of the one before it; after a rollback the live root, made
    first, has none) are not compared; its path, flags and qgroup
    membership are.  (Its ID is snapper_ids', where there is load's plan.)"""
    for fs in (d.get("storage") or {}).get("btrfs") or []:
        subs = fs.get("subvolumes") or []
        for v in subs:
            path = str(v.get("path") or "").removeprefix("<FS_TREE>/")
            # (btrfs subvolume list -a writes <FS_TREE>/ before the paths
            # outside the subvolume mounted at /: which those are moves with
            # the root, a transactional system's booted slot.)
            if "path" in v:
                v["path"] = path
            if SNAPPER_SLOT.search(path):
                v["id"] = "<a snapper snapshot's>"
                v["parent_uuid"] = "<a snapper snapshot's>"
            elif IN_SLOT.search(path):
                for k in ("id", "parent", "top_level", "parent_uuid"):
                    if k in v:
                        v[k] = "<in a snapper snapshot>"
        subs.sort(key=lambda v: str(v.get("path") or ""))
        ds = fs.get("default_subvolume")
        if isinstance(ds, dict) and SNAPPER_SLOT.search(str(ds.get("path") or "")):
            ds["id"] = "<a snapper snapshot's>"
        qs = fs.get("qgroups") or []
        for q in qs:
            path = str(q.get("path") or "")
            if str(q.get("qgroupid") or "").startswith("0/") and (SNAPPER_SLOT.search(path) or IN_SLOT.search(path)):
                q["qgroupid"] = f"0/<{path}>"
        qs.sort(key=lambda q: (str(q.get("qgroupid") or "")[:2], str(q.get("path") or ""), str(q.get("qgroupid") or "")))
    return d


# A Timeshift snapshot in btrfs mode: TOP/timeshift-btrfs/snapshots/NAME/@...
# (load's timeshift_snapshot()).
TIMESHIFT_SNAPSHOT = re.compile(r"^(<FS_TREE>/)?timeshift-btrfs/snapshots/[^/]+/@[^/]*$")


TOP_ROW = "/.bko-holt/btrfs/"


def top_rows(d):
    """{btrfs UUID: the paths left out} of D's rows for a btrfs's top level
    (docs/design/unreached-subvolumes.md, 3.1)."""
    st = d.get("storage") or {}
    uuids = {TOP_ROW + str(fs.get("uuid")): fs.get("uuid") for fs in st.get("btrfs") or []}
    return {uuids[b["path"]]: b.get("exclude") or [] for b in st.get("backup_sources") or []
            if b.get("path") in uuids and b.get("fstype") == "btrfs" and not b.get("from")}


def row_has(rows, uuid, path):
    """Whether the row of the btrfs UUID covers the subvolume PATH."""
    return uuid in rows and not any(f"/{path}/".startswith(x.rstrip("/") + "/") for x in rows[uuid])


def row_kin(d):
    """{btrfs UUID: {a subvolume that D's row for its top level covers: (whether
    load makes it as a snapshot, its relatives among the mounted live ones, all of
    its relatives)}}.
    Load does where it has files, nothing is nested in it and it has such a
    relative, by the parent UUIDs, either way, in any number of steps (rule R2 of
    docs/design/unreached-subvolumes.md).  The others come back with "the rest":
    in full, as no snapshot of anything."""
    out, rows = {}, top_rows(d)
    for fs in (d.get("storage") or {}).get("btrfs") or []:
        uuid = fs.get("uuid")
        if uuid not in rows:
            continue
        subs = {str(v.get("path")).removeprefix("<FS_TREE>/"): v for v in fs.get("subvolumes") or []}
        mounted = {str(m.get("subvol")).lstrip("/") for m in fs.get("mounted_subvolumes") or []}
        out[uuid] = {}
        for p in subs:
            if not row_has(rows, uuid, p):
                continue
            kin, step = {p}, [p]
            while step:
                x = subs[step.pop()]
                new = [q for q, v in subs.items() if q not in kin and
                       (x.get("uuid") and x["uuid"] == v.get("parent_uuid") or v.get("uuid") and v["uuid"] == x.get("parent_uuid"))]
                kin.update(new)
                step += new
            live = sorted(q for q in kin & mounted if not subs[q].get("readonly"))
            nested = any(q.startswith(p + "/") for q in subs)
            out[uuid][p] = (bool(live) and not nested and unmounted_has_files(subs[p]) is not False, live, kin)
    return out


def row_parents(src, dst, kin):
    """What KIN (row_kin) says of a subvolume's parent, put into SRC where DST
    has it so: a snapshot that comes back with the rest has none any more, an
    old root that had none is made as a snapshot, and a live subvolume that was
    made from one of them (`timeshift --restore`'s @) is made first here, so it
    has none.  The paths of each."""
    full, made, first = [], [], []
    there = {(fs.get("uuid"), v.get("path")): v for fs in (dst.get("storage") or {}).get("btrfs") or [] for v in fs.get("subvolumes") or []}
    for fs in (src.get("storage") or {}).get("btrfs") or []:
        covered = {v["uuid"] for v in fs.get("subvolumes") or []
                   if v.get("uuid") and str(v.get("path")).removeprefix("<FS_TREE>/") in kin.get(fs.get("uuid"), {})}
        mounted = {str(m.get("subvol")).lstrip("/") for m in fs.get("mounted_subvolumes") or []}
        for v in fs.get("subvolumes") or []:
            p = str(v.get("path")).removeprefix("<FS_TREE>/")
            new = there.get((fs.get("uuid"), v.get("path")))
            if p in mounted and v.get("parent_uuid") in covered and new is not None and new.get("parent_uuid") is None:
                v["parent_uuid"] = None
                first.append(p)
                continue
            snapshot = kin.get(fs.get("uuid"), {}).get(p, (None,))[0]
            if new is None or snapshot is None or bool(v.get("parent_uuid")) == bool(new.get("parent_uuid")) or snapshot != bool(new.get("parent_uuid")):
                continue
            v["parent_uuid"] = new.get("parent_uuid")
            (made if snapshot else full).append(p)
    return full, made, first


def timeshift_left_out(src, rows):
    """Timeshift's snapshots (BigLinux's; docs/design/biglinux.md, decision
    3) aren't in the backup, but for those that ROWS (top_rows) cover, so
    load leaves them out with a note ("N Timeshift snapshots (NAMES) are
    not in the backup; not made"): they
    come off the source's subvolume list, and their level-0 qgroups with
    them, where nothing mounts them, as load decides.  One the restored
    dump has all the same is a DIFF.  The paths it took off."""
    out = []
    for fs in (src.get("storage") or {}).get("btrfs") or []:
        mounted = {str(m.get("subvol") or "").lstrip("/") for m in fs.get("mounted_subvolumes") or []}
        gone = [v for v in fs.get("subvolumes") or []
                if TIMESHIFT_SNAPSHOT.search(str(v.get("path") or "")) and str(v.get("path")).removeprefix("<FS_TREE>/") not in mounted
                and not row_has(rows, fs.get("uuid"), str(v.get("path")).removeprefix("<FS_TREE>/"))]
        if not gone:
            continue
        ids = {f"0/{v.get('id')}" for v in gone}
        fs["subvolumes"] = [v for v in fs["subvolumes"] if not any(v is g for g in gone)]
        if isinstance(fs.get("qgroups"), list):
            fs["qgroups"] = [q for q in fs["qgroups"] if str(q.get("qgroupid")) not in ids]
        out += [str(v.get("path")).removeprefix("<FS_TREE>/") for v in gone]
    return out


def unmounted_has_files(v):
    """Whether the subvolume V of a dump has files, where no mount shows it
    (its properties are then null); None where the dump doesn't say."""
    return (v.get("space") or {}).get("has_files") if v and v.get("properties", 0) is None else None


def emptied_subvolumes(src, dst, rows):
    """What ROWS (top_rows) cover, mounted nowhere, that had files on the
    source and has none here, a line each."""
    there = {(fs.get("uuid"), v.get("path")): v for fs in (dst.get("storage") or {}).get("btrfs") or [] for v in fs.get("subvolumes") or []}
    return [f"{v['path']}: it had files on the source, the backup has them, and it is empty here"
            for fs in (src.get("storage") or {}).get("btrfs") or [] for v in fs.get("subvolumes") or []
            if row_has(rows, fs.get("uuid"), v.get("path")) and unmounted_has_files(v) is True
            and unmounted_has_files(there.get((fs.get("uuid"), v.get("path")))) is False]


def judge_snaps(layout, src_path, dst_path):
    """What ht1.sh's SNAPS said with HT_TOP_ROW on the source (SRC_PATH) and on the
    restored system: `btrfs filesystem du` of every subvolume, of the whole btrfs
    (ALL) and of /boot (BOOT).  Each snapshot must be there, read-only if it was,
    with at most twice the source's exclusive bytes plus 64 MiB, as ht1.sh's
    snaps_check has it.  That alone doesn't see snapshots that share with each
    other and not with the live system.  So also: what the btrfs holds beside the
    live subvolumes (the row's "exclude") may be at most 64 MiB more than on the
    source, and /boot's size, as load writes the live one anew.  What
    comes back with the rest (row_kin) is in full, so its size is allowed."""
    d = load_json(layout)
    [(uuid, kin)] = row_kin(d).items()
    left_out = [x.strip("/") for x in top_rows(d)[uuid]]
    mounted = {str(m.get("subvol")).lstrip("/") for fs in d["storage"]["btrfs"] for m in fs.get("mounted_subvolumes") or []}
    subs = {str(v.get("path")).removeprefix("<FS_TREE>/"): v for fs in d["storage"]["btrfs"] for v in fs.get("subvolumes") or []}
    snapshots = {p for p, v in subs.items() if v.get("readonly") or v.get("parent_uuid") and p not in mounted}

    def read(path):
        out = {}
        with open(path, encoding="utf-8", errors="surrogateescape") as f:
            for line in f:
                m = re.match(r"(?:SNAP (.*) ro=(\S+)|(ALL|BOOT)) total=(\d+) excl=(\d+) shared=(\d+)(?: bootx=(\d+))?$", line)
                if m:
                    out[m[1] or "/" + m[3]] = dict(zip(("total", "excl", "shared", "bootx"), map(int, m.groups("0")[3:])), ro=m[2])
        return out

    src, dst = read(src_path), read(dst_path)
    bad, slack = 0, 64 * MIB

    def say(is_ok, text):
        nonlocal bad
        bad += not is_ok
        print(("ok " if is_ok else "FAIL ") + text)

    full = 0
    for p in sorted(kin.keys() | snapshots):
        a, b = src.get(p), dst.get(p)
        if not a or not b:
            say(False, f"{p}: no sizes from the {'restored system: missing?' if a else 'source'}")
            continue
        if p in kin and not kin[p][0]:
            full += a["total"]
            say(True, f"{p} restored in full, {b['total'] / MIB:.1f} MiB")
            continue
        if a["ro"] == "true" != b["ro"]:
            say(False, f"{p} not read-only")
            continue
        say(b["excl"] - b["bootx"] <= 2 * a["excl"] + slack,
            f"{p} ro={b['ro']} excl {b['excl'] / MIB:.1f} MiB (source {a['excl'] / MIB:.1f} MiB) of {b['total'] / MIB:.1f} MiB")
    lacks = [f"{x} ({who})" for who, r in (("source", src), ("restored", dst)) for x in ("/ALL", "/BOOT", *left_out) if x not in r]
    if lacks:
        say(False, f"no sizes, so what the snapshots share with the live system isn't checked: {', '.join(lacks)}")
    else:
        was, here = (sum(r["/ALL"][k] - sum(r[x][k] for x in left_out) for k in ("excl", "shared")) for r in (src, dst))
        more = slack + src["/BOOT"]["total"] + full
        say(here <= was + more, f"beside the live subvolumes the btrfs holds {here / MIB:.1f} MiB (source {was / MIB:.1f} MiB, and up to {more / MIB:.1f} MiB more is right)")
    sys.exit(1 if bad else 0)


def _subvol_id(v):
    i = v.get("id")
    return i if isinstance(i, int) and not isinstance(i, bool) else None


# A note of load's plan (load/shared.rs, `plan_among`): a snapshot that gets another ID here.
PLAN_MOVED = re.compile(r"#   - btrfs (\S+): (.+): ID (\d+) on the source, (\d+) here "
                        r"\((?:a subvolume made after it on the source is made first here|too many IDs before it are no subvolume's here)\)")


def plan_lines(path, use):
    """The lines of load's plan at PATH; None, said in a line with its USE,
    when it can't be read or isn't a plan."""
    try:
        with open(path, encoding="utf-8", errors="surrogateescape") as f:
            lines = f.read().split("\n")
        if any(x.startswith("# bko-holt load plan for ") for x in lines):
            return lines
        why = "not load's plan"
    except OSError as e:
        why = str(e)
    print(f"no plan to compare {use} with: {path}: {why}")
    return None


def plan_moved_ids(path):
    """{btrfs UUID: {subvolume path: (ID on the source, ID here)}}, as the
    notes of load's plan at PATH announce them; None with no plan."""
    lines = plan_lines(path, "the btrfs snapshots' IDs")
    if lines is None:
        return None
    out = {}
    for m in filter(None, map(PLAN_MOVED.fullmatch, lines)):
        out.setdefault(m[1], {})[m[2]] = (int(m[3]), int(m[4]))
    return out


def plan_is_late(path):
    """Whether load's plan at PATH makes btrfs snapshots after boot (its stage
    snapshots, as ht1-lib.sh's ht_load_stages reads it); None with no plan."""
    lines = plan_lines(path, "the menu of snapshots") if path else None
    return None if lines is None else "# ---- snapshots ----" in lines


def btrfs_ids(d):
    """[{subvolume path: its ID}] of D's btrfs filesystems, snapper's slots
    too, whose IDs btrfs_by_path takes out."""
    return [{str(v.get("path") or "").removeprefix("<FS_TREE>/"): v["id"] for v in fs.get("subvolumes") or [] if _subvol_id(v) is not None}
            for fs in (d.get("storage") or {}).get("btrfs") or []]


def snapper_ids(src, dst, plan):
    """The IDs of snapper's snapshots, and of the subvolumes in them, that are
    in both dumps, which must be as they are before btrfs_by_path: with PLAN
    (plan_moved_ids'), each must have the ID it announced for the source's,
    or else the source's.  (Load's reason isn't asked for, as
    moved_as_planned does: after a rollback, one may move only because the
    slot before it, an older one, did.)  One that is missing is a DIFF by its
    path.  Without PLAN, nothing.  -> (problems, how many were compared)."""
    bad, n = [], 0
    if plan is None:
        return bad, n
    fa, fb = ((d.get("storage") or {}).get("btrfs") or [] for d in (src, dst))
    # (By UUID; by place where the restored one has another, as with --new-uuids.)
    place = {fs.get("uuid"): i for i, fs in enumerate(fb)}
    ia, ib = btrfs_ids(src), btrfs_ids(dst)
    for i, fs in enumerate(fa):
        uuid = fs.get("uuid")
        j = place.get(uuid, i if len(fa) == len(fb) else None)
        if j is None:
            continue
        told = plan.get(uuid) or {}
        for p, a in ia[i].items():
            if p not in ib[j] or not (SNAPPER_SLOT.search(p) or IN_SLOT.search(p)):
                continue
            n += 1
            was, here = told.get(p, (None, None))
            want, why = (here, "as load's plan announced") if was == a else (a, "the source's, as load's plan announced no other")
            if ib[j][p] != want:
                bad.append(f"btrfs {uuid}: {p}: ID {ib[j][p]}, not {want} ({why})")
    return bad, n


def moved_as_planned(sa, sb, told, ids_a, ids_b):
    """{source ID: ID here} that load's plan announced (TOLD: path to both).
    One is left out, and so a DIFF if it moved, unless its source ID is the
    dump's, it is a snapshot on both sides, and the move has one of load's two
    reasons: a subvolume with a later ID on the source has an earlier one here
    (or isn't here), or more than 4096 IDs before it were free.  IDS_A and
    IDS_B are btrfs_ids' of the two."""
    m = {}
    for p, (a, b) in told.items():
        if p not in sa or p not in sb or sa[p]["id"] != a or not (sa[p].get("parent_uuid") and sb[p].get("parent_uuid")):
            continue
        if a - b > 4096 or any(i > a and ids_b.get(q, 0) < b for q, i in ids_a.items()):
            m[a] = b
    return m


def moved_unplanned(sa, sb):
    """The same with no plan to go by, so only what every restore in the
    source's order gives: each moved subvolume is a snapshot on both sides;
    every other one's ID is past none of theirs here; each had a subvolume
    after it on the source; and they keep their source order."""
    moved = [p for p in sa if p in sb and sa[p]["id"] != sb[p]["id"]
             and sa[p].get("parent_uuid") and sb[p].get("parent_uuid")]
    rest_a = [v["id"] for p, v in sa.items() if p not in moved]
    rest_b = [v["id"] for p, v in sb.items() if p not in moved]
    if any(sb[p]["id"] <= max(rest_b, default=0) or sa[p]["id"] >= max(rest_a, default=0) for p in moved):
        return {}
    if sorted(moved, key=lambda p: sb[p]["id"]) != sorted(moved, key=lambda p: sa[p]["id"]):
        return {}
    return {sa[p]["id"]: sb[p]["id"] for p in moved}


def shared_snapshot_ids(src, dst, plan=None, ids=None):
    """A btrfs snapshot load makes after the main restore, as a snapshot of
    its restored base so that it shares its extents (a shared snapshot:
    docs/design/btrfs-snapshots.md, restore step 4), gets the next free ID
    when a subvolume after it on the source was made first: the plan's note
    "ID 262 on the source, 268 here" (KDE Linux's @system/.etc.EPOCH, a
    snapshot of @system/etc, before its etc.mstack.v/ subvolumes).  btrfs
    IDs can't be set, only burnt up to.  Which ID each gets depends on what
    load makes first (format's, then the live ones, then the late ones, and
    those the newest first where not all may fit: docs/design/live-first.md),
    and a later one may still get its own, above a moved one's (KDE Linux:
    262 -> 266, and 267 as it was).  The dumps don't say that; the plan does.
    So with PLAN (plan_moved_ids'; IDS: btrfs_ids of the two dumps), each
    must have the very ID it announced, and every other its source ID
    (moved_as_planned).  With none, the strict rule (moved_unplanned).
    Such a subvolume's source ID, and what names it (its level-0 qgroup, a
    qgroup's parents, a subvolume's parent and top_level, the default
    subvolume), become its ID here, in SRC.  Otherwise nothing changes, and
    the IDs are DIFFs.  Snapper's slots are snapper_ids'.  The (path,
    source ID, ID here) of each moved."""
    out = []
    pairs = zip((src.get("storage") or {}).get("btrfs") or [], (dst.get("storage") or {}).get("btrfs") or [])
    for n, (fa, fb) in enumerate(pairs):
        sa = {str(v.get("path")): v for v in fa.get("subvolumes") or [] if _subvol_id(v) is not None}
        sb = {str(v.get("path")): v for v in fb.get("subvolumes") or [] if _subvol_id(v) is not None}
        if plan is None:
            m = moved_unplanned(sa, sb)
        else:
            m = moved_as_planned(sa, sb, plan.get(fa.get("uuid")) or {}, ids[0][n], ids[1][n])
        if not m:
            continue
        out += sorted(((p, v["id"], m[v["id"]]) for p, v in sa.items() if v["id"] in m), key=lambda x: x[2])
        for v in fa.get("subvolumes") or []:
            for k in ("id", "parent", "top_level"):
                if isinstance(v.get(k), int) and v[k] in m:
                    v[k] = m[v[k]]
        ds = fa.get("default_subvolume")
        if isinstance(ds, dict) and isinstance(ds.get("id"), int) and ds["id"] in m:
            ds["id"] = m[ds["id"]]

        def q(x):
            lv, _, n = str(x).partition("/")
            return f"0/{m[int(n)]}" if lv == "0" and n.isdigit() and int(n) in m else x
        for g in fa.get("qgroups") or []:
            if "qgroupid" in g:
                g["qgroupid"] = q(g["qgroupid"])
            if isinstance(g.get("parents"), list):
                g["parents"] = [q(x) for x in g["parents"]]
        if isinstance(fa.get("qgroups"), list):
            fa["qgroups"].sort(key=lambda g: (str(g.get("qgroupid") or "")[:2], str(g.get("path") or ""), str(g.get("qgroupid") or "")))
    return out


def md_by_name(d):
    """A named md array (Anaconda's /dev/md/boot, /dev/md/pv00) gets its
    kernel number, md127 downwards, in the order the arrays come up at boot,
    as mdadm.conf gives it none: each such mdN is called md:NAME throughout
    the dump instead (its device number too), and md_arrays are sorted by
    those names.  A numbered array (/dev/md/0, md0) keeps its name."""
    ren = {}
    for a in (d.get("storage") or {}).get("md_arrays") or []:
        dn = str((a.get("md") or {}).get("devname") or "")
        if dn and not dn.isdigit() and re.fullmatch(r"md\d+", a.get("name") or ""):
            ren[a["name"]] = f"md:{dn}"
    if not ren:
        return d
    word = re.compile(r"\b(" + "|".join(map(re.escape, ren)) + r")\b")

    def walk(v):
        if isinstance(v, dict):
            return {(word.sub(lambda m: ren[m.group(1)], k) if isinstance(k, str) else k): walk(x) for k, x in v.items()}
        if isinstance(v, list):
            return [walk(x) for x in v]
        return word.sub(lambda m: ren[m.group(1)], v) if isinstance(v, str) else v

    d = walk(d)
    arrays = d["storage"]["md_arrays"]
    for a in arrays:
        if a.get("name") in ren.values():
            a["devno"] = f"9:<{a['name']}>"
    arrays.sort(key=lambda a: a.get("name") or "")
    return d


def dm_names(d):
    """{dm-N: its device-mapper name} of the dump's dm_devices."""
    return {x.get("name"): (x.get("dm") or {}).get("dm_name") for x in (d.get("storage") or {}).get("dm_devices") or []
            if (x.get("dm") or {}).get("dm_name")}


def dm_by_name(d):
    """A device-mapper device's kernel number (dm-N) is the order the
    volume groups came up at boot, which needn't be the source's (vanilla3:
    vos-var before vos-root after the restore): each dm-N is called
    dm:NAME (its device-mapper name) throughout the dump instead, its device
    number 253:<dm:NAME>, and dm_devices are sorted by those names.  main
    does it only when the two dumps number the same devices differently."""
    ren = {k: f"dm:{v}" for k, v in dm_names(d).items()}
    if not ren:
        return d
    word = re.compile(r"\b(" + "|".join(map(re.escape, sorted(ren, key=len, reverse=True))) + r")\b")

    def walk(v):
        if isinstance(v, dict):
            return {(word.sub(lambda m: ren[m.group(1)], k) if isinstance(k, str) else k): walk(x) for k, x in v.items()}
        if isinstance(v, list):
            return [walk(x) for x in v]
        return word.sub(lambda m: ren[m.group(1)], v) if isinstance(v, str) else v

    d = walk(d)
    devs = d["storage"]["dm_devices"]
    for x in devs:
        if x.get("name") in ren.values():
            x["devno"] = f"253:<{x['name']}>"
    devs.sort(key=lambda x: x.get("name") or "")
    return d


# A zvol's kernel name (zdN) or its partition's (zdNpM), bare or under /dev,
# the whole of a string.
ZD_NAME = re.compile(r"(/dev/)?(zd\d+)(?:p(\d+))?")
# storage's records of a configuration file: their words are the file's, but
# for the devices the dump found a line to name.
CONF_FILES = ("fstab", "vfstab", "crypttab", "dmcrypt", "mdadm_conf")
CONF_FOUND = ("resolves_to", "ambiguous")


def zvol_names(d):
    """{zdN: its dataset} of the dump's zvols (storage.disks), by udev's
    /dev/zvol/DATASET link, as load finds them."""
    out = {}
    for x in (d.get("storage") or {}).get("disks") or []:
        ds = next((v[len("/dev/zvol/"):] for v in x.get("links") or [] if isinstance(v, str) and v.startswith("/dev/zvol/")), None)
        if ds and re.fullmatch(r"zd\d+", x.get("name") or ""):
            out[x["name"]] = ds
    return out


def zvols_by_link(src, dst):
    """A zvol's kernel number (zdN) is the order its pool's zvols came up in
    at this import: it changes from one import of a pool to the next (R11-A,
    2026-12-23: rpool/r11/thinafter was zd0 on the source, zd48 restored),
    and load doesn't choose it.  So where the two dumps number their zvols
    differently, a zvol is compared with the one of its dataset, by the
    /dev/zvol/DATASET link: storage.disks has the zvols after the other
    disks, first those both dumps have, in the order of their datasets, then
    those only one has (each a DIFF); a zdN is called zvol:DATASET and
    /dev/zdN /dev/zvol/DATASET wherever storage names it (a partition's
    zdNpM: ...-partM; the words of CONF_FILES stay the file's), and its
    device number is that name's.  Its by-diskseq link is main's to ignore,
    as any disk's.  Which zvols there are, their sizes, block sizes and
    contents, and what is on them, stay compared.  Changes SRC and DST; the
    note, or None when their numbers agree or they share no zvol."""
    ns, nd = zvol_names(src), zvol_names(dst)
    both = set(ns.values()) & set(nd.values())
    if ns == nd or not both:
        return None
    for d, names in ((src, ns), (dst, nd)):
        def named(v):
            m = ZD_NAME.fullmatch(v)
            ds = names.get(m.group(2)) if m else None
            if ds is None:
                return v
            return ("/dev/zvol/" if m.group(1) else "zvol:") + ds + (f"-part{m.group(3)}" if m.group(3) else "")

        def walk(v, conf):
            if isinstance(v, dict):
                return {(k if conf else named(k)): walk(x, conf and k not in CONF_FOUND) for k, x in v.items()}
            if isinstance(v, list):
                return [walk(x, conf) for x in v]
            return named(v) if isinstance(v, str) and not conf else v

        def place(x):
            ds = names.get(x.get("name"))
            if ds in both:
                return 1, ds
            return (2, ds or x["name"]) if re.fullmatch(r"zd\d+", x.get("name") or "") else (0, "")

        st = d["storage"]
        st["disks"].sort(key=place)
        for x in st["disks"]:
            for y in [x] + (x.get("partitions") or []) if x.get("name") in names else []:
                y["devno"] = f"<{named(y['name'])}'s>"
        d["storage"] = {k: walk(x, k in CONF_FILES) for k, x in st.items()}
    rs, rd = {v: k for k, v in ns.items()}, {v: k for k, v in nd.items()}
    return ("zvols compared by their /dev/zvol links: their zdN differ ("
            + ", ".join(f"{ds} {rs.get(ds, 'none')} -> {rd.get(ds, 'none')}" for ds in sorted(set(rs) | set(rd)) if rs.get(ds) != rd.get(ds)) + ")")


def lvcreate_made(d):
    """The LVs load makes anew by lvcreate, which vgcfgrestore can't
    (docs/design/vanillaos.md, V3): each thin pool, its data and metadata
    LVs, the group's pool metadata spare and the thin LVs, as {(VG, LV)},
    with their LV UUIDs; their groups' LV lists sorted by name (lvcreate
    writes them in its own order).  Returns (names, uuids)."""
    names, uuids = set(), set()
    for vg in ((d.get("storage") or {}).get("lvm") or {}).get("volume_groups") or []:
        lvs = vg.get("logical_volumes") or []
        made = set()
        for lv in lvs:
            for s in lv.get("segments") or []:
                if s.get("type") == "thin-pool":
                    made |= {lv.get("name"), s.get("metadata"), s.get("pool")}
                elif s.get("type") == "thin":
                    made.add(lv.get("name"))
        if not made:
            continue
        made |= {lv.get("name") for lv in lvs if re.fullmatch(r"lvol\d+_pmspare", lv.get("name") or "")}
        lvs.sort(key=lambda lv: lv.get("name") or "")
        for lv in lvs:
            if lv.get("name") in made:
                names.add((vg.get("name"), lv.get("name")))
                uuids.add(lv.get("id"))
    return names, uuids


# A volume group's own fields LVM rewrites with any commit, not the group's
# layout: lvm_seqno_why's sign of a fitted group is any other one differing.
LVM_COMMIT_FIELDS = re.compile(r"^(seqno|creation_host|physical_volumes\.\d+\.device_hint)$")


def lvm_seqno_why(k, va, vb, src, plan, a, b):
    """Why volume group N's seqno (K: storage.lvm.volume_groups.N.seqno) may
    be VB on the restored system where the source's is VA, or None.  load
    restores a group at the source's seqno (docs/design/layload.md, "LVM:
    from metadata"): the restored /etc/lvm/backup is the source's, and a
    group at another seqno makes the restored system's first LVM command
    (its boot's autoactivation) archive it into /etc/lvm/archive and write
    it anew, which BackShot1's manifest then shows.  Both dumps are made
    after a boot, so LVM's boot-time writes are on both sides.  Load's
    exceptions all land above the source's, never below:
    - a group with a thin pool (in SRC, the dump load was given): lvcreate
      commits a pool or a thin LV two or three times, so load keeps the
      dump's seqno in its metadata file;
    - with --fit (PLAN), a group the fit changed (load's Fit::vgs): the one
      judge.py's own plan resizes, or any whose record differs in the dumps
      but for LVM_COMMIT_FIELDS (a PV's size or extents, an LV's size or
      segments, each held to the plan on its own);
    - a source seqno too small for close's lvchanges (one commit each, for a
      read-only LV and an ACTIVATION_SKIP LV): the file's seqno is at least
      0, vgcfgrestore commits 1, so the group lands at 1 + those.
    Not seen here: a resumed load (HT_RESUME, debug-only), whose second close
    runs those lvchanges again."""
    m = re.fullmatch(r"storage\.lvm\.volume_groups\.(\d+)\.seqno", k)
    if not m:
        return None
    if va is None:
        return "the source's dump records no seqno for the group: load's metadata file has nothing to keep"
    if not (isinstance(va, int) and isinstance(vb, int)):
        return None
    v = int(m.group(1))
    groups = ((src.get("storage") or {}).get("lvm") or {}).get("volume_groups") or []
    if v >= len(groups):
        return None
    vg = groups[v]
    lvs = vg.get("logical_volumes") or []
    if vb > va and any(s.get("type") == "thin-pool" for lv in lvs for s in lv.get("segments") or []):
        return ("a group with a thin pool: load keeps the dump's seqno in its metadata file (lvcreate commits a pool "
                "or a thin LV two or three times), so it lands above the source's")
    if vb > va and plan is not None:
        at = f"storage.lvm.volume_groups.{v}."
        changed = v in plan["vgs"] or any(
            x.startswith(at) and not LVM_COMMIT_FIELDS.match(x[len(at):]) and a.get(x, ABSENT) != b.get(x, ABSENT)
            for x in set(a) | set(b))
        if changed:
            return ("a group the fit changed: load keeps the dump's seqno in its metadata file (the restored "
                    "/etc/lvm/backup describes the group before the fit), so it lands above the source's")
    writes = 0
    for lv in lvs:
        flags = list(lv.get("status") or []) + list(lv.get("flags") or [])
        writes += "ACTIVATION_SKIP" in flags
        writes += lv.get("status") is not None and "WRITE" not in flags
    if va < 1 + writes and vb == 1 + writes:
        return (f"the source's seqno {va} is below vgcfgrestore's commit and close's {writes} lvchange(s) "
                f"(read-only, ACTIVATION_SKIP), so the group lands at {1 + writes}")
    return None


# A dm device's LVM layer (dm.lv_layer, its dm UUID's suffix) that reads a
# thin pool's data: the data LV, the pool's target, and the pool LV's own.
THIN_POOL_LAYERS = ("tdata", "tpool", "pool")


def pool_sub_lvs(d):
    """{(VG, LV): (its extents in all, {(segment type, stripe count)})} of
    dump D's thin pools' data and metadata LVs and the groups' pool metadata
    spares: lvcreate places them, and may split one into several segments
    (qf6b qubes43: the source's vm-pool_tdata one segment of 8826 extents,
    the restored one 5120 + 3706), so only their total and their segments'
    kinds are layout."""
    out = {}
    for vg in ((d.get("storage") or {}).get("lvm") or {}).get("volume_groups") or []:
        lvs = vg.get("logical_volumes") or []
        subs = set()
        for lv in lvs:
            for s in lv.get("segments") or []:
                if s.get("type") == "thin-pool":
                    subs |= {s.get("metadata"), s.get("pool")}
        if not subs:
            continue
        for lv in lvs:
            if lv.get("name") in subs or re.fullmatch(r"lvol\d+_pmspare", lv.get("name") or ""):
                segs = lv.get("segments") or []
                out[(vg.get("name"), lv.get("name"))] = (
                    sum(s.get("extent_count") or 0 for s in segs),
                    {(s.get("type"), s.get("stripe_count")) for s in segs})
    return out


def sort_holders(v):
    """Every holders list in V sorted, in place: sysfs lists a device's
    holders in the order they were made (qf6b qubes43: the restored LUKS
    device's root-pool_tmeta, root-pool_tdata and swap in load's order of
    lvcreates, not the installer's), so the set is compared, not the order."""
    if isinstance(v, dict):
        for k, x in v.items():
            if k == "holders" and isinstance(x, list) and all(isinstance(h, str) for h in x):
                x.sort()
            else:
                sort_holders(x)
    elif isinstance(v, list):
        for x in v:
            sort_holders(x)


def sort_seen_at(st):
    """STORAGE's only_seen_at and mounted_over (holt/src/covered.rs) sorted, in
    place, and each entry's seen_at: the dump writes them in the order of the
    kernel's mount table, and snapd mounts its snaps in no fixed order at boot
    (t2h-20261226T2343-1eb3-r2 uc24: 40 fields, the same 51 entries).
    Load reads them as sets.  Every entry is compared, and how often it's there."""
    text = lambda x: json.dumps(x, sort_keys=True)
    for k in ("only_seen_at", "mounted_over"):
        if isinstance(st.get(k), list):
            for e in st[k]:
                if isinstance(e, dict) and isinstance(e.get("seen_at"), list):
                    e["seen_at"].sort(key=text)
            st[k].sort(key=text)


def fs_thin_lvs(d):
    """{(VG, LV)} of dump D's thin LVs that hold a filesystem the backup
    reads: its dm device has a filesystem content, isn't a raw volume, and
    is a backup source's device (so judge.py fs compares what it holds).
    Such an LV's mapped_bytes is how much its restored filesystem wrote,
    not layout; an LV holding anything else (a raw volume, nothing) keeps
    its mapping compared, which is all that would show it came back empty."""
    st = d.get("storage") or {}
    backed = {s.get("device") for s in st.get("backup_sources") or [] if s.get("device")}
    dms = {}
    for x in st.get("dm_devices") or []:
        dm = x.get("dm") or {}
        c = x.get("content") if isinstance(x.get("content"), dict) else {}
        if dm.get("vg") and dm.get("lv") and c.get("usage") == "filesystem" and c.get("type") \
                and not x.get("raw_volume") and x.get("name") in backed:
            dms[(dm.get("vg"), dm.get("lv"))] = c.get("type")
    return {w for w, (_, seg) in thin_lvs(d).items() if seg.get("type") == "thin" and w in dms}


def fs_thin_pools(d, fs_thins):
    """{(VG, POOL)} of dump D's thin pools whose every thin LV is in
    FS_THINS (fs_thin_lvs), and that have one at least: their used data and
    metadata are only what those filesystems wrote."""
    pools = {}
    for (vg, _), (lv, seg) in thin_lvs(d).items():
        if seg.get("type") == "thin":
            pools.setdefault((vg, seg.get("thin_pool")), []).append((vg, lv.get("name")) in fs_thins)
    return {w for w, ok in pools.items() if ok and all(ok)}


def geli_records(d):
    """GELI providers (docs/design/geli.md) in dump D: (holder, record), the
    flattened paths of the disk or partition that holds one and of its geli
    record: a geli object on it or in its content, or a content of type geli.
    The same reading as ht1-bsd.sh's geli_provs, where the shape may move."""
    out = []
    for i, disk in enumerate((d.get("storage") or {}).get("disks") or []):
        for at, x in [(f"storage.disks.{i}", disk)] + [(f"storage.disks.{i}.partitions.{j}", p) for j, p in enumerate(disk.get("partitions") or [])]:
            c = x.get("content") if isinstance(x.get("content"), dict) else {}
            if isinstance(x.get("geli"), dict):
                out.append((at, at + ".geli"))
            elif isinstance(c.get("geli"), dict):
                out.append((at, at + ".content.geli"))
            elif c.get("type") == "geli":
                out.append((at, at + ".content"))
    return out


def geli_key(k, records):
    """K, a field inside a GELI provider's own probe (its zfs_member, its
    UFS), as the same field of a partition's content, so IGNORED's rules for
    those apply there too; else K."""
    for holder, rec in records:
        m = re.match(re.escape(rec) + r"\.content\.(?:\d+\.)?(.+)$", k)
        if m:
            return f"{holder}.content.{m.group(1)}"
    return k


def flatten(v, path, out):
    if isinstance(v, dict) and isinstance(v.get("links"), list) and isinstance(v.get("content"), dict):
        # A by-uuid link that isn't the content's own UUID names a member
        # (bcachefs's device UUID): compared as such, its value ignored.
        own = v["content"].get("uuid")
        links = []
        for x in v["links"]:
            if isinstance(x, str) and x.startswith("/dev/disk/by-uuid/") and x[len("/dev/disk/by-uuid/"):] != own:
                out[f"{path}.links.{len(links)}:member"] = x
                links.append("/dev/disk/by-uuid/<member>")
            else:
                links.append(x)
        # Sorted again: the member's new UUID sorts elsewhere among the links.
        v = dict(v, links=sorted(links, key=str))
    if isinstance(v, dict) and v.get("type") in ("ufs", "hammer2", "redoxfs") and "uuid" in v:
        # UFS's UUID is its fs_id, which newfs picks at random; HAMMER2's and
        # RedoxFS's newfs take none either.
        out[f"{path}.uuid:ufs"] = v["uuid"]
        v = {k: x for k, x in v.items() if k != "uuid"}
    if isinstance(v, dict):
        for k, x in v.items():
            flatten(x, f"{path}.{k}" if path else k, out)
    elif isinstance(v, list):
        for i, x in enumerate(v):
            flatten(x, f"{path}.{i}" if path else str(i), out)
    elif re.search(r"\.subvolumes\.\d+\.parent_uuid$", path):
        # Whether it's a snapshot; the origin's UUID itself is new.
        out[path] = v is not None
        out[path + ":set"] = v
    else:
        out[path] = v


# A path in a snapshot tree: PREFIX.snapshots/.../(root|snapshot)/REST, the
# first root or snapshot component after .snapshots/ the snapshot's own
# root (snapper's .snapshots/N/snapshot, AnduinOS's
# .snapshots/anduinos-btrfs-snapshots-manager/deployments/ID/root), its
# live counterpart PREFIX + REST.
SNAPSHOT_TREE = re.compile(r"^((?:.*/)?)\.snapshots/(?:[^/]+/)*?(?:root|snapshot)/(.+)$")
SNAPSHOT_HOLE_KINDS = ("holes gained", "allocation lost", "holes lost", "holes lost (sub-block)")
FS_NOCOW_FL = 0x00800000


def snapshot_holes_why(kind, p, before, after, top=None):
    """judge_fs's excuse for KIND, a sparseness difference of P, a file in
    a snapshot tree (SNAPSHOT_TREE; with TOP, a subvolume that load makes as
    a snapshot, by row_kin), or None.  Load makes such a snapshot as
    a snapshot of the restored live subvolume, then restores the snapshot's
    own files into it with --exact --clone-from: a file whose bytes already
    match is kept as it is, its extents shared with the live copy (the
    restore punches no holes into it, and on btrfs fills them only in a
    NOCOW file: rustic_core's sparse.rs).  So where the source's two copies
    had the same bytes but not the same holes, the restored snapshot's file
    has the restored live copy's allocation.  Excused only when it is exactly that: the live
    counterpart is in both records, the source's two copies have the same
    size and SHA-256 and differ in holes or blocks, neither snapshot copy is
    NOCOW, and the restored snapshot copy has the restored live copy's
    size, SHA-256, blocks and holes."""
    if kind not in SNAPSHOT_HOLE_KINDS:
        return None
    if top:
        sub, rest = top.split(p)
        snapshot, kin, _ = top.kin.get(sub, (False, (), ()))
        lives = [(top.places[q] + "/" + rest).lstrip("/") for q in kin] if snapshot and rest else []
        before_live, after_live = (top.before, top.after) if lives else ({}, {})
    else:
        m = SNAPSHOT_TREE.match(p)
        lives, before_live, after_live = [m.group(1) + m.group(2)] if m else [], before, after
    return next((SNAPSHOT_HOLES_WHY for x in lives if has_lives_holes(before.get(p), after.get(p), before_live.get(x), after_live.get(x))), None)


SNAPSHOT_HOLES_WHY = ("a snapshot's file with its live copy's bytes but not its holes on the source: load makes the snapshot from the restored "
                      "live tree and the restore keeps a file whose bytes match as it is (--clone-from), so it has the restored live copy's "
                      "allocation, which it does")


def has_lives_holes(*records):
    """Whether the records of a snapshot's file, before and after, and of its
    live copy, before and after, are as snapshot_holes_why asks."""
    b, a, bl, al = (e or {} for e in records)
    if not all(e.get("type") == "file" for e in (b, a, bl, al)):
        return False
    if any(not isinstance(e.get("flags"), int) or e.get("flags") & FS_NOCOW_FL for e in (b, a)):
        return False
    if b.get("sha256") is None or (b.get("size"), b.get("sha256")) != (bl.get("size"), bl.get("sha256")):
        return False
    alloc = ("holes", "hole_blocks", "blocks")
    if all(b.get(f) == bl.get(f) for f in alloc):
        return False
    if any(a.get(f) is None or a.get(f) != al.get(f) for f in ("size", "sha256") + alloc) or a.get("sha256") != b.get("sha256"):
        return False
    return True


class Top:
    """For --top: the subvolumes that the row of the dump LAYOUT covers (KIN, by
    row_kin), where each mounted one is (PLACES), every one's path (SUBS), and the
    two systems' own records (BEFORE and AFTER)."""

    def __init__(self, layout, src, dst):
        d = load_json(layout)
        kin = row_kin(d)
        if not kin:
            sys.exit(f"judge.py fs: --top: {layout} has no row for a btrfs's top level")
        [(uuid, self.kin)] = kin.items()
        [fs] = [fs for fs in d["storage"]["btrfs"] if fs.get("uuid") == uuid]
        self.places = {str(m.get("subvol")).lstrip("/"): str(m.get("target")).rstrip("/") for m in fs.get("mounted_subvolumes") or []}
        self.subs = {str(v.get("path")).removeprefix("<FS_TREE>/") for v in fs.get("subvolumes") or []}
        self.src, self.dst = src, dst

    # (Large, and mostly not asked for.)
    before = functools.cached_property(lambda self: load_json(self.src))
    after = functools.cached_property(lambda self: load_json(self.dst))

    def split(self, p):
        """The subvolume that the path P is in, and P's path in it; ("", P) in the top level itself."""
        sub = p
        while sub and sub not in self.kin:
            sub = sub.rpartition("/")[0]
        return sub, p[len(sub):].lstrip("/")


def stub_why(kind, p, before, after, top):
    """With TOP: the excuse for the time of a folder P that is empty in both
    records and stands for a subvolume nested in the one that its snapshot is
    related to.  Btrfs shows a folder of its own there, made anew with the time of
    each first look, so no two records agree."""
    sub, rest = top.split(p)
    if kind != "mtime (dirs)" or not rest or not any(f"{q}/{rest}" in top.subs for q in top.kin.get(sub, (False, (), ()))[2]):
        return None
    if any(r.get(p, {}).get("type") != "dir" or any(k.startswith(p + "/") for k in r) for r in (before, after)):
        return None
    return "an empty folder in a snapshot, where its origin has a nested subvolume: btrfs gives it the time when it is first looked at"


# Snapper's slot of the booted root, the root itself again (openSUSE's /:
# its default subvolume, .snapshots/N/snapshot), and a path in it.
ROOT_ALIAS = re.compile(r"^(\.snapshots/\d+/snapshot)/(.+)$")
ALIAS_SAME = ("type", "size", "sha256", "mtime", "mode", "uid", "gid", "target")


def root_alias_slots(before, after):
    """The snapper slots that are the booted root met again (ROOT_ALIAS):
    each one's every file and symlink, in both records, the same file as
    the live path (ALIAS_SAME; not atime, which the walk's own reads can
    move between its two visits of one inode).  Its directories may differ
    (the mount points hidden under it: /boot/efi, /var), so aren't asked.
    A read-only snapshot of the root is another subvolume: the files the
    boot stage wrote are new in the live tree only, so its copies aren't
    the live ones in the restored record."""
    seen, bad = set(), set()
    for rec in (before, after):
        for p, e in rec.items():
            m = ROOT_ALIAS.match(p)
            if not m or e.get("type") == "dir" or m.group(1) in bad:
                continue
            live = rec.get(m.group(2))
            if live and all(e.get(f) == live.get(f) for f in ALIAS_SAME):
                seen.add(m.group(1))
            else:
                bad.add(m.group(1))
    return seen - bad


def root_alias_live(kind, p, before, after, diff, slots):
    """judge_fs's live counterpart of P when P is a path in one of SLOTS
    (root_alias_slots), the booted root seen again through its snapper
    slot, or None: the live path differs the same way (KIND), and P and it
    are the same in each record (a directory too)."""
    m = ROOT_ALIAS.match(p)
    if not m or m.group(1) not in slots or m.group(2) not in diff.get(kind, ()):
        return None
    live = m.group(2)
    for rec in (before, after):
        a, b = rec.get(p), rec.get(live)
        if not a or not b or any(a.get(f) != b.get(f) for f in ALIAS_SAME):
            return None
    return live


def judge_fs(fsmeta_py, src_path, dst_path, no_atime=False, new_uuids=False, reforms=(), swaps=(), th_booted=False, th_grow=False, th_arch="x86_64", kdelinux=None,
             gnomeos=False, eos_dump=(False, ()), sos_origins=None, drifted=False, late=None, top=None):
    import importlib.util
    spec = importlib.util.spec_from_file_location("fsmeta", fsmeta_py)
    fsmeta = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(fsmeta)
    before = load_json(src_path)
    after = load_json(dst_path)
    if kdelinux:
        if "@system" not in before or "etc.mstack.v" not in before:
            sys.exit(f"judge.py fs: --kdelinux is for a KDE Linux btrfs top level, and {src_path} has no @system and etc.mstack.v")
        if kdelinux == "newest":
            kdelinux = kdelinux_booted(before)
        if not kdelinux or f"etc.mstack.v/etc_{kdelinux}.mstack/rw/data" not in before:
            sys.exit(f"judge.py fs: --kdelinux: {src_path} has no etc.mstack.v/etc_{kdelinux}.mstack/rw/data")
        try:
            before, after = kdelinux_record(before, kdelinux), kdelinux_record(after, kdelinux)
        except ValueError as e:
            sys.exit(f"judge.py fs: --kdelinux: {e}")
    # What tells a distribution by its files.  (--top: nothing.  An old root there, or
    # the files of one, is no system that load makes bootable.)
    marks = {} if top else before
    # GNOME OS (GNOMEOS_SOURCE's comment): its UKIs judged without their boot
    # counters; renamed, the ones that lost or gained one.
    gos = any(re.search(GNOMEOS_SOURCE, p) for p in marks)
    if gnomeos and not gos:
        sys.exit(f"judge.py fs: --gnomeos is for a GNOME OS tree, and {src_path} has no boot/EFI/org.gnome.os/shimx64.efi nor boot/EFI/Linux/gnomeos_*.efi")
    renamed = []
    if gos:
        mb, ma = {gnomeos_path(p) for p in before}, {gnomeos_path(p) for p in after}
        renamed = sorted(p for p in set(before) ^ set(after) if gnomeos_path(p) != p and gnomeos_path(p) in mb & ma)
        before, after = renamed_record(before, gnomeos_path), renamed_record(after, gnomeos_path)
    diff = fsmeta.differences(before, after)
    # rEFInd (PikaOS) is kept, not reinstalled: on a source that has it, its
    # ESP files and refind_linux.conf get no boot-stage excuse.
    refind = any(re.search(REFIND_SOURCE, p) for p in marks)
    anduin = any(re.search(ANDUINOS_SOURCE, p) for p in marks)
    abroot = any(re.search(ABROOT_SOURCE, p) for p in marks)
    solus = any(re.search(SOLUS_SOURCE, p) for p in marks)
    tu = any(re.search(TU_SOURCE, p) for p in marks)
    snapcore = marks.get(SNAPCORE_SOURCE, {}).get("type") == "file"
    deepin = marks.get(DEEPIN_SOURCE, {}).get("type") == "file"
    tinyhat = marks.get(TINYHAT_SOURCE, {}).get("type") == "file"
    if (th_booted or th_grow) and not tinyhat:
        sys.exit(f"judge.py fs: --tinyhat-booted and --tinyhat-grow are for a Tiny Hat source, and {src_path} has no {TINYHAT_SOURCE}")
    opensuse = not tu and any(re.search(OPENSUSE_SOURCE, p) for p in marks)
    mageia = any(re.search(MAGEIA_SOURCE, p) for p in marks)
    zbm = any(re.search(ZBM_SOURCE, p) for p in marks)
    # Slackware's loaders (S6): LILO's own rules, mkinitrd's, ELILO kept.
    lilo = all(marks.get(p, {}).get("type") == "file" for p in LILO_SOURCE)
    slack = marks.get("etc/slackware-version", {}).get("type") == "file"
    elilo = any(re.search(ELILO_SOURCE, p) for p in marks)
    copies = elilo_initrd_copies(before) if elilo else set()
    own_stage = (LILO_STAGE if lilo else []) + (MKINITRD_STAGE if slack else []) + (MAGEIA_STAGE if mageia else []) + (KDELINUX_STAGE if kdelinux else [])
    if gos:
        own_stage = own_stage + GNOMEOS_STAGE + ([GNOMEOS_RENAMED] if renamed else [])
    if tinyhat:
        own_stage = own_stage + TINYHAT_STAGE + (TINYHAT_BOOTED if th_booted else []) + (TINYHAT_GROW if th_grow else [])
    # EasyOS (EASYOS_UPPER's comment): its own stage only, as Tiny Hat's.
    eos = easyos_trees(marks)
    eos_flags, eos_wrong, eos_reset = easyos_flags(before, after, eos, *eos_dump)
    own_stage = own_stage + easyos_stage(eos) + eos_flags
    # SteamOS (STEAMOS_SOURCE's comment): load regenerates nothing, so its
    # own stage only, as theirs.
    sos = steamos_is(marks)
    if sos_origins and not sos:
        sys.exit(f"judge.py fs: --steamos-origins is for a SteamOS tree, and {src_path} has no {STEAMOS_SOURCE}")
    own_stage = own_stage + (STEAMOS_EXPECTED if sos else [])
    # (--top: load's boot stage writes nothing there.)
    own_only = tinyhat or bool(eos) or sos or bool(top)
    real, allowed = {}, {}
    renewed = set()   # (Mageia's fallback copies of GRUB, with the new GRUB's bytes)
    if mageia:
        if not ("boot/grub2/i386-pc" in before and "boot/EFI/EFI" not in before):
            for p in MAGEIA_REQUIRED:
                if before.get(p, {}).get("type") != "file":
                    real.setdefault("not in the source's record (Mageia's GRUB on the ESP)", []).append(p)
        g = after.get(MAGEIA_GRUB) or {}
        for p in sorted(mageia_copies(before)):
            a = after.get(p) or {}
            if a.get("type") != "file":
                continue   # (missing, or its type: a difference of its own)
            if (a.get("size"), a.get("sha256")) == (g.get("size"), g.get("sha256")):
                renewed.add(p)
            else:
                real.setdefault("not the restored grubx64.efi's bytes (Mageia's fallback loader, a copy of it on the source)", []).append(p)
        own_stage += [(f"^{re.escape(p)}$", {"content", "mtime", "atime"}, MAGEIA_COPY_WHY) for p in sorted(renewed)]
    if lilo and LILO_COPY in after:
        real.setdefault("left behind by load (lilo's copy of lilo.conf)", []).append(LILO_COPY)
    pclos = None
    if marks.get(PCLOS_SOURCE, {}).get("type") == "file":
        pstage, preal, pclos = pclos_rules(before, after, ids_kept=not (new_uuids or reforms))
        own_stage = own_stage + pstage
        for k, v in preal.items():
            real.setdefault(k, []).extend(v)
    if elilo:
        for p in elilo_missing(before):
            real.setdefault("not in the source's record (ELILO's files on the ESP)", []).append(p)
        bi = after.get("boot/initrd.gz") or {}
        for p in sorted(copies):
            a = after.get(p) or {}
            if a.get("type") == "file" and (a.get("size"), a.get("sha256")) != (bi.get("size"), bi.get("sha256")):
                real.setdefault("not the restored boot/initrd.gz's bytes (ELILO's initrd on the ESP, a copy of it on the source)", []).append(p)
    # A transactional source's slot at / (the booted one) is in the backup
    # through / only, where @/var and the other subvolumes fstab mounts hide
    # its own directories under them (transactional-update writes into a new
    # snapshot's /var, which @/var then shadows): the source's record reaches
    # them through /.snapshots/N/snapshot, which load leaves out as that
    # slot's alias.  Such a directory comes back an empty mount point.
    hidden = set()
    if tu:
        filled = {k.rsplit("/", 1)[0] for k in after if "/" in k}
        for k in before:
            m = re.match(r"^(\.snapshots/\d+/snapshot/[^/]+)/", k)
            if m and m.group(1) not in filled and after.get(m.group(1), {}).get("type") == "dir" \
                    and before.get(m.group(1).split("/snapshot/", 1)[1], {}).get("type") == "dir" and not m.group(1).endswith("/etc"):
                hidden.add(m.group(1))
    if anduin:
        for p in ANDUINOS_REQUIRED:
            if before.get(p, {}).get("type") != "file":
                real.setdefault("not in the source's record (AnduinOS's MOK-signed loaders)", []).append(p)
    if abroot:
        for p in abroot_missing(before):
            real.setdefault("not in the source's record (ABRoot's boot files)", []).append(p)
    if solus:
        for p in solus_missing(before):
            real.setdefault("not in the source's record (Solus's ESP at /boot)", []).append(p)
    if kdelinux:
        for p in kdelinux_missing(before, kdelinux):
            real.setdefault("not in the source's record (KDE Linux's loaders, booted version and marker)", []).append(p)
    if opensuse:
        for p in OPENSUSE_REQUIRED:
            if before.get(p, {}).get("type") != "file":
                real.setdefault("not in the source's record (openSUSE's shim and signed GRUB)", []).append(p)
    if gos:
        for p in gnomeos_missing(before):
            real.setdefault("not in the source's record (GNOME OS's shim, systemd-boot, a UKI, the marker and the staged raw images)", []).append(p)
    sos_ok = {}
    if sos:
        for p in steamos_missing(before):
            real.setdefault("not in the source's record (SteamOS's two slots, their GRUB, partsets, kernels and manifests, steamcl and its boot records)", []).append(p)
        if sos_origins:
            sos_bad, sos_ok = steamos_origins_judge(before, after, *sos_origins)
            for p, w in sorted(sos_bad.items()):
                real.setdefault(f"overlay origin ({w})", []).append(p)
        else:
            real.setdefault("not judged (what the /etc overlays' origins name: --steamos-origins)", []).append(STEAMOS_ORIGIN)
    if snapcore:
        for p in snapcore_missing(before):
            real.setdefault("not in the source's record (Ubuntu Core's seed, boot and snaps)", []).append(p)
    if tinyhat:
        for p in tinyhat_missing(before, th_arch):
            real.setdefault("not in the source's record (Tiny Hat's ESP, TINYHAT and THDATA)", []).append(p)
    if eos:
        for p in easyos_missing(before, eos):
            real.setdefault("not in the source's record (EasyOS's kernel, initrd, sfs and Limine on the FAT)", []).append(p)
        for p in easyos_tempwork(after, eos):
            real.setdefault("not an empty directory in the restored record (EasyOS's .session/tempwork, which load restores empty)", []).append(p)
        for p in eos_wrong:
            real.setdefault("not as load's reset of a running EasyOS's flags leaves it (.fsckme.flg removed, .XLOADED false)", []).append(p)
    def is_kept(kind, q):
        return (refind and re.search(REFIND_KEPT, q)) or (anduin and re.search(ANDUINOS_KEPT, q)) or (abroot and re.search(ABROOT_KEPT, q)) \
            or (solus and re.search(SOLUS_KEPT, q)) or (kdelinux and re.search(KDELINUX_KEPT, q)) or (opensuse and re.search(OPENSUSE_KEPT, q)) or (zbm and re.search(ZBM_KEPT, q)) \
            or (elilo and re.search(ELILO_KEPT, q) and q not in copies) or (sos and re.search(STEAMOS_KEPT, q)) \
            or (gos and re.search(GNOMEOS_KEPT, q) and not (renamed and q == "boot/EFI/Linux" and kind in GNOMEOS_RENAMED[1])) \
            or (mageia and ((re.search(MAGEIA_KEPT, q) and q not in renewed) or (q == MAGEIA_GRUBENV and kind in MAGEIA_GRUBENV_HELD)))

    # (The loaders load keeps: no rule for the ESP they are on.)
    boot_stage = BOOT_STAGE + ([] if refind or anduin or abroot or solus or opensuse or elilo else esp_stage(before, drifted))
    made = functools.lru_cache(None)(lambda: boot_copies(after))

    def stage_why(kind, q):
        if label_gained(kind, q, before, after):
            return None
        why = next((w for r, kinds, w in own_stage + (TU_STAGE if tu else SNAPCORE_STAGE if snapcore else DEEPIN_STAGE if deepin else [])
                    if kind in kinds and re.search(r, q)), None)
        if why or tu or snapcore or deepin or own_only:
            return why
        why = next((w for r, kinds, w in boot_stage if kind in kinds and re.search(r, q)), None)
        return why if why and boot_stage_holds(kind, q, before, after, made, late) else None
    alias_slots = set() if tu else root_alias_slots(before, after)
    for kind, paths in diff.items():
        for p in paths:
            kept = is_kept(kind, p)
            if lilo and p == LILO_COPY:
                continue   # (counted above)
            if label_gained(kind, p, before, after):
                real.setdefault(kind, []).append(p)
                continue
            why = None if kept else \
                next((w for r, kinds, w in own_stage if kind in kinds and re.search(r, p)), None)
            if not why and p in copies:
                # Load's cp and touch -r of the remade initrd; its bytes are judged above.
                why = "load copies the remade /boot/initrd.gz over the ESP's (as eliloconfig does)" if kind in ("content", "mtime", "atime") else None
            elif not why and not kept:
                why = stage_why(kind, p)
            if not why and not kept and not tu:
                # The booted root seen again through its snapper slot
                # (openSUSE's / is the subvolume .snapshots/N/snapshot, and
                # the walk of / meets it once more under /.snapshots, where
                # its own /boot is no mount point on Leap 16): the same
                # files, so what the boot stage wrote shows there too, with
                # the live path's difference.  Excused as the live path is,
                # only when it is that alias in both records.
                live = root_alias_live(kind, p, before, after, diff, alias_slots)
                lw = live and not is_kept(kind, live) and stage_why(kind, live)
                if lw:
                    why = f"the booted root again at {p[:-len(live) - 1]}, its snapper slot (the same subvolume as /): {lw}"
            if not why and not kept and not own_only:
                why = pacman_gpg_why(kind, p, before, after)
            if not why and sos:
                why = steamos_flags_why(kind, p, before, after)
            if not why and kind == "trusted-xattr" and p in sos_ok:
                # (Noted once for each trusted.* that differs: the origin alone.)
                bx, ax = before[p]["xattrs"], after[p]["xattrs"]
                if all(n == STEAMOS_ORIGIN for n in set(bx) | set(ax) if n.startswith("trusted.") and bx.get(n) != ax.get(n)):
                    why = f"trusted.overlay.origin, the overlay's file handle of a lower inode, all made anew by the restore: {sos_ok[p]}"
            if not why and kind == "missing" and before.get(p, {}).get("type") == "socket":
                why = "a socket is made by whatever listens on it; no archiver restores one"
            if not why and new_uuids and any(re.search(r, p) for r in NEW_UUIDS_FILES) and kind in _WRITTEN:
                why = "--new-uuids: load rewrites what names the new identifiers"
            if not why and no_atime and kind.startswith("atime"):
                why = "the filesystem's driver here updates atimes on every read (RedoxFS's FUSE driver): the source's moved as it was backed up"
            if not why and top:
                why = stub_why(kind, p, before, after, top)
            if not why and not top and kind in ("mtime (dirs)", "atime (dirs)", "selinux") and re.search(r"^(.*/)?\.snapshots/\d+/snapshot/.", p) \
                    and before.get(p, {}).get("type") == "dir" and not any(k.startswith(p + "/") for k in before):
                why = ("a mount point hidden under its mount in a btrfs subvolume mounted elsewhere too (openSUSE's root, again at .snapshots/N/snapshot): "
                       "the backup holds it only through that alias, which load leaves out (docs/design/btrfs-snapshots.md)")
            if not why and hidden and kind in ("missing", "mtime (dirs)", "atime (dirs)", "selinux", "other-xattr") \
                    and any(p == h or p.startswith(h + "/") for h in hidden):
                why = ("a directory of the booted slot hidden under a subvolume fstab mounts on it (MicroOS's /var: transactional-update "
                       "wrote into the snapshot's own /var, which @/var shadows): the running system, and so its backup, can't reach it")
            if not why and kind == "hard links" and before.get(p, {}).get("type") == "symlink" and not after.get(p, {}).get("links"):
                # rustic-bko (and restic-bko) relink regular files only: an
                # ostree repository's symlink objects, hardlinked into each
                # deployment, come back as separate symlinks, each with its
                # target and metadata (SticTest1's kinoite44 LIMIT).
                why = "a hardlinked symlink restored as separate symlinks: the archivers relink regular files only"
            if not why and kind == "hard links" and before.get(p, {}).get("type") in ("chardev", "blockdev", "fifo", "socket") \
                    and not after.get(p, {}).get("links"):
                # Overlayfs makes a whiteout (a 0:0 character device) a hard
                # link of work/work/#N; both archivers restore each name as a
                # device of its own (SticTest1's tinyhat64 and vanilla3 LIMIT).
                why = "a hardlinked device, FIFO or socket restored as separate ones: the archivers relink regular files only"
            if not why and kind == "inode flags":
                # btrfs sets FS_NOCOMP_FL itself on a file whose data didn't
                # compress, as it was written: not the restore's to keep.
                af, bf = before.get(p, {}).get("flags"), after.get(p, {}).get("flags")
                if isinstance(af, int) and isinstance(bf, int) and (af ^ bf) & ~0x1400 == 0:
                    why = "btrfs's own no-compress flag, which its compression heuristic sets as data is written"
            if not why:
                why = snapshot_holes_why(kind, p, before, after, top)
            if not why and reforms:
                why = reformat_why(kind, p, before, after, reforms, swaps)
            (allowed.setdefault(why, []) if why else real.setdefault(kind, [])).append(p)
    for kind, paths in sorted(real.items()):
        print(f"DIFF {kind}: {len(paths)}: {', '.join(paths[:5])}{' ...' if len(paths) > 5 else ''}")
    for why, paths in allowed.items():
        print(f"boot stage ({why}): {len(paths)}: {', '.join(paths[:4])}{' ...' if len(paths) > 4 else ''}")
    if refind:
        print(f"rEFInd kept: {sum(1 for p in before if re.search(REFIND_KEPT, p))} paths of refind_linux.conf, EFI/refind and EFI/BOOT held to the source's")
    if anduin:
        held = sorted(p for p in before if re.search(ANDUINOS_KEPT, p))
        print(f"AnduinOS's MOK-signed loaders kept: {len(held)} paths held to the source's bytes: {', '.join(p.removeprefix('boot/efi/EFI/') for p in held)}")
    if abroot:
        held = [p for p in before if re.search(ABROOT_KEPT, p)]
        print(f"ABRoot kept: {len(held)} paths of the master grub.cfg, init's abroot.cfgs, kernels and initramfs, and EFI/vanilla and EFI/BOOT held to the source's")
    if solus:
        held = [p for p in before if re.search(SOLUS_KEPT, p)]
        print(f"Solus's ESP at /boot kept: {len(held)} paths of EFI/com.solus-project, EFI/BOOT, loader/ and solus-enroll-me.cer held to the source's bytes")
    if kdelinux:
        held = [p for p in before if re.search(KDELINUX_KEPT, p)]
        print(f"kdelinux kept: {len(held)} paths of the ESP's loaders, UKIs and addons, the image files, the /etc layers (the booted {kdelinux} as etc/), "
              f"@system/etc and its snapshots held to the source's bytes; a UKI's counter rename is allowed, its bytes are not")
    if gos:
        held = [p for p in before if re.search(GNOMEOS_KEPT, p)]
        images = [p for p in before if GNOMEOS_IMAGE.match(p)]
        print(f"GNOME OS kept: {len(held)} paths of the ESP at boot/ (shim, systemd-boot, the UKIs, loader/) held to the source's bytes; "
              f"{len(images)} staged raw images left out by load (their bytes judged on the dumps)"
              f"{'; UKIs renamed by their boot counters: ' + ', '.join(renamed) if renamed else ''}")
    if sos:
        held = [p for p in before if re.search(STEAMOS_KEPT, p)]
        other = sum(1 for p in held if p == "var/mnt" or p.startswith("var/mnt/"))
        print(f"SteamOS kept: {len(held)} paths held to the source's: both rootfs trees, each efi's GRUB and partsets ({len(held) - other} with the booted slot's and "
              f"the ESP's steamcl, {other} the other slot's); {len(sos_ok)} /etc overlay origins name in the restored tree what they named in the source's")
    if opensuse:
        held = sorted(p for p in before if re.search(OPENSUSE_KEPT, p))
        print(f"openSUSE's shim and signed GRUB kept: {len(held)} paths of EFI/opensuse and EFI/boot held to the source's bytes: {', '.join(p.removeprefix('boot/efi/EFI/') for p in held)}")
    if mageia:
        held = [p for p in before if p == MAGEIA_GRUBENV or (re.search(MAGEIA_KEPT, p) and p not in renewed)]
        print(f"Mageia kept: {len(held)} paths of the ESP at /boot/EFI and {MAGEIA_GRUBENV} held to the source's bytes; "
              f"{len(renewed)} fallback copies of GRUB with the restored grubx64.efi's")
    if zbm:
        held = sorted(p for p in before if re.search(ZBM_SOURCE, p))
        print(f"ZFSBootMenu's images kept: {len(held)} held to the source's bytes: {', '.join(held)}")
    if lilo:
        print(f"LILO: etc/lilo.conf held to the source's bytes, no {LILO_COPY} left behind; lilo's map and MBR backup the boot stage's")
    if elilo:
        held = sorted(p for p in before if re.search(ELILO_KEPT, p) and p not in copies)
        print(f"ELILO kept: {len(held)} paths of EFI/Slackware and EFI/BOOT held to the source's bytes; "
              f"{len(copies)} ESP initrd.gz (copies of /boot/initrd.gz on the source) held to the restored /boot/initrd.gz's")
    if pclos:
        print(pclos)
    if tu:
        held = [p for p in before if re.search(TU_HELD, p)]
        print(f"transactional-update: no boot-stage excuse but load's log and health-check.state: {len(held)} paths of the ESP and every slot's /boot and /usr held to the source's")
    if tinyhat:
        held = [p for p in before if p.startswith(("run/tinyhat/", "persist/"))]
        print(f"Tiny Hat: no boot-stage excuse but load's log{' and a boot' + chr(39) + 's churn (--tinyhat-booted)' if th_booted else ''}: "
              f"{len(held)} paths of the ESP, TINYHAT and THDATA held to the source's")
    if eos:
        held = [p for p in before if p.startswith(tuple(f"{w}/" for w, _ in eos) + (EASYOS_ESP + "/",))]
        reset = f", the running flags reset ({', '.join(eos_reset)})" if eos_reset else ""
        print(f"EasyOS: no boot-stage excuse but load's log and the emptied .session/tempwork{reset}: {len(held)} paths of the FAT and the working "
              f"partition ({', '.join(f'{w}/{d}' for w, d in eos)}: kernel, initrd, sfs, the session's upper) held to the source's")
    if snapcore:
        held = [p for p in before if re.search(SNAPCORE_HELD, p)]
        print(f"Ubuntu Core: no boot-stage excuse but load's log: {len(held)} paths of ubuntu-seed, ubuntu-boot, the .snaps, modeenv and state.json held to the source's")
    if deepin:
        print("deepin: no boot-stage excuse but load's log in /persistent/var/log/bko-holt: /boot, the ESP and the layers held to the source's")
    n = sum(len(v) for v in real.values())
    print(f"{n} differences, {sum(len(v) for v in allowed.values())} " + (f"excused, in {len(set(before) | set(after))} paths" if top else "from the boot stage"))
    sys.exit(1 if n else 0)


# With --grow: the fields a bigger disk moves, and the unit of each.
GROWN = [
    (r"^storage\.disks\.\d+\.size_bytes$", "bytes"),
    (r"^storage\.disks\.\d+\.partition_table\.(last_usable_lba|backup_lba)$", "sectors"),
    (r"^storage\.disks\.\d+\.partition_table\.protective_mbr\.entries\.0\.sectors$", "sectors"),
    (r"^storage\.disks\.\d+\.partition_table\.protective_mbr\.entries\.0\.size_bytes$", "bytes"),
]


def grown(k, va, vb, grow, flat):
    """Why field K may differ by GROW, or None."""
    if re.search(r"^storage\.disks\.\d+\.size$", k):
        return "the disk's size, in words"
    for pat, unit in GROWN:
        if re.search(pat, k) and isinstance(va, int) and isinstance(vb, int):
            ss = flat.get(re.sub(r"\.partition_table\..*|\.size_bytes$", "", k) + ".logical_sector_size", 512)
            if vb - va == (grow if unit == "bytes" else grow // ss):
                return "the target disk is bigger by --grow: GPT's backup header and last usable LBA move to its end"
    return None


MIB = 1 << 20
# What load can remake at another size, so what the largest partition may hold
# (docs/design/layload.md's fitting section): one of these filesystems, plain,
# inside LUKS, or holding LVM; btrfs on one device only.  Anything else is
# refused, so a dump that shows it means the run should never have got here.
# A field a dump doesn't have, as the comparison prints it (and a fit's WANT
# names one that must be gone).
ABSENT = "<absent>"
FIT_FS = ("ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "jfs", "nilfs2")
# The numbers a mkfs picks from the size it is given, which a fit therefore
# changes.  Everything that makes up the filesystem's identity (its UUID,
# label, block and inode size, features) is compared as always.
FIT_GEOMETRY = {
    "ext2": ("inodes", "inodes_per_group", "reserved_blocks", "reserved_gdt_blocks"),
    "ext3": ("inodes", "inodes_per_group", "reserved_blocks", "reserved_gdt_blocks"),
    "ext4": ("inodes", "inodes_per_group", "reserved_blocks", "reserved_gdt_blocks"),
    "xfs": ("ag_count", "ag_blocks", "log_blocks"),
    "f2fs": ("segment_count",),
    "nilfs2": ("segments",),
    "btrfs": (),
    "jfs": (),
}


def _int(v):
    """V when it is a plain integer, else None (a bool is not a size)."""
    return v if isinstance(v, int) and not isinstance(v, bool) else None


def _step(va, vb):
    """How much integer field value VA moved to VB, or None."""
    a, b = _int(va), _int(vb)
    return None if a is None or b is None else b - a


def _round(n, unit, up):
    """N rounded to a whole UNIT, up or down.  N may be negative."""
    q, r = divmod(abs(n), unit)
    return (q + (1 if r and up else 0)) * unit * (-1 if n < 0 else 1)


def _dm_of(st, want):
    """The index of the dm device WANT(its dm map) picks, or None."""
    for i, dm in enumerate(st.get("dm_devices") or []):
        if want(dm.get("dm") or {}):
            return i
    return None


def fit_plan(src, delta, pct, lv=False):
    """What `load --fit-largest PCT` does to SRC's layout on targets DELTA
    bytes bigger (negative: smaller), worked out as load works it out: per
    disk, the largest partition and the bytes it gains or loses, the
    partitions that move with it, and the dm, LUKS and LVM objects whose sizes
    follow.  What load would refuse outright is a problem here, not a guess:
    the run should not have reached the judging."""
    plan = {"delta": delta, "pct": pct, "lv": lv, "disks": {}, "dm": {}, "vgs": {}, "problems": []}
    st = src.get("storage") or {}
    for i, disk in enumerate(st.get("disks") or []):
        who = disk.get("name")
        ss = _int(disk.get("logical_sector_size")) or 512
        size = _int(disk.get("size_bytes"))
        if size is None or delta % ss or (size + delta) % ss:
            plan["problems"].append(f"disk {who}: its size {size} and the target's {delta} aren't whole {ss}-byte sectors")
            continue
        parts = [(j, p) for j, p in enumerate(disk.get("partitions") or []) if not p.get("extended")]
        if not parts:
            # No partition table (or an MBR extended container alone): there is
            # nothing to fit, and the room a bigger target has goes unused, as
            # it does without --fit-largest.  Such a disk may be no target at
            # all (a guest's /dev/ram0, a zvol), so its new size is allowed,
            # not expected.
            plan["disks"][i] = {"disk": who, "ss": ss, "amount": 0, "big": None,
                                "name": None, "moved": set(), "table": False}
            continue
        # new_last: the target's last usable LBA, with the source's table
        # length kept (GPT's tail of entries and backup header), else its last
        # sector.
        table = disk.get("partition_table") or {}
        tail = 0
        if table.get("type") == "gpt":
            tail = size // ss - 1 - (_int(table.get("last_usable_lba")) or size // ss - 1)
        new_last = (size + delta) // ss - 1 - tail
        big = max(parts, key=lambda jp: _int(jp[1].get("sectors")) or 0)
        sectors = _int(big[1].get("sectors")) or 0
        tied = [p.get("name") for _, p in parts if (_int(p.get("sectors")) or 0) == sectors]
        if len(tied) > 1:
            plan["problems"].append(f"disk {who}: {', '.join(tied)} tie for largest, which load refuses: nothing to judge")
            continue
        if big[1].get("logical"):
            plan["problems"].append(f"disk {who}: its largest partition {tied[0]} is an MBR logical one, which load refuses")
            continue
        end = max((_int(p.get("start_lba")) or 0) + (_int(p.get("sectors")) or 0) - 1 for _, p in parts)
        bytes_big = _int(big[1].get("size_bytes")) or sectors * ss
        if delta < 0:
            # The overrun past the target's end, rounded up to a whole MiB; a
            # target that lost only the source's own slack changes nothing.
            amount = -_round((end - new_last) * ss, MIB, True) if end > new_last else 0
            if pct is not None and -amount * 100 > pct * bytes_big:
                plan["problems"].append(
                    f"disk {who}: {-amount} is more than {pct}% of {tied[0]}, which load refuses: nothing to judge")
                continue
        elif delta > 0:
            amount = _round((new_last - end) * ss, MIB, False) if end < new_last else 0
            if pct is not None:
                amount = min(amount, _round(bytes_big * pct // 100, MIB, False))
        else:
            amount = 0
        moved = {j for j, p in parts if (_int(p.get("start_lba")) or 0) > (_int(big[1].get("start_lba")) or 0)}
        if amount:
            # A filesystem's BPB that records a first sector other than its
            # partition's start (or 0) isn't one load can move (fit.rs).
            for j, p in parts:
                hs = _int((p.get("content") or {}).get("hidden_sectors"))
                if j in moved and hs not in (None, 0, _int(p.get("start_lba"))):
                    plan["problems"].append(f"disk {who}: {p.get('name')} would have to move, and its filesystem records "
                                            f"sector {hs} as its first, which load refuses")
        plan["disks"][i] = {
            "disk": who, "ss": ss, "amount": amount, "big": big[0], "name": tied[0], "table": True,
            "bytes": bytes_big, "holds": (big[1].get("content") or {}).get("type") or "-", "moved": moved}
        if amount:
            fit_stack(plan, st, big[1], amount, who)
    return plan


def fit_plan_lines(delta, pct, path, lv=False):
    """`judge.py --fit-plan DELTA [--fit-pct PCT] LAYOUT.json`: what the fit
    comes to on that layout, for the test rig to check its own run against.
    One line "DISK LARGEST AMOUNT LARGEST_BYTES HOLDS" per disk, then a
    "problem:" line for each thing load would refuse; exit 1 if there was one."""
    plan = fit_plan(load_json(path), delta, pct, lv)
    for d in plan["disks"].values():
        print(d["disk"], d["name"] or "-", d["amount"], d.get("bytes") or 0, d.get("holds") or "-")
    for p in plan["problems"]:
        print(f"problem: {p}")
    sys.exit(1 if plan["problems"] else 0)


def fit_stack(plan, st, part, amount, who):
    """The dm, LUKS and LVM objects on PART whose sizes follow the fit, and the
    problems a stack load refuses leaves (the judging would be meaningless)."""
    content = part.get("content") or {}
    kind, holder, inner = content.get("type"), part.get("name"), content
    if kind == "crypto_LUKS":
        # The payload offset doesn't move: what is inside loses or gains what
        # the partition does.
        i = _dm_of(st, lambda m: m.get("target") == "crypt" and m.get("luks_uuid") == content.get("uuid"))
        if i is None:
            plan["problems"].append(f"disk {who}: {part.get('name')} is LUKS with nothing open on it in the dump")
            return
        plan["dm"][i] = amount
        holder = (st["dm_devices"][i].get("name"))
        inner = st["dm_devices"][i].get("content") or {}
        kind = inner.get("type")
    if kind == "LVM2_member":
        fit_vg(plan, st, inner, holder, amount, who)
    elif kind not in FIT_FS:
        plan["problems"].append(f"disk {who}: {part.get('name')} holds {kind}, which load refuses to fit")
    elif kind == "btrfs" and (_int(inner.get("num_devices")) or 1) > 1:
        plan["problems"].append(f"disk {who}: {part.get('name')} is one device of a btrfs of {inner['num_devices']}, which load refuses to fit")


def fit_vg(plan, st, pv_content, holder, amount, who):
    """The volume group on HOLDER: the PV's new size and extent count, and the
    logical volume a shrink takes the rest out of (item 8 of the feature:
    free extents first, then the largest LV, by whole extents from its end)."""
    groups = ((st.get("lvm") or {}).get("volume_groups")) or []
    found = [(v, vg) for v, vg in enumerate(groups)
             if any(pv.get("device") == holder for pv in vg.get("physical_volumes") or [])]
    if len(found) != 1:
        plan["problems"].append(f"disk {who}: {len(found)} volume groups on {holder} in the dump")
        return
    v, vg = found[0]
    pvs = vg.get("physical_volumes") or []
    if len(pvs) > 1:
        plan["problems"].append(f"disk {who}: volume group {vg.get('name')} has {len(pvs)} PVs, which load refuses to fit")
        return
    extent = _int(vg.get("extent_size_bytes"))
    pe_count = _int(pvs[0].get("pe_count"))
    pe_start = _int(pvs[0].get("pe_start_bytes"))
    dev_size = _int(pvs[0].get("dev_size_bytes"))
    lvs = vg.get("logical_volumes") or []
    if not extent or pe_count is None or pe_start is None or dev_size is None:
        plan["problems"].append(f"disk {who}: volume group {vg.get('name')} is missing its extent or PV sizes in the dump")
        return
    # The PV covers the whole of HOLDER, so the extents it gains or loses are
    # what fits in the new area; its leftover tail stays whatever it was.
    spare = (dev_size - pe_start) - pe_count * extent
    new_count = pe_count + (spare + amount) // extent
    used = sum(_int(s.get("extent_count")) or 0 for lv in lvs for s in lv.get("segments") or [])
    free = pe_count - used
    lost = pe_count - new_count
    shrink, lv, need, lv_ext = 0, None, 0, 0
    if lost > free:
        # The largest LV gives up the rest, and must be one load can remake.
        big = max(lvs, key=lambda x: _int(x.get("size_bytes")) or 0, default=None)
        sizes = [_int(x.get("size_bytes")) or 0 for x in lvs]
        if big is None or sizes.count(_int(big.get("size_bytes")) or 0) > 1:
            plan["problems"].append(f"disk {who}: volume group {vg.get('name')} has no single largest LV, which load refuses")
            return
        segs = big.get("segments") or []
        if any((s.get("type") or "") != "striped" or (_int(s.get("stripe_count")) or 1) != 1 for s in segs):
            plan["problems"].append(f"disk {who}: LV {big.get('name')} isn't linear, which load refuses to shrink")
            return
        need = lost - free
        # load caps the LV's shrink by PCT too, of the LV's own extents
        # (holt/src/load/fit.rs, FitOverPct "would have to shrink by"), not
        # only the partition's: a PCT that covers the partition's loss may
        # still be too small for the LV, which is smaller than its PV.
        lv_ext = sum(_int(s.get("extent_count")) or 0 for s in segs) or (_int(big.get("size_bytes")) or 0) // extent
        pct = plan.get("pct")
        if pct is not None and need * 100 > pct * lv_ext:
            plan["problems"].append(f"disk {who}: LV {big.get('name')} would shrink by {need * extent}, more than {pct}% "
                                    f"of its {lv_ext * extent}, which load refuses: nothing to judge")
            return
        shrink = need * extent
        lv = lvs.index(big)
        dm = _dm_of(st, lambda m: m.get("target") == "lvm" and m.get("vg") == vg.get("name") and m.get("lv") == big.get("name"))
        if dm is not None:
            plan["dm"][dm] = -shrink
    segments, grown = {}, None
    if lost > 0:
        segments = fit_segments(plan, lvs, pe_count, lost, lv, need, f"disk {who}: volume group {vg.get('name')}")
    elif plan.get("lv"):
        # --fit-lv: the PV's new extents to one LV, or a problem.
        grown = fit_lv_grow(plan, st, vg, -lost, who)
        if grown is None:
            return
        segments = {grown[0]: grown[1]}
    plan["vgs"][v] = {"amount": amount, "extent": extent, "dev_size": dev_size + amount,
                      "pe_count": new_count, "lv": lv, "shrink": shrink, "segments": segments,
                      "need_extents": need, "lv_extents": lv_ext,
                      "grown": None if grown is None else (grown[0], -lost * extent, len(grown[1]) - len(lvs[grown[0]].get("segments") or []))}


def fit_lv_grow(plan, st, vg, gain, who):
    """--fit-lv (load's `--fit SRC=fill-lv`, holt/src/load/fit.rs grow_lv):
    the GAIN extents the PV gained all go to one LV, the one of / (else the
    largest that isn't swap), linear, whose filesystem (inside LUKS or not)
    filled it at the backup: its last segment lengthened where it ends at
    the PV's old last extent, else a segment added.  Its dm device (and
    LUKS's) grow by as much in plan["dm"].  (LV index, its segments), or
    None with a problem where load refuses."""
    name, extent = vg.get("name"), _int(vg.get("extent_size_bytes"))
    pv = (vg.get("physical_volumes") or [{}])[0]
    pe_count = _int(pv.get("pe_count")) or 0
    lvs = vg.get("logical_volumes") or []
    pre = f"disk {who}: volume group {name}"
    if gain <= 0:
        plan["problems"].append(f"{pre} gains no extent, so --fit SRC=fill-lv grows no LV, which load refuses")
        return None
    dms = st.get("dm_devices") or []
    dm_of = {}
    for i, d in enumerate(dms):
        m = d.get("dm") or {}
        if m.get("vg") == name and m.get("lv"):
            dm_of[m["lv"]] = i
    roots = {m.get("device") for m in st.get("mounts") or [] if m.get("target") == "/"}
    root = [li for li, x in enumerate(lvs) if x.get("name") in dm_of
            and ("/" in (dms[dm_of[x["name"]]].get("mounted_at") or []) or dms[dm_of[x["name"]]].get("name") in roots)]
    if root:
        li = root[0]
    else:
        cands = [(li, _int(x.get("size_bytes")) or 0) for li, x in enumerate(lvs)
                 if x.get("name") in dm_of and ((dms[dm_of[x["name"]]].get("content") or {}).get("type")) != "swap"
                 and not re.search(r"_(tmeta|tdata|pmspare|rimage_\d+|rmeta_\d+)$", x.get("name") or "")]
        if not cands:
            plan["problems"].append(f"{pre}: no LV for --fit SRC=fill-lv to grow, which load refuses")
            return None
        best = max(s for _, s in cands)
        if [s for _, s in cands].count(best) > 1:
            plan["problems"].append(f"{pre}: no single largest LV, which load refuses")
            return None
        li = next(i for i, s in cands if s == best)
    x = lvs[li]
    segs = sorted(copy.deepcopy(x.get("segments") or []), key=lambda s: _int(s.get("start_extent")) or 0)
    if not segs or any((s.get("type") or "") != "striped" or (_int(s.get("stripe_count")) or 1) != 1 for s in segs):
        plan["problems"].append(f"{pre}: LV {x.get('name')} isn't linear, which load refuses to grow")
        return None
    i = dm_of[x["name"]]
    plan["dm"][i] = gain * extent
    content, size = dms[i].get("content") or {}, _int(dms[i].get("size_bytes"))
    if content.get("type") == "crypto_LUKS":
        c = _dm_of(st, lambda m: m.get("target") == "crypt" and m.get("luks_uuid") == content.get("uuid"))
        if c is None:
            c = next((k for k, d in enumerate(dms) if (d.get("dm") or {}).get("target") == "crypt"
                      and dms[i].get("name") in (d.get("slaves") or [])), None)
        if c is None:
            plan["problems"].append(f"{pre}: LV {x.get('name')} is LUKS with nothing open on it in the dump")
            return None
        plan["dm"][c] = gain * extent
        content, size = dms[c].get("content") or {}, _int(dms[c].get("size_bytes"))
    kind = content.get("type")
    filled = _int(content.get("total_bytes") if kind == "btrfs" else content.get("size_bytes"))
    if kind not in FIT_FS:
        plan["problems"].append(f"{pre}: LV {x.get('name')} holds {kind}, which load refuses to grow")
        return None
    if kind == "btrfs" and (_int(content.get("num_devices")) or 1) > 1:
        plan["problems"].append(f"{pre}: LV {x.get('name')} is one device of a btrfs of {content['num_devices']}, which load refuses to grow")
        return None
    if kind not in ("btrfs", "f2fs", "jfs", "nilfs2") and filled != size:
        plan["problems"].append(f"{pre}: the {kind} on LV {x.get('name')} didn't fill it at the backup, which load refuses to grow")
        return None
    last = segs[-1]
    st_ = last.get("stripes") or []
    if len(st_) == 2 and st_[0] == pv.get("name") and (_int(st_[1]) or 0) + (_int(last.get("extent_count")) or 0) == pe_count:
        last["extent_count"] = (_int(last.get("extent_count")) or 0) + gain
    else:
        segs.append(dict(last, start_extent=sum(_int(s.get("extent_count")) or 0 for s in segs), extent_count=gain,
                         stripe_count=1, stripes=[pv.get("name"), pe_count]))
    return li, segs


def _stripe_runs(seg):
    """[(pv, first physical extent, extents)] of segment SEG, one per stripe."""
    st = seg.get("stripes") or []
    n = max(_int(seg.get("stripe_count")) or 1, 1)
    count = _int(seg.get("extent_count")) or 0
    return [(st[2 * k], _int(st[2 * k + 1]), count // n) for k in range(n)
            if 2 * k + 1 < len(st) and _int(st[2 * k + 1]) is not None]


def _below(runs, x):
    """How many of RUNS' extents lie below extent X."""
    return sum(min(n, max(0, x - s)) for s, n in runs)


def _mergeable(a, b):
    """Whether LVM keeps segments A and B (in that logical order) as one: of
    one type and stripe set, and next to each other in both logical and
    physical extents on each PV (lv_merge_segments)."""
    if a.get("type") != b.get("type") or a.get("type") != "striped":
        return False
    rest = lambda x: {k: v for k, v in x.items() if k not in ("start_extent", "extent_count", "stripes")}
    if rest(a) != rest(b):
        return False
    if (_int(a.get("start_extent")) or 0) + (_int(a.get("extent_count")) or 0) != _int(b.get("start_extent")):
        return False
    ra, rb = _stripe_runs(a), _stripe_runs(b)
    return len(ra) == len(rb) and len(ra) > 0 and all(
        pa == pb and sa + na == sb for (pa, sa, na), (pb, sb, _) in zip(ra, rb))


def fit_segments(plan, lvs, pe_count, lost, lv, need, who):
    """Every LV's segments once the fit drops LOST extents from the PV, as
    load drops them (holt/src/load/fit.rs resize_vg and rewrite_lvs): the
    highest free extents, or every free one and NEED from the logical end of
    LV (the index of the one that shrinks); every extent above a dropped one
    moves down by as many as were dropped below it; then segments made
    adjacent, in logical and physical extents on the same PV, are one, as
    LVM merges them.  {LV index: segments}, for the LVs whose segments change."""
    used = sorted((s, n) for x in lvs for seg in x.get("segments") or [] for _, s, n in _stripe_runs(seg))
    free, at = [], 0
    for s, n in used:
        if s > at:
            free.append((at, s - at))
        at = max(at, s + n)
    if at < pe_count:
        free.append((at, pe_count - at))
    if lv is None:
        gone, left = [], lost
        for s, n in reversed(free):
            take = min(left, n)
            if take:
                gone.append((s + n - take, take))
                left -= take
    else:
        gone, left = list(free), need
        for seg in sorted(lvs[lv].get("segments") or [], key=lambda x: -(_int(x.get("start_extent")) or 0)):
            for _, s, n in _stripe_runs(seg):
                take = min(left, n)
                if take:
                    gone.append((s + n - take, take))
                    left -= take
    gone.sort()
    out = {}
    for i, x in enumerate(lvs):
        segs = json.loads(json.dumps(x.get("segments") or []))
        left = need if i == lv else 0
        for seg in sorted(segs, key=lambda y: -(_int(y.get("start_extent")) or 0)):
            n = _int(seg.get("extent_count")) or 0
            take = min(left, n)
            left -= take
            if take:
                seg["extent_count"] = n - take
        segs = [y for y in segs if (_int(y.get("extent_count")) or 0) > 0]
        for seg in segs:
            st = seg.get("stripes")
            for k in range(1, len(st or []), 2):
                if _int(st[k]) is not None:
                    st[k] -= _below(gone, st[k])
        merged = []
        for seg in segs:
            if merged and _mergeable(merged[-1], seg):
                merged[-1]["extent_count"] += seg["extent_count"]
            else:
                merged.append(seg)
        if merged != (x.get("segments") or []):
            if any((_int(y.get("stripe_count")) or 1) != 1 for y in x.get("segments") or []):
                plan["problems"].append(f"{who}: LV {x.get('name')} is striped and would have to move, which load refuses")
            out[i] = merged
    return out


def fit_fs_expect(want, flat, at, container, amount):
    """What the fit decides about the sizes of the filesystem (or LVM PV) whose
    fields start at AT, inside a CONTAINER that changed by AMOUNT bytes: one
    that filled its container goes on filling it, with the block count that
    follows (an ext's or an XFS's less a last group too small to be made,
    ext_fit_blocks, xfs_fit_blocks).  One the source left short of its end is its mkfs's business, not
    the fit's (JFS's aggregate is 52 MiB under its partition), so nothing is
    expected of it; fit_may_differ lets it move."""
    kind = flat.get(at + "type")
    if kind == "LVM2_member":
        fields = ("device_size",)
    elif kind == "btrfs":
        fields = ("total_bytes", "device.total_bytes")
    elif kind in FIT_FS:
        fields = ("size_bytes",)
    else:
        return
    if container is None or _int(flat.get(at + fields[0])) != container:
        return
    for f in fields:
        want[at + f] = container + amount
    block = _int(flat.get(at + "block_size"))
    blocks = _int(flat.get(at + "blocks"))
    if block and blocks is not None and amount % block == 0:
        n = blocks + amount // block
        if kind in ("ext2", "ext3", "ext4", "xfs") and amount:
            n = (xfs_fit_blocks if kind == "xfs" else ext_fit_blocks)(flat, at, n)
            if fields == ("size_bytes",):
                want[at + "size_bytes"] = n * block
        want[at + "blocks"] = n


# xfsprogs' XFS_AG_MIN_BYTES: the least a last allocation group may be.
XFS_AG_MIN_BYTES = 16 << 20


def xfs_fit_blocks(flat, at, n):
    """The blocks an XFS whose fields start at AT has once remade on N blocks:
    a last allocation group under XFS_AG_MIN_BYTES (and the log too, where
    that group is the second of two, mkfs.xfs's log group agcount/2) is left
    out, by mkfs.xfs and so by load (holt/src/load/fit.rs, its "xfs" arm),
    which keeps the groups whole.  N itself where the dump doesn't give the
    group size, or one group is more than N (load refuses that)."""
    bs, ag = _int(flat.get(at + "block_size")), _int(flat.get(at + "ag_blocks"))
    if not bs or not ag or ag > n:
        return n
    least = max(XFS_AG_MIN_BYTES // bs, 1)
    if -(-n // ag) == 2:
        least += _int(flat.get(at + "log_blocks")) or 0
    rem = n % ag
    return n - rem if n > ag and rem and rem < least else n


def _ext_has_super(g, feats):
    """Whether ext block group G holds a superblock backup (ext2fs_bg_has_super):
    every group without sparse_super, else 0, 1 and the powers of 3, 5 and 7;
    with sparse_super2, take it that it does (mke2fs's last-group backup)."""
    if "sparse_super2" in feats or g <= 1 or "sparse_super" not in feats:
        return True
    for b in (3, 5, 7):
        x = b
        while x < g:
            x *= b
        if x == g:
            return True
    return False


def ext_fit_blocks(flat, at, n):
    """The blocks an ext filesystem whose fields start at AT has once remade on
    N blocks: a last group too small for its own bitmaps, inode table (and
    superblock backup) and 50 blocks more is left out, by mke2fs
    (lib/ext2fs/initialize.c) as by resize2fs (adjust_fs_info), and so by
    load (holt/src/load/fit.rs ext_resized, which gives mke2fs that size), as
    is a last group that would take the inodes past 2^32 - 1.  N itself where
    the dump doesn't give the geometry (or for bigalloc, whose groups count
    clusters)."""
    feats = [v for k, v in flat.items() if re.fullmatch(re.escape(at) + r"features\.\d+", k)]
    bs, bpg, ipg, isz = (_int(flat.get(at + f)) for f in ("block_size", "blocks_per_group", "inodes_per_group", "inode_size"))
    if not bs or not bpg or not ipg or not isz or "bigalloc" in feats:
        return n
    first = _int(flat.get(at + "first_data_block"))
    first = (1 if bs == 1024 else 0) if first is None else first
    desc = (_int(flat.get(at + "descriptor_size")) or 0) if "64bit" in feats else 32
    desc = desc if desc >= 32 else 64
    gdpb = max(1, bs // desc)
    rsv = (_int(flat.get(at + "reserved_gdt_blocks")) or 0) if "resize_inode" in feats else 0
    itb = -(-(ipg * isz) // bs)
    while n > first:
        groups = -(-(n - first) // bpg)
        over = 2 + itb
        if _ext_has_super(groups - 1, feats):
            over += 1 + -(-groups // gdpb) + rsv
        rem = (n - first) % bpg
        if groups > 1 and rem and rem < over + 50:
            n -= rem
            continue
        if groups > 1 and groups * ipg > 0xFFFFFFFF:
            n = first + (groups - 1) * bpg
            continue
        break
    return n


def fit_expect(plan, flat):
    """Every field the fit must change, with the value it must then have, from
    the source's own numbers.  A restored dump that left one of them as it was
    is as much a DIFF as one that moved it by the wrong amount, so a run that
    fitted nothing can't pass."""
    want = {}

    def step(k, by):
        v = _int(flat.get(k))
        if v is not None:
            want[k] = v + by

    delta = plan["delta"]
    for i, d in plan["disks"].items():
        at, ss, amount = f"storage.disks.{i}.", d["ss"], d["amount"]
        if delta and d["table"]:
            step(at + "size_bytes", delta)
            for f in ("partition_table.last_usable_lba", "partition_table.backup_lba",
                      "partition_table.protective_mbr.entries.0.sectors"):
                step(at + f, delta // ss)
            step(at + "partition_table.protective_mbr.entries.0.size_bytes", delta)
        if not amount:
            continue
        p = at + f"partitions.{d['big']}."
        step(p + "sectors", amount // ss)
        step(p + "end_lba", amount // ss)
        step(p + "size_bytes", amount)
        fit_fs_expect(want, flat, p + "content.", _int(flat.get(p + "size_bytes")), amount)
        for j in d["moved"]:
            q = at + f"partitions.{j}."
            step(q + "start_lba", amount // ss)
            step(q + "end_lba", amount // ss)
            step(q + "start_bytes", amount)
            # A FAT records its start (mkfs.fat's hidden sectors), and load
            # makes a moved one where it now starts: only one that recorded
            # its own start (0 stays 0; anything else, load refuses to move,
            # fit_plan's problem).  holt/src/load/fit.rs
            hs = _int(flat.get(q + "content.hidden_sectors"))
            if hs is not None and hs != 0 and hs == _int(flat.get(q + "start_lba")):
                step(q + "content.hidden_sectors", amount // ss)
    # Ubuntu Core's boot.snapcore.partitions[] (snapd's seed, boot, save and
    # data roles) repeat their partitions' start and size: each follows its
    # own partition's fit, found by disk and device name where the source's
    # numbers agree (one that doesn't is no mirror, and is compared as is).
    names = {flat.get(f"storage.disks.{i}.name"): i for i in plan["disks"]}
    n = 0
    while f"boot.snapcore.partitions.{n}.device" in flat:
        s = f"boot.snapcore.partitions.{n}."
        n += 1
        i = names.get(flat.get(s + "disk"))
        if i is None:
            continue
        j = 0
        while f"storage.disks.{i}.partitions.{j}.name" in flat \
                and flat[f"storage.disks.{i}.partitions.{j}.name"] != flat.get(s + "device"):
            j += 1
        q = f"storage.disks.{i}.partitions.{j}."
        if q + "name" not in flat or any(_int(flat.get(s + f)) != _int(flat.get(q + f))
                                         for f in ("start_bytes", "size_bytes")):
            continue
        for f in ("start_bytes", "size_bytes"):
            if q + f in want:
                want[s + f] = want[q + f]
    for i, amount in plan["dm"].items():
        at = f"storage.dm_devices.{i}."
        step(at + "size_bytes", amount)
        fit_fs_expect(want, flat, at + "content.", _int(flat.get(at + "size_bytes")), amount)
    for v, g in plan["vgs"].items():
        at = f"storage.lvm.volume_groups.{v}."
        want[at + "physical_volumes.0.dev_size_bytes"] = g["dev_size"]
        want[at + "physical_volumes.0.pe_count"] = g["pe_count"]
        if g["shrink"]:
            step(at + f"logical_volumes.{g['lv']}.size_bytes", -g["shrink"])
        # --fit-lv: the LV that took the PV's new extents.
        if g.get("grown"):
            li, by, added = g["grown"]
            step(at + f"logical_volumes.{li}.size_bytes", by)
            step(at + f"logical_volumes.{li}.segment_count", added)
        # Each LV's segments as the fit leaves them: a segment that's gone
        # (merged with the one before it, or the shrink's) must be absent.
        for li, segs in g.get("segments", {}).items():
            sp = at + f"logical_volumes.{li}.segments"
            pred = {}
            flatten(segs, sp, pred)
            for k in flat:
                if k.startswith(sp + "."):
                    want[k] = ABSENT
            want.update(pred)
    return want


def fit_may_differ(k, vb, plan, flat, want):
    """Why field K may differ under --fit by an amount judge.py doesn't work
    out, or None.  The sizes it does work out are WANT's, fit_expect's map."""
    m = re.match(r"^storage\.(disks|dm_devices)\.(\d+)\.", k)
    if m:
        dm = m.group(1) == "dm_devices"
        where = plan["dm"] if dm else plan["disks"]
        if int(m.group(2)) not in where:
            return None
        rest = k[m.end():]
        if rest == "size":
            return "a disk's or volume's size, in words"
        if not dm and rest == "size_bytes" and not plan["disks"][int(m.group(2))]["table"] \
                and _step(flat.get(k), vb) == plan["delta"]:
            # A target with no partition table: nothing to fit on it, so it is
            # only bigger or smaller, as it is without --fit-largest.
            return "the target disk is of another size, with no partition table to fit"
        # The filesystem the fit remade: the fitted partition's, or the one in
        # what that partition holds (LUKS, an LVM volume).
        if dm:
            fs = re.fullmatch(r"content\.(.+)", rest)
        else:
            big = plan["disks"][int(m.group(2))]["big"]
            fs = big is not None and re.fullmatch(rf"partitions\.{big}\.content\.(.+)", rest)
        at = re.sub(r"[^.]+$", "", k)
        kind = flat.get(at + "type")
        if fs and "." not in fs.group(1) and kind in FIT_FS:
            field = fs.group(1)
            if field in FIT_GEOMETRY[kind]:
                return "a mkfs picks this from the size it is given"
            if field in ("size_bytes", "blocks") and at + field not in want:
                return "the source's filesystem was short of its container's end: its new size is its mkfs's"
        return None
    # An LV's segments, under a fit, are WANT's (fit_segments): where the
    # extents left were renumbered, merged, or the shrink taken from.
    return None


# Proxmox's proxmox-boot-tool ESPs (docs/design/proxmox.md): no backup source,
# rebuilt by load's `proxmox-boot-tool init` and `refresh`, so judged by
# content, ESP by ESP of the same volume ID.  What each may show (any other
# path must be on both with the same type and bytes; times, which every
# rebuilt file has new, aren't compared):
ESP_REBUILT = [
    (r"^EFI/proxmox/[^/]+/initrd\.img-[^/]+$", {"content"}, "update-initramfs rebuilt it in the boot stage, and refresh copied it"),
    (r"^loader/random-seed$", {"content", "missing", "extra"}, "bootctl install writes a new random seed"),
    (r"^loader/entries\.srel$", {"content", "missing", "extra"}, "bootctl install's entry-layout stamp"),
]


# TrueNAS's ESPs (docs/design/truenas.md): mounted by nothing, so judged by
# content too, under their volume IDs (load's mkfs.fat -i keeps them);
# load's boot stage runs grub-install --target=x86_64-efi on each and copies
# EFI/debian/grubx64.efi to EFI/boot/bootx64.efi, so their loaders may
# differ in bytes, but not the set of paths, and in each restored ESP the
# fallback must be grubx64.efi.
ESP_REBUILT_TRUENAS = [
    (r"^EFI/(debian/[^/]+|boot/bootx64\.efi)$", {"content"}, "grub-install rebuilt it in the boot stage (EFI/boot/bootx64.efi: its copy of grubx64.efi)"),
]
TRUENAS_FALLBACK = ("EFI/boot/bootx64.efi", "EFI/debian/grubx64.efi")


def esp_files(rec):
    """A record's paths (fsmeta.py's, of one ESP mounted alone) by type and,
    for files, their bytes; its root '.' left out."""
    return {p: (e.get("type"), e.get("sha256") if e.get("type") == "file" else None) for p, e in rec.items() if p != "."}


def esp_compare(a, b, rules):
    """{kind: [paths]} that differ between esp_files A and B, and
    {why: [paths]} of those RULES allow."""
    real, allowed = {}, {}
    for p in sorted(set(a) | set(b)):
        if p not in b:
            kind = "missing"
        elif p not in a:
            kind = "extra"
        elif a[p][0] != b[p][0]:
            kind = "type"
        elif a[p][1] != b[p][1]:
            kind = "content"
        else:
            continue
        why = next((w for r, kinds, w in rules if kind in kinds and re.search(r, p)), None)
        (allowed.setdefault(why, []) if why else real.setdefault(kind, [])).append(p)
    return real, allowed


def judge_esp(esp_dir):
    """`judge.py esp DIR`: ht1.sh's records of a proxmox-boot-tool source's
    ESPs (DIR/src-uuids and dst-uuids, the two /etc/kernel/proxmox-boot-uuids;
    DIR/src-ID.json and dst-ID.json, fsmeta.py's record of each ESP): the
    UUID files byte-identical, every source ESP restored under its ID with
    the same files, the kernels byte for byte (ESP_REBUILT names what may
    differ), and with more than one, the restored ESPs equal to each other
    but for their random seeds.  With DIR/src-kind "truenas" (TrueNAS's
    ESPs, the uuids files ht1.sh's lists of their volume IDs):
    ESP_REBUILT_TRUENAS's rules, each restored ESP's EFI/boot/bootx64.efi
    equal to its EFI/debian/grubx64.efi, and the restored ESPs equal to
    each other."""
    import os
    out, n = [], 0

    def read(name):
        try:
            with open(os.path.join(esp_dir, name), "rb") as f:
                return f.read()
        except OSError:
            return None
    su, du = read("src-uuids"), read("dst-uuids")
    truenas = (read("src-kind") or b"").strip() == b"truenas"
    if su is None:
        print(f"DIFF no src-uuids in {esp_dir}: nothing to judge")
        sys.exit(1)
    if su != du:
        out.append(f"DIFF {'the ESPs (volume IDs)' if truenas else 'etc/kernel/proxmox-boot-uuids'}: source {su!r}, restored {du!r}")
        n += 1
    ids = [l.strip() for l in su.decode(errors="replace").splitlines() if l.strip()]
    restored = {}
    for i in ids:
        try:
            s, d = esp_files(load_json(os.path.join(esp_dir, f"src-{i}.json"))), esp_files(load_json(os.path.join(esp_dir, f"dst-{i}.json")))
        except OSError as e:
            out.append(f"DIFF ESP {i}: no record ({e.filename})")
            n += 1
            continue
        restored[i] = d
        real, allowed = esp_compare(s, d, ESP_REBUILT_TRUENAS if truenas else ESP_REBUILT)
        for kind, paths in real.items():
            out.append(f"DIFF ESP {i}: {kind}: {len(paths)}: {', '.join(paths)}")
            n += len(paths)
        if truenas:
            fb, grub = (d.get(p) for p in TRUENAS_FALLBACK)
            if not fb or not grub or fb[0] != "file" or fb != grub:
                out.append(f"DIFF ESP {i}: {TRUENAS_FALLBACK[0]} isn't {TRUENAS_FALLBACK[1]}: {fb} and {grub}")
                n += 1
            same = sum(1 for p in d if p in s and s[p] == d[p] and d[p][0] == "file")
            out.append(f"ESP {i}: {len(d)} paths, {len(s)} on the source's; {same} of its {sum(1 for p in d if d[p][0] == 'file')} files byte for byte, "
                       f"{TRUENAS_FALLBACK[0]} its {TRUENAS_FALLBACK[1]}" + "".join(f"; {why}: {len(paths)}" for why, paths in allowed.items()))
            continue
        kernels = sorted(p for p in d if re.search(r"^EFI/proxmox/[^/]+/vmlinuz-[^/]+$", p) and s.get(p) == d[p])
        entries = sorted(p for p in d if re.search(r"^loader/entries/proxmox-[^/]+\.conf$", p) and s.get(p) == d[p])
        out.append(f"ESP {i}: {len(d)} paths, {len(s)} on the source's; {len(kernels)} kernels and {len(entries)} proxmox entries byte for byte"
                   + "".join(f"; {why}: {len(paths)}" for why, paths in allowed.items()))
    if len(restored) > 1:
        first, *rest = restored
        m = 0
        for i in rest:
            real, _ = esp_compare(restored[first], restored[i], [] if truenas else ESP_REBUILT[1:2])
            for kind, paths in real.items():
                out.append(f"DIFF ESPs {first} and {i} (restored): {kind}: {len(paths)}: {', '.join(paths)}")
                m += len(paths)
        n += m
        if m == 0:
            out.append(f"the {len(restored)} restored ESPs are equal" + ("" if truenas else " but for their random seeds"))
    print("\n".join(out))
    print(f"{n} differences in {len(ids)} ESPs")
    sys.exit(1 if n else 0)


# --reformat MOUNT=TYPE (docs/design/reformat.md): load made the filesystem
# mounted at MOUNT anew as TYPE, with the old one's UUID and label, and its
# boot stage rewrote what named the old type.  The dump form holds the
# restored dump to what that change predicts from the source's (as load's
# reformat::work_out and rewrite.rs work it out), and the rest to the
# source's as ever: reformat_expect edits the source's dump into that.
REFORMAT_TYPES = ("ext4", "xfs", "btrfs")
# GRUB's module for each type (grub-mkconfig's insmod; ext2 reads ext2-4).
# XFS incompat features GRUB 2.12's xfs.c doesn't know: grub-probe and GRUB
# fail on such a filesystem (XFS_SB_FEAT_INCOMPAT_EXCHRANGE, _PARENT, _METADIR).
GRUB_XFS_UNREADABLE = {"exchange", "parent", "metadir"}
GRUB_FS_MODULE = {"ext2": "ext2", "ext3": "ext2", "ext4": "ext2", "xfs": "xfs", "btrfs": "btrfs"}
# reformat.rs's GENERIC_OPTIONS: what an fstab entry and rootflags= keep.
REFORMAT_GENERIC = {"defaults", "ro", "rw", "noatime", "relatime", "strictatime", "lazytime", "nolazytime", "nodiratime", "diratime",
                    "nodev", "dev", "nosuid", "suid", "noexec", "exec", "nofail", "noauto", "auto", "sync"}


def reformat_args(args):
    """[(MOUNT, TYPE)] from ARGS' --reformat MOUNT=TYPE pairs; exits on a bad one."""
    out = []
    for i, x in enumerate(args):
        if x != "--reformat":
            continue
        v = args[i + 1] if i + 1 < len(args) else ""
        m, _, t = v.partition("=")
        if not m.startswith("/") or t not in REFORMAT_TYPES:
            sys.exit(f"judge.py: --reformat MOUNT=TYPE (TYPE {', '.join(REFORMAT_TYPES)}), not {v!r}")
        out.append((m.rstrip("/") or "/", t))
    return out


def generic_options(o):
    keep = [x for x in str(o or "").split(",") if x and (x in REFORMAT_GENERIC or x.startswith("x-") or x.startswith("comment="))]
    return ",".join(keep) or "defaults"


def reformat_cmdline(line, frm, to):
    """rewrite.rs's cmdline(), line by line: rootflags= cut to its generic
    options (gone when none are left), rootfstype=FROM set to TO."""
    def word(w):
        if w.startswith("rootflags="):
            keep = [x for x in w[len("rootflags="):].split(",") if x and x != "defaults" and generic_options(x) != "defaults"]
            return f"rootflags={','.join(keep)}" if keep else None
        return f"rootfstype={to}" if w == f"rootfstype={frm}" else w
    out = []
    for ln in line.split("\n"):
        words = ln.split()
        new = [x for x in map(word, words) if x is not None]
        if new == words:
            out.append(ln)
            continue
        lead, trail = ln[: len(ln) - len(ln.lstrip())], ln[len(ln.rstrip()):]
        out.append(lead + " ".join(new) + trail)
    return "\n".join(out)


def _dicts(v):
    if isinstance(v, dict):
        yield v
        for x in v.values():
            yield from _dicts(x)
    elif isinstance(v, list):
        for x in v:
            yield from _dicts(x)


def _under(p, m):
    return m == "/" or p == m or p.startswith(m + "/")


def _mkinitrd_modules(lst, frm, to):
    """holt's mkinitrd_modules: -m's colon list with each FRM entry (by its
    first word, - read as _) made TO in its place, TO kept once, and TO
    added at the end when FRM wasn't listed."""
    name = lambda e: (e.split() or [""])[0].replace("-", "_")
    fn, tn = frm.replace("-", "_"), to.replace("-", "_")
    out, had = [], False
    for e in lst.split(":"):
        n = name(e)
        if n == fn:
            had = True
            if not any(name(x) == tn for x in out):
                out.append(to)
        elif n == tn and any(name(x) == tn for x in out):
            continue
        else:
            out.append(e)
    if not had and not any(name(x) == tn for x in out):
        if out and out[-1] == "":
            out.pop()
        out.append(to)
    return ":".join(out)


def slackware_mkinitrd_reformat(line, frm, to):
    """mkinitrd_replay's edit of Slackware's mkinitrd command for a reformat
    of / from FRM to TO: -f TO (appended when there is no -f), and in -m the
    FRM module made TO's in its place (TO's appended when FRM's isn't listed
    and TO's isn't either); every other word kept."""
    w = line.split()
    if "-f" in w and w.index("-f") + 1 < len(w):
        w[w.index("-f") + 1] = to
    else:
        w += ["-f", to]
    if "-m" in w and w.index("-m") + 1 < len(w):
        i = w.index("-m") + 1
        w[i] = _mkinitrd_modules(w[i], frm, to)
    else:
        w += ["-m", to]
    return " ".join(w)


# t2-only: reformat-*
# (A block of its own, run before reformat_expect: judge.py keys every HoltTest2
# and BackShot2 cell, and this re-keys the +reformat cells only.  A BackShot2 case
# with --reformat runs it too, though its key doesn't hold it.  What
# reformat_expect itself does with a cut label then finds nothing left to cut.)
# reformat.rs's new_label: the longest label each type takes, in bytes of UTF-8.
REFORMAT_LABEL_MAX = {"xfs": 12, "ext4": 16}


def reformat_label(label, to):
    """reformat.rs's cut_label: LABEL's characters that fit whole in TO's limit."""
    return label.encode()[:REFORMAT_LABEL_MAX.get(to, 255)].decode(errors="ignore")


def udev_label(label):
    """rewrite.rs's udev_escape: LABEL as udev's by-label link has it."""
    return "".join(c if not c.isascii() or c.isalnum() or c in "#+-.:=@_" else f"\\x{ord(c):02x}" for c in label)


def names_label(spec, label):
    """rewrite.rs's names_cut_label: whether SPEC is LABEL=LABEL, quoted or not, or its by-label link."""
    if spec.startswith("LABEL="):
        v = spec[len("LABEL="):]
        return (v[1:-1] if len(v) > 1 and v[0] == v[-1] == '"' else v) == label
    link = "/dev/disk/by-label/"
    return spec.startswith(link) and spec[len(link):] in (label, udev_label(label))


def reformat_cut_labels(src, reforms):
    """SRC's dump with each label that a --reformat (MOUNT, TYPE) of REFORMS
    cuts as load cuts it, in the filesystem's record and udev's by-label
    links; fstab and the root's command lines, where they named it by the old
    label, name it by its UUID (rewrite.rs).  Notes."""
    notes, st = [], src.get("storage") or {}
    for mount, to in reforms:
        entry = next((e for e in st.get("fstab") or [] if e.get("file") == mount), None) or {}
        dev = entry.get("resolves_to")
        c = next((d["content"] for d in _dicts(st) if dev and d.get("name") == dev and isinstance(d.get("content"), dict)), {})
        old, uuid = c.get("label"), c.get("uuid")
        if not uuid or not isinstance(old, str) or reformat_label(old, to) == old:
            continue
        # (The dump drops a label's spaces at the end: bytes.rs label.)
        cut = reformat_label(old, to).rstrip(" ")
        was, now = f"/by-label/{udev_label(old)}", f"/by-label/{udev_label(cut)}"
        for d in _dicts(st):
            c = d.get("content")
            if isinstance(c, dict) and c.get("uuid") == uuid and c.get("type") in REFORMAT_TYPES + ("ext2", "ext3"):
                c["label"] = cut or None
                if isinstance(d.get("links"), list):
                    d["links"] = [x[: -len(was)] + now if isinstance(x, str) and x.endswith(was) else x for x in d["links"]]
        notes.append(f"--reformat {mount}={to}: the label {old!r} cut to {cut!r}, {to}'s limit")
        if names_label(entry.get("spec") or "", old):
            entry["spec"] = f"UUID={uuid}"
            entry.pop("ambiguous", None)    # (another filesystem had the label too: none has the UUID)
            notes.append(f"--reformat {mount}={to}: fstab names it by UUID={uuid}, not by the label that is cut")
        if mount != "/":
            continue

        def line(ln):
            words = ln.split()
            new = [f"root=UUID={uuid}" if w.startswith("root=") and names_label(w[len("root="):], old) else w for w in words]
            return ln if new == words else ln[: len(ln) - len(ln.lstrip())] + " ".join(new) + ln[len(ln.rstrip()):]

        def walk(v):
            if isinstance(v, str):
                return "\n".join(map(line, v.split("\n"))) if "root=" in v else v
            if isinstance(v, list):
                return [walk(x) for x in v]
            return {k: walk(x) for k, x in v.items()} if isinstance(v, dict) else v
        boot = walk(src.get("boot") or {})
        words = (boot.get("cmdline") or {}).get("storage")
        if isinstance(words, dict) and names_label(str(words.get("root") or ""), old):
            words["root"] = f"UUID={uuid}"
        if boot != (src.get("boot") or {}):
            src["boot"] = boot
            notes.append(f"--reformat {mount}={to}: the kernel command lines name it by root=UUID={uuid}, not by the label that is cut")
    return notes


# t2-only-end
def reformat_expect(src, dst, reforms):
    """SRC's dump edited into what each --reformat (MOUNT, TYPE) of REFORMS
    predicts, and the fields it can't predict taken out of both: problems
    (each a DIFF) and notes."""
    bad, notes = [], []
    ss, ds = src.setdefault("storage", {}), dst.setdefault("storage", {})
    for mount, to in reforms:
        entry = next((e for e in ss.get("fstab") or [] if e.get("file") == mount), None)
        if not entry or not entry.get("resolves_to"):
            bad.append(f"--reformat {mount}={to}: the source's fstab doesn't mount {mount}")
            continue
        dev, frm = entry["resolves_to"], entry.get("type")
        # The filesystem's record: the dump's content of the device fstab names.
        holder = next((d for d in _dicts(ss) if d.get("name") == dev and isinstance(d.get("content"), dict)), None)
        uuid = (holder or {}).get("content", {}).get("uuid")
        # (Before the record is cut to what load keeps, below.)
        features, partuuid = set((holder or {}).get("content", {}).get("features") or []), (holder or {}).get("uuid")
        if not uuid:
            bad.append(f"--reformat {mount}={to}: no filesystem record of {dev} in the source's dump")
            continue
        # Every other fstab mount of the filesystem is folded into MOUNT's.
        folded = [e.get("file") for e in ss.get("fstab") or [] if e.get("resolves_to") == dev and e.get("type") != "swap" and e.get("file") != mount]
        for f in folded:
            if not _under(f, mount):
                bad.append(f"--reformat {mount}={to}: {dev} is mounted at {f} too, outside {mount}")
        sides = {"source": (ss, src), "restored": (ds, dst)}
        found = {}
        for who, (st, _) in sides.items():
            for d in _dicts(st):
                c = d.get("content")
                if isinstance(c, dict) and c.get("uuid") == uuid and c.get("type") in REFORMAT_TYPES + ("ext2", "ext3"):
                    found.setdefault(who, []).append(d)
        rec = found.get("restored") or []
        if not rec:
            bad.append(f"--reformat {mount}={to}: the restored dump has no filesystem with the source's UUID {uuid}")
        for d in rec:
            if d["content"].get("type") != to:
                bad.append(f"--reformat {mount}={to}: {d.get('name')}'s filesystem {uuid} is {d['content'].get('type')}, not {to}")
        # Its record is the new type's: only what load keeps is compared
        # (the type, UUID, usage and label; XFS's label cut to 12 bytes).
        for who, ds_ in found.items():
            for d in ds_:
                c = d["content"]
                label = c.get("label")
                if who == "source":
                    c = dict(c, type=to)
                    if to == "xfs" and isinstance(label, str) and len(label.encode()) > 12:
                        label = label.encode()[:12].decode(errors="ignore")
                d["content"] = {"type": c.get("type"), "uuid": uuid, "usage": c.get("usage"), "label": label}
                if who == "source" and isinstance(d.get("mounted_at"), list):
                    d["mounted_at"] = [m for m in d["mounted_at"] if m not in folded]
        notes.append(f"--reformat {mount}={to}: {dev} ({frm}, {uuid}) compared by type, UUID and label only; "
                     f"folded into {mount}: {', '.join(folded) or 'none'}")
        # btrfs's own record: the old one's is gone; a new btrfs is one with no subvolumes.
        for st in (ss, ds):
            if isinstance(st.get("btrfs"), list):
                st["btrfs"] = [f for f in st["btrfs"] if f.get("uuid") != uuid]
        # fstab: MOUNT's entry with the new type, generic options and pass; the folded ones gone.
        if isinstance(ss.get("fstab"), list):
            ss["fstab"] = [e for e in ss["fstab"] if not (e.get("resolves_to") == dev and e.get("file") in folded)]
            entry.update(type=to, options=generic_options(entry.get("options")),
                         passno=(1 if mount == "/" else 2) if to == "ext4" else 0)
            # A label cut to the new type's limit (reformat.rs new_label):
            # rewrite.rs names the filesystem by its UUID where the spec
            # named the old label (audit rewrite-2).
            old_label = (holder or {}).get("content", {}).get("label")
            limit = {"xfs": 12, "ext4": 16}.get(to)
            spec = entry.get("spec") or ""
            if isinstance(old_label, str) and limit and len(old_label.encode()) > limit and (
                    spec in (f"LABEL={old_label}", f'LABEL="{old_label}"')
                    or spec.startswith("/dev/disk/by-label/")):
                entry["spec"] = f"UUID={uuid}"
                notes.append(f"--reformat {mount}={to}: fstab names it by UUID={uuid}, its label {old_label!r} cut to {to}'s limit")
        # Slackware's mkinitrd (load's mkinitrd_replay, 8ff49dc): a reformat
        # of / remakes the initrd by the source's command with -f the new
        # type (added when it had none) and the old type's module in -m the
        # new type's, in its place (added at the end when it wasn't listed);
        # mkinitrd writes that command to its tree's command_line.
        mk = (src.get("boot") or {}).get("initramfs") or {}
        if mount == "/" and mk.get("generator") == "mkinitrd" and isinstance((mk.get("mkinitrd") or {}).get("command_line"), str):
            old = mk["mkinitrd"]["command_line"]
            new = slackware_mkinitrd_reformat(old, frm, to)
            mk["mkinitrd"]["command_line"] = new
            mk["evidence"] = [e.replace(f'"{old}"', f'"{new}"') if isinstance(e, str) else e for e in mk.get("evidence") or []]
            notes.append(f"--reformat {mount}={to}: mkinitrd's command line with -f {to} and the {to} module in -m")
        # The subvolume MOUNT was (the source's mount root, /@): GRUB's paths
        # on the btrfs began with it, the new type's begin at MOUNT's root.
        sub = next((m.get("root") for m in ss.get("mounts") or [] if m.get("device") == dev and m.get("target") == mount), None)
        # The running mounts and what a backup of the restored system would take.
        for key, field in (("mounts", "target"), ("backup_sources", "path")):
            if isinstance(ss.get(key), list):
                ss[key] = [m for m in ss[key] if not (m.get("device") == dev and m.get(field) in folded)]
            for st in (ss, ds):
                for m in st.get(key) or []:
                    if m.get("device") != dev:
                        continue
                    m["fstype"] = to if st is ss else m.get("fstype")
                    if key == "mounts":
                        m.pop("super_options", None)
                        if st is ss:
                            m["root"] = "/"
                    elif st is ss:
                        # A backup source's subvol is its mount's subvol=
                        # (report/sources.rs): a new btrfs has no subvolumes,
                        # load mounts its top level, which the kernel shows
                        # as subvol=/; no other type has one.
                        m["subvol"] = "/" if to == "btrfs" else None
        # grub-mkconfig's grub.cfg loads the module of each filesystem it reads:
        # its own directory's, and the root's for a font or theme under /usr
        # (Void's insmod btrfs before gfxterm, with an ext4 /boot).  The boot
        # stage's grub-mkconfig writes the new type's (ext2 for ext2-4) where
        # the old one was, when no other filesystem of the old module's type
        # is left to need it: one grub.cfg reads, which its prepare_grub_to_
        # access_device names by a search --fs-uuid (boot.rs search_uuids;
        # rocky10 /boot=ext4, bs2rf2 2026-11-26: / is XFS too, but GRUB reads
        # only /boot).  Without search_uuids every other fstab filesystem
        # counts, as does one whose UUID the dump doesn't give.  Its modules
        # are deduplicated, the first kept (boot.rs parse_grub_cfg).
        g = ((src.get("boot") or {}).get("grub") or {}).get("grub_cfg")
        old, new = GRUB_FS_MODULE.get(frm), GRUB_FS_MODULE.get(to)
        reads = set(g.get("search_uuids") or []) if isinstance(g, dict) else set()

        def grub_reads(e):
            if not reads:
                return True
            h = next((d for d in _dicts(ss) if d.get("name") == e.get("resolves_to") and isinstance(d.get("content"), dict)), None)
            u = (h or {}).get("content", {}).get("uuid")
            return not u or u in reads
        others = {GRUB_FS_MODULE.get(e.get("type")) for e in ss.get("fstab") or [] if e is not entry and grub_reads(e)}
        if isinstance(g, dict) and isinstance(g.get("modules"), list) and old and new and old != new and old in g["modules"] and old not in others:
            mods = []
            for m in (new if m == old else m for m in g["modules"]):
                if m not in mods:
                    mods.append(m)
            g["modules"] = mods
            notes.append(f"--reformat {mount}={to}: GRUB's grub.cfg loads {new} where it loaded {old}")
        # A grubenv on a btrfs points at the block btrfs keeps in its first
        # MiB (env_block=); off btrfs rewrite.rs takes the line out (XH1-01),
        # the block's variables written into the file in its place.
        gd = (src.get("boot") or {}).get("grub") or {}
        env = gd.get("grubenv")
        if frm == "btrfs" and to != "btrfs" and isinstance(env, dict) and "env_block" in env:
            gdir = gd.get("dir") or "/boot/grub"
            holders = [e.get("file") for e in ss.get("fstab") or [] if e.get("type") != "swap" and isinstance(e.get("file"), str) and e["file"].startswith("/") and _under(gdir, e["file"])]
            if holders and max(holders, key=len) == mount:
                notes.append(f"--reformat {mount}={to}: {gdir}/grubenv's env_block={env.pop('env_block')} taken out (rewrite.rs)")
        # GRUB_SAVEDEFAULT=true: each entry's savedefault writes saved_entry
        # to grubenv as it boots, which GRUB can't do on a btrfs (manjaro,
        # bs2all-20261128-101037 J4: the source had none).  On the new type
        # the restored system's first boot writes the entry it booted, the
        # default one (GRUB_DEFAULT saved, with nothing saved yet, or 0):
        # 10_linux's gnulinux-simple-<the root's UUID>.
        dg = gd.get("default_grub") or {}
        gdir = gd.get("dir") or "/boot/grub"
        holders = [e.get("file") for e in ss.get("fstab") or [] if e.get("type") != "swap" and isinstance(e.get("file"), str) and e["file"].startswith("/") and _under(gdir, e["file"])]
        rent = next((e for e in ss.get("fstab") or [] if e.get("file") == "/"), None)
        rh = next((d for d in _dicts(ss) if rent and d.get("name") == rent.get("resolves_to") and isinstance(d.get("content"), dict)), None)
        ruuid = (rh or {}).get("content", {}).get("uuid")
        if (frm == "btrfs" and to in ("ext4", "xfs") and isinstance(env, dict) and "saved_entry" not in env and ruuid
                and dg.get("GRUB_SAVEDEFAULT") == "true" and dg.get("GRUB_DEFAULT", "0") in ("saved", "0")
                and holders and max(holders, key=len) == mount):
            env["saved_entry"] = f"gnulinux-simple-{ruuid}"
            notes.append(f"--reformat {mount}={to}: GRUB_SAVEDEFAULT=true: the restored boot's savedefault writes {gdir}/grubenv's "
                         f"saved_entry={env['saved_entry']}, which GRUB couldn't on {frm}")
        # The kernels on this btrfs, in subvolume SUB (BigLinux's /@/boot): GRUB
        # named them by the subvolume's path, /@/boot/vmlinuz-*, and the boot
        # stage's grub-mkconfig on the new type names them /boot/vmlinuz-*:
        # grub.cfg's default entry and the BOOT_IMAGE= it boots with.
        kholders = [e.get("file") for e in ss.get("fstab") or [] if e.get("type") != "swap" and isinstance(e.get("file"), str) and e["file"].startswith("/") and _under("/boot", e["file"])]
        if frm == "btrfs" and to != "btrfs" and isinstance(sub, str) and sub.strip("/") and kholders and max(kholders, key=len) == mount:
            pat = re.compile(r"(?<![^\s=])" + re.escape(sub.rstrip("/")) + r"(?=/)")
            def unsub(v):
                if isinstance(v, str):
                    return pat.sub("", v)
                if isinstance(v, list):
                    return [unsub(x) for x in v]
                if isinstance(v, dict):
                    return {k: unsub(x) for k, x in v.items()}
                return v
            boot = src.get("boot") or {}
            hit = False
            if isinstance(boot.get("cmdline"), dict):
                new = unsub(boot["cmdline"])
                hit |= new != boot["cmdline"]
                boot["cmdline"] = new
            g = (boot.get("grub") or {}).get("grub_cfg")
            if isinstance(g, dict):
                for k in ("default_linux", "default_initrd"):
                    if isinstance(g.get(k), str):
                        new = unsub(g[k])
                        hit |= new != g[k]
                        g[k] = new
            if hit:
                notes.append(f"--reformat {mount}={to}: GRUB names the kernels without the subvolume's {sub.rstrip('/')} now")
        if mount != "/":
            continue
        # The root's kernel command lines, wherever the dump found one.
        def walk(v):
            if isinstance(v, str):
                return reformat_cmdline(v, frm, to) if ("rootflags=" in v or "rootfstype=" in v) else v
            if isinstance(v, list):
                return [x for x in (walk(x) for x in v) if x is not None]
            if isinstance(v, dict):
                return {k: walk(x) for k, x in v.items()}
            return v
        boot = src.get("boot") or {}
        for d in _dicts(boot):
            if isinstance(d.get("words"), list):
                # One word each: a word rewrite.rs drops comes out empty.
                d["words"] = [w for w in (reformat_cmdline(x, frm, to) if isinstance(x, str) else x for x in d["words"])
                              if not (isinstance(w, str) and not w.strip())]
            st = d.get("storage")
            if isinstance(st, dict) and "rootflags" in st:
                v = reformat_cmdline(f"rootflags={st['rootflags']}", frm, to)
                if v:
                    st["rootflags"] = v[len("rootflags="):]
                else:
                    st.pop("rootflags")
            if isinstance(st, dict) and st.get("rootfstype") == frm:
                st["rootfstype"] = to
        src["boot"] = walk(boot)
        # An XFS root with an incompat feature GRUB 2.12 can't read
        # (chimera, bs2all-20261128-101037 J4: exchange, parent): grub-probe
        # failed on it, so grub-mkconfig named the root by its partition
        # (10_linux's root=PARTUUID=, GRUB_DEVICE_UUID empty) and had no
        # search or insmod for it.  On the new type grub-mkconfig reads it:
        # root=UUID=<the kept UUID>, the root's search --fs-uuid, and its
        # partition map's and filesystem's insmods (the same modules, in
        # the order the new blocks put them).
        g = ((src.get("boot") or {}).get("grub") or {}).get("grub_cfg")
        h = ((dst.get("boot") or {}).get("grub") or {}).get("grub_cfg")
        dg = ((src.get("boot") or {}).get("grub") or {}).get("default_grub") or {}
        cl = (src.get("boot") or {}).get("cmdline") or {}
        lacks = features & GRUB_XFS_UNREADABLE
        word = f"root=PARTUUID={partuuid}"
        if (frm == "xfs" and to != "xfs" and lacks and partuuid and isinstance(g, dict) and isinstance(cl, dict)
                and (cl.get("storage") or {}).get("root") == f"PARTUUID={partuuid}" and dg.get("GRUB_DISABLE_LINUX_UUID") != "true"):
            pat = re.compile(r"(?<!\S)" + re.escape(word) + r"(?!\S)")
            for k in ("raw", "words"):
                if isinstance(cl.get(k), str):
                    cl[k] = pat.sub(f"root=UUID={uuid}", cl[k])
                elif isinstance(cl.get(k), list):
                    cl[k] = [pat.sub(f"root=UUID={uuid}", w) if isinstance(w, str) else w for w in cl[k]]
            cl["storage"]["root"] = f"UUID={uuid}"
            if isinstance(g.get("default_linux"), str):
                g["default_linux"] = pat.sub(f"root=UUID={uuid}", g["default_linux"])

            def same_set(mine, theirs):
                """THEIRS when it holds MINE's items, each once; else MINE."""
                return list(theirs) if isinstance(theirs, list) and len(set(theirs)) == len(theirs) == len(set(mine)) and set(theirs) == set(mine) else mine
            hh = h if isinstance(h, dict) else {}
            if isinstance(g.get("search_uuids"), list):
                g["search_uuids"] = same_set(([uuid] if uuid not in g["search_uuids"] else []) + g["search_uuids"], hh.get("search_uuids"))
            if isinstance(g.get("modules"), list):
                ptype = str((holder or {}).get("type") or "")
                want = [m for m in ("part_gpt" if "-" in ptype else "part_msdos" if ptype else None, GRUB_FS_MODULE.get(to)) if m and m not in g["modules"]]
                g["modules"] = same_set(want + g["modules"], hh.get("modules"))
            notes.append(f"--reformat {mount}={to}: GRUB 2.12 can't read the source's XFS ({', '.join(sorted(lacks))}): grub-mkconfig on {to} "
                         f"names the root root=UUID={uuid}, not {word}, searches it and loads its modules")
        # GRUB: snapper's snapshot entries (openSUSE's 80_suse_btrfs_snapshot,
        # grub-btrfs) are made for a btrfs root only.  The dump's default is
        # its first entry's, which on the source was snapper's help entry.
        g = ((src.get("boot") or {}).get("grub") or {}).get("grub_cfg")
        h = ((dst.get("boot") or {}).get("grub") or {}).get("grub_cfg")
        if frm == "btrfs" and to != "btrfs" and isinstance(g, dict) and isinstance(g.get("entries"), list):
            snap = [e for e in g["entries"] if re.search(r"(?i)snapshot", str(e))]
            if snap:
                first = g["entries"][0] in snap
                g["entries"] = [e for e in g["entries"] if e not in snap]
                notes.append(f"--reformat {mount}={to}: GRUB's btrfs snapshot entries left out: {'; '.join(map(str, snap))}")
                if first and g.get("default_linux") is None and isinstance(h, dict):
                    g["default_linux"], g["default_initrd"] = h.get("default_linux"), h.get("default_initrd")
                    notes.append(f"--reformat {mount}={to}: the source's first GRUB entry was a snapshot entry, with no kernel: the restored default isn't compared")
    return bad, notes


# The fs form's --reformat: what load's rewrite of the restored system
# writes (rewrite.rs's files), whatever the type.
REFORMAT_FILES = (r"^etc/(fstab|kernel/cmdline|cmdline\.d/[^/]+|default/grub|default/limine|mkinitcpio\.conf|mkinitcpio\.conf\.d/[^/]+|systemd/system/[^/]+\.mount)$",
                  r"^(boot/|efi/|boot/efi/)?(loader/entries/[^/]+\.conf|limine\.conf|EFI/[^/]+/limine\.conf|refind_linux\.conf|EFI/[^/]+/refind\.conf"
                  r"|grub2?/grubenv|EFI/[^/]+/(grubenv|grub\.cfg))$")
# btrfs's inode flags no other type keeps: no-copy-on-write (C), compress (c), no-compress.
BTRFS_ONLY_FLAGS = 0x00800000 | 0x4 | 0x400
# A snapper snapshot (and the root's own alias among them): left out of a
# restore onto another type, its .snapshots/N directory kept, empty.  So too
# AnduinOS's snapshot manager's read-only snapshots, a deployment's root
# (deployments/ID/root) and a personal snapshot's (personal/snapshots/ID/NAME):
# load leaves out every btrfs snapshot (its "left out of the restore
# (--reformat)" excludes), the directory it was mounted on kept.
LEFT_OUT_SNAPSHOT = re.compile(r"(^|/)\.snapshots/(\d+/snapshot|anduinos-btrfs-snapshots-manager/(deployments/[^/]+/root|personal/snapshots/[^/]+/[^/]+))(/|$)")
# XFS keeps each POSIX ACL under its own trusted.SGI_ACL_* name as well.
XFS_ACL_COPY = {"trusted.SGI_ACL_FILE": "system.posix_acl_access", "trusted.SGI_ACL_DEFAULT": "system.posix_acl_default"}


# FS_NOCOW_FL, chattr's C.
NOCOW = 0x00800000


def swap_files_of(path):
    """The swap files of the source's dump at PATH, as fsmeta.py's paths
    (no leading /): reformat.rs's swap_files, its storage.swaps files and
    fstab's swap entries naming a file; none without a dump."""
    if not path:
        return set()
    d = load_json(path)
    st = d.get("storage") or {}
    on = [s.get("file") for s in st.get("swaps") or [] if s.get("type") == "file"]
    listed = [e.get("spec") for e in st.get("fstab") or []
              if e.get("type") == "swap" and e.get("resolves_to") is None]
    return {f.lstrip("/") for f in on + listed
            if isinstance(f, str) and f.startswith("/") and not f.startswith("/dev/")}


def reformat_why(kind, p, before, after, reforms, swaps=()):
    """Why the difference KIND at path P is a --reformat's, or None.  SWAPS:
    the source's swap files (swap_files_of)."""
    for mount, to in reforms:
        rel = mount.strip("/")
        inside = not rel or p == rel or p.startswith(rel + "/")
        if kind in _WRITTEN and any(re.search(r, p) for r in REFORMAT_FILES):
            return "--reformat: load's boot stage rewrites what names the old type (rewrite.rs)"
        if not inside:
            continue
        if kind == "extra" and to == "ext4" and p == (rel + "/" if rel else "") + "lost+found":
            return "--reformat onto ext4: mke2fs's lost+found"
        if kind == "missing" and LEFT_OUT_SNAPSHOT.search(p):
            return "--reformat: a btrfs snapshot (snapper's, the root's alias at .snapshots/N/snapshot, or AnduinOS's snapshot manager's) isn't restored onto another type (docs/design/reformat.md)"
        if kind == "hard links":
            def kept(links):
                left = [x for x in links or [] if not LEFT_OUT_SNAPSHOT.search(x)]
                return left if len(left) > 1 else None
            if before.get(p, {}).get("links") and kept(before[p]["links"]) == (after.get(p, {}).get("links") or None):
                return "--reformat: a hard-link group without its left-out snapshots' paths"
        if kind == "inode flags":
            af, bf = before.get(p, {}).get("flags"), after.get(p, {}).get("flags")
            # (Less ext4's hashed-directory index, which fsmeta.py doesn't compare.)
            if isinstance(af, int) and isinstance(bf, int) and not (bf & ~af & ~0x1000) and not ((af ^ bf) & ~(BTRFS_ONLY_FLAGS | 0x1000)):
                return "--reformat off btrfs: its no-copy-on-write and compression flags, which no other type keeps"
            # Onto btrfs from another type: load's rewrite makes a swap file
            # again with chattr +C (rewrite.rs remake_swapfile), as btrfs
            # swaps on no copy-on-write file; that flag alone, on a swap file.
            b, a = before.get(p, {}), after.get(p, {})
            if (to == "btrfs" and p in swaps and b.get("type") == "file" and not b.get("btrfs") and a.get("btrfs")
                    and isinstance(af, int) and isinstance(bf, int) and (af ^ bf) & ~0x1000 == NOCOW and bf & NOCOW):
                return "--reformat onto btrfs: a swap file made again without copy-on-write (chattr +C), as btrfs swaps on no other"
        if kind == "trusted-xattr" and to == "xfs":
            bx, ax = before.get(p, {}).get("xattrs") or {}, after.get(p, {}).get("xattrs") or {}
            names = {n for n in set(bx) | set(ax) if n.startswith("trusted.") and bx.get(n) != ax.get(n)}
            if names and all(n in XFS_ACL_COPY and n not in bx and XFS_ACL_COPY[n] in ax for n in names):
                return "--reformat onto XFS: XFS lists each POSIX ACL again as trusted.SGI_ACL_* (the system.posix_acl_* are compared)"
    return None


# TrueNAS's boot pool (docs/design/truenas.md): what judge.py bes compares.
TRUENAS_POOL = "boot-pool"


def bes_pool(d):
    """The pool judge_bes compares: TrueNAS's boot-pool, or on illumos the
    one / is in (mnttab's; None without a ZFS root)."""
    if (d.get("os") or {}).get("family") != "illumos":
        return TRUENAS_POOL
    root = next((m.get("source") for m in (d.get("storage") or {}).get("mounts") or []
                 if m.get("target") == "/" and m.get("fstype") == "zfs"), None)
    return str(root).split("/")[0] if root else None


def judge_bes(src_path, dst_path):
    """`judge.py bes SRC DST`: a TrueNAS source's boot-pool, or an illumos
    source's root pool, in the two dumps: the same datasets (every boot
    environment, its children, grub, .system), each with the source's
    mountpoint, canmount and local and user properties (readonly,
    truenas:kernel_version, zectl:keep, org.opensolaris.libbe:uuid and
    :policy, ...), and the source's bootfs; a clone's origin (and so whether
    it is one) and the snapshots may differ (the spec's Decision 4), but on
    illumos only a clone that came back plain."""
    src, dst = load_json(src_path), load_json(dst_path)
    pn = bes_pool(src)
    plain_only = pn != TRUENAS_POOL

    def pool(d):
        t = ((d.get("storage") or {}).get("zfs") or {}).get("tools") or {}
        bootfs = next((((p.get("properties") or {}).get("bootfs")) for p in t.get("imported_pools") or [] if p.get("name") == pn), None)
        ds = {x.get("name"): x for x in t.get("datasets") or [] if str(x.get("name", "")).split("/")[0] == pn}
        return bootfs, ds
    sb, sd = pool(src)
    db, dd = pool(dst)
    bad = []
    if not sd:
        print(f"DIFF the source's dump has no {pn or 'ZFS root'} datasets")
        sys.exit(1)
    if sb != db:
        bad.append(f"bootfs: {sb} -> {db}")
    for name in sorted(set(sd) - set(dd)):
        bad.append(f"{name}: missing")
    for name in sorted(set(dd) - set(sd)):
        bad.append(f"{name}: extra")
    for name in sorted(set(sd) & set(dd)):
        a, b = sd[name], dd[name]
        for k in ("type", "mountpoint", "canmount"):
            if a.get(k) != b.get(k):
                bad.append(f"{name}: {k} {a.get(k)} -> {b.get(k)}")
        if plain_only and b.get("origin") and b["origin"] != a.get("origin"):
            bad.append(f"{name}: origin {a.get('origin')} -> {b['origin']}")
        pa, pb = a.get("properties") or {}, b.get("properties") or {}
        for k in sorted(set(pa) | set(pb)):
            if pa.get(k) != pb.get(k):
                bad.append(f"{name}: property {k} {json.dumps(pa.get(k))} -> {json.dumps(pb.get(k))}")
    for x in bad:
        print(f"DIFF {x}")
    bes = sorted(n.split("/")[2] for n in sd if n.count("/") == 2 and n.startswith(f"{pn}/ROOT/"))
    clones = sorted(n for n, x in sd.items() if x.get("origin"))
    ro = sorted(n for n, x in sd.items() if ((x.get("properties") or {}).get("readonly") or {}).get("value") == "on")
    print(f"{len(bes)} boot environments ({', '.join(bes)}), bootfs {sb}; {len(sd)} datasets of {pn}, {len(ro)} readonly=on; "
          f"{len(clones)} clones on the source, {sum(1 for n in clones if n in dd and dd[n].get('origin'))} restored as clones")
    print(f"{len(bad)} differences")
    sys.exit(1 if bad else 0)


# ZFSBootMenu (docs/design/zfsbootmenu.md, "HoltTest1 1V"): what judge.py zbm
# compares, besides the dump form's every field and the fs form's every path.
ZBM_PREFIX = "org.zfsbootmenu:"


def zbm_kver(name):
    """A sort key for a kernel's version (vmlinuz-6.18.63_1: its numbers)."""
    return [int(x) if x.isdigit() else x for x in re.split(r"(\d+)", name)]


def zbm_newest(be):
    """The newest kernel version in a dump's BE record (its /boot's
    vmlinuz-VERSION), the one ZFSBootMenu boots; None without one."""
    ks = sorted((k.removeprefix("vmlinuz-") for k in be.get("kernels") or [] if k.startswith("vmlinuz-")), key=zbm_kver)
    return ks[-1] if ks else None


def zbm_be_path(d, be):
    """Where a dump's backup sources have an inactive BE (its record's
    path, without the leading /): /run/bko-be/NAME unless they say else."""
    for s in (d.get("storage") or {}).get("backup_sources") or []:
        if s.get("source") == be.get("dataset") and not s.get("from"):
            return str(s.get("path") or "").lstrip("/")
    return f"run/bko-be/{be.get('name')}"


def zbm_props(d):
    """{(dataset, property): (value, source)} for every org.zfsbootmenu:*
    property, as set locally on the dataset or inherited from the nearest
    ancestor that sets it ("inherited from DATASET"), over the dump's
    datasets (it records the local ones)."""
    ds = {x.get("name"): x for x in ((((d.get("storage") or {}).get("zfs") or {}).get("tools") or {}).get("datasets") or [])}
    local = {(n, k): v.get("value") for n, x in ds.items() for k, v in (x.get("properties") or {}).items()
             if k.startswith(ZBM_PREFIX) and isinstance(v, dict) and v.get("source") == "local"}
    keys = sorted({k for _, k in local})
    out = {}
    for n in ds:
        for k in keys:
            a = n
            while a and (a, k) not in local:
                a = a.rpartition("/")[0]
            if a:
                out[(n, k)] = (local[(a, k)], "local" if a == n else f"inherited from {a}")
    return out


def judge_zbm(src_path, dst_path, smeta_path, dmeta_path):
    """`judge.py zbm SRC DST SRC-META DST-META`: a ZFSBootMenu source's
    restore, from its dump and the restored one's (each of a boot through
    the source's NVRAM entries) and fsmeta.py's records of the source and
    the restored disk (vm-mount mounts each inactive BE at run/bko-be/NAME,
    where dump's backup sources have it):

    - the restored dump names the loader zfsbootmenu, and has each of the
      source's images (ESP path, size, SHA-256), which both records hold
      with those bytes;
    - every BE of the source's boot.zfsbootmenu.bes, with the same
      dataset, bootfs, mounted, command line (and where it comes from),
      kernels and initramfs files, and no other; a clone's origin may be
      gone (Decision 3a);
    - the booted BE's kernels byte for byte (its initramfs files are
      rebuilt by the boot stage, but must be there); each inactive BE's
      kernels and initramfs files in both records under its path, byte for
      byte (the boot stage rebuilds nothing there, Decision 6);
    - each pool's bootfs and compatibility, and every org.zfsbootmenu:*
      property (keysource too) at the same dataset with the same value and
      source (local, or inherited from the same dataset);
    - each encryption root's encryption, keyformat and keylocation, and
      every dataset's encryptionroot."""
    src, dst = load_json(src_path), load_json(dst_path)
    smeta, dmeta = load_json(smeta_path), load_json(dmeta_path)
    sz, dz = (src.get("boot") or {}).get("zfsbootmenu"), (dst.get("boot") or {}).get("zfsbootmenu")
    if not sz:
        print("DIFF the source's dump has no boot.zfsbootmenu: nothing to judge")
        sys.exit(1)
    bad, out = [], []
    if not dz:
        print("DIFF the restored dump has no boot.zfsbootmenu")
        sys.exit(1)
    loader = ((dst.get("boot") or {}).get("loader") or {}).get("name")
    if loader != "zfsbootmenu":
        bad.append(f"the restored dump's loader is {loader!r}, not zfsbootmenu")

    def rec(meta, p):
        e = meta.get(p) or {}
        return e.get("sha256") if e.get("type") == "file" else None

    # The images.
    dimg = {(i.get("esp_mount"), i.get("path")): i for i in dz.get("images") or []}
    for i in sz.get("images") or []:
        at = (i.get("esp_mount"), i.get("path"))
        j = dimg.pop(at, None)
        name = f"{str(at[0] or '').rstrip('/')}/{at[1]}"
        if not j:
            bad.append(f"image {name}: not in the restored dump")
            continue
        for k in ("size", "sha256", "cmdline", "kernel"):
            if i.get(k) != j.get(k):
                bad.append(f"image {name}: {k} {i.get(k)!r} -> {j.get(k)!r}")
        p = name.lstrip("/")
        hs, hd = rec(smeta, p), rec(dmeta, p)
        if hs != i.get("sha256") or hd != i.get("sha256"):
            bad.append(f"image {name}: the records' bytes: source {hs}, restored {hd}, the dump's {i.get('sha256')}")
    for at in dimg:
        bad.append(f"image {str(at[0] or '').rstrip('/')}/{at[1]}: only in the restored dump")
    out.append(f"{len(sz.get('images') or [])} images byte for byte (records and dumps): "
               + ", ".join(sorted(str(i.get("path")) for i in sz.get("images") or [])))

    # The boot environments.
    dbe = {b.get("dataset"): b for b in dz.get("bes") or []}
    for b in sz.get("bes") or []:
        ds = b.get("dataset")
        c = dbe.pop(ds, None)
        if not c:
            bad.append(f"BE {ds}: not in the restored dump")
            continue
        for k in ("name", "pool", "bootfs", "mounted", "commandline", "commandline_from", "locked", "read", "kernels", "initramfs"):
            if b.get(k) != c.get(k):
                bad.append(f"BE {ds}: {k} {json.dumps(b.get(k))} -> {json.dumps(c.get(k))}")
        if b.get("origin") != c.get("origin") and c.get("origin") is not None:
            bad.append(f"BE {ds}: origin {b.get('origin')} -> {c.get('origin')}")
        if b.get("mounted"):
            base, what = "boot", "booted"
        else:
            root = zbm_be_path(src, b)
            base, what = root + "/boot", "inactive"
            for who, meta in (("source", smeta), ("restored", dmeta)):
                if not any(p.startswith(root + "/") for p in meta):
                    bad.append(f"BE {ds}: the {who} record has nothing under {root} (vm-mount didn't mount it there)")
        held, rebuilt = [], []
        for f in (b.get("kernels") or []) + (b.get("initramfs") or []):
            p = f"{base}/{f}"
            hs, hd = rec(smeta, p), rec(dmeta, p)
            if hs is None or hd is None:
                bad.append(f"BE {ds} ({what}): {p}: not a file in the {'source' if hs is None else 'restored'} record")
            elif what == "booted" and f in (b.get("initramfs") or []):
                rebuilt.append(f)
            elif hs != hd:
                bad.append(f"BE {ds} ({what}): {p}: its bytes differ ({'the boot stage rebuilds nothing in an inactive BE' if what == 'inactive' else 'a kernel'})")
            else:
                held.append(f)
        out.append(f"BE {ds} ({what}{', bootfs' if b.get('bootfs') else ''}; origin {b.get('origin') or '-'} -> {c.get('origin') or '-'}): "
                   f"newest kernel {zbm_newest(b)}; {len(held)} byte for byte under {base}" + (f", {len(rebuilt)} initramfs rebuilt" if rebuilt else ""))
    for ds in dbe:
        bad.append(f"BE {ds}: only in the restored dump")

    # The pools and the properties.
    def pools(d):
        t = (((d.get("storage") or {}).get("zfs") or {}).get("tools") or {})
        return {p.get("name"): p.get("properties") or {} for p in t.get("imported_pools") or []}, \
               {x.get("name"): x for x in t.get("datasets") or []}
    sp, sds = pools(src)
    dp, dds = pools(dst)
    for p in sz.get("pools") or []:
        n = p.get("name")
        for k in ("bootfs", "compatibility"):
            a, b2 = (sp.get(n) or {}).get(k), (dp.get(n) or {}).get(k)
            if a != b2:
                bad.append(f"pool {n}: {k} {a} -> {b2}")
        if (sp.get(n) or {}).get("bootfs") != p.get("bootfs"):
            bad.append(f"pool {n}: bootfs {(sp.get(n) or {}).get('bootfs')}, boot.zfsbootmenu's {p.get('bootfs')}")
        out.append(f"pool {n}: bootfs {(dp.get(n) or {}).get('bootfs')}, compatibility {(dp.get(n) or {}).get('compatibility')}")
    spr, dpr = zbm_props(src), zbm_props(dst)
    for k in sorted(set(spr) | set(dpr)):
        if spr.get(k) != dpr.get(k):
            bad.append(f"{k[0]}: {k[1]} {spr.get(k)} -> {dpr.get(k)}")
    out.append(f"{len(spr)} {ZBM_PREFIX}* settings (local and inherited) as the source's: "
               + "; ".join(f"{n} {k.removeprefix(ZBM_PREFIX)}={v} ({w})" for (n, k), (v, w) in sorted(spr.items()) if w == "local"))
    roots = sorted(n for n, x in sds.items() if x.get("encryptionroot") == n)
    for n in sorted(set(sds) & set(dds)):
        if sds[n].get("encryptionroot") != dds[n].get("encryptionroot"):
            bad.append(f"{n}: encryptionroot {sds[n].get('encryptionroot')} -> {dds[n].get('encryptionroot')}")
    for n in roots:
        for k in ("encryption", "keyformat", "keylocation"):
            a, b2 = sds[n].get(k), (dds.get(n) or {}).get(k)
            if a != b2:
                bad.append(f"{n}: {k} {a} -> {b2}")
        out.append(f"encryption root {n}: {sds[n].get('encryption')}, {sds[n].get('keyformat')}, keylocation {(dds.get(n) or {}).get('keylocation')}")
    for x in out:
        print(x)
    for x in bad:
        print(f"DIFF {x}")
    print(f"{len(bad)} differences; {len(sz.get('bes') or [])} BEs, {len(sz.get('images') or [])} images")
    sys.exit(1 if bad else 0)


# Qubes OS (docs/design/qubes.md, "Tests": HoltTest1 1Obscure, Q7).  The
# dump fields are bko-holt's Q2-Q4 (thin snapshots, raw volumes, boot.xen),
# by the names that work gave (2026-11-15, before it was built): a thin LV's
# segments[0].origin, ACTIVATION_SKIP in an LV's flags, a thin pool's
# data_used_bytes and metadata_used_bytes, a thin LV's mapped_bytes, a
# dm device's raw_volume, storage.qubes, boot.xen.  If Q2-Q4 change a name,
# change it here too.
QUBES_POOL_PCT = 5      # a pool's sharing, restored, no more than this much below the source's, its used data and metadata no more above


def thin_lvs(d):
    """{(VG, LV): (lv, its first segment)} of the dump's LVs."""
    out = {}
    for vg in ((d.get("storage") or {}).get("lvm") or {}).get("volume_groups") or []:
        for lv in vg.get("logical_volumes") or []:
            out[(vg.get("name"), lv.get("name"))] = (lv, ((lv.get("segments") or [{}])[0]) or {})
    return out


def thin_snapshot_pools(d):
    """{(VG, POOL)} of the thin pools that hold a thin snapshot (an LV with an origin)."""
    return {(vg, seg.get("thin_pool")) for (vg, _), (_, seg) in thin_lvs(d).items() if seg.get("type") == "thin" and seg.get("origin")}


def qubes_thin_why(k, va, vb, a, snap_pools):
    """main's excuse for K, a field of an LV in a VG with thin snapshots
    (Qubes's vm-pool), or None.  Load makes a snapshot with lvcreate -s after
    its origin's content is restored (Q2), so in such a pool the thin device
    ids and the transaction ids are load's order; a pool's used data and
    metadata may move (judge.py qubes holds its sharing and its growth
    within QUBES_POOL_PCT), and a thin LV's own mapping more (a zero run the
    source had provisioned stays unprovisioned)."""
    m = re.match(r"^(storage\.lvm\.volume_groups\.\d+)\.logical_volumes\.(\d+)\.(.+)$", k)
    if not m or not snap_pools:
        return None
    vg, lvk = a.get(m.group(1) + ".name"), f"{m.group(1)}.logical_volumes.{m.group(2)}"
    seg_type, pool = a.get(lvk + ".segments.0.type"), a.get(lvk + ".segments.0.thin_pool")
    field = m.group(3)
    if seg_type == "thin-pool" and (vg, a.get(lvk + ".name")) in snap_pools:
        if re.fullmatch(r"(segments\.\d+\.)?transaction_id", field):
            return "a thin pool with snapshots counts load's own lvcreates (Qubes: snapshots made after their origins' restore)"
        if re.fullmatch(r"(segments\.\d+\.)?(data|metadata)_used_bytes", field) and isinstance(va, int) and isinstance(vb, int):
            return f"a thin pool's used data and metadata (judge.py qubes holds its sharing and its growth within {QUBES_POOL_PCT} %)"
    if seg_type == "thin" and (vg, pool) in snap_pools:
        if re.fullmatch(r"segments\.\d+\.(device_id|transaction_id)", field):
            return "a thin LV's device id in a pool with snapshots is load's order of lvcreates (Qubes: snapshots made after their origins' restore)"
        if re.fullmatch(r"(segments\.\d+\.)?mapped_bytes", field):
            return "a thin LV's mapped blocks: a zero run the source had provisioned stays unprovisioned (the pool's total is held by judge.py qubes)"
    return None


def pool_sharing(lvs, vg, pool, data_used):
    """The sharing of thin pool VG/POOL in LVS (thin_lvs): the sum of its
    thin LVs' mapped_bytes over its DATA_USED bytes (1 where nothing is
    shared, more where snapshots share their origins' blocks); None for an
    empty pool, a message where a thin LV has no mapped_bytes."""
    total = 0
    for (v, name), (lv, seg) in lvs.items():
        if v == vg and seg.get("type") == "thin" and seg.get("thin_pool") == pool:
            n = lv.get("mapped_bytes", seg.get("mapped_bytes"))
            if not isinstance(n, int):
                return f"no mapped_bytes for its thin LV {name} (bko-holt's Q2)"
            total += n
    return total / data_used if data_used else None


def read_sums(path):
    """{VG/LV: sha256} of ht1-offline.sh's raw-volume list ("VG/LV SHA256" lines)."""
    out = {}
    try:
        with open(path) as f:
            for line in f:
                w = line.split()
                if len(w) == 2:
                    out[w[0]] = w[1]
    except OSError:
        pass
    return out


def judge_qubes(src_path, dst_path, sraw_path, draw_path):
    """A Qubes OS source's LVM thin layout and raw volumes, against the
    restored disk's (docs/design/qubes.md, Tests): each thin snapshot (an LV
    with an origin) has a new LV UUID (made by lvcreate -s, not vgcfgrestore)
    and its origin by name; every LV's activation-skip flag is the source's;
    each thin pool's sharing (its thin LVs' mapped bytes over its used data)
    is no more than QUBES_POOL_PCT % below the source's (the snapshots share
    their origins' blocks again), and its used data and metadata no more
    than QUBES_POOL_PCT % above (less is fine: a zero run the source had
    provisioned stays unprovisioned); each raw volume's SHA-256
    (ht1-offline.sh's, read from the LVs) is the source's; the raw volumes,
    storage.qubes and boot.xen are the source's."""
    src, dst = load_json(src_path), load_json(dst_path)
    sl, dl = thin_lvs(src), thin_lvs(dst)
    bad, out = [], []
    snaps = [(w, lv, seg) for w, (lv, seg) in sl.items() if seg.get("type") == "thin" and seg.get("origin")]
    if not snaps:
        bad.append("the source's dump has no thin snapshot (no LV with an origin: bko-holt's Q2, or not a Qubes OS dump)")
    for (vg, name), lv, seg in snaps:
        got = dl.get((vg, name))
        if not got:
            bad.append(f"{vg}/{name}: not in the restored dump")
            continue
        if got[1].get("origin") != seg.get("origin"):
            bad.append(f"{vg}/{name}: origin {seg.get('origin')!r} -> {got[1].get('origin')!r}")
        if lv.get("id") and got[0].get("id") == lv.get("id"):
            bad.append(f"{vg}/{name}: the source's LV UUID: a snapshot is made anew by lvcreate -s")
    for w, (lv, _) in sl.items():
        got = dl.get(w)
        if got and ("ACTIVATION_SKIP" in (lv.get("flags") or [])) != ("ACTIVATION_SKIP" in (got[0].get("flags") or [])):
            bad.append(f"{w[0]}/{w[1]}: activation skip {'set' if 'ACTIVATION_SKIP' in (lv.get('flags') or []) else 'unset'} on the source, not on the restored disk")
    out.append(f"{len(snaps)} thin snapshots made anew, their origins as the source's")
    pools = [(w, lv, seg) for w, (lv, seg) in sl.items() if seg.get("type") == "thin-pool"]
    for (vg, name), lv, seg in pools:
        got = dl.get((vg, name))
        if not got:
            bad.append(f"pool {vg}/{name}: not in the restored dump")
            continue
        used = {}
        for f in ("data_used_bytes", "metadata_used_bytes"):
            va = lv.get(f, seg.get(f))
            vb = got[0].get(f, got[1].get(f))
            if not isinstance(va, int) or not isinstance(vb, int):
                bad.append(f"pool {vg}/{name}: no {f} in {'the source' if not isinstance(va, int) else 'the restored'} dump (bko-holt's Q2)")
                continue
            used[f] = (va, vb)
            if vb > va * (100 + QUBES_POOL_PCT) / 100:
                bad.append(f"pool {vg}/{name}: {f} {va} -> {vb}, grown more than {QUBES_POOL_PCT} % (sharing lost?)")
            else:
                out.append(f"pool {vg}/{name} {f} {va} -> {vb}")
        # Sharing: the pool's thin LVs map more than the pool holds where
        # snapshots share their origins' blocks.  Less used data is fine (a
        # zero run the source had provisioned stays unprovisioned), less
        # sharing isn't.
        if "data_used_bytes" in used:
            rs, rd = (pool_sharing(t, vg, name, n) for t, n in zip((sl, dl), used["data_used_bytes"]))
            missing = next((f"{side} dump: {r}" for side, r in (("the source", rs), ("the restored", rd)) if isinstance(r, str)), None)
            if missing:
                bad.append(f"pool {vg}/{name}: {missing}")
            elif rs is not None and (rd is None or rd < rs * (100 - QUBES_POOL_PCT) / 100):
                bad.append(f"pool {vg}/{name}: sharing (its thin LVs' mapped bytes over its used data) {rs:.2f} -> "
                           f"{'none' if rd is None else format(rd, '.2f')}, down more than {QUBES_POOL_PCT} % (sharing lost?)")
            elif rs is not None:
                out.append(f"pool {vg}/{name} sharing {rs:.2f} -> {rd:.2f}")
    sraw, draw = read_sums(sraw_path), read_sums(draw_path)
    if not sraw:
        bad.append(f"no raw volumes' checksums in {sraw_path}")
    for lv, h in sorted(sraw.items()):
        if draw.get(lv) != h:
            bad.append(f"raw volume {lv}: sha256 {h[:16]}... -> {(draw.get(lv) or 'missing')[:16]}")
    for lv in sorted(set(draw) - set(sraw)):
        bad.append(f"raw volume {lv}: only on the restored disk")
    out.append(f"{len(sraw)} raw volumes' checksums as the source's")

    def raws(d):
        return {x.get("dm", {}).get("dm_name") or x.get("name"): x.get("raw_volume") for x in (d.get("storage") or {}).get("dm_devices") or [] if x.get("raw_volume")}
    rs, rd = raws(src), raws(dst)
    if rs != rd:
        bad.append(f"raw_volume records: {sorted(rs)} -> {sorted(rd)}")
    for path, what in ((("storage", "qubes"), "storage.qubes"), (("boot", "xen"), "boot.xen")):
        vs, vd = (src.get(path[0]) or {}).get(path[1]), (dst.get(path[0]) or {}).get(path[1])
        if vs is None:
            bad.append(f"no {what} in the source's dump (bko-holt's Q4)")
        elif vs != vd:
            bad.append(f"{what}: {json.dumps(vs)[:160]} -> {json.dumps(vd)[:160]}")
    for b in bad:
        print(f"DIFF {b}")
    for o in out:
        if o.startswith("pool "):
            print(o)
    print(f"{len(bad)} differences; " + "; ".join(x for x in out if not x.startswith("pool ")))
    sys.exit(1 if bad else 0)


# zbm-boot: a console's escapes (ZBM's colours, cursor moves, charset picks).
ZBM_ANSI = re.compile(r"\x1b\[[0-9;?=]*[A-Za-z]|\x1b[()%][A-Za-z0-9@]")
# The dracut zfs module's own prompt (mount-zfs.sh's ask_for_password, tries
# 5), printed before each `zfs load-key` it runs, also when the keylocation
# is a file and nothing is read: "Encrypted ZFS password for zroot:  [1/5]:".
ZBM_INITRD_PROMPT = re.compile(r"Encrypted ZFS password for (\S+?):\s*(?:\[(\d+)/(\d+)\])?")
# What console-boot.py and console-keys.py --passphrase answer (their PROMPT).
ZBM_TYPED_PROMPT = re.compile(r"(?i)(?:please unlock disk|geli passphrase for|(?:^|\n)passphrase:|enter passphrase)[^\n]*")


def judge_zbm_boot(state_path, log_path, ds, kver, prompts):
    """`judge.py zbm-boot STATE LOG DATASET KVER PROMPTS`: the passphrase
    prompts of one boot of a ZFSBootMenu BE (ht1.sh's zbm_judge_boot): its
    serial console LOG and the guest's state after it (STATE, ht1.sh's
    ZBM_STATE: the "key" line).  ZBM's line booting vmlinuz-KVER for DATASET
    splits the console: before it, PROMPTS (0 or 1) of ZBM's "Enter
    passphrase"; after it, in the BE's own initramfs, nothing typed (no
    console-keys.py line, no prompt console-boot.py answers) and, on an
    encrypted pool (PROMPTS 1), the dracut zfs module's "Encrypted ZFS
    password for POOL: [1/5]" once and never a retry ([2/5]...: the key
    file didn't open the pool), none on a plain one.  STATE's key line: on
    an encrypted pool, the encryption root of / with a file:// keylocation,
    its key available, and that file in the BE's initramfs for KVER (the
    one ZBM loaded); on a plain one "key -".  Prints DIFF lines and a
    summary; exit 1 on any DIFF."""
    want = int(prompts)
    bad, said = [], []
    try:
        with open(log_path, "rb") as f:
            con = ZBM_ANSI.sub("", f.read().decode("utf-8", "replace")).replace("\r", "")
    except OSError as e:
        bad.append(f"the console log unread ({e.strerror})")
        con = ""
    m = re.search(r"Booting /boot/vmlinuz-" + re.escape(kver) + r" for " + re.escape(ds) + r"(?=\s|$)", con)
    if not m:
        bad.append(f'no "Booting /boot/vmlinuz-{kver} for {ds}" on the console')
        before, after = con, ""
    else:
        before, after = con[:m.start()], con[m.end():]
    n = len(re.findall(r"(?i)enter passphrase", before))
    if n != want:
        bad.append(f"{n} of ZFSBootMenu's passphrase prompts before it booted the BE, not {want}")
    else:
        said.append(f"{n} ZFSBootMenu passphrase prompt(s)")
    if ZBM_TYPED_PROMPT.search(after):
        bad.append(f"a passphrase prompt in the BE's initramfs: {ZBM_TYPED_PROMPT.search(after).group(0).strip()[:60]!r} (the key file didn't open the pool)")
    if "[console-keys.py:" in after:
        bad.append("console-keys.py typed after ZFSBootMenu booted the BE")
    tries = ZBM_INITRD_PROMPT.findall(after)
    if want:
        if not tries:
            bad.append("the BE's initramfs never ran its load-key (no \"Encrypted ZFS password for POOL: [1/5]\" after ZFSBootMenu booted it)")
        elif len(tries) != 1 or tries[0][1] not in ("", "1"):
            shown = ", ".join(f"for {p}" + (f" [{t}/{o}]" if t else "") for p, t, o in tries)
            bad.append(f"the BE's initramfs asked {len(tries)} time(s) ({shown}), not once at [1/5] (a retry: its key file didn't open the pool)")
        else:
            said.append(f"the initramfs's load-key once ({tries[0][0]} [1/{tries[0][2] or '?'}]), no retry")
    elif tries:
        bad.append(f"the BE's initramfs asked for a ZFS password on a pool without one ({len(tries)} time(s))")
    try:
        with open(state_path, errors="replace") as f:
            key = next((ln.split()[1:] for ln in f if ln.startswith("key ")), None)
    except OSError:
        key = None
    if key is None:
        bad.append("no key line in the boot's state (unread)")
    elif want:
        if len(key) != 4 or not key[1].startswith("file://") or key[2] != "available" or key[3] != "initramfs:yes":
            bad.append(f"key {' '.join(key)}, not an encryption root with a file:// keylocation, available, and the file in initramfs-{kver}.img")
        else:
            said.append(f"{key[0]}'s key available from {key[1]}, in initramfs-{kver}.img")
    elif key != ["-"]:
        bad.append(f"key {' '.join(key)} on a pool ZFSBootMenu never asked for")
    for b in bad:
        print(f"DIFF {b}")
    print(f"{len(bad)} differences; " + "; ".join(said))
    sys.exit(1 if bad else 0)


QUBES_CHECK = re.compile(r"^BKO-QUBES-CHECK (\S+) (PASS|FAIL)(?: (.*))?$")


def judge_qubes_check(src_path, dst_path):
    """bko-qubes-check.service's lines from the restored disk's boot against
    the source's (ht1-offline.sh's logs/*-check.log): DONE PASS; every item
    the source passed passes, none fails; what the qubes print (run-*: each
    qube's hostname and its seeded file's hash) and the lvm item (thin LV
    and origin counts, work's chain) are the source's.  Times (start-*,
    shutdown, qubesd) may differ."""
    def items(path):
        out = {}
        with open(path, errors="replace") as f:
            for line in f:
                m = QUBES_CHECK.match(line.strip())
                if m:
                    out[m.group(1)] = (m.group(2), m.group(3) or "")
        return out
    s, d = items(src_path), items(dst_path)
    bad = []
    if d.get("DONE", ("",))[0] != "PASS":
        bad.append(f"the restored boot's DONE is {d.get('DONE', ('missing',))[0]}")
    for k, (r, rest) in sorted(s.items()):
        if k == "DONE":
            continue
        got = d.get(k)
        if not got:
            bad.append(f"{k}: missing on the restored boot")
        elif got[0] != "PASS" and r == "PASS":
            bad.append(f"{k}: {got[0]} {got[1]}")
        elif (k.startswith("run-") or k == "lvm" or k == "qvm-ls") and got[1] != rest:
            bad.append(f"{k}: {rest!r} -> {got[1]!r}")
    for k, (r, rest) in sorted(d.items()):
        if r == "FAIL" and k not in s:
            bad.append(f"{k}: FAIL {rest} (not on the source)")
    for b in bad:
        print(f"DIFF {b}")
    print(f"{len(bad)} differences; {sum(1 for v in d.values() if v[0] == 'PASS')} items PASS, "
          + ", ".join(f"{k} {v[1]}" for k, v in sorted(d.items()) if k == "lvm"))
    sys.exit(1 if bad else 0)


# The dump's two warnings that name the ZFS file systems a backup has no file of
# (holt/src/report/zfs.rs, unmounted_data): each "NAME (SIZE)", at most ten, then
# " and N more".  (A dataset's name has no comma and no bracket.)
ZFS_LEFT_OUT = re.compile(
    r"ZFS (?:datasets that weren't mounted|boot environments that weren't the running one) when the dump was made, "
    r"so the backup has none of their files: ([^,()]+ \([^,()]+\)(?:, [^,()]+ \([^,()]+\))*)(?: and (\d+) more)?; they are made empty\b.*", re.S)


def zfs_left_out(src, dst):
    """A ZFS file system the source's dump itself names as not in the backup
    (not mounted, or another boot environment) comes back empty, so its
    `objects` may fall to an empty one's two at most, and the warning naming
    it may be missing, once every file system it names is empty.  Both are made
    the same in the two dumps here, and the notes given.

    Nothing else may: `objects` is only there for a file system that isn't
    mounted, which nothing writes to, so any other difference of it counts, a
    small one too, and so does any other warning.  With " and N more", the
    unnamed ones are the source's other unmounted file systems with files, if
    they are no more than N."""
    def sets(d):
        tools = ((d.get("storage") or {}).get("zfs") or {}).get("tools") or {}
        return {x["name"]: x for x in tools.get("datasets") or [] if x.get("type") == "filesystem" and isinstance(x.get("name"), str)}

    def count(x):
        return x["objects"] if type(x.get("objects")) is int else None

    old, new = sets(src), sets(dst)

    def empty(name):
        a, b = old.get(name) or {}, new.get(name) or {}
        if a.get("mounted") != "no" or b.get("mounted") != "no":
            return False
        if count(b) is not None:
            return count(b) <= 2
        # Not counted on either side (its key isn't loaded, an old pool): as
        # bko-holt does, by the pool's emptiest file system.
        least = [x["referenced"] for n, x in new.items() if n.split("/")[0] == name.split("/")[0] and type(x.get("referenced")) is int]
        return count(a) is None and type(b.get("referenced")) is int and b["referenced"] <= min(least)

    said = {}
    for w in src.get("warnings") or []:
        m = ZFS_LEFT_OUT.fullmatch(w) if isinstance(w, str) else None
        if m:
            said[w] = ([x.rsplit(" (", 1)[0] for x in m[1].split(", ")], int(m[2] or 0))
    if not said:
        return []
    named = {n for names, _ in said.values() for n in names}
    rest = [n for n, x in old.items() if n not in named and x.get("mounted") == "no" and (count(x) or 0) > 2]
    if len(rest) > sum(more for _, more in said.values()):
        rest = []
    notes, fell = [], []
    for n in sorted(named | set(rest)):
        was, now = count(old.get(n) or {}), count(new.get(n) or {})
        if was is not None and now is not None and now < was and empty(n):
            fell.append(f"{n} {was} -> {now}")
            old[n]["objects"] = now
    if fell:
        notes.append("objects of ZFS file systems the source's dump names as not in the backup, which load makes empty: " + ", ".join(fell))
    for w, (names, more) in said.items():
        # (Which unnamed ones are whose isn't said: all of them, then.)
        if w not in (dst.get("warnings") or []) and all(map(empty, names + (rest if more else []))) and (not more or len(rest) >= more):
            src["warnings"] = [x for x in src["warnings"] if x != w]
            notes.append(f"a warning the restored dump has no more, every file system it names being empty now: {w}")
    return notes


# t2-only: btrfs-left-out
# The dump's warning that names the btrfs subvolumes with files that no mount
# showed (holt/src/covered.rs, subvolume_warnings).  One that names only the
# first five (" and N more") isn't matched: it says too little.
BTRFS_LEFT_OUT = re.compile(
    r"btrfs (\S+): its subvolumes? (.+) (?:was|were) mounted nowhere: no backup of files has what is in (?:it|them), "
    r"and a restore makes (?:it|them) empty; .*", re.S)


def btrfs_left_out(src, dst, reforms):
    """A btrfs subvolume the source's dump itself names as not in the backup
    (it has files, and no mount shows it) comes back with none, so the
    restored dump has no such warning.  openSUSE's @: its installer leaves
    etc/snapper/configs/root there, below the snapshot that / is.  The
    warning is taken out of SRC, and a note given, if each subvolume it names
    is in both dumps, mounted nowhere, with files in SRC (has_files) and none
    in DST; or if --reformat made the filesystem one without subvolumes.
    Any other warning that is missing still counts."""
    def subvolumes(d, uuid):
        for fs in (d.get("storage") or {}).get("btrfs") or []:
            if fs.get("uuid") == uuid:
                return {str(x.get("path")).removeprefix("<FS_TREE>/"): x for x in fs.get("subvolumes") or []}
        return None

    notes = []
    for w in list(src.get("warnings") or []):
        m = BTRFS_LEFT_OUT.fullmatch(w) if isinstance(w, str) else None
        if not m or w in (dst.get("warnings") or []):
            continue
        uuid, names = m[1], m[2].split(", ")
        old, new = subvolumes(src, uuid) or {}, subvolumes(dst, uuid)
        if not all(unmounted_has_files(old.get(n)) is True for n in names):
            continue
        if new is None:
            made = {c.get("type") for c in (d.get("content") for d in _dicts(dst.get("storage") or {})) if isinstance(c, dict) and c.get("uuid") == uuid}
            if len(made) != 1 or not made <= {to for _, to in reforms if to != "btrfs"}:
                continue
            why = f"its filesystem being {made.pop()} now (--reformat)"
        elif all(unmounted_has_files(new.get(n)) is False for n in names):
            why = "every subvolume it names having no files now"
        else:
            continue
        src["warnings"] = [x for x in src["warnings"] if x != w]
        notes.append(f"a warning the restored dump has no more, {why}: {w}")
    return notes


# t2-only-end
def cmdline_newline(src, dst):
    """bko-holt before 6b752c0d kept /proc/cmdline's trailing newline: on
    boot.cmdline.words's last word, the storage value picked from it
    (resume_offset "N\\n") and boot.ostree.karg.  Trailing blanks under
    boot.cmdline and boot.ostree are dropped on both sides.  What the
    newline hid is filled in from the other side, only where it agrees: a
    bare last word (`ro\\n`) older holt couldn't pick into storage, when the
    other side's words have it and its storage holds it as ""; and an
    ostree= karg older holt couldn't resolve (stateroot, booted_deployment
    and that deployment's booted null or false), when the other side's
    karg is the same.  The note, or None when neither dump had a newline."""
    def rstrip(v):
        if isinstance(v, str):
            return v.rstrip()
        if isinstance(v, list):
            return [rstrip(x) for x in v]
        if isinstance(v, dict):
            return {k: rstrip(x) for k, x in v.items()}
        return v
    old = {}
    for side, d in (("source", src), ("restored", dst)):
        boot = d.get("boot")
        for k in ("cmdline", "ostree") if isinstance(boot, dict) else ():
            new = rstrip(boot.get(k))
            if new != boot.get(k):
                old[side, k] = boot[k]
                boot[k] = new
    if not old:
        return None
    filled = []
    for (side, k), was in old.items():
        mine, theirs = (src, dst) if side == "source" else (dst, src)
        me, them = mine["boot"][k], (theirs.get("boot") or {}).get(k)
        if not (isinstance(me, dict) and isinstance(them, dict)):
            continue
        if k == "cmdline":
            words = was.get("words")
            last = words[-1] if isinstance(words, list) and words and isinstance(words[-1], str) else ""
            st, ts = me.get("storage"), them.get("storage")
            w = last.rstrip()
            if (w and w != last and "=" not in w and isinstance(st, dict) and w not in st
                    and isinstance(ts, dict) and ts.get(w) == "" and w in (them.get("words") or [])):
                st[w] = ""
                filled.append(f"{side} boot.cmdline.storage.{w}")
        elif (isinstance(was.get("karg"), str) and was["karg"] != me.get("karg") and me.get("karg") == them.get("karg")
              and me.get("stateroot") is None and me.get("booted_deployment") is None
              and them.get("stateroot") is not None and them.get("booted_deployment") is not None):
            me["stateroot"], me["booted_deployment"] = them["stateroot"], them["booted_deployment"]
            for dep in me.get("deployments") or []:
                if isinstance(dep, dict) and dep.get("path") == them["booted_deployment"] and dep.get("booted") is False:
                    dep["booted"] = True
            filled.append(f"{side} boot.ostree's booted deployment")
    return ("/proc/cmdline's trailing newline (older bko-holt's dump) dropped from the "
            + " and ".join(sorted({f"{side} boot.{k}" for side, k in old}))
            + (f"; filled in from the other dump: {', '.join(filled)}" if filled else ""))


# Parrot OS 7's boot chain (docs/design/parrot.md, "bko-holt support"): the
# key slots load makes where the source had 0 (the passphrase) and 1
# (/crypto_keyfile.bin).  Load's cryptodisk path makes the container with a
# temporary key in slot 0, adds the passphrase (slot 1, at the source's
# first slot's iterations) and the key file (slot 2, luksAddKey's own
# benchmark), then removes the temporary key (the reviewer's reading,
# 2026-12-12).  Nothing reads the numbers (GRUB and cryptsetup try every
# slot), but it is restore output that isn't the source's: the user decides
# on it at the fsmeta/judge review, so other slot numbers (each key still in
# a slot of its own, the two the only ones) and the key file's slot's
# iterations are printed as KNOWN, never passed or failed silently.  The
# passphrase's slot's iterations are the source's (load's
# --pbkdf-force-iterations): a difference there is a DIFF.
PARROT_EXPECTED_SLOTS = (("0", "1"), ("1", "2"))   # (passphrase, key file): the source's, load's


def parrot_record(path):
    """parrot-boot.sh's lines, and ht1.sh's prompt counts, as a dict."""
    r = {"slots": {}, "opens": {}, "initrd": {}, "grubefi": set()}
    with open(path, errors="replace") as f:
        for line in f:
            w = line.split()
            if not w:
                continue
            k, rest = w[0], w[1:]
            if k == "luks" and len(rest) >= 2:
                r["luks"] = (rest[0], rest[1], rest[2] if len(rest) > 2 else "")
            elif k == "slot" and len(rest) == 2:
                r["slots"][rest[0]] = rest[1]
            elif k == "opens" and len(rest) == 2:
                r["opens"][rest[0]] = rest[1]
            elif k == "initrd" and len(rest) == 4:
                r["initrd"][rest[0]] = tuple(rest[1:])
            elif k == "grubefi":
                if rest[:2] == ["cryptomount", "-u"] and len(rest) == 3:
                    r["grubefi"].add(rest[2].lower())
            elif k in ("bootattr", "bootcompression", "esp"):
                r[k] = " ".join(rest)
            elif k in ("grub-prompts", "initramfs-prompts") and len(rest) == 1:
                r[k] = rest[0]
            elif k == "nvram":
                r[k] = " ".join(rest)
    return r


def parrot_diffs(s, d):
    """(DIFF lines, KNOWN lines, ok notes) for the restored record D against the source's S."""
    bad, known, ok = [], [], []
    sl, dl = s.get("luks"), d.get("luks")
    if not sl or sl[1] == "none":
        bad.append("the source's record has no LUKS container for /")
        return bad, known, ok
    if not dl or dl[1] != sl[1]:
        bad.append(f"/'s LUKS container: {dl[1] if dl else 'none'}, the source's {sl[1]}")
    elif dl[2] != "1":
        bad.append(f"/'s LUKS container is LUKS{dl[2] or '?'}, not LUKS1 (GRUB's cryptodisk reads /boot through it)")
    else:
        ok.append(f"LUKS1 {dl[1]}")
    # The slots: two, the passphrase's and the key file's, nothing else.
    so, do = s["opens"], d["opens"]
    for side, o, slots in (("source", so, s["slots"]), ("restored", do, d["slots"])):
        for key in ("passphrase", "keyfile"):
            if o.get(key, "none") == "none":
                bad.append(f"the {side}'s {'passphrase' if key == 'passphrase' else '/crypto_keyfile.bin'} opens no key slot")
        if len(slots) != 2:
            bad.append(f"the {side} has {len(slots)} enabled key slots ({', '.join(sorted(slots)) or 'none'}), not 2")
        elif set(slots) != {o.get("passphrase"), o.get("keyfile")}:
            bad.append(f"the {side}'s enabled slots {', '.join(sorted(slots))} aren't the passphrase's ({o.get('passphrase')}) and the key file's ({o.get('keyfile')}): a temporary key left?")
    if not bad:
        sp, sk, dp, dk = so["passphrase"], so["keyfile"], do["passphrase"], do["keyfile"]
        if (sp, sk) == (dp, dk):
            ok.append(f"key slots as the source's (passphrase {dp}, key file {dk})")
        else:
            why = ("load's temporary key took slot 0 and was removed" if ((sp, sk), (dp, dk)) == PARROT_EXPECTED_SLOTS
                   else "not the 1 and 2 load was read to make: look at load.log's cryptsetup lines")
            known.append(f"key slot numbers: the source's passphrase in slot {sp} and /crypto_keyfile.bin in slot {sk}, "
                         f"the restored disk's in {dp} and {dk} ({why})")
        si, di = s["slots"][sp], d["slots"][dp]
        if si != di:
            bad.append(f"the passphrase's slot: {si} PBKDF2 iterations on the source, {di} restored (GRUB's cryptomount pays it at every boot)")
        else:
            ok.append(f"the passphrase's slot at the source's {di} iterations")
        si, di = s["slots"][sk], d["slots"][dk]
        if si != di:
            known.append(f"the key file's slot: {si} PBKDF2 iterations on the source, {di} restored (load's luksAddKey benchmarks its own cost)")
        else:
            ok.append(f"the key file's slot at the source's {di} iterations")
    # The initrds: the source's names, mode 600, each with the key file and crypttab.
    si, di = s["initrd"], d["initrd"]
    if sorted(si) != sorted(di) or not di:
        bad.append(f"initrds: {', '.join(sorted(di)) or 'none'}, the source's {', '.join(sorted(si)) or 'none'}")
    for name, (mode, kf, ct) in sorted(di.items()):
        if (mode, kf, ct) != ("600", "keyfile=yes", "crypttab=yes"):
            bad.append(f"{name}: mode {mode}, {kf}, {ct} (wanted 600 with crypto_keyfile.bin and etc/crypttab)")
    if not any(b.startswith(("initrds:", "initrd.img-")) for b in bad):
        ok.append(f"{len(di)} initrd(s) 600 with the key file and crypttab")
    # /boot: NOCOW and no compression, as the source's (fsmeta's judge lets btrfs's m go).
    for k, what in (("bootattr", "/boot's flags"), ("bootcompression", "/boot's btrfs compression property")):
        if s.get(k) != d.get(k) or d.get(k) in (None, "", "unknown"):
            bad.append(f"{what}: {d.get(k) or 'none'}, the source's {s.get(k) or 'none'}")
    if s.get("bootattr") == d.get("bootattr") and d.get("bootattr"):
        ok.append(f"/boot {d['bootattr']}, compression {d.get('bootcompression')}")
    # GRUB's image opens the restored container itself.
    for side, r in (("source", s), ("restored", d)):
        u = (r.get("luks") or ("", ""))[1].lower()
        if u not in r["grubefi"] and u.replace("-", "") not in r["grubefi"]:
            bad.append(f"the {side}'s EFI/Parrot/grubx64.efi doesn't embed cryptomount -u {u or '?'} ({', '.join(sorted(r['grubefi'])) or 'none'})")
    if s.get("esp") != d.get("esp"):
        bad.append(f"the ESP's EFI/: {d.get('esp') or 'nothing'}, the source's {s.get('esp') or 'nothing'}")
    # The firmware booted GRUB through NVRAM's Parrot entry (an HD() path to
    # \EFI\Parrot\grubx64.efi), the same entry on both sides: the restored
    # disk boots from a copy of the source's store, and there is no EFI/BOOT.
    want = re.compile(r"^Boot[0-9A-F]{4}\*? Parrot\s.*HD\(.*EFI.Parrot.grubx64\.efi", re.I)
    for side, r in (("source", s), ("restored", d)):
        if not want.search(r.get("nvram", "")):
            bad.append(f"the {side} didn't boot through NVRAM's Parrot entry for \\EFI\\Parrot\\grubx64.efi: {r.get('nvram') or 'no record'}")
    if s.get("nvram") != d.get("nvram") and want.search(d.get("nvram", "")) and want.search(s.get("nvram", "")):
        bad.append(f"the restored disk booted through {d.get('nvram')}, the source through {s.get('nvram')}")
    elif want.search(d.get("nvram", "")):
        ok.append("booted through NVRAM's Parrot entry")
    # GRUB asks once; the initramfs never does (the key file opens /).
    for side, r in (("source", s), ("restored", d)):
        if r.get("grub-prompts") != "1" or r.get("initramfs-prompts") != "0":
            bad.append(f"the {side}'s console: GRUB asked {r.get('grub-prompts', '?')} times (wanted 1), the initramfs {r.get('initramfs-prompts', '?')} (wanted 0)")
    return bad, known, ok


def judge_parrot(src_path, dst_path):
    """A Parrot OS 7 restore's boot chain record against the source's (judge.py
    parrot): DIFF lines fail; KNOWN lines (PARROT_KNOWN_SLOTS, the key file's
    slot's cost) are printed for the user's review and don't."""
    bad, known, ok = parrot_diffs(parrot_record(src_path), parrot_record(dst_path))
    for b in bad:
        print(f"DIFF {b}")
    for k in known:
        print(f"KNOWN {k}")
    print(f"{len(bad)} differences, {len(known)} known; " + "; ".join(ok))
    sys.exit(1 if bad else 0)


# t2-only: uc24-fde
# HoltTest1's cell c (docs/design/ubuntu-core.md): uc24-fde, restored and booted on a
# copy of the source's own TPM and variable store.  ht1.sh's UCFDE_STATE and UCFDE_REVERT
# are the records read here, "== NAME" and its lines, "== end" last.  The ucfde-* forms
# print PASS, FAIL and HARNESS lines, each a line of the run's report, and exit 1 with
# any but PASS.  ucfde_by_role is the dumps' comparison's.  (No Test2 cell has this guest, so none keys these blocks.)
#
# What opened the volumes (snapd 2.76's snap-bootstrap, the guest's initrd):
# in run mode ubuntu-data by the key the TPM unseals, which the journal says ("... with
# TPM"; the recovery key is "... using a fallback activation method"), and ubuntu-save by
# a key kept in ubuntu-data, which it doesn't say.  /run/snapd/snap-bootstrap/unlocked.json
# has both, "unlock-key" run, fallback or recovery.  Its prompt is on tty1 (the last
# console=), not on the serial log, so a serial log without one is no proof by itself.
UCFDE_VOLUMES = ("ubuntu-data", "ubuntu-save")
UCFDE_PROMPT = re.compile(r"(?i)recovery key|\benter (the |your )?(passphrase|pin|password)\b")
UCFDE_TPM = re.compile(r'successfully activated encrypted device "(?:[^"]*/)?([0-9a-fA-F-]+)" with TPM')
UCFDE_NOT_TPM = re.compile(r"(?i)fallback activation|error with keyslot|cannot (unlock|activate)|\benter (the )?(passphrase|pin|recovery key)")
UCFDE_SAME = [   # (section, its name in the report, what the source's must look like)
    ("snap-list", "snap list --all (every revision)", r"(?s)\AName +Version +Rev .*\nhello .*\nhello "),
    ("snap-recovery", "snap recovery", r"\ALabel .*\n\S+ .*\n\S+ "),
    ("modeenv", "modeenv", r"(?s)(?m:^mode=run$).*(?m:^current_kernels=\S)"),
    ("mark-data", "ubuntu-data's bko-mark", r"\Auc24-fde data \S+\Z"),
    ("mark-save", "ubuntu-save's bko-mark", r"\Auc24-fde save \S+\Z"),
    ("recovery-keys", "snap recovery --show-keys (by its SHA-256)", r"\Arecovery [0-9a-f]{64}\nall [0-9a-f]{64}\Z"),
    ("secure-boot", "Secure Boot", r"\A1\Z"),
]


def ucfde_record(text):
    """{section: its lines joined}, or ValueError for a record that isn't whole."""
    out, cur = {}, None
    for line in text.replace("\r", "").splitlines():
        m = re.fullmatch(r"== (\S+)", line)
        if m:
            cur = m.group(1)
            out[cur] = []
        elif cur:
            out[cur].append(line)
    if cur != "end":
        raise ValueError("it isn't whole (no == end line)")
    return {k: "\n".join(v).strip("\n") for k, v in out.items()}


def ucfde_unlocked(rec):
    """{volume: its unlock-key} from unlocked.json, or ValueError."""
    text = rec.get("unlocked.json", "absent")
    if text == "absent":
        raise ValueError("snap-bootstrap left no unlocked.json")
    try:
        d = json.loads(text)
        return {v: str((d.get(v) or {}).get("unlock-key") or "none named") for v in UCFDE_VOLUMES}
    except (ValueError, AttributeError):
        raise ValueError("unlocked.json can't be read") from None


def ucfde_boot(who, rec, serial):
    """One boot's own evidence (WHO: source or restored): run mode at the first try, nothing
    asked, the TPM's key.  [(kind, line)]; a source's boot that isn't so is the harness's."""
    src = who == "source"
    no, name = ("HARNESS", "uc24-fde: the source") if src else ("FAIL", "cell c: the restored disk")
    out = []
    modes = re.findall(r"\] Command line: (.*)", serial.replace("\r", ""))
    modes = [" ".join(re.findall(r"\bsnapd_recovery_mode=(\S*)", m)) or "none" for m in modes]
    here = " ".join(re.findall(r"\bsnapd_recovery_mode=(\S*)", rec.get("cmdline", ""))) or "none"
    if not modes:
        out.append(("HARNESS", f"{name}'s serial log has no kernel command line: it says nothing of the boot"))
    elif here != "run" or modes != ["run"]:
        out.append((no, f"{name} didn't boot straight to run mode: snapd_recovery_mode is {here} in /proc/cmdline, and in the serial log's {len(modes)} kernel boots {', '.join(modes)}"))
    else:
        out.append(("PASS", f"{name} booted in run mode, in one kernel boot (snapd_recovery_mode=run), SSH up"))
    bad = []
    asked = [x.strip() for x in serial.replace("\r", "").splitlines() if UCFDE_PROMPT.search(x)]
    if asked:
        bad.append(f"{len(asked)} lines of its serial log ask for a key: {asked[0][:120]}")
    journal = rec.get("journal", "").splitlines()
    data, save = rec.get("luks-data", ""), rec.get("luks-save", "")
    if not data or not save or data == save:
        bad.append(f"the two LUKS2 volumes' UUIDs weren't found ({data or 'none'}, {save or 'none'})")
    tpm = [m.group(1) for m in map(UCFDE_TPM.search, journal) if m]
    if not tpm:
        bad.append("its journal has no line that the TPM's key opened a volume")
    elif tpm != [data]:
        bad.append(f"its journal says the TPM's key opened {', '.join(tpm)}, not ubuntu-data ({data}) alone")
    other = [x for x in journal if UCFDE_NOT_TPM.search(x)]
    if other:
        bad.append(f"its journal: {other[0][:240]}")
    try:
        by = ucfde_unlocked(rec)
        bad += [f"unlocked.json: {v} was opened by the {k} key, not the run key" for v, k in by.items() if k != "run"]
    except ValueError as e:
        bad.append(str(e))
    if rec.get("degraded.json") != "absent":
        bad.append("snap-bootstrap left a degraded.json")
    mounts = dict(x.split(" ", 1) for x in rec.get("mounts", "").splitlines() if " " in x)
    for m, v in (("data", "ubuntu-data"), ("ubuntu-save", "ubuntu-save")):
        if not mounts.get(m, "").startswith(f"/dev/mapper/{v}-"):
            bad.append(f"/run/mnt/{m} is {mounts.get(m) or 'not mounted'}, not {v}'s opened LUKS2 volume")
    if bad:
        out.append((no, f"{name} didn't unlock unattended by its TPM: " + "; ".join(bad)))
    else:
        out.append(("PASS", f"{name} unlocked unattended: no recovery key or passphrase asked for in its serial log or journal; ubuntu-data ({data}) "
                    "opened with the TPM's key (journal), ubuntu-save with the run key kept in ubuntu-data (unlocked.json), no degraded.json"))
    return out


def ucfde_evidence(rec):
    """How a boot opened its volumes, less what each boot has of its own (the time)."""
    out = [re.sub(r"^\d{4}/\d\d/\d\d \d\d:\d\d:\d\d(\.\d+)? ", "", x) for x in rec.get("journal", "").splitlines()]
    try:
        out += [f"{v}: {k} key" for v, k in ucfde_unlocked(rec).items()]
    except ValueError as e:
        out.append(str(e))
    return "\n".join([*out, "degraded.json " + ("absent" if rec.get("degraded.json") == "absent" else "there")])


# Sections compared as lines in any order, each as often as the source has it: snapd lists
# the revisions of one snap in no fixed order (the guest's build.txt has the same system's
# pc 178 before 196, and after it).
UCFDE_ANY_ORDER = ("snap-list",)


def ucfde_same(src, dst, key_sha):
    """Everything of the restored boot's record that must be the source's: [(kind, line)]."""
    from collections import Counter
    out = []
    src, dst = (dict(r, evidence=ucfde_evidence(r)) for r in (src, dst))
    for k, what, shape in [*UCFDE_SAME, ("evidence", "how its volumes were opened (the journal's lines, unlocked.json's keys)", UCFDE_TPM.pattern)]:
        a, b = src.get(k, ""), dst.get(k, "")
        if not re.search(shape, a):
            out.append(("HARNESS", f"cell c: {what}: the source's record has none to compare with ({a[:80]!r})"))
        elif a != b and (k not in UCFDE_ANY_ORDER or sorted(a.splitlines()) != sorted(b.splitlines())):
            x, y = Counter(a.splitlines()), Counter(b.splitlines())
            d = [f"-{v}" for v in (x - y).elements()] + [f"+{v}" for v in (y - x).elements()] or ["the same lines in another order"]
            out.append(("FAIL", f"cell c: {what} isn't the source's (- the source's, + the restored disk's): " + " | ".join(v[:160] for v in d[:6])))
        elif k == "recovery-keys" and a.split()[1] != key_sha:
            out.append(("HARNESS", f"cell c: {what}: the source's key isn't the one in the guest's key file"))
        else:
            out.append(("PASS", f"cell c: {what} is the source's: {len(a.splitlines())} lines" + ("" if a == b else ", in another order (snapd's isn't fixed)")))
    return out


def ucfde_opened(d):
    """{the name snap-bootstrap opened a volume by: that name with <opened> for its UUID} of
    an Ubuntu Core dump: boot.snapcore's own record (luks.opened_as) of the one partition
    of each role.  Only a name of the form snapd makes, ubuntu-ROLE- and a random (version
    4) UUID, new at every boot: any other is left, and so compared, as it is."""
    parts = ((d.get("boot") or {}).get("snapcore") or {}).get("partitions") or []
    out = {}
    for role in ("data", "save"):
        names = [(p.get("luks") or {}).get("opened_as") for p in parts if p.get("role") == role]
        if len(names) == 1 and re.fullmatch(rf"ubuntu-{role}-[0-9a-f]{{8}}-[0-9a-f]{{4}}-4[0-9a-f]{{3}}-[89ab][0-9a-f]{{3}}-[0-9a-f]{{12}}", names[0] or ""):
            out[names[0]] = f"ubuntu-{role}-<opened>"
    return out


def ucfde_by_role(src, dst):
    """(SRC, DST, a line that says what was done or None): each dump with the names its own
    boot opened ubuntu-data and ubuntu-save by (ucfde_opened) called by their role, wherever
    that very name stands (the mounts, dm_devices' links and dm_uuid).  Nothing else of a
    field changes and no field is left out: a volume mounted from the other role's name, or
    from a name the boot didn't open, and another LUKS UUID in a dm_uuid still differ."""
    maps = [ucfde_opened(d) for d in (src, dst)]

    def walk(v, m):
        if isinstance(v, dict):
            return {walk(k, m): walk(x, m) for k, x in v.items()}
        if isinstance(v, list):
            return [walk(x, m) for x in v]
        if isinstance(v, str):
            for name, role in m.items():
                v = v.replace(name, role)
        return v
    if not any(maps):
        return src, dst, None
    said = "; ".join(f"{who} {', '.join(f'{n} as {r}' for n, r in m.items()) or 'none'}" for who, m in zip(("source", "restored"), maps))
    return walk(src, maps[0]), walk(dst, maps[1]), f"Ubuntu Core's opened volumes compared by role, their names being new at each boot (boot.snapcore's opened_as): {said}"


def ucfde_revert(rec):
    """snap revert hello, offline: [(kind, line)]."""
    def revs(k):
        """(the active revision, all of them) of `snap list --all hello`'s table."""
        rows = [x.split() for x in rec.get(k, "").splitlines() if x.startswith("hello ")]
        on = [r[2] for r in rows if len(r) > 2 and "disabled" not in r[-1].split(",")]
        return (on[0] if len(on) == 1 else None), sorted(r[2] for r in rows if len(r) > 2)
    was, had = revs("before")
    now, have = revs("after")
    if rec.get("offline", "?"):
        return [("HARNESS", f"cell c: snap revert hello: the guest wasn't offline ({rec.get('offline', 'not recorded')[:120]!r})")]
    bad = []
    if was is None or len(had) != 2:
        bad.append(f"hello has revisions {', '.join(had) or 'none'} before it, {was or 'none'} active, not two")
    done = rec.get("revert", "").splitlines()
    if not done or done[-1] != "exit 0":
        bad.append(f"it failed: {' | '.join(done[-3:])[:240] or 'no output'}")
    if have != had or now is None or now == was:
        bad.append(f"active after it: {now or 'none'} (before: {was or 'none'}) of {', '.join(have) or 'none'}")
    current = rec.get("current", "").splitlines()
    if current[:1] != [str(now)] or f"bko hello revision {now}" not in current[1:]:
        bad.append(f"/var/snap/hello/current is {' | '.join(current)[:160] or 'unread'}, not revision {now}'s data")
    if bad:
        return [("FAIL", "cell c: snap revert hello, offline: " + "; ".join(bad))]
    ran = rec.get("run", "").splitlines()
    return [("PASS", f"cell c: snap revert hello works offline: revision {was} to {now}, its data with it (hello then ran: {' | '.join(ran)[:80]})")]


def ucfde_gpt(head):
    """{name: (first byte, bytes)} of the GPT in HEAD, a disk's first MiB (512-byte sectors)."""
    if head[512:520] != b"EFI PART":
        raise ValueError("no GPT")
    lba, n, size = (int.from_bytes(head[512 + o:512 + o + w], "little") for o, w in ((72, 8), (80, 4), (84, 4)))
    out = {}
    for i in range(n):
        e = head[lba * 512 + i * size:lba * 512 + (i + 1) * size]
        if len(e) == size and e[:16] != bytes(16):
            first, last = int.from_bytes(e[32:40], "little"), int.from_bytes(e[40:48], "little")
            out[e[56:128].decode("utf-16-le", "replace").rstrip("\0")] = (first * 512, (last - first + 1) * 512)
    return out


def ucfde_read(disk, start, size, tmp):
    """SIZE bytes at START of DISK, a qcow2 that is only read (qemu-img convert's source)."""
    import os
    import subprocess
    import tempfile
    node = {"driver": "raw", "offset": start, "size": size,
            "file": {"driver": "qcow2", "read-only": True, "file": {"driver": "file", "filename": os.path.abspath(disk)}}}
    fd, out = tempfile.mkstemp(dir=tmp)   # (0600: a header has the wrapped keys)
    os.close(fd)
    try:
        p = subprocess.run(["qemu-img", "convert", "-O", "raw", "json:" + json.dumps(node), out], capture_output=True, text=True)
        if p.returncode:
            raise ValueError(f"qemu-img: {(p.stderr.strip().splitlines() or ['failed'])[-1]}")
        with open(out, "rb") as f:
            return f.read()
    finally:
        os.unlink(out)


def ucfde_headers(dump, share, disk, tmp):
    """The restored disk's two LUKS2 headers against the files the source's dump kept
    (SHARE's), themselves held to the dump's SHA-256: [(kind, line)]."""
    import os
    kept = {h.get("label"): h for h in (dump.get("storage") or {}).get("luks_headers") or []}
    if sorted(map(str, kept)) != [v + "-enc" for v in UCFDE_VOLUMES]:
        return [("HARNESS", f"cell c: the source's dump kept the LUKS2 headers of {', '.join(sorted(map(str, kept))) or 'no volume'}, not of ubuntu-data-enc and ubuntu-save-enc")]
    bad, good = [], []
    try:
        gpt = ucfde_gpt(ucfde_read(disk, 0, 1 << 20, tmp))
        for v in UCFDE_VOLUMES:
            h = kept[v + "-enc"]
            with open(os.path.join(share, os.path.basename(h["file"])), "rb") as f:
                want = f.read()
            if not want.startswith(b"LUKS\xba\xbe\x00\x02") or len(want) != h["bytes"] or hashlib.sha256(want).hexdigest() != h["sha256"]:
                return [("HARNESS", f"cell c: {v}'s kept LUKS2 header file isn't the one the dump recorded ({len(want)} bytes)")]
            if v not in gpt or gpt[v][1] < len(want):
                bad.append(f"no partition {v} that holds one")
                continue
            got = ucfde_read(disk, gpt[v][0], len(want), tmp)
            if got == want:
                good.append(f"{v} {len(want)} bytes, sha256 {h['sha256'][:12]}")
            else:
                n = [i for i, (x, y) in enumerate(zip(got, want)) if x != y]
                bad.append(f"{v}'s differs in {len(n) + abs(len(got) - len(want))} of {len(want)} bytes" + (f", first at {n[0]}" if n else ""))
    except (OSError, KeyError, TypeError, ValueError) as e:
        return [("HARNESS", f"cell c: the restored disk's LUKS2 headers couldn't be read: {type(e).__name__}: {e}")]
    if bad:
        return [("FAIL", "cell c: the restored disk's LUKS2 headers aren't the source's: " + "; ".join(bad))]
    return [("PASS", "cell c: both LUKS2 headers on the restored disk, read before its first boot, are the source's byte for byte: " + "; ".join(good))]


def ucfde_vars(before, after):
    """What the source's boot changed of the variables PCR 7 measures (virt-fw-vars' JSON)."""
    def of(d):
        return {v["name"]: (v.get("guid"), v.get("attr"), v.get("data")) for v in d["variables"]}
    a, b = of(before), of(after)
    names = ("PK", "KEK", "db", "dbx", "SbatLevel", "SecureBootEnable")
    diff = [n for n in names if a.get(n) != b.get(n)]
    lost = [n for n in names if n not in a and n not in b]
    return (f"{', '.join(n for n in names if n not in diff and n not in lost) or 'none'} as in the guest's store" +
            (f"; CHANGED: {', '.join(diff)}" if diff else "") + (f"; in neither: {', '.join(lost)}" if lost else ""))


def judge_ucfde(args):
    """judge.py ucfde-boot source|restored STATE.txt SERIAL.log | ucfde-same SRC-STATE.txt
    DST-STATE.txt KEY-SHA256 | ucfde-revert REVERT.txt | ucfde-headers SRC.json SHARE
    DISK.qcow2 TMPDIR | ucfde-vars BEFORE.json AFTER.json."""
    def read(p):
        with open(p, errors="replace") as f:
            return f.read()

    def record(p):
        try:
            return ucfde_record(read(p))
        except (OSError, ValueError) as e:
            print(f"HARNESS uc24-fde: the record {p.rsplit('/', 1)[-1]}: {e}")
            sys.exit(1)
    what = args[0]
    if what == "ucfde-vars":
        print(ucfde_vars(load_json(args[1]), load_json(args[2])))
        sys.exit(0)
    if what == "ucfde-boot":
        out = ucfde_boot(args[1], record(args[2]), read(args[3]))
    elif what == "ucfde-same":
        out = ucfde_same(record(args[1]), record(args[2]), args[3])
    elif what == "ucfde-revert":
        out = ucfde_revert(record(args[1]))
    elif what == "ucfde-headers":
        out = ucfde_headers(load_json(args[1]), *args[2:5])
    else:
        sys.exit(f"judge.py: no such form {what}")
    for kind, line in out:
        print(kind, line)
    sys.exit(0 if all(kind == "PASS" for kind, _ in out) else 1)


# t2-only-end
def main():
    if sys.argv[1] == "parrot":
        judge_parrot(*sys.argv[2:4])
    if sys.argv[1] == "esp":
        judge_esp(sys.argv[2])
    if sys.argv[1] == "bes":
        judge_bes(sys.argv[2], sys.argv[3])
    if sys.argv[1] == "zbm":
        judge_zbm(*sys.argv[2:6])
    if sys.argv[1] == "zbm-boot":
        judge_zbm_boot(*sys.argv[2:7])
    if sys.argv[1] == "qubes":
        judge_qubes(*sys.argv[2:6])
    if sys.argv[1] == "qubes-check":
        judge_qubes_check(*sys.argv[2:4])
    if sys.argv[1].startswith("kdelinux-"):
        judge_kdelinux(sys.argv[1:])
    if sys.argv[1].startswith("gnomeos-"):
        judge_gnomeos(sys.argv[1:])
    if sys.argv[1].startswith("steamos-"):
        judge_steamos(sys.argv[1:])
# t2-only: uc24-fde
    if sys.argv[1].startswith("ucfde-"):
        judge_ucfde(sys.argv[1:])
# t2-only-end
    if sys.argv[1] == "rawparts":
        judge_rawparts(*sys.argv[2:4])
    if sys.argv[1] == "snaps":
        judge_snaps(*sys.argv[2:5])
    if sys.argv[1] == "fs":
        rest = sys.argv[5:]
        swaps_dump = rest[rest.index("--swap-files-of") + 1] if "--swap-files-of" in rest[:-1] else None
        th_dump = rest[rest.index("--tinyhat-dump") + 1] if "--tinyhat-dump" in rest[:-1] else None
        eos_dump = rest[rest.index("--easyos-dump") + 1] if "--easyos-dump" in rest[:-1] else None
        judge_fs(*sys.argv[2:5], no_atime="--no-atime" in rest, new_uuids="--new-uuids" in rest,
                 reforms=reformat_args(rest), swaps=swap_files_of(swaps_dump),
                 th_booted="--tinyhat-booted" in rest, th_grow="--tinyhat-grow" in rest, th_arch=tinyhat_arch(th_dump),
                 kdelinux=rest[rest.index("--kdelinux") + 1] if "--kdelinux" in rest[:-1] else None,
                 gnomeos="--gnomeos" in rest, eos_dump=easyos_dump(eos_dump), drifted="--drifted" in rest,
                 late=plan_is_late(rest[rest.index("--plan") + 1] if "--plan" in rest[:-1] else None),
                 top=Top(*rest[rest.index("--top") + 1:][:3]) if "--top" in rest[:-3] else None,
                 sos_origins=tuple(load_json(p) for p in rest[rest.index("--steamos-origins") + 1:][:2]) if "--steamos-origins" in rest[:-2] else None)
    grow, fit, pct, plan_only = 0, None, None, None
    flags = set()
    reforms = []
    preboot = disk = plan = layout = None
# t2-only: bs2
    if "--no-nvram" in sys.argv[1:-2]:   # (blank_nvram(): BackShot2's only)
        sys.argv.remove("--no-nvram")
        flags.add("--no-nvram")
# t2-only-end
# t2-only: luksunread
    luks_made = []
    while "--luks-defaults" in sys.argv[1:-3]:
        i = sys.argv.index("--luks-defaults")
        luks_made.append(sys.argv[i + 1])
        del sys.argv[i:i + 2]
# t2-only-end
    while sys.argv[1] in ("--steamos-preboot", "--steamos-source", "--expect", "--new-uuids", "--removable", "--nvram-kept", "--disk-ports", "--grow", "--fit", "--fit-pct", "--fit-plan", "--reformat", "--fit-lv", "--plan", "--row"):
        if sys.argv[1] in ("--expect", "--new-uuids", "--removable", "--nvram-kept", "--disk-ports", "--fit-lv"):
            flags.add(sys.argv.pop(1))
            continue
        if sys.argv[1] == "--reformat":
            reforms += reformat_args(sys.argv[1:3])
        elif sys.argv[1] == "--steamos-preboot":
            preboot = steamos_record(sys.argv[2])
        elif sys.argv[1] == "--steamos-source":
            disk = steamos_record(sys.argv[2])
        elif sys.argv[1] == "--plan":
            plan = plan_moved_ids(sys.argv[2])
        elif sys.argv[1] == "--row":
            layout = load_json(sys.argv[2])
        elif sys.argv[1] == "--grow":
            grow = int(sys.argv[2])
        elif sys.argv[1] == "--fit":
            fit = int(sys.argv[2])
        elif sys.argv[1] == "--fit-plan":
            plan_only = int(sys.argv[2])
        else:
            pct = int(sys.argv[2].rstrip("%"))
        del sys.argv[1:3]
    fit_lv = "--fit-lv" in flags
    if fit_lv and (pct is not None or (fit is None and plan_only is None)):
        sys.exit("judge.py: --fit-lv is load's --fit SRC=fill-lv, for --fit or --fit-plan without --fit-pct")
    if plan_only is not None:
        fit_plan_lines(plan_only, pct, sys.argv[1], fit_lv)
    if grow and fit is not None:
        sys.exit("judge.py: --grow and --fit are two modes (--fit allows --grow's fields too)")
    if pct is not None and fit is None:
        sys.exit("judge.py: --fit-pct is load's PCT, for --fit")
    degraded = sys.argv[1] == "--degraded"
    if degraded:
        del sys.argv[1]
    src, dst = (md_by_name(illumos_normalise(load_json(p))) for p in sys.argv[1:3])
    rows, kin = top_rows(layout or src), row_kin(layout or src)
    ids = btrfs_ids(src), btrfs_ids(dst)
    sn_bad, sn_count = snapper_ids(src, dst, plan)
    src, dst = btrfs_by_path(src), btrfs_by_path(dst)
    illumos_clones(src, dst)
    for x in zfs_left_out(src, dst):
        print(x)
# t2-only: btrfs-left-out
    for x in btrfs_left_out(src, dst, reforms):
        print(x)
# t2-only-end
    nl = cmdline_newline(src, dst)
    if nl:
        print(nl)
# t2-only: uc24-fde
    # (Before the names are used below: dm-N's numbering, the sorted lists.)
    src, dst, by_role = ucfde_by_role(src, dst)
    if by_role:
        print(by_role)
# t2-only-end
    # The same device-mapper devices numbered in another order: by name.
    ns, nd = dm_names(src), dm_names(dst)
    if ns != nd and sorted(ns.values()) == sorted(nd.values()):
        src, dst = dm_by_name(src), dm_by_name(dst)
        print(f"device-mapper devices compared by name: their dm-N differ ({', '.join(f'{v} {k}' for k, v in sorted(ns.items()) if nd.get(k) != v)} on the source)")
    # The same zvols numbered in another order: by their datasets.
    zv = zvols_by_link(src, dst)
    if zv:
        print(zv)
    tu_bad, tu_notes = transactional_judge(src, dst)
    so_bad, so_notes = steamos_dump_judge(src, dst, preboot, disk)
# t2-only: reformat-*
    for x in reformat_cut_labels(src, reforms):
        print(x)
# t2-only-end
    rf_bad, rf_notes = reformat_expect(src, dst, reforms) if reforms else ([], [])
    made_src, made_uuid_src = lvcreate_made(src)
    made_dst, made_uuid_dst = lvcreate_made(dst)
    subs_src, subs_dst = pool_sub_lvs(src), pool_sub_lvs(dst)
    snap_pools = thin_snapshot_pools(src)
    # Thin LVs holding a backed-up filesystem on both sides, and the pools
    # (without snapshots: Qubes's keep qubes_thin_why) holding only those.
    src_thins = thin_lvs(src)
    fs_thins = {w for w in fs_thin_lvs(src) & fs_thin_lvs(dst) if (w[0], src_thins[w][1].get("thin_pool")) not in snap_pools}
    fs_pools = fs_thin_pools(src, fs_thins) & fs_thin_pools(dst, fs_thins)
    timeshift = timeshift_left_out(src, rows)
    in_full, made_one, made_first = row_parents(src, dst, kin)
    if in_full:
        print(f"btrfs snapshots that can't be made as such, restored in full, so with no parent (rule R2 of docs/design/unreached-subvolumes.md): {', '.join(in_full)}")
    if made_one:
        print(f"btrfs subvolumes with no parent on the source, made as snapshots of a relative here: {', '.join(made_one)}")
    if made_first:
        print(f"live btrfs subvolumes made from a snapshot on the source, made before it here, so with no parent: {', '.join(made_first)}")
    shared_moved = shared_snapshot_ids(src, dst, plan, ids)
    if shared_moved:
        print("btrfs snapshots load made after the main restore, sharing their bases' extents, compared with their IDs here "
              + ("(a subvolume after each on the source was made first, by format; load's plan notes it): " if plan is None else
                 "(each as load's plan announced it): ")
              + ", ".join(f"{p} {a} -> {b}" for p, a, b in shared_moved))
# t2-only: bs2
    bn = blank_nvram(src, dst) if "--no-nvram" in flags else None
    if bn:
        print(bn)
# t2-only-end
    for d in (src, dst):
        if "--removable" in flags:
            drop_removable(d)
        if "--nvram-kept" in flags:
            nvram_kept(d)
# t2-only: bs2
            nvram_kept_text(d)
# t2-only-end
    fl = floppy_one_side(src, dst)
    if fl:
        print(fl)
    fb = fallback_boot(src, dst)
    if fb:
        print(fb)
    gb = grub_bootnext(src, dst)
    if gb:
        print(gb)
    # Lists whose order is the boot's, not the layout's: ZFS mounts its
    # datasets in parallel, snapd its snaps.
    for d in (src, dst):
        st = d.get("storage") or {}
        if isinstance((d.get("boot") or {}).get("esps"), list):
            d["boot"]["esps"].sort(key=lambda e: e.get("mounted_at") or "")
        if isinstance(st.get("swaps"), list):
            st["swaps"].sort(key=lambda w: w.get("file") or "")
        if isinstance(st.get("mounts"), list):
            st["mounts"].sort(key=lambda m: (m.get("target") or "", m.get("source") or ""))
        sort_holders(st)
        sort_seen_at(st)
    # The fit is worked out from the source's layout alone, before anything is
    # compared, as load works it out from the same numbers.
    plan = fit_plan(src, fit, pct, fit_lv) if fit is not None else None
    xattr_fs = xfs_attr_bit(src, dst)
    if xattr_fs:
        print(f"XFS's ATTR feature bit set on the restored {', '.join(xattr_fs)} (the kernel's, when the restore made the first inode: xfs_attr_bit)")
    a, b = {}, {}
    flatten(src, "", a)
    flatten(dst, "", b)
    want = fit_expect(plan, a) if plan is not None else {}
    idbad = []
    if "--new-uuids" in flags:
        m, idbad = id_map(a, b)
        a = remap(a, m)
        want = {k: (remap({0: v}, m)[0]) for k, v in want.items()}
        if not m:
            idbad.append("--new-uuids, and no identifier changed")
    # md: "active" is "clean" with writes in flight (it turns clean after
    # safe_mode_delay idle), "write-pending" active with its superblock write
    # in flight, so each is a running, healthy array. Stopped, suspended or
    # read-only states (inactive, readonly, read-auto ...) are compared.
    for m in (a, b):
        for k, v in m.items():
            if k.endswith(".md.array_state") and v in ("active", "clean", "active-idle", "write-pending"):
                m[k] = "clean (or active)"
    real, ignored = [], {}
# t2-only: luksunread
    luks_at = {at: dev for dev in luks_made for at in luks_contents(src, dev)}
    for dev in luks_made:
        if dev not in luks_at.values():
            sys.exit(f"judge.py: --luks-defaults {dev}: the source has no LUKS2 container on {dev}")
# t2-only-end
    port_moves = set()
    geli = geli_records(src)
    luks_kept = {h.get("device") for h in ((src.get("storage") or {}).get("luks_headers") or []) if isinstance(h, dict)}
    for k in sorted(set(a) | set(b)):
        if a.get(k, "<absent>") == b.get(k, "<absent>"):
            continue
        kk = geli_key(k, geli)
        why = next((w for p, w in IGNORED + (EXPECT_IGNORED if "--expect" in flags else []) if re.search(p, kk)), None)
# t2-only: luksunread
        if not why and luks_at:
            why = luks_defaults_why(k, luks_at)
# t2-only-end
        # A LUKS header's format_id (probe/luks.rs: a hash of the salt
        # luksFormat wrote once) names the luksFormat that made it: load's
        # makes another, so it is compared only for a header the source's
        # dump kept (storage.luks_headers), which load puts back as it was.
        fid = k[: -len(".content.format_id")] + ".name" if k.endswith(".content.format_id") else None
        if not why and fid in a and a[fid] not in luks_kept:
            why = "which luksFormat made a LUKS header (a hash of its salt, probe/luks.rs): load's luksFormat makes another; a header the dump kept comes back with the source's (compared)"
        # GELI's provsize is its consumer's size: it may differ where the
        # partition's own size does, which is compared (or allowed) itself.
        gh = next((h for h, r in geli if k in (r + ".provsize", r + ".provsize_bytes")), None)
        if not why and gh and a.get(k) == a.get(gh + ".size_bytes") and b.get(k) == b.get(gh + ".size_bytes"):
            why = "a GELI provider's provsize, its partition's size (compared on its own)"
        if not why and k.endswith(".content.device.uuid") and (a.get(k[: -len("device.uuid")] + "num_devices") or 1) > 1:
            why = "a multi-device btrfs member's own device UUID: mkfs.btrfs --device-uuid sets it for a single device only"
        va, vb = a.get(k), b.get(k)
        if not why and grow:
            why = grown(k, va, vb, grow, a)
        if not why and grow and "boot.tinyhat.live" in a:
            why = tinyhat_grown(k, va, vb, grow, a, b)
        if not why and plan is not None and "boot.tinyhat.live" in a:
            why = tinyhat_fitted(k, va, vb, a, b)
        if not why and plan is not None:
            if k in want and b.get(k, ABSENT) == want[k]:
                why = "the fit's own: the size judge.py works out for it (checked below)"
            else:
                why = fit_may_differ(k, vb, plan, a, want)
        if not why and k.startswith("storage.zfs.zpool_cache.") and k not in a:
            why = "zpool.cache fields only the rescue system's newer OpenZFS writes"
        if not why and re.search(r"\.features\.[a-z_]+$", k) and {va, vb} <= {"enabled", "active"}:
            why = "a ZFS feature is active once something uses it (block cloning: cp)"
        if not why and k.endswith(".content.device_number") and a.get(k[: -len("device_number")] + "type") == "linux_raid_member":
            why = "an md member's device number, which mdadm --create gives in order (the source's RAID 5, made without --assume-clean, got its last member as a spare to rebuild, numbered after the others); its role is compared"
        if not why and k.endswith(".version") and a.get(k[: -len("version")] + "type") == "f2fs":
            why = "an F2FS superblock records the f2fs-tools release that made it (the rescuer's mkfs.f2fs, not the source's), and its checksum covers it"
        if not why and k.endswith(".inodes") and a.get(k[: -len("inodes")] + "type") == "xfs":
            why = "XFS's sb_icount counts the inodes allocated so far (in chunks of 64, as files are made): usage, not layout"
        m = re.match(r"^(storage\.other_devices\.\d+)\.", k)
        if not why and m and a.get(m.group(1) + ".kind") == "zram":
            why = "zram is made anew at each boot"
        # Both QEMU machine types of the same chipset, versions alone moved.
        qm = [re.fullmatch(r"pc-(q35|i440fx)-\d+\.\d+", v) if isinstance(v, str) else None for v in (va, vb)]
        if not why and k == "host.dmi.product_version" and all(qm) and qm[0].group(1) == qm[1].group(1):
            why = ("QEMU's machine version: -machine q35 (or pc) is the newest the host's QEMU has, so an upgrade between "
                   "the source's boot and the restored one moves it (2026-11-14: 10.0 to 11.1); bko-holt restores nothing from DMI")
        # A zvol (Proxmox's VM disk) load makes empty: its bytes aren't in the backup.
        m = re.match(r"^(storage\.disks\.\d+)\.boot_code\.(kind|first_bytes)$", k)
        if not why and m and b.get(m.group(1) + ".boot_code.kind") == "none" \
                and any(str(v).startswith("/dev/zvol/") for x, v in a.items() if x.startswith(m.group(1) + ".links.")):
            why = "a zvol's bytes: load makes it empty (archivers back up files, not zvols: the plan's note)"
        # A thin pool's data device (and the pool's own, which read the same
        # blocks) starts with whichever thin LV's blocks landed first in it.
        m = re.match(r"^(storage\.dm_devices\.\d+)\.boot_code\.", k)
        if not why and m and a.get(m.group(1) + ".dm.lv_layer") in THIN_POOL_LAYERS \
                and b.get(m.group(1) + ".dm.lv_layer") == a.get(m.group(1) + ".dm.lv_layer"):
            why = ("a thin pool's data (its tdata, tpool and pool devices) starts with whichever thin LV's blocks "
                   "the pool placed first: what the restore wrote, not a boot record")
        m = re.match(r"^(storage\.swaps\.\d+)\.size_bytes$", k)
        if not why and m and str(a.get(m.group(1) + ".device") or "").startswith("zram"):
            why = "a swap on zram is made anew at each boot, sized from MemTotal (zram-tools' PERCENT), which moves with the initramfs's size (pikaos4)"
        # A swap file's usable pages (/proc/swaps) fall by about one per extent
        # the file lies in (bs2all-20261128-101037 ubuntu24-uefi: 2 extents on
        # the source, 46 restored, 46 pages fewer). The archiver restores the
        # file, not where its blocks land; fsmeta compares its size. A fall of
        # more than 1/1024 of it (512 extents in 4 KiB pages) is a shorter
        # swap area, and still counts, as does any growth.
        if not why and m and all(d.get(m.group(1) + ".type") == "file" for d in (a, b)) \
                and a.get(m.group(1) + ".file") == b.get(m.group(1) + ".file") \
                and isinstance(va, int) and isinstance(vb, int) and 0 < va - vb <= va // 1024:
            why = "a swap file's usable pages: about one fewer for each extent the restored file lies in (its blocks' layout, not restored)"
        if not why:
            why = gnomeos_swap_why(k, a, b)
        if not why:
            why = dev_root_link_why(k, a, b)
        if not why:
            why = gentoo_bls_initrd_why(k, src, dst)
        if not why and k == "time.rtc_from" and (va, vb) == ("default", "/etc/adjtime") and a.get("time.rtc") == b.get("time.rtc") == "utc":
            why = ("the source was dumped running, before a first shutdown whose script's hwclock made /etc/adjtime (slackware15's); "
                   "the backup, read after it, holds the file (judge.py fs holds it to the source's); the clock stays UTC")
        if not why and k not in a and any(re.search(r, kk) for r in NEW_FIELDS):
            why = "a field bko-holt began recording after the source's dump was made"
        if not why and re.match(r"^storage\.zfs\.tools\.datasets\.\d+\.origin$", k) and va and vb is None:
            why = "a ZFS clone (a boot environment) comes back as a plain dataset: its origin snapshot isn't in the backup"
        if not why and all(isinstance(v, str) and v.startswith("/dev/disk/by-diskseq/") for v in (va, vb)):
            why = "by-diskseq links count the disks the kernel has seen since it booted"
        mv = disk_port_move(k, va, vb) if "--disk-ports" in flags else None
        if not why and mv:
            port_moves.add(mv)
            why = ("by-path links name the disk's PCI address, the virtual machine's: tier 2's restored boot puts each disk "
                   "behind a PCIe root port of its own (vm-run --disk-ports), the source's was on pcie.0; nothing load restores")
        # A volume group's seqno: the source's, but where load can't keep it.
        if not why:
            why = lvm_seqno_why(k, va, vb, src, plan, a, b)
        # Thin pools and their LVs, made anew by lvcreate (lvcreate_made).
        m = re.match(r"^(storage\.lvm\.volume_groups\.\d+)\.logical_volumes\.(\d+)\.(.+)$", k)
        if not why and m:
            lvk = f"{m.group(1)}.logical_volumes.{m.group(2)}"
            who = (a.get(m.group(1) + ".name"), a.get(lvk + ".name"))
            if who in made_src and who == (b.get(m.group(1) + ".name"), b.get(lvk + ".name")) and who in made_dst:
                if m.group(3) in ("id", "creation_host", "creation_time"):
                    why = "a thin pool, its data and metadata LVs, the pool metadata spare and the thin LVs are made anew by lvcreate: new LV UUIDs, the rescuer's host and time"
                elif re.fullmatch(r"segments\.\d+\.stripes\.\d+", m.group(3)) and isinstance(va, int) and isinstance(vb, int):
                    why = "where lvcreate puts a thin pool's data, metadata and spare LVs on the PV is its own"
                elif re.fullmatch(r"segments\.\d+\..+", m.group(3)) and who in subs_src and subs_src.get(who) == subs_dst.get(who):
                    why = ("where lvcreate puts a thin pool's data, metadata and spare LVs on the PV is its own, "
                           "and in how many segments (their extents in all and their segments' types are the source's)")
                elif re.fullmatch(r"(segments\.\d+\.)?mapped_bytes", m.group(3)) and who in fs_thins and isinstance(va, int) and isinstance(vb, int):
                    why = ("a thin LV's mapped blocks, where it holds a filesystem the backup reads (judge.py fs compares its files): "
                           "what the restore wrote into a new LV, not the source's history of writes and discards")
                elif re.fullmatch(r"(segments\.\d+\.)?(data|metadata)_used_bytes", m.group(3)) and who in fs_pools and isinstance(va, int) and isinstance(vb, int):
                    why = ("a thin pool's used data and metadata, where its every thin LV holds a filesystem the backup reads "
                           "(judge.py fs compares their files): what the restore wrote into a new pool")
        if not why:
            why = qubes_thin_why(k, va, vb, a, snap_pools)
        m = re.match(r"^(storage\.dm_devices\.\d+)\.(dm\.dm_uuid|dm\.lv_uuid|links\.\d+)$", k)
        if not why and m and a.get(m.group(1) + ".dm.lv_uuid") in made_uuid_src and b.get(m.group(1) + ".dm.lv_uuid") in made_uuid_dst \
                and (not m.group(2).startswith("links") or all(isinstance(v, str) and v.startswith("/dev/disk/by-id/dm-uuid-LVM-") for v in (va, vb))):
            why = "a thin pool's or thin LV's device-mapper UUID holds its LV UUID, new from lvcreate"
        if why:
            ignored.setdefault(why, []).append(k)
        else:
            real.append(k)
            print(f"DIFF {k}: {json.dumps(a.get(k, '<absent>'))[:200]} -> {json.dumps(b.get(k, '<absent>'))[:200]}")
    for x in sn_bad:
        real.append("snapper-ids")
        print(f"DIFF snapper-ids: {x}")
    if sn_count and not sn_bad:
        print(f"snapper's snapshots, and the subvolumes in them, have the IDs that load's plan says: {sn_count}")
    for x in tu_bad:
        real.append("transactional")
        print(f"DIFF transactional: {x}")
    for x in tu_notes:
        print(x)
    for x in so_bad:
        real.append("steamos")
        print(f"DIFF steamos: {x}")
    if so_notes:
        print(f"SteamOS's own per boot and per restore: {'; '.join(so_notes)}")
    for x in emptied_subvolumes(src, dst, rows):
        real.append("emptied")
        print(f"DIFF emptied: {x}")
    for x in rf_bad:
        real.append("reformat")
        print(f"DIFF reformat: {x}")
    for x in rf_notes:
        print(x)
    for x in idbad:
        real.append("new-uuids")
        print(f"DIFF new-uuids: {x}")
    for x in disk_port_problems(port_moves):
        real.append("disk-ports")
        print(f"DIFF disk-ports: {x}")
    if degraded:
        # Both dumps' arrays with empty slots: name -> the slots filled, of
        # how many.  (The fields themselves are compared above.)
        def empty_slots(d):
            out = {}
            for a in (d.get("storage") or {}).get("md_arrays") or []:
                md = a.get("md") or {}
                n = md.get("raid_disks") or 0
                filled = sorted(int(m["slot"]) for m in md.get("members") or [] if str(m.get("slot", "")).isdigit())
                if len(filled) < n:
                    out[a.get("name")] = f"slots {filled} of {n}"
            return out
        es, ed = empty_slots(src), empty_slots(dst)
        if not es:
            real.append("md:degraded")
            print("DIFF md:degraded: the source has no md array with an empty slot (--degraded)")
        elif es != ed:
            real.append("md:degraded")
            print(f"DIFF md:degraded: source {es} -> restored {ed}")
        else:
            print(f"degraded as the source, as --degraded asks: {es}")
    if plan is not None:
        # A fit that didn't happen must not pass: every size the fit decides
        # has to be the one judge.py worked out, whether the restored dump
        # moved it elsewhere or left it alone.
        for p in plan["problems"]:
            real.append("fit:plan")
            print(f"DIFF fit:plan: {p}")
        missed = [k for k in sorted(want) if b.get(k, ABSENT) != want[k]]
        for k in missed:
            real.append(f"fit:{k}")
            print(f"DIFF fit:{k}: {json.dumps(a.get(k, '<absent>'))} should have been fitted to "
                  f"{want[k]}, and is {json.dumps(b.get(k, '<absent>'))}")
        if not missed and not plan["problems"]:
            for d in plan["disks"].values():
                what = f"{d['name']} by {d['amount']}" if d["amount"] else "no partition of it resized"
                print(f"fitted as --fit asks: {d['disk']} by {plan['delta']} bytes, {what}")
    for why, keys in ignored.items():
        print(f"ignored ({why}): {len(keys)}: {', '.join(keys[:6])}{' ...' if len(keys) > 6 else ''}")
    if timeshift:
        print(f"left out (Timeshift's snapshots aren't in the backup, and load doesn't make them): {len(timeshift)}: {', '.join(timeshift)}")
    if dst.get("warnings"):
        print(f"restored dump's warnings: {dst['warnings']}")
    print(f"{len(real)} differences, {sum(len(v) for v in ignored.values())} ignored, of {len(set(a) | set(b))} fields")
    sys.exit(1 if real else 0)


if __name__ == "__main__":
    main()
