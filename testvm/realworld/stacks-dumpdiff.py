#!/usr/bin/env python3
"""stick-stacks S3 (docs/design/stick-stacks.md): compare a guest's offline dump (the stick:
bko-holt source open, bko-holt dump --only-disk in a chroot of the opened root) with its
running dump (the guest booted, bko-holt dump --only-disk), after taking out what belongs to
the booted environment rather than to the installed system, and print what is left as JSON
paths.

Usage:
  stacks-dumpdiff.py RUNNING OFFLINE [--json] [--no-normalize]
  stacks-dumpdiff.py --rules            the normalizer's rules and their reasons

A path names list items by a key when one tells them apart (storage.disks[name=vda].
partitions[name=vda1].read_only), else by index.  A value only one side has is "<absent>".
--json prints {"running", "offline", "normalized": [{"rule", "reason", "applied"}],
"differences": [{"path", "running", "offline"}]}; the default is a line a difference,
"PATH: RUNNING -> OFFLINE", after the rules that applied.  Exit 0 when nothing is left, 1
when something is, 2 on bad usage.

The rules (RULES below, each with its reason) take a field out of both dumps, or make it
the same on both sides, only where the difference is the environment's: the kernel that
runs, its command line, the firmware's NVRAM and live state, the devices and swap the
booted system has on top of the disks, what a mount read-only (or a mount read-write by
the running system) changes, the udev links the booted system's own rules make, and the
test rig's machine.  Anything an offline dump has to get right (names from the installed
system's configuration, the stack, fstab and crypttab, ZFS properties, the loader) is left
to compare.
"""

from __future__ import annotations

import argparse
import copy
import json
import re
import sys

ABSENT = "<absent>"

# Mount options that say how the filesystem is mounted now, not what it is: the running
# system mounts read-write, the stick read-only and without replaying a log.
MOUNT_STATE_OPTS = re.compile(r"^(rw|ro|norecovery|noload|rescue=nologreplay|nologreplay)$")
# btrfs leaves these out of a read-only mount's super options (S1).
BTRFS_RW_ONLY_OPTS = re.compile(r"^(compress(-force)?(=.*)?|space_cache(=.*)?|discard(=.*)?|ssd|ssd_spread|autodefrag|commit=.*)$")
# The rw-vs-ro difference in used and available bytes: the running system writes its logs
# and state while it is up (the stick's is the disk as it was shut down).
USED_SLACK_BYTES = 256 << 20
USED_SLACK_FRACTION = 0.01
# Mount options the booted kernel shows of itself: XFS's attr2 (always on; older kernels
# show it, newer ones don't), seclabel (the booted system runs SELinux; the stick doesn't).
KERNEL_SHOWN_OPTS = re.compile(r"^(attr2|seclabel)$")
# ext3/4 superblock flags a read-write mount sets while it is mounted: the journal needs
# replaying, the orphan file holds inodes.
LIVE_FEATURES = {"needs_recovery", "orphan_present"}
# Zone names tzdata links to one zone, either of which a system's /etc/localtime may name
# (ubuntu26-luks relinks /etc/localtime from Etc/UTC to UTC at every boot).
ZONE_ALIASES = {"Etc/UTC": "UTC", "Etc/Universal": "UTC", "Universal": "UTC", "Zulu": "UTC",
                "Etc/Zulu": "UTC", "Etc/GMT": "GMT", "GMT0": "GMT", "Etc/GMT0": "GMT", "Greenwich": "GMT"}


def _walk(x, fn, path=()):
    """fn(dict, path) for every dict in x, parents first."""
    if isinstance(x, dict):
        fn(x, path)
        for k, v in list(x.items()):
            _walk(v, fn, path + (k,))
    elif isinstance(x, list):
        for i, v in enumerate(x):
            _walk(v, fn, path + (i,))


def _pop(d: dict, *path) -> None:
    for k in path[:-1]:
        d = d.get(k) if isinstance(d, dict) else None
        if not isinstance(d, dict):
            return
    if isinstance(d, dict):
        d.pop(path[-1], None)


def _storage(d: dict) -> dict:
    s = d.get("storage")
    return s if isinstance(s, dict) else {}


# --- The rules: fn(dump, other) changes dump in place (other: the other side's copy, for
# rules that keep a field when both sides agree). -----------------------------------------

def r_run_time(d, o):
    _pop(d, "generated")
    _pop(d, "time", "measured_at")


def r_kernel(d, o):
    _pop(d, "os", "kernel_release")
    _pop(d, "os", "kernel_version")
    for k in (d.get("boot") or {}).get("kernels", {}).get("installed", []) or []:
        if isinstance(k, dict):
            k.pop("running", None)


def r_cmdline(d, o):
    _pop(d, "boot", "cmdline")


def r_nvram(d, o):
    _pop(d, "boot", "efi")


def r_loader_evidence(d, o):
    _pop(d, "boot", "loader", "evidence")


def r_firmware_live(d, o):
    _pop(d, "firmware", "secure_boot")
    _pop(d, "firmware", "setup_mode")


def r_rig_machine(d, o):
    _pop(d, "host", "dmi")


def r_runtime_devices(d, o):
    s = _storage(d)
    s.pop("loop_devices", None)
    s.pop("other_devices", None)
    s.pop("zram_devices", None)
    for k in [k for k in s.get("disks", []) or []]:
        if isinstance(k, dict) and str(k.get("kind")) in ("zram", "loop", "rom"):
            s["disks"].remove(k)
    topo = s.get("topology")
    if isinstance(topo, dict):
        for k in list(topo):
            if re.match(r"^(loop|zram|sr)\d+ ", k):
                del topo[k]


def r_swaps(d, o):
    _storage(d).pop("swaps", None)


def r_read_only(d, o):
    def fn(x, path):
        if path[:1] == ("storage",) and "read_only" in x and ("kind" in x or "devno" in x or "name" in x):
            x.pop("read_only")
        if path[:1] == ("storage",) and "array_state" in x:
            x.pop("array_state")
    _walk(d, fn)


def r_mount_state(d, o):
    # Second views of a mounted filesystem that the booted system made itself, not fstab
    # (ABRoot's bind of /var's top level for podman's store): out of the mounts, the
    # devices' mounted_at and the topology's "on" lists.
    in_fstab = {e.get("file") for x in (d, o) for e in _storage(x).get("fstab", []) or [] if isinstance(e, dict)}
    aliases = {m.get("target") for m in _storage(d).get("mounts", []) or []
               if isinstance(m, dict) and m.get("alias_of") and m.get("target") not in in_fstab}
    if aliases:
        _storage(d)["mounts"] = [m for m in _storage(d)["mounts"]
                                 if not (isinstance(m, dict) and m.get("target") in aliases)]

        def drop(x, path):
            if isinstance(x.get("mounted_at"), list):
                x["mounted_at"] = [t for t in x["mounted_at"] if t not in aliases]
        _walk(d, drop)

        def topo_drop(t):
            if not isinstance(t, dict):
                return t
            out = {}
            for k, v in t.items():
                m = re.match(r"^(.* on )(.+)$", k)
                if m:
                    k = m.group(1) + ", ".join(w for w in m.group(2).split(", ") if w not in aliases)
                out[k] = topo_drop(v)
            return out
        if isinstance(_storage(d).get("topology"), dict):
            _storage(d)["topology"] = topo_drop(_storage(d)["topology"])
    # How much each subvolume and dataset holds (load's space check): of the moment, as the
    # used bytes below, and of what each had mounted.
    tools = (_storage(d).get("zfs") or {}).get("tools") or {}
    tools.pop("space_why", None)
    for x in (_storage(d).get("btrfs") or []) + (tools.get("datasets") or []):
        if isinstance(x, dict):
            x.pop("space", None)
            for v in x.get("subvolumes") or []:
                if isinstance(v, dict):
                    v.pop("space", None)
    om = {m.get("target"): m for m in _storage(o).get("mounts", []) or [] if isinstance(m, dict)}
    for m in _storage(d).get("mounts", []) or []:
        if not isinstance(m, dict):
            continue
        btrfs = m.get("fstype") == "btrfs"
        for f in ("options", "super_options"):
            if isinstance(m.get(f), str):
                words = [w for w in m[f].split(",") if not MOUNT_STATE_OPTS.match(w)
                         and not KERNEL_SHOWN_OPTS.match(w)
                         and not (btrfs and BTRFS_RW_ONLY_OPTS.match(w))]
                m[f] = ",".join(words)
        # statfs's available counts the mount's own reserves (btrfs's global reserve,
        # XFS's per-AG metadata reservations on a read-write mount): never the disk's.
        m.pop("available_bytes", None)
        if m.get("fstype") == "zfs":
            # A dataset's statfs size is its used plus the pool's available.
            m.pop("size_bytes", None)
        if m.get("fstype") == "xfs":
            # XFS's used is size less that available (its superblock's free blocks are
            # compared in the device's content).
            m.pop("used_bytes", None)
        other = om.get(m.get("target"))
        if other:
            a, b = m.get("used_bytes"), other.get("used_bytes")
            size = m.get("size_bytes") or other.get("size_bytes") or 0
            if isinstance(a, int) and isinstance(b, int) and \
                    abs(a - b) <= max(USED_SLACK_BYTES, USED_SLACK_FRACTION * size):
                m["used_bytes"] = "~"
    # The order the booted system mounted them in (systemd mounts in parallel), in the
    # mounts and in the topology's "... on /, /home" keys.
    def topo(t):
        if not isinstance(t, dict):
            return t
        out = {}
        for k, v in t.items():
            m = re.match(r"^(.* on )(.+)$", k)
            if m:
                k = m.group(1) + ", ".join(sorted(m.group(2).split(", ")))
            out[k] = topo(v)
        return out
    if isinstance(_storage(d).get("topology"), dict):
        _storage(d)["topology"] = topo(_storage(d)["topology"])
    if isinstance(_storage(d).get("mounts"), list):
        _storage(d)["mounts"].sort(key=lambda m: (str(m.get("target")), str(m.get("source"))) if isinstance(m, dict) else ("", ""))


def r_fs_live(d, o):
    def fn(x, path):
        c = x.get("content")
        if not isinstance(c, dict):
            return
        if isinstance(c.get("features"), list):
            c["features"] = [f for f in c["features"] if f not in LIVE_FEATURES]
        for k in ("last_mounted_on", "mount_count", "last_mount_time", "last_write_time", "state",
                  "events", "update_time", "txg", "generation"):
            c.pop(k, None)
        if c.get("type") == "btrfs":
            # (The mounts' used bytes are compared, within the slack.)
            c.pop("bytes_used", None)
    _walk(d, fn)


def r_udev_links(d, o):
    def fn(x, path):
        if path[:1] == ("storage",) and isinstance(x.get("links"), list):
            x.pop("links")
    _walk(d, fn)


def r_kernel_names(d, o):
    """dm-N (and the topology's keys holding it) by the dm name: N is the order the
    booting system made the mappings in."""
    names = {}
    for x in _storage(d).get("dm_devices", []) or []:
        if isinstance(x, dict) and isinstance(x.get("name"), str):
            dm = x.get("dm") if isinstance(x.get("dm"), dict) else {}
            if dm.get("dm_name"):
                names[x["name"]] = f"dm[{dm['dm_name']}]"
    if not names:
        return
    pat = re.compile(r"\b(" + "|".join(re.escape(k) for k in sorted(names, key=len, reverse=True)) + r")\b")

    def sub(v):
        if isinstance(v, str):
            return pat.sub(lambda m: names[m.group(1)], v)
        if isinstance(v, list):
            return [sub(i) for i in v]
        if isinstance(v, dict):
            return {sub(k): sub(i) for k, i in v.items()}
        return v
    new = sub(d)
    d.clear()
    d.update(new)
    # And what lists them in N's order.
    s = _storage(d)
    if isinstance(s.get("dm_devices"), list):
        s["dm_devices"].sort(key=lambda x: str(x.get("name")) if isinstance(x, dict) else "")

    def fn(x, path):
        for k in ("holders", "slaves"):
            if isinstance(x.get(k), list) and all(isinstance(i, str) for i in x[k]):
                x[k] = sorted(x[k])
    _walk(d, fn)


def r_thin_pool_dev(d, o):
    """LVM's own device for a thin pool LV (dm UUID ending -pool, a linear map over -tpool):
    the opener's dmsetup activation of a thin pool (S1's THIN=dm) doesn't make it."""
    s = _storage(d)
    gone = {x.get("name") for x in s.get("dm_devices", []) or []
            if isinstance(x, dict) and str(((x.get("dm") or {}).get("dm_uuid") or "")).endswith("-pool")}
    if not gone:
        return
    s["dm_devices"] = [x for x in s["dm_devices"] if not (isinstance(x, dict) and x.get("name") in gone)]

    def fn(x, path):
        for k in ("holders", "slaves"):
            if isinstance(x.get(k), list):
                x[k] = [i for i in x[k] if i not in gone]
    _walk(d, fn)

    def topo(t):
        if not isinstance(t, dict):
            return t
        return {k: topo(v) for k, v in t.items() if not any(k.startswith(f"{g} (") for g in gone)}
    if isinstance(s.get("topology"), dict):
        s["topology"] = topo(s["topology"])


def r_devno(d, o):
    def fn(x, path):
        if path[:1] == ("storage",) and "devno" in x:
            x.pop("devno")
    _walk(d, fn)


def r_dm_discard(d, o):
    def fn(x, path):
        if path[:2] in (("storage", "dm_devices"), ("storage", "md_arrays")) and len(path) == 3:
            x.pop("discard", None)
    _walk(d, fn)


def r_zfs_live(d, o):
    zfs = _storage(d).get("zfs")
    if not isinstance(zfs, dict):
        return
    for p in zfs.get("pools_from_labels", []) or []:
        if isinstance(p, dict):
            p.pop("txg", None)
    tools = zfs.get("tools") if isinstance(zfs.get("tools"), dict) else {}
    for p in tools.get("imported_pools", []) or []:
        if not isinstance(p, dict):
            continue
        for sect in ("properties", "local_properties"):
            if isinstance(p.get(sect), dict):
                for k in ("altroot", "cachefile", "readonly"):
                    p[sect].pop(k, None)
    od = {x.get("name"): x for x in ((_storage(o).get("zfs") or {}).get("tools") or {}).get("datasets", []) or []
          if isinstance(x, dict)}
    for x in tools.get("datasets", []) or []:
        if not isinstance(x, dict):
            continue
        x.pop("available", None)
        if isinstance(x.get("properties"), dict):
            x["properties"].pop("available", None)
        other = od.get(x.get("name"))
        for k in ("used", "referenced", "written", "logicalused", "logicalreferenced", "usedbydataset",
                  "usedbychildren", "usedbysnapshots", "usedbyrefreservation"):
            a = x.get(k)
            b = other.get(k) if other else None
            if isinstance(a, int) and isinstance(b, int) and \
                    abs(a - b) <= max(USED_SLACK_BYTES, USED_SLACK_FRACTION * max(a, b)):
                x[k] = "~"


def r_zfs_alloc(d, o):
    zfs = _storage(d).get("zfs")
    if not isinstance(zfs, dict) or not isinstance(zfs.get("tools"), dict):
        return
    op = {x.get("name"): x for x in ((_storage(o).get("zfs") or {}).get("tools") or {}).get("imported_pools", [])
          or [] if isinstance(x, dict)}

    def no_alloc(v):
        if isinstance(v, dict):
            v.pop("alloc_space", None)
            for c in v.values():
                no_alloc(c)
        elif isinstance(v, list):
            for c in v:
                no_alloc(c)

    for p in zfs["tools"].get("imported_pools", []) or []:
        if not isinstance(p, dict):
            continue
        no_alloc(p.get("vdevs"))
        other = op.get(p.get("name")) or {}
        for src, dst in ((p, other), (p.get("properties"), other.get("properties"))):
            if not isinstance(src, dict) or not isinstance(dst, dict):
                continue
            for k in ("allocated", "free"):
                a, b = src.get(k), dst.get(k)
                if isinstance(a, str) and a.isdigit():
                    a = int(a)
                if isinstance(b, str) and b.isdigit():
                    b = int(b)
                if isinstance(a, int) and isinstance(b, int) and \
                        abs(a - b) <= max(USED_SLACK_BYTES, USED_SLACK_FRACTION * max(a, b)):
                    src[k] = "~"


def r_zone_alias(d, o):
    t = d.get("time")
    if isinstance(t, dict) and isinstance(t.get("zone"), str):
        t["zone"] = ZONE_ALIASES.get(t["zone"], t["zone"])


RULES = [
    ("run_time", r_run_time, "generated and time.measured_at: when the dump ran"),
    ("kernel", r_kernel, "os.kernel_release, os.kernel_version, boot.kernels.installed[].running: "
     "the kernel that runs (the stick's, offline); the installed kernels are compared"),
    ("cmdline", r_cmdline, "boot.cmdline: the running kernel's command line (the stick's, offline); "
     "the installed system's (grub, loader entries) is compared"),
    ("nvram", r_nvram, "boot.efi: the firmware's NVRAM (BootCurrent, BootOrder, entries, shim's and "
     "the loader's runtime variables).  On a machine both dumps read the same NVRAM bar BootCurrent "
     "and the stick's own boot; in the rig each VM gets a fresh variable store"),
    ("loader_evidence", r_loader_evidence, "boot.loader.evidence: the reasons given for the loader, "
     "which on the running system name what its own boot left (BootCurrent, LoaderInfo, shim's MOK "
     "variables) and offline what the disks hold (NVRAM's entries, the ESP's files); the loader's "
     "name, package and via_shim are compared"),
    ("firmware_live", r_firmware_live, "firmware.secure_boot, setup_mode: the firmware's live state "
     "(the rig's stick VM runs OVMF without Secure Boot keys); firmware.mode is compared"),
    ("rig_machine", r_rig_machine, "host.dmi: the rig's QEMU machine and firmware build (a BIOS guest "
     "boots on vm-run's pc machine, the stick on q35); one machine on hardware"),
    ("runtime_devices", r_runtime_devices, "storage.loop_devices, other_devices, zram, and their topology "
     "entries: devices the booted system has besides the dumped disks (snap loops, the VM's CD "
     "drive; the stick's own squashfs loops and zram)"),
    ("swaps", r_swaps, "storage.swaps: the swap the booted system has on (the stick's zram, offline); "
     "fstab's swap lines are compared"),
    ("read_only", r_read_only, "read_only and md array_state on disks, partitions, dm, md and zvols: the "
     "opener makes every layer read-only"),
    ("mount_state", r_mount_state, "storage.mounts[] rw/ro/norecovery/noload/rescue=nologreplay (and "
     "btrfs's read-write-only super options, XFS's attr2 and SELinux's seclabel, which the booted "
     "kernel shows), available bytes (statfs counts the mount's own reserves), XFS's used bytes "
     "(per-AG reservations of a read-write mount; its superblock's free blocks are compared), "
     "other used bytes within 1% or 256 MiB (what the running system wrote while up), and the "
     "mounts' order (the order the booted system mounted them in); second views (alias_of) "
     "the booted system made that no fstab line names (ABRoot's bind of /var for podman)"),
    ("fs_live", r_fs_live, "content.features needs_recovery and orphan_present, last_mounted_on, mount counts and times, "
     "state, an md member's events and update_time, a ZFS member's txg, btrfs's generation and "
     "bytes_used (its mounts' used bytes are compared): what the running system's read-write "
     "mount or array assembly writes into the superblock (the stick mounts and assembles "
     "read-only and reads the disks as they were shut down)"),
    ("udev_links", r_udev_links, "storage's links (/dev/disk/by-*, /dev/mapper): made by the booted "
     "system's device manager (its udev rules: by-dname, by-designator, LVM's PV links the stick "
     "masks; Alpine's mdev makes none) in its probe order; the identities they name (UUIDs, "
     "PARTUUIDs, labels, dm and LVM names) are compared, and fstab's resolves_to"),
    ("kernel_names", r_kernel_names, "dm-N, wherever it appears (names, devices, mounts, fstab's "
     "resolves_to, topology), as dm[DM_NAME]: N is the order the booting system made the mappings in"),
    ("thin_pool_dev", r_thin_pool_dev, "a thin pool's own LV device (dm UUID ...-pool, LVM's linear map "
     "over -tpool) and the references to it: the opener activates thin pools by dmsetup (S1's "
     "THIN=dm), which makes -tpool and the thin LVs only; storage.lvm's pool is compared"),
    ("devno", r_devno, "storage's devno: major and minor numbers the booted kernel hands out "
     "(virtio-blk's major is dynamic, dm-N and mdN go in the order they were made)"),
    ("dm_discard", r_dm_discard, "discard on dm and md devices: whether the table loaded passes "
     "discards (crypttab's discard opens it so; the opener's read-only table doesn't); "
     "crypttab's options are compared"),
    ("zfs_live", r_zfs_live, "ZFS: the labels' txg (the running system's read-write import moves it on), "
     "the pools' altroot, cachefile and readonly (the opener's import -R ... -o readonly=on; "
     "load's zpool create never takes them), datasets' available, and their used and "
     "referenced within 1% or 256 MiB (what the running system wrote while up)"),
    ("zfs_alloc", r_zfs_alloc, "ZFS pools' allocated and free within 1% or 256 MiB, and the vdevs' "
     "alloc_space: a read-only import loads no space maps, so it reports allocated 0 and no "
     "alloc_space; the offline dump takes allocated from the root dataset's used (bko-holt "
     "report/zfs.rs), which leaves out what only the pool counts.  load reads allocated for a "
     "one-disk pool's fit only, alloc_space nowhere"),
    ("zone_alias", r_zone_alias, "time.zone UTC and Etc/UTC (and GMT's aliases): one zone in tzdata; "
     "ubuntu26-luks relinks /etc/localtime at boot"),
]


def normalize(running: dict, offline: dict) -> tuple[dict, dict, list[dict]]:
    """Copies of both dumps with every rule applied, and the rules with whether each
    changed either side."""
    a, b = copy.deepcopy(running), copy.deepcopy(offline)
    out = []
    for name, fn, reason in RULES:
        before = json.dumps([a, b], sort_keys=True)
        a0, b0 = copy.deepcopy(a), copy.deepcopy(b)
        fn(a, b0)
        fn(b, a0)
        out.append({"rule": name, "reason": reason, "applied": json.dumps([a, b], sort_keys=True) != before})
    return a, b, out


# --- The diff -----------------------------------------------------------------------------

LIST_KEYS = ("name", "target", "file", "spec", "dataset", "uuid", "guid", "path", "device", "id",
             "label", "mountpoint", "dir")


def _list_key(x: list, y: list) -> str | None:
    """A key every item of both lists has, unique in each."""
    items = x + y
    if not items or not all(isinstance(i, dict) for i in items):
        return None
    for k in LIST_KEYS:
        if all(isinstance(i.get(k), (str, int)) for i in items):
            if len({i[k] for i in x}) == len(x) and len({i[k] for i in y}) == len(y):
                return k
    return None


def _fmt(path: str, k) -> str:
    return f"{path}.{k}" if path else str(k)


def diff(x, y, path: str = "") -> list[dict]:
    out: list[dict] = []
    if isinstance(x, dict) and isinstance(y, dict):
        for k in sorted(set(x) | set(y), key=str):
            if k not in x:
                out.append({"path": _fmt(path, k), "running": ABSENT, "offline": y[k]})
            elif k not in y:
                out.append({"path": _fmt(path, k), "running": x[k], "offline": ABSENT})
            else:
                out += diff(x[k], y[k], _fmt(path, k))
    elif isinstance(x, list) and isinstance(y, list):
        key = _list_key(x, y)
        if key:
            xm, ym = {i[key]: i for i in x}, {i[key]: i for i in y}
            for v in list(xm) + [v for v in ym if v not in xm]:
                p = f"{path}[{key}={v}]"
                if v not in ym:
                    out.append({"path": p, "running": xm[v], "offline": ABSENT})
                elif v not in xm:
                    out.append({"path": p, "running": ABSENT, "offline": ym[v]})
                else:
                    out += diff(xm[v], ym[v], p)
            if [i[key] for i in x if i[key] in ym] != [i[key] for i in y if i[key] in xm]:
                out.append({"path": f"{path}[order]", "running": [i[key] for i in x],
                            "offline": [i[key] for i in y]})
        elif all(not isinstance(i, (dict, list)) for i in x + y):
            if x != y:
                out.append({"path": path, "running": x, "offline": y})
        else:
            for i in range(max(len(x), len(y))):
                p = f"{path}[{i}]"
                if i >= len(y):
                    out.append({"path": p, "running": x[i], "offline": ABSENT})
                elif i >= len(x):
                    out.append({"path": p, "running": ABSENT, "offline": y[i]})
                else:
                    out += diff(x[i], y[i], p)
    elif x != y:
        out.append({"path": path, "running": x, "offline": y})
    return out


def compare(running: dict, offline: dict, use_rules: bool = True) -> dict:
    if use_rules:
        a, b, applied = normalize(running, offline)
    else:
        a, b, applied = running, offline, []
    return {"normalized": applied, "differences": diff(a, b)}


def _short(v) -> str:
    s = json.dumps(v, sort_keys=True) if v != ABSENT else ABSENT
    return s if len(s) <= 160 else s[:157] + "..."


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("running", nargs="?")
    ap.add_argument("offline", nargs="?")
    ap.add_argument("--json", action="store_true")
    ap.add_argument("--no-normalize", action="store_true")
    ap.add_argument("--rules", action="store_true")
    a = ap.parse_args(argv)
    if a.rules:
        for name, _, reason in RULES:
            print(f"{name}: {reason}")
        return 0
    if not (a.running and a.offline):
        ap.print_usage(sys.stderr)
        return 2
    try:
        with open(a.running) as f:
            running = json.load(f)
        with open(a.offline) as f:
            offline = json.load(f)
    except (OSError, ValueError) as e:
        print(f"stacks-dumpdiff: {e}", file=sys.stderr)
        return 2
    r = compare(running, offline, not a.no_normalize)
    if a.json:
        print(json.dumps({"running": a.running, "offline": a.offline, **r}, indent=1, sort_keys=True))
    else:
        for n in r["normalized"]:
            if n["applied"]:
                print(f"# normalized: {n['rule']}")
        for d in r["differences"]:
            print(f"{d['path']}: {_short(d['running'])} -> {_short(d['offline'])}")
        print(f"# {len(r['differences'])} difference(s)")
    return 1 if r["differences"] else 0


if __name__ == "__main__":
    sys.exit(main())
