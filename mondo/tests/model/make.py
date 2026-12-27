#!/usr/bin/env python3
"""Writes the records that Mondo 3.2.2 with Mindi 3.0.2 would have made of a
machine, from a `bko-holt dump` of it.

usage: python3 -I make.py [--no-link-tool] OUT NAME DUMP.json [NAME DUMP.json ...]

Each machine gets a directory OUT/NAME in the form of ../fixtures/layout (see
the README there), so that `fixture::load` reads it like a real backup.  Beside
that form:

  templates  a line for each file, or each value, that a dump has no place for
             and that is made up here.  It proves nothing, so the tests don't
             count what `layout` makes of it.
  stops      why Mondo would have made no backup of this machine, a line for
             each reason.  The records are written all the same, as far as they
             go: `layout` has to say no by itself.

This is written from Mondo's source (commit 45142f0; file and function are
named where something comes from), and NOT from what bko-mondo's parsers take:
the two must be able to disagree.  Mondo's faults are in here on purpose.

--no-link-tool: Mindi without the program mr-read-all-link, as in the three
real fixtures.  Then i-want-my-lvm lacks the volumes of a group whose name has
a dash.
"""
import hashlib, json, math, os, re, shutil, sys

HERE = os.path.dirname(os.path.abspath(__file__))
FIXTURES = os.path.join(HERE, "../fixtures/layout")
WORK = "/mnt/work"  # where the backup is written: `mondoarchive -E /mnt/work`
KIB = 1024

# How fdisk calls the partition types (util-linux, libfdisk's gpt.c and
# dos.c).  Not the dump's `type_name`: those are bko-holt's own words.
GPT = dict(l.split(" ", 1) for l in """\
c12a7328-f81f-11d2-ba4b-00a0c93ec93b EFI System
21686148-6449-6e6f-744e-656564454649 BIOS boot
e3c9e316-0b5c-4db8-817d-f92df00215ae Microsoft reserved
ebd0a0a2-b9e5-4433-87c0-68b6b72699c7 Microsoft basic data
0657fd6d-a4ab-43c4-84e5-0933c84b4f4f Linux swap
0fc63daf-8483-4772-8e79-3d69d8477de4 Linux filesystem
4f68bce3-e8cd-4db1-96e7-fbcaf984b709 Linux root (x86-64)
933ac7e1-2eb4-4f13-b844-0e14e2aef915 Linux home
a19d880f-05fc-4d3b-a006-743f0f84911e Linux RAID
e6d6d379-f507-44c2-a23c-238f2a3df928 Linux LVM
4d21b016-b534-45c2-a9fb-5c16e091fd2d Linux variable data
8484680c-9521-48c6-9c11-b0720656f69e Linux /usr (x86-64)
2c7357ed-ebd2-46d9-aec1-23d437ec2bf5 Linux root verity (x86-64)
77ff5f63-e7b6-4633-acf4-1565b864c0e6 Linux /usr verity (x86-64)
bc13c2ff-59e6-4262-a352-b275fd6f7172 Linux extended boot
516e7cb4-6ecf-11d6-8ff8-00022d09712b FreeBSD data
83bd6b9d-7f41-11dc-be0b-001560b84f0f FreeBSD boot
516e7cb5-6ecf-11d6-8ff8-00022d09712b FreeBSD swap
516e7cb6-6ecf-11d6-8ff8-00022d09712b FreeBSD UFS
516e7cba-6ecf-11d6-8ff8-00022d09712b FreeBSD ZFS
6a85cf4d-1dd2-11b2-99a6-080020736631 Solaris root
6a898cc3-1dd2-11b2-99a6-080020736631 Solaris /usr & Apple ZFS
6a945a3b-1dd2-11b2-99a6-080020736631 Solaris reserved 1""".splitlines())
MBR = {0x05: "Extended", 0x07: "HPFS/NTFS/exFAT", 0x0B: "W95 FAT32",
       0x0C: "W95 FAT32 (LBA)", 0x0F: "W95 Ext'd (LBA)",
       0x82: "Linux swap / Solaris", 0x83: "Linux", 0x85: "Linux extended",
       0x8E: "Linux LVM", 0xA5: "FreeBSD", 0xBF: "Solaris", 0xEE: "GPT",
       0xEF: "EFI (FAT-12/16/32)", 0xFD: "Linux raid autodetect"}

# What a running system mounts besides its disks.  A dump leaves these out.
VIRTUAL = [
    ("sysfs", "/sys", "sysfs", "rw,nosuid,nodev,noexec,relatime"),
    ("proc", "/proc", "proc", "rw,nosuid,nodev,noexec,relatime"),
    ("udev", "/dev", "devtmpfs", "rw,nosuid,relatime,mode=755,inode64"),
    ("devpts", "/dev/pts", "devpts", "rw,nosuid,noexec,relatime,gid=5,mode=620,ptmxmode=000"),
    ("tmpfs", "/run", "tmpfs", "rw,nosuid,nodev,noexec,relatime,mode=755,inode64"),
    ("cgroup2", "/sys/fs/cgroup", "cgroup2", "rw,nosuid,nodev,noexec,relatime"),
]


def human(size, digits):
    """util-linux lib/strutils.c, size_to_human_string: `15.3 GiB`."""
    exp = max((e for e in range(0, 70, 10) if size >= 1 << e), default=0)
    whole, frac = divmod(size, 1 << exp)
    frac = frac * 1000 // (1 << exp)
    frac = (frac + 5) // 10 if digits == 2 else (frac + 50) // 100 * 10
    if frac == 100:
        whole, frac = whole + 1, 0
    text = f"{whole}.{frac:02}".removesuffix("0") if frac else str(whole)
    return text, "BKMGTPE"[exp // 10]


def table(rows, left, hints):
    """Columns as libsmartcols has them for fdisk: a hint counts only where the
    data are no narrower than the heading."""
    wide = []
    for i, head in enumerate(rows[0]):
        w = max(len(r[i]) for r in rows[1:])
        wide.append(len(head) if w < len(head) else max(w, hints.get(head, 0)))
    out = ""
    for r in rows:
        cells = [c.ljust(w) if h in left else c.rjust(w)
                 for c, w, h in zip(r, wide, rows[0])]
        out += " ".join(cells).rstrip() + "\n"
    return out


def escaped(name):
    return re.sub(r"[ \t\n\\]", lambda m: "\\%03o" % ord(m[0]), name)


class Machine:
    """The dump, by device."""

    def __init__(self, dump):
        self.dump = dump
        self.storage = dump["storage"]
        self.os = dump["os"]
        self.boot = dump.get("boot") or {}
        self.packages = self.boot.get("packages") or {}
        self.uefi = dump["firmware"]["mode"] == "uefi"
        self.disks = [dict(d, kind="disk") for d in self.storage["disks"]]
        self.dms = self.storage.get("dm_devices") or []
        self.mds = self.storage.get("md_arrays") or []
        self.loops = self.storage.get("loop_devices") or []
        self.others = self.storage.get("other_devices") or []
        self.mounts = list(self.storage.get("mounts") or [])
        self.fstab = [
            [escaped(l["spec"]), escaped(l["file"]), l["type"], l["options"],
             str(l["freq"]), str(l["passno"])]
            for l in self.storage.get("fstab") or []]
        self.swaps = self.storage.get("swaps") or []
        self.groups = (self.storage.get("lvm") or {}).get("volume_groups") or []
        self.templates, self.stops = [], []
        if all(m["target"] != WORK for m in self.mounts):
            self.add_backup_disk()
        self.devices = {}
        for d in self.disks + self.mds + self.dms + self.loops + self.others:
            for x in [d, *(d.get("partitions") or [])]:
                self.devices[x["name"]] = x

    def add_backup_disk(self):
        """The backup must go somewhere, and it isn't in the backup itself.
        In the trials that was a disk without a table, mounted by hand.  A dump
        that was taken just before a backup has it."""
        names = {d["name"] for d in self.disks}
        letters = "abcdefghijklmnopqrstuvwxyz"
        stem = "vd" if any(n.startswith("vd") for n in names) else "sd"
        name = next(stem + c for c in letters if stem + c not in names)
        size = 12 << 30
        content = {"type": "ext4", "uuid": "bacc0000-0000-4000-8000-000000000001",
                   "inodes": 786432, "free_inodes": 786420}
        self.disks.append({"name": name, "path": "/dev/" + name, "kind": "disk",
                           "devno": "259:4080", "size_bytes": size,
                           "logical_sector_size": 512, "physical_sector_size": 512,
                           "content": content, "links": [], "partitions": []})
        self.mounts.append({
            "target": WORK, "source": "/dev/" + name, "fstype": "ext4",
            "device": name, "options": "rw,relatime", "super_options": "rw",
            "size_bytes": size - (300 << 20), "used_bytes": 6 << 20,
            "available_bytes": size - (900 << 20)})
        self.templates.append("the disk the backup is written to")

    def path(self, name):
        """As `mount`, `findfs` and `blkid` call it."""
        x = self.devices[name]
        return (x.get("dm") or {}).get("mapper_path") or x["path"]

    def nodes(self):
        """Every device, as `blkid` lists them."""
        return [n for n, x in self.devices.items()
                if x.get("content") or x.get("partlabel") is not None]

    def tags(self, name):
        x = self.devices[name]
        c = x.get("content") or {}
        md = c.get("type") == "linux_raid_member"
        uuid = c.get("uuid")
        if md and uuid and re.fullmatch("[0-9a-f]{8}(:[0-9a-f]{8}){3}", uuid):
            h = uuid.replace(":", "")
            uuid = "-".join([h[:8], h[8:12], h[12:16], h[16:20], h[20:]])
        tags = [("LABEL", c.get("label")), ("UUID", uuid), ("TYPE", c.get("type")),
                ("PARTLABEL", x.get("partlabel")),
                ("PARTUUID", x.get("uuid") if "number" in x else None)]
        return [(k, v) for k, v in tags if v]

    def blkid(self, name):
        words = "".join(' %s="%s"' % (k, re.sub(r'(["\\$`])', r"\\\1", v))
                        for k, v in self.tags(name))
        return f"{self.path(name)}:{words}"

    def findfs(self, key, value):
        for n in self.nodes():
            if (key, value) in self.tags(n):
                return self.path(n)
        return ""

    def real(self, path):
        """`readlink -f`: the kernel's own name."""
        for n, x in self.devices.items():
            links = [x["path"], *(x.get("links") or [])]
            mapper = (x.get("dm") or {}).get("mapper_path")
            if path in links or path == mapper:
                return "/dev/" + n
        return path

    def named(self, path):
        """The device at PATH, or None."""
        return self.devices.get(self.real(path).removeprefix("/dev/"))

    def volume(self, path):
        """`/dev/VG/LV` of the volume at PATH: what `lvdisplay` knows."""
        dm = (self.named(path) or {}).get("dm") or {}
        return f"/dev/{dm['vg']}/{dm['lv']}" if dm.get("vg") and dm.get("lv") else ""

    def below(self, name):
        """NAME and all the devices that it is on, each once."""
        out = [name]
        for n in out:
            out += [s for s in (self.devices.get(n) or {}).get("slaves") or []
                    if s in self.devices and s not in out]
        return out

    def on(self, *targets):
        """The device of the first of TARGETS that something is mounted on."""
        names = (x.get("device") for t in targets for x in self.mounts if x["target"] == t)
        return next((n for n in names if n in self.devices), None)

    def is_pv(self, path):
        x = self.named(path)
        return bool(x and (x.get("content") or {}).get("type") == "LVM2_member")


def grep_w(word, lines):
    """`grep -w WORD`, a basic regular expression, over LINES."""
    word = re.sub(r"[+?(){}|]", lambda m: "\\" + m[0], word)
    try:
        pattern = re.compile(rf"(?<!\w)(?:{word})(?!\w)")
    except re.error:
        return []
    return [l for l in lines if pattern.search(l)]


def field(line, n):
    f = line.split()
    return f[n - 1] if len(f) >= n else ""


# ---- /etc/raidtab, which mondoarchive writes itself ------------------------

LEVELS = {"multipath": -2, "linear": -1, "raid0": 0, "raid1": 1, "raid4": 4,
          "raid5": 5, "raid6": 6, "raid10": 10}


def chunk(md):
    return (md.get("chunk_size") or 0) // KIB


def has_mdstat(m):
    """/proc/mdstat is there once md is loaded.  Ubuntu's kernels (and those of the
    systems made from it, `-generic`), Fedora's and Red Hat's have it built in.  Debian's
    and Arch's have a module: loaded for an array, and where the hook of the package
    mdadm for initramfs-tools puts it into every initramfs."""
    if m.mds or m.family == "redhat":
        return True
    return (m.os.get("kernel_release") or "").endswith("-generic") \
        or "mdadm" in m.packages and "initramfs-tools" in m.packages


def mdstat(m):
    """The kernel's drivers/md/md.c, md_seq_show, and each level's `status`."""
    out = "Personalities : " + "".join(
        f"[{l}] " for l in dict.fromkeys(x["md"]["level"] for x in m.mds)) + "\n"
    for x in m.mds:
        md = x["md"]
        # The number in brackets is the one in the superblock; a dump has only
        # the place, which is the same until a disk was changed.
        members = "".join(
            " %s[%s]%s" % (d["device"], d["slot"] if d["slot"] != "none" else len(md["members"]),
                           "" if d["state"] == "in_sync" else "(S)" if d["state"] == "spare" else "(F)")
            for d in md["members"])
        out += f"{x['name']} : active {md['level']}{members}\n"
        n, c = md["raid_disks"], chunk(md)
        up = sum(d["state"] == "in_sync" for d in md["members"])
        signs = "U" * up + "_" * (n - up)
        line = f"      {x['size_bytes'] // KIB} blocks super {md['metadata_version']}"
        if md["level"] in ("raid4", "raid5", "raid6"):
            line += (f" level {md['level'][4:]}, {c}k chunk, algorithm {md.get('layout') or 0}"
                     f" [{n}/{up}] [{signs}]")
        elif md["level"] == "raid10":
            line += f" {c}K chunks {int(md['layout']) & 255} near-copies [{n}/{up}] [{signs}]"
        elif md["level"] == "raid1":
            line += f" [{n}/{up}] [{signs}]"
        else:
            line += f" {c}k {'chunks' if md['level'] == 'raid0' else 'rounding'}"
        out += line + "\n      \n"
    return out + "unused devices: <none>\n"


def raidtab(m, fdisk):
    """libmondo-tools.c, pre_param_configuration: only if `fdisk -l` has a line
    with "raid" in it.  Then libmondo-raid.c, create_raidtab_from_mdstat."""
    if not m.mds or "raid" not in fdisk.lower():
        return None
    out = "# Generated by Mondo Rescue\n"
    for x in m.mds:
        md = x["md"]
        lines = [f"raiddev /dev/{x['name']}"]

        def put(key, value):
            lines.append(f"    {key:<21} {value}")

        level = LEVELS.get(md["level"], md["level"])
        put("raid-level", {-2: "multipath", -1: "linear"}.get(level, level))
        data = [d for d in md["members"] if d["state"] == "in_sync"]
        spare = [d for d in md["members"] if d["state"] == "spare"]
        put("nr-raid-disks", len(data))
        if spare:
            put("nr-spare-disks", len(spare))
        put("persistent-superblock", 1)
        # raid1 has no "k chunk" in mdstat.
        if md["level"] not in ("raid1", "linear"):
            put("chunk-size", chunk(md))
        if md["level"] in ("raid4", "raid5", "raid6"):
            names = ["left-asymmetric", "right-asymmetric", "left-symmetric", "right-symmetric"]
            put("parity-algorithm", names[int(md.get("layout") or 0)])
        put("UUID", md["uuid"])
        put("Version", md["metadata_version"])
        lines.append("")
        for kind, disks in (("raid-disk", data), ("spare-disk", spare)):
            for i, d in enumerate(disks):
                put("device", "/dev/" + d["device"])
                put(kind, i)
        out += "\n".join(lines) + "\n\n"
    return out


# ---- Mindi's mountlist -----------------------------------------------------

USELESS = """/dev/floppy /dev/fd0h1440 /dev/fd0H1440 /dev/cdrom /dev/cdrom/cdrom
    /dev/cdrom/cdrom1 /dev/cdrom/cdrom2 /dev/cdrom0 /dev/cdrom1 /dev/cdrom2
    /dev/cdrom3 /dev/cdrw /dev/scd /dev/ram :/ /dev/sr0 /dev/sr1 /dev/cdrom1
    tmpfs devpts sysfs proc debugfs""".split()


class Die(Exception):
    """Mindi's `Die`: mondoarchive ends without a backup."""


def raid_members(tab, dev=None):
    """GetRaidDevMembers of DEV; without one the `device` lines of all."""
    found, on = [], dev is None
    for l in (tab or "").splitlines():
        if field(l, 1) == "raiddev":
            on = dev is None or field(l, 2) == dev
        elif field(l, 1) == "device" and on:
            found.append(field(l, 2))
    return found


def size_of(m, tab, dev):
    """SizeOfPartition: `fdisk -s`, but an array has its smallest member's."""
    if "/dev/md" in dev:
        sizes = [int(size_of(m, tab, d)) for d in raid_members(tab, dev)]
        return str(min(sizes, default=-1))
    x = m.named(dev)
    if x:
        return str(x["size_bytes"] // KIB)
    if not dev.startswith("/dev/"):
        raise Die(f"Cannot find {dev}'s size - is your /etc/fstab sane?")
    return "-1"


def printf(form, words):
    """The shell's: the format is used again as long as there are words."""
    n, out = form.count("%s"), ""
    for i in range(0, max(len(words), 1), n):
        some = words[i:i + n]
        out += form % tuple(some + [""] * (n - len(some)))
    return out


def by_tag(m, key, spec):
    """How MakeMountlist looks for `LABEL=` and `UUID=`.  It takes
    `PARTLABEL=` and `PARTUUID=` for these, and finds them all the same: in
    its second try, where it greps in what `blkid` says."""
    value = (spec.split("=") + [""])[1]
    dev = m.findfs(key, value)
    if not dev:
        lines = [m.blkid(n) for n in m.nodes()]
        found = [l for l in grep_plain(value, lines) if key + "=" in l]
        dev = " ".join(l.split(":")[0] for l in found)
    if not dev:
        raise Die(f"Your system uses a {key} partition ({spec}), "
                  "but you lack the tool to support it.")
    return dev, value


def grep_plain(word, lines):
    try:
        return [l for l in lines if re.search(word, l)]
    except re.error:
        return []


def mount_lines(m):
    """What `mount` prints: libmount puts the options of the mount before
    those of the file system."""
    all_ = [(s, t, k, o) for s, t, k, o in VIRTUAL]
    for x in m.mounts:
        words = x["options"].split(",")
        words += [w for w in (x.get("super_options") or "").split(",")
                  if w and w not in ("rw", "ro")]
        all_.append((x["source"], x["target"], x["fstype"], ",".join(words)))
    return [f"{s} on {t} type {k} ({o})" for s, t, k, o in all_]


def list_all_partitions(m, fstab, tab):
    """ListAllPartitions.  Its awk has an empty alternative, `||`, so that
    every line of fstab passes, and not only those it was written for."""
    out = []
    for l in fstab:
        if re.fullmatch(r" *#.*| *none.*", l) or re.search("/fdd|/cdr|/zip|/floppy", l):
            continue
        out += l.split()[:1]
    return out + raid_members(tab)


def mountlist(m, tab, pvs):
    """MakeMountlist.  PVS: what analyze-my-lvm has after `>>>>>`, or None."""
    fstab = [" ".join(l) for l in m.fstab]
    lines = [l for l in fstab if not re.fullmatch(" *#.*", l)]
    mounted = mount_lines(m)
    out = ""
    for c_p in [*(pvs or []), *list_all_partitions(m, fstab, tab)]:
        if any(c_p in u for u in USELESS) or ":" in c_p or c_p.startswith("//"):
            continue
        part, target = c_p, m.real(c_p)
        links = not re.search("/dev/hd|/dev/sd|/dev/md", c_p)
        if links and c_p.startswith("/dev/") and target != c_p:
            part = target
            if target.startswith("/dev/dm-"):
                # analyze-my-lvm --givevglvofdm
                part = m.volume(target) or target
        label = uuid = ""
        mount = next((field(l, 2) for l in grep_w(part, lines)), "")
        key = part  # str_to_find_fmt_with
        if "label=" in part.lower():
            part, label = by_tag(m, "LABEL", part)
        elif "uuid=" in part.lower():
            part, uuid = by_tag(m, "UUID", part)
        elif not mount:
            for l in fstab:
                spec = field(l, 1)
                if not l.startswith("#") and m.real(spec) == m.real(part):
                    key = spec
                    mount = next((field(l, 2) for l in grep_w(spec, lines)), "")
                    break
        options = next((field(l, 4) for l in grep_w(key, lines)), "")
        if "noauto" in options.lower() and not grep_w(mount, mounted):
            m.excluded.append(f"INFO: Excluding {part} from mountlist"
                              " (due to noauto option in fstab)")
            continue
        if grep_w("bind", [options.lower()]):
            m.excluded.append(f"INFO: Excluding {part} from mountlist"
                              " (due to bind option in fstab)")
            continue
        # One word for EACH line of fstab with that device: a btrfs with three
        # subvolumes has three, and the shell parts them again below.
        kinds = [field(l, 3) for l in fstab if field(l, 1) == key]
        if "iso9660" in kinds:
            m.excluded.append(f"INFO: Excluding {part} from mountlist"
                              " (due to iso9660 format in fstab)")
            continue
        if pvs is not None and m.volume(part):
            size = "lvm"
        else:
            # A name without a digit, as of a whole disk, is left out.
            if not re.search("[0-9]", part) or not part.startswith("/"):
                continue
            if kinds == ["swap"] or mount == "swap":
                if not part.startswith("/dev"):
                    continue  # a swap file
                mount, kinds = "swap", ["swap"]
                sizes = {s["file"]: s["size_bytes"] // KIB for s in m.swaps}
                size = str(sizes[part]) if part in sizes else ""
                if not size:
                    # "I'm guessing": the mean of all swaps.
                    mean = sum(sizes.values()) // len(sizes) if sizes else 0
                    size = str(max(mean, 125000))
            else:
                size = size_of(m, tab, part)
        if mount == "swap":
            kinds = ["swap"]
        if kinds == ["swap"]:
            mount = "swap"
        in_raid = bool(grep_w(part, raid_members(tab)))
        if not mount and pvs is not None and m.is_pv(part):
            mount, kinds = ("raid", ["raid"]) if in_raid else ("lvm", ["lvm"])
        if not mount and not in_raid:
            continue  # "Unable to find mountpoint"
        name = label or uuid
        if not name:
            x = m.named(part)
            line = m.blkid(x["name"]) if x and m.tags(x["name"]) else ""
            got = re.fullmatch('.* UUID="([A-z0-9-]+)" .*', line + " ")
            name = got[1] if got else line
        if kinds:
            kinds = [kinds[0].split(",")[0], *(k.split(",")[0] for k in kinds[1:])]
        if kinds == ["auto"]:
            kinds = [field(l, 5) for l in grep_w(part, mounted)]
        if not mount:
            # MakeMountlist has one `%s` too many here.
            out += printf("%s %s %s %s %s %s\n", [part, "raid", "raid", size, name])
        elif kinds and mount not in ("/proc", "/dev/pts"):
            kinds = ["vfat" if k in ("dos", "msdos") else k for k in kinds]
            out += printf("%s %s %s %s %s\n", [part, mount, *kinds, size, name])
    return out


# ---- i-want-my-lvm ---------------------------------------------------------

def group_pvs(m, g):
    paths = []
    for p in g["physical_volumes"]:
        if p.get("device"):
            paths.append(m.path(p["device"]))
    return paths


def active(m, g, l):
    """The volume's device.  A pool has one too, under its own name, though a dump
    says of it that no volume is active there."""
    return l.get("active_device") or next(
        (d["name"] for d in m.dms
         if ((d.get("dm") or {}).get("vg"), (d.get("dm") or {}).get("lv")) == (g["name"], l["name"])),
        None)


def shown(m, g):
    """The volumes `lvscan` lists as active, a pool of thin volumes among them."""
    return [l for l in g["logical_volumes"] if "VISIBLE" in l["status"] and active(m, g, l)]


def want_my_lvm(m, link_tool):
    """mindi's analyze-my-lvm, which `mindi` keeps as i-want-my-lvm."""
    groups, pvs = m.groups, [p for g in m.groups for p in group_pvs(m, g)]
    # `which`.  Arch and, since 42, Fedora have one directory for both.
    release = m.os.get("version_id") or ""
    merged = m.family == "arch" \
        or m.os["id"] == "fedora" and release.isdigit() and int(release) >= 42
    where = "/usr/bin" if merged else "/usr/sbin"
    out = (f"{where}/lvmdiskscan\n{where}/lvm\ni=2\nLVM version >= 2.0 found.\n"
           "Just before you extrapolate mountlist to include RAID partitions,\n"
           "extrapolate it to include the following LVM drives and partitions:-\n")
    out += ">>>>> " + "".join(p + " " for p in pvs) + "\n"
    out += "To get started, type:-\n(insmod dm-mod)\n(insmod dm_mod)\n# lvm vgchange -an\n"
    out += "".join(f"# echo y | lvm pvcreate -ff {p}\n" for p in pvs)
    out += "# lvm vgscan\n\nCreate and activate the VG's (volume groups).\n"
    for g in groups:
        limit = [min(g.get(k) or 0, 255) for k in ("max_lv", "max_pv")]
        size, unit = human(g["extent_size_bytes"], 2)
        size = "%.2f" % float(size) + unit.lower()
        names = "".join(p + " " for p in group_pvs(m, g))
        out += f"# lvm vgcreate {g['name']} -l {limit[0]} -p {limit[1]} -s {size} {names}\n"
        out += f"# lvm vgchange -a y {g['name']}\n"
    out += "\nFinally, create the LV's (logical volumes).\n"
    volumes = [(g, l) for g in groups for l in shown(m, g)]
    # ListAllLogicalVolumesSortedBydm: `sort -n` by what is behind the first
    # dash of "/dev/dm-0|/dev/VG/LV".  Without mr-read-all-link that dash is the
    # first one of "|/dev/VG/LV", and the rest is no name of a volume.
    if link_tool:
        volumes.sort(key=lambda v: int(active(m, *v).removeprefix("dm-")))
    else:
        # `sort -n` takes the number that a line begins with, or 0, and the whole
        # line where they are the same.
        def key(v):
            rest = f"/dev/{v[0]['name']}/{v[1]['name']}"
            rest = rest.split("-", 1)[1] if "-" in rest else "|" + rest
            return int(re.match(r"\d*", rest)[0] or 0), rest
        volumes.sort(key=key)
    for g, l in volumes:
        path = f"/dev/{g['name']}/{l['name']}"
        if not link_tool and "-" in path:
            out += f"WARNING - cannot find LV file {path.split('-', 1)[1]}\n"
            continue
        out += f"# echo y | lvm lvcreate{lvcreate(g, l)} -n {l['name']} {g['name']}\n"
    out += "\n# lvm vgscan\nNow you may format the LV's:-\n"
    volumes = [f"/dev/{g['name']}/{l['name']}" for g in groups for l in shown(m, g)]
    out += "".join(f"(mkfs -t foo {v} or something like that)\n" for v in volumes)
    out += "\nFinally, to shut down and delete the volumes, do this:-\n"
    out += "".join(f"(lvm lvremove -f {v})\n" for v in volumes)
    out += "".join(f"(lvm vgchange -a n {g['name']})\n" for g in groups)
    out += "".join(f"(lvm vgremove {g['name']})\n" for g in groups)
    return out + "(rmmod dm-mod & rmmod dm_mod & )\n", pvs


def lvcreate(g, l):
    """GenerateLvcreateParameters: whole percents, rounded down.  Its field
    names for stripes are those of LVM 1, and `lvdisplay` without -m has none."""
    extents = l["size_bytes"] // g["extent_size_bytes"]
    total = sum(p["pe_count"] for p in g["physical_volumes"])
    percent = extents * 100 // total
    size = f" -l {percent}%VG" if percent else f" -l {extents}"
    return size + " -r auto"


# ---- the log ---------------------------------------------------------------

def io_size(m, d, floor):
    """The smallest and the best size of a read or write, as the drivers set them,
    0 for none: md's raid0.c, raid5.c and raid10.c, dm-thin.c, dm-stripe.c; and each
    device takes those of what it is on (block/blk-settings.c)."""
    low, best = floor, 0
    for name in d.get("slaves") or []:
        # A partition has its disk's.
        x = next((x for x in m.disks + m.mds + m.dms
                  if x["name"] == name or name in [p["name"] for p in x.get("partitions") or []]),
                 None)
        if x:
            a, b = io_size(m, x, x.get("physical_sector_size") or 512)
            low, best = max(low, a), math.lcm(best, b) if best and b else max(best, b)
    md, own = d.get("md"), d.get("dm") or {}
    if md and chunk(md) and md["level"] in ("raid0", "raid4", "raid5", "raid6", "raid10"):
        n = md["raid_disks"]
        if md["level"] == "raid10":
            near = int(md["layout"]) & 255
            n = n if n % near else n // near
        else:
            n -= {"raid0": 0, "raid6": 2}.get(md["level"], 1)
        low, best = max(low, md["chunk_size"]), math.lcm(best or 1, md["chunk_size"] * n)
    for g in m.groups:
        lvs = {l["name"]: l for l in g["logical_volumes"]}
        l = lvs.get(own.get("lv")) if own.get("vg") == g["name"] else None
        for s in (l or {}).get("segments") or []:
            pool = lvs.get(s.get("thin_pool")) if s["type"] == "thin" else None
            if pool:
                low = best = pool["segments"][0]["chunk_size"] * 512
            elif s["type"] == "striped" and s.get("stripe_count", 1) > 1:
                size = s["stripe_size"] * 512
                low, best = max(low, size), math.lcm(best or 1, size * s["stripe_count"])
    return low, best


def private(d):
    """util-linux lib/sysfs.c, sysfs_devno_is_dm_private: a part of a volume, such as
    a pool's data and the pool itself.  fdisk leaves these out."""
    return re.fullmatch(r"LVM-\w+-\w+", (d.get("dm") or {}).get("dm_uuid") or "")


def fdisk_l(m):
    """`fdisk -l`, which Mindi calls through mr-parted2fdisk: with a new fdisk
    that passes everything on.  In the order of /proc/partitions."""
    tables = []
    for d in listed(m):
        if d.get("kind") in ("rom", "floppy") or private(d):
            continue
        size, sector = d["size_bytes"], d.get("logical_sector_size") or 512
        if not size:
            continue
        phys = d.get("physical_sector_size") or sector
        low, best = io_size(m, d, phys)
        text, unit = human(size, 2)
        name = m.path(d["name"])
        unit = f"{unit}iB" if unit != "B" else "B"
        out = f"Disk {name}: {text} {unit}, {size} bytes, {size // sector} sectors\n"
        if d.get("model"):
            out += f"Disk model: {d['model']}\n"
        out += (f"Units: sectors of 1 * {sector} = {sector} bytes\n"
                f"Sector size (logical/physical): {sector} bytes / {phys} bytes\n"
                f"I/O size (minimum/optimal): {low} bytes / {best or low} bytes\n")
        t = d.get("partition_table")
        if t and t.get("type") in ("gpt", "dos"):
            gpt = t["type"] == "gpt"
            ident = t["disk_guid"].upper() if gpt else "0x%08x" % int(t["disk_signature"], 16)
            out += f"Disklabel type: {t['type']}\nDisk identifier: {ident}\n"
            out += partitions_l(d, gpt, sector)
        tables.append(out)
    return "\n\n".join(tables)


def partitions_l(d, gpt, sector):
    parts = d.get("partitions") or []
    if not parts:
        return ""
    head = ["Device", "Start", "End", "Sectors", "Size", "Type"]
    if not gpt:
        head[1:1] = ["Boot"]
        head[6:6] = ["Id"]
    rows, starts = [head], []
    for p in parts:
        start, sectors = p["start_bytes"] // sector, p["size_bytes"] // sector
        starts.append(start)
        size = "".join(human(p["size_bytes"], 1))
        row = [p["path"], str(start), str(start + sectors - 1), str(sectors), size]
        if gpt:
            row.append(GPT.get(p["type"].lower(), "unknown"))
        else:
            kind = int(p["type"], 16)
            row[1:1] = ["*" if p.get("bootable") else ""]
            row += ["%x" % kind, MBR.get(kind, "unknown")]
        rows.append(row)
    hints = {"Device": 10, "Boot": 1, "Start": 5, "End": 5, "Sectors": 5, "Size": 5, "Id": 2}
    out = "\n" + table(rows, ("Device", "Boot", "Type"), hints)
    if starts != sorted(starts):
        out += "\nPartition table entries are not in disk order.\n"
    return out


def listed(m):
    """The kernel's block devices, without their partitions, in the order in which
    they came: the disks, then each array and mapped device after what it is on."""
    left, made = m.mds + m.dms, []
    while left:
        names = {x["name"] for x in left}
        first = next((x for x in left if not names & set(x.get("slaves") or [])), left[0])
        left.remove(first)
        made.append(first)
    return m.loops + m.others + m.disks + made


def proc_partitions(m):
    """block/genhd.c, show_partition."""
    out = "major minor  #blocks  name\n\n"
    for d in listed(m):
        for x in [d, *(d.get("partitions") or [])]:
            major, minor = map(int, x.get("devno", "0:0").split(":"))
            # An extended partition is 1 KiB for the kernel.
            blocks = 1 if x.get("extended") else x["size_bytes"] // KIB
            if x["size_bytes"]:
                out += "%4d  %7d %10d %s\n" % (major, minor, blocks, x["name"])
    return out


def proc_swaps(m):
    """mm/swapfile.c, swap_show."""
    out = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n"
    for s in m.swaps:
        size, used = s["size_bytes"] // KIB, s["used_bytes"] // KIB
        tab = lambda n: "\t" if n < 10000000 else ""
        kind = "file\t" if s["type"] == "file" else s["type"]
        name = escaped(s["file"])
        out += name + " " * max(40 - len(name), 1)
        out += f"{kind}\t{size}\t{tab(size)}{used}\t{tab(used)}{s['priority']}\n"
    return out


def percent(used, free):
    whole = used + free
    return "%d%%" % -(-used * 100 // whole) if whole else "-"


def df_table(rows, texts):
    """coreutils' df: at least 14 for the device; TEXTS go to the left."""
    wide = [max(len(r[i]) for r in rows) for i in range(len(rows[0]) - 1)]
    wide[0] = max(wide[0], 14)
    out = ""
    for r in rows:
        cells = [c.ljust(w) if i < texts else c.rjust(w)
                 for i, (c, w) in enumerate(zip(r, wide))]
        out += " ".join([*cells, r[-1]]) + "\n"
    return out


def df(m):
    rows = [["Filesystem", "Type", "1K-blocks", "Used", "Available", "Use%", "Mounted on"]]
    rows += [[s, k, "0", "0", "0", "-", t] for s, t, k, _ in VIRTUAL]
    for x in m.mounts:
        size, used, free = ((x.get(k) or 0) // KIB
                            for k in ("size_bytes", "used_bytes", "available_bytes"))
        rows.append([x["source"], x["fstype"], str(size), str(used), str(free),
                     percent(used, free), x["target"]])
    return df_table(rows, 2)


def inodes(m, x):
    """statfs's f_files and f_ffree of the mount X, or None if a dump doesn't
    say it.  FAT and btrfs count none."""
    c = (m.devices.get(x.get("device")) or {}).get("content") or {}
    if x["fstype"] in ("vfat", "btrfs"):
        return 0, 0
    if x["fstype"] == "xfs" and "imax_pct" in c:
        # fs/xfs/xfs_super.c, xfs_fs_statfs: as many as there is room for, but
        # no more than imax_pct of the blocks.
        per = c["block_size"] // c["inode_size"]
        room = c["inodes"] + c["free_blocks"] * per
        files = min(room, c["blocks"] * c["imax_pct"] // 100 * per)
        return files, files - (c["inodes"] - c["free_inodes"])
    if "free_inodes" in c and "inodes" in c:
        return c["inodes"], c["free_inodes"]
    return None


def df_inodes(m):
    rows = [["Filesystem", "Inodes", "IUsed", "IFree", "IUse%", "Mounted on"]]
    for x in m.mounts:
        got = inodes(m, x)
        if got is None:
            m.templates.append(f"the row of {x['target']} in df -i")
            continue
        files, free = got
        rows.append([x["source"], str(files), str(files - free), str(free),
                     percent(files - free, free), x["target"]])
    return df_table(rows, 1)


def log(m, fdisk, tab, mdadm_conf):
    """mindi's main part, "INFO: LVM set to" and after, as far as cut.py keeps
    it.  Not in here: the 16 empty RAM disks that Mindi itself makes."""
    line = "-------------"
    out = [f"DBG1: [Main] libmondo-devices.c->mr_make_devlist_from_pathlist#2114:"
           f" exclude_paths is now '|{WORK}'",
           "DBG2: [Main] libmondo-filelist.c->mondo_makefilelist#1549: include_paths = '/'",
           # In mondo_makefilelist: its own, then those of `-E`.
           "DBG2: [Main] libmondo-filelist.c->mondo_makefilelist#1570: Excluding paths = '"
           f"/var/cache/mondo||{WORK}/tmp/mondo.tmp.XXXXXX|{WORK}/scratch/mondo.scratch.XXXXXX"
           "|.|..|/mnt/cdrom|/mnt/floppy|/media|/tmp|/selinux|/proc|/sys|/run|/dev/shm"
           f"|/var/cache/mindi||{WORK}|'",
           *m.excluded,
           "INFO: LVM set to " + ("v2" if m.lvm else "false"),
           "----------", "mount result:", line, *mount_lines(m)]
    if tab:
        out += [line, "/etc/raidtab content:", line, tab.rstrip("\n"), ""]
    else:
        out += ["No file /etc/raidtab"]
    out += [line]
    if mdadm_conf:
        out += ["/etc/mdadm.conf content:", line, mdadm_conf.rstrip("\n")]
    else:
        out += ["No file /etc/mdadm.conf"]
    cmdline = ((m.boot.get("cmdline") or {}).get("raw") or "").rstrip("\n")
    out += [line, "cat /proc/cmdline", line, cmdline,
            line, "cat /proc/swaps:", line, proc_swaps(m).rstrip("\n"), line]
    if has_mdstat(m):
        out += ["cat /proc/mdstat:", line, mdstat(m).rstrip("\n")]
    else:
        out += ["No pseudo file /proc/mdstat"]
    out += [line, "cat /proc/partitions:", line, proc_partitions(m).rstrip("\n"),
            line, "cat /proc/filesystems:", line,
            line, "df result:", "----------", df(m).rstrip("\n"),
            line, "df -i result:", "----------", df_inodes(m).rstrip("\n"),
            line, "Full fdisk info", "---------------", fdisk.rstrip("\n"),
            "----------------"]
    return "\n".join(out) + "\n"


# ---- mondorestore.cfg and the boot loader ----------------------------------

def boot_loader(m, fdisk):
    """libmondo-archive.c, do_that_initial_phase, and libmondo-devices.c,
    which_boot_loader: name and device."""
    device = ""
    for target in ("/boot", "/"):
        source = next((x["source"] for x in m.mounts if x["target"] == target), "")
        device = device or re.sub("[0-9].*", "", source)
    if m.uefi:
        return "GRUB", device  # "hardcoded for now"
    whole = [d for d in m.disks if f"Disk {d['path']}:" in fdisk]
    for d in whole:
        kind = (d.get("boot_code") or {}).get("kind") or ""
        for sign, name in (("grub", "GRUB"), ("lilo", "LILO")):
            if sign in kind:
                return name, d["path"]
    m.stops.append("no GRUB or LILO in any MBR: Please specify your boot loader and device")
    return "unknown", device


def grub_version(m):
    """Debian's grub-install is no grub2-install, so there it stays empty."""
    if m.family != "redhat":
        return ""
    names = ("grub2-tools", "grub2-common", "grub2-pc", "grub2-efi-x64")
    v = next((str(m.packages[n]) for n in names if n in m.packages), "")
    v = v.split(":")[-1].split("-")[0]
    return f"grub2-install (GRUB) {v}"


def config(m, loader, device):
    """mindi's MakeMondoConfigFile.  How the backup is made is the user's
    choice, and no fact of the machine; it is that of the trials."""
    star = m.family == "redhat"
    yes = {True: "yes", False: "no"}
    lines = ["media-size 0", "files-in-filelist 50000", "last-filelist-number 100",
             "internal-tape-block-size 32768", "use-lzo no", f"use-gzip {yes[not star]}",
             f"use-star {yes[star]}", "use-lzma no", "use-comp yes",
             f"boot-type {'UEFI' if m.uefi else 'BIOS'}",
             "datestamp Tue Dec 22 06:19:58 AM UTC 2026", "total-slices 10",
             "iso-dev " + next(x["source"] for x in m.mounts if x["target"] == WORK),
             f"iso-mnt {WORK}", "iso-prefix model", "iso-dir /model",
             f"bootloader.device {device}", f"bootloader.name {loader}",
             f"bootloader.ver {grub_version(m) if loader == 'GRUB' else ''}",
             "backup-media-type iso", "differential 0", "acl TRUE", "xattr TRUE"]
    return "\n".join(lines) + "\n"


def mbr(d):
    """Mondo's copy of the first 446 bytes.  The dump has the first 16 of them,
    where GRUB's core is, and the disk's signature."""
    code, b = d.get("boot_code") or {}, bytearray(446)
    first = bytes.fromhex(code.get("first_bytes") or "")
    b[:len(first)] = first
    if "grub" in (code.get("kind") or ""):
        if code.get("grub_core_lba") is not None:
            b[0x5C:0x64] = int(code["grub_core_lba"]).to_bytes(8, "little")
        b[0x64] = int(code.get("grub_boot_drive") or "0xff", 16)
        b[0x180:0x185] = b"GRUB "
    t = d.get("partition_table") or {}
    if t.get("type") == "dos":
        b[440:444] = int(t["disk_signature"], 16).to_bytes(4, "little")
    return bytes(b)


# ---- the system's own files ------------------------------------------------

def quoted(v):
    return v if re.fullmatch(r"[\w.:/=,-]+", v) else '"' + v.replace('"', '\\"') + '"'


def os_release(m):
    pairs = [("PRETTY_NAME", "pretty_name"), ("VERSION_ID", "version_id"),
             ("VERSION_CODENAME", "version_codename"), ("ID", "id")]
    return "".join(f'{k}="{m.os[v]}"\n' if k != "ID" else f"ID={m.os[v]}\n"
                   for k, v in pairs if m.os.get(v) is not None)


def grub_access(m, settings):
    """grub-mkconfig_lib, prepare_grub_to_access_device, for /boot: the commands that
    open encrypted devices, and GRUB's own name of the device."""
    name = m.on("/boot", "/")
    out, hint = "", ""
    if not name:
        return out, hint
    for n in m.below(name):
        x = m.devices[n]
        content, md, dm = x.get("content") or {}, x.get("md"), x.get("dm") or {}
        if content.get("type") == "crypto_LUKS" and settings.get("GRUB_ENABLE_CRYPTODISK") == "y":
            out += f"cryptomount -u {content['uuid']}\n"
            hint = hint or "cryptouuid/" + content["uuid"].replace("-", "")
        elif dm.get("vg_uuid") and dm.get("lv_uuid"):
            hint = hint or f"lvmid/{dm['vg_uuid']}/{dm['lv_uuid']}"
        elif md:
            hint = hint or "mduuid/" + (md.get("uuid") or "").replace(":", "")
        elif x.get("number"):
            disk = next(d for d in m.disks if n in [p["name"] for p in d["partitions"]])
            table = {"gpt": "gpt", "dos": "msdos"}.get((disk["partition_table"] or {}).get("type"))
            at = [d["name"] for d in m.disks].index(disk["name"])
            hint = hint or f"hd{at},{table}{x['number']}"
    return out, hint


def grub_cfg(m, kernels, images):
    """Only the frame is made up: the modules, the UUIDs and the first command
    line are the dump's."""
    settings = (m.boot.get("grub") or {}).get("default_grub") or {}
    cfg = (m.boot.get("grub") or {}).get("grub_cfg") or {}
    modules, uuids = cfg.get("modules") or [], cfg.get("search_uuids") or []
    names = {"ext4": "ext2", "ext3": "ext2", "vfat": "fat"}
    out = "### BEGIN /etc/grub.d/00_header ###\n"
    out += "if [ -s $prefix/grubenv ]; then\n  set have_grubenv=true\n  load_env\nfi\n"
    out += "".join(f"insmod {i}\n" for i in modules if i != "blscfg")
    if cfg.get("lang"):
        out += f"set lang={cfg['lang']}\n"
    search, hint = grub_access(m, settings)
    search += f"set root='{hint}'\n" if hint else ""
    # GRUB takes the line with its own name of the device, if it can.
    hints = ["", *([f"--hint='{hint}'  "] if hint and not hint.startswith("hd") else [])]
    search += "".join(f"search --no-floppy --fs-uuid --set=root {h}{names.get(u, u)}\n"
                      for u in uuids for h in hints)
    out += "### END /etc/grub.d/00_header ###\n\n### BEGIN /etc/grub.d/10_linux ###\n"
    end = "### END /etc/grub.d/10_linux ###\n"
    line = cfg.get("default_linux")
    if "blscfg" in modules:
        # Fedora's and Red Hat's 10_linux: for entries without options of their own.
        words = ((m.boot.get("cmdline") or {}).get("raw") or "").split()
        root = [w for w in words if w.startswith(("root=", "rootflags="))]
        line = " ".join([*root[:1], "ro", *root[1:], settings.get("GRUB_CMDLINE_LINUX") or ""])
        out += search + "insmod blscfg\nblscfg\n"
        return out + f'if [ -z "${{kernelopts}}" ]; then\n  set kernelopts="{line} "\nfi\n' + end
    if not line:
        return out + search + end
    image, _, options = line.partition(" ")
    title = next(iter(m.boot["grub"]["grub_cfg"].get("entries") or ["Linux"]))
    for n, v in enumerate(kernels):
        old = next((k for k in kernels if image.endswith(k)), None)
        this = image.replace(old, v) if old else image
        rd = images.get(v)
        top = os.path.dirname(image)
        name = title if n == 0 else f"{title}, with Linux {v}"
        # The file system of /, whatever `root=` calls it.
        root = ((m.devices.get(m.on("/")) or {}).get("content") or {}).get("uuid")
        ident = f" $menuentry_id_option 'gnulinux-simple-{root}'" if root else ""
        out += f"menuentry '{name}' --class gnu-linux --class os{ident} {{\n"
        out += "".join("\t" + l + "\n" for l in search.splitlines())
        out += f"\tlinux\t{this} {options}\n"
        if rd:
            out += f"\tinitrd\t{top.rstrip('/')}/{rd}\n"
        out += "}\n"
    return out + end


def loader_entry(e):
    keys = [k for k in e if k != "file" and e[k] is not None]
    return "".join(f"{k} {v}\n" for k in keys for v in (e[k] if isinstance(e[k], list) else [e[k]]))


def lvm_backup(m, g):
    """LVM's own text of a group.  Its frame and comments are made up; what is
    said in it is the dump's, which has it from the same place."""
    host = m.dump["host"].get("hostname") or "host"
    if_ = lambda v: "[" + ", ".join(f'"{x}"' for x in v or []) + "]"
    when = g.get("creation_time") or 0
    size = g["extent_size_bytes"] // 512
    out = ["# Generated by LVM2 version 2.03.31(2) (2025-02-27): Fri Nov  6 09:25:50 2026",
           "", 'contents = "Text Format Volume Group"', "version = 1", "",
           "description = \"Created *after* executing 'vgchange -ay'\"", "",
           f'creation_host = "{g.get("creation_host") or host}"', f"creation_time = {when}", "",
           g["name"] + " {", f'id = "{g["id"]}"', f"seqno = {g['seqno']}",
           f'format = "{g["format"]}"', f"status = {if_(g['status'])}",
           f"flags = {if_(g.get('flags'))}", f"extent_size = {size}",
           f"max_lv = {g.get('max_lv') or 0}", f"max_pv = {g.get('max_pv') or 0}",
           f"metadata_copies = {g.get('metadata_copies') or 0}", "", "physical_volumes {"]
    for p in g["physical_volumes"]:
        hint = p.get("device_hint") or m.path(p["device"])
        out += ["", p["name"] + " {", f'id = "{p["id"]}"', f'device = "{hint}"',
                f"status = {if_(p['status'])}", f"flags = {if_(p.get('flags'))}",
                f"dev_size = {p['dev_size_bytes'] // 512}",
                f"pe_start = {p['pe_start_bytes'] // 512}", f"pe_count = {p['pe_count']}", "}"]
    out += ["}", "", "logical_volumes {"]
    for l in g["logical_volumes"]:
        out += ["", l["name"] + " {", f'id = "{l["id"]}"', f"status = {if_(l['status'])}",
                f"flags = {if_(l.get('flags'))}"]
        if l.get("creation_time"):
            out += [f"creation_time = {l['creation_time']}",
                    f'creation_host = "{l.get("creation_host") or host}"']
        out += [f"segment_count = {len(l['segments'])}"]
        for n, s in enumerate(l["segments"], 1):
            out += ["", f"segment{n} {{"]
            for k, v in s.items():
                if isinstance(v, list):
                    words = [f'"{x}"' if isinstance(x, str) else str(x) for x in v]
                    v = "[" + ", ".join(words) + "]"
                elif isinstance(v, str):
                    v = f'"{v}"'
                out.append(f"{k} = {v}")
            out.append("}")
        out.append("}")
    return "\n".join([*out, "}", "}"]) + "\n"


def esp_grub_cfg(m, esp, folder):
    """The grub.cfg in FOLDER, the system's directory on ESP, as Debian's and Ubuntu's
    grub-install writes it (util/grub-install.c): it opens what GRUB's own directory is
    on, and has a name for the device only where that isn't a plain partition.  That
    directory is below /boot, or beside this file (`--boot-directory`: elementary's
    installer).  Red Hat's is written by the installer, in other words: as in the real
    backup of fedora44-uefi."""
    files = {f["path"] for f in (esp.get("contents") or {}).get("files") or []}
    if folder + "/grub/grub.cfg" in files:
        on, here, opens, hint = m.devices.get(esp.get("device")) or {}, f"/{folder}/grub", "", ""
    else:
        on = m.devices.get(m.on("/boot", "/")) or {}
        opens, hint = grub_access(m, (m.boot.get("grub") or {}).get("default_grub") or {})
        hint = "" if hint.startswith("hd") else hint + " "
        here = "/grub" if any(x["target"] == "/boot" for x in m.mounts) else "/boot/grub"
    uuid = (on.get("content") or {}).get("uuid") or ""
    if ((m.boot.get("grub") or {}).get("dir") or "").endswith("grub2"):
        return (f"search --no-floppy --root-dev-only --fs-uuid --set=dev {uuid}\n"
                f"set prefix=($dev){here}2\nexport $prefix\nconfigfile $prefix/grub.cfg\n")
    return (f"{opens}search.fs_uuid {uuid} root {hint}\nset prefix=($root)'{here}'\n"
            "configfile $prefix/grub.cfg\n")


def csv(m, vendor, size):
    """shim's BOOTX64.CSV, UTF-16.  A dump has only its size, and the names of the
    firmware's entries, which were made from it: the name that fits both."""
    entries = (m.boot.get("efi") or {}).get("entries") or []
    names = [e["description"] for e in entries
             if f"\\{vendor.lower()}\\" in (e.get("file") or "").lower()]
    names += [{"fedora": "Fedora", "rocky": "Rocky Linux", "centos": "CentOS",
               "ubuntu": "Ubuntu"}.get(vendor, vendor), vendor]
    texts = [f"shimx64.efi,{n},,This is the boot entry for {n}\n".encode("utf-16-le")
             for n in names]
    # Fedora's begins with the mark for the order of the bytes, Debian's doesn't.
    all_ = [mark + t for t in texts for mark in (b"", b"\xff\xfe")]
    return next((t for t in all_ if len(t) == size), all_[-2])


class Tree:
    """The names in the backup and their files."""

    def __init__(self, m):
        self.m, self.names, self.files, self.odd, self.loaders = m, {}, {}, [], []

    def add(self, name, data=None, big=False):
        """NAME and, in /boot, the directories above it."""
        self.names[name] = "-" if big else "1"
        up = os.path.dirname(name)
        while up.startswith(("boot/", "efi/")):
            self.names.setdefault(up, "1")
            up = os.path.dirname(up)
        if data is not None:
            self.files[name] = data.encode() if isinstance(data, str) else data

    def link(self, name):
        self.add(name)
        self.odd.append(f"l {name}")


def system_files(m, t):
    """/etc and /usr, as far as a dump tells what is there, and what every system has."""
    for name in "bin dev home lib lib64 opt proc root run sbin srv sys tmp".split():
        t.add(name)
    t.add("etc/fstab", "".join(" ".join(l) + "\n" for l in m.fstab))
    t.add("usr/lib/os-release", os_release(m))
    t.link("etc/os-release")
    t.add("etc/hostname", (m.dump["host"].get("hostname") or "") + "\n")
    tab = m.storage.get("crypttab")
    if tab is not None:
        rows = [[c["name"], c["device"], c.get("key_file") or "none", ",".join(c["options"])]
                for c in tab]
        t.add("etc/crypttab", "".join(" ".join(r) + "\n" for r in rows))
        for r in rows:
            if r[2].startswith("/") and not r[2].startswith("/dev/"):
                t.add(r[2].strip("/"))
    pick = "rlvm" if m.family == "redhat" else "deb"
    with open(os.path.join(FIXTURES, pick, "files/etc/mke2fs.conf"), "rb") as f:
        t.add("etc/mke2fs.conf", f.read())
    m.templates.append("etc/mke2fs.conf")
    if m.os.get("architecture") == "x86_64":
        if m.family == "debian":
            t.add("usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2")
        if m.family != "arch":  # there it is in /usr/lib, and /usr/lib64 is a link to that
            t.add("usr/lib64/ld-linux-x86-64.so.2")
    made = (m.boot.get("initramfs") or {}).get("generator") or ""
    if "dracut" in made or any(p.startswith("dracut") for p in m.packages):
        t.add("usr/bin/dracut")
        if m.family == "redhat":
            t.add("usr/lib/dracut/dracut-init.sh")  # newer ones haven't got it
    # Ubuntu has changed to dracut, but most of initramfs-tools stays installed.
    kept = m.os["id"] == "ubuntu" and "dracut" in m.packages
    if made == "initramfs-tools" or "initramfs-tools" in m.packages or kept:
        t.add("usr/sbin/mkinitramfs")
        t.add("usr/share/initramfs-tools/hooks")
    if m.family == "debian":
        for package in {"dracut", "initramfs-tools"} & set(m.packages):
            t.add(f"var/lib/dpkg/info/{package}.md5sums")
        t.add("var/lib/dpkg/status")
    if m.family == "redhat":
        t.add("usr/lib/sysimage/rpm")  # beside it /var/lib/rpm on Rocky, but not on Fedora
    if "multipath-tools" in m.packages:
        t.add("etc/multipath.conf")
    zfs = m.storage.get("zfs")
    if zfs and (zfs.get("pools") if isinstance(zfs, dict) else zfs):
        t.add("etc/zfs/zpool.cache")
    if m.boot.get("ostree") or m.storage.get("ostree"):
        t.add("ostree")
    # What tells the systems that have Debian's name: files of their own
    # packages.  TrueNAS's is the one bko-holt knows it by (holt/src/truenas.rs).
    product = m.os.get("product") or ""
    if product.startswith("Proxmox VE") or "pve-manager" in m.packages:
        t.add("usr/bin/pveversion")
    if product.startswith("TrueNAS"):
        t.add("data/freenas-v1.db")
    # No such machine was seen here: a tool of each package, and what dpkg has of
    # it.  The client is for any system that sends its backups to the server.
    for package, tool in (("proxmox-backup-server", "usr/sbin/proxmox-backup-manager"),
                          ("proxmox-backup-client", "usr/bin/proxmox-backup-client"),
                          ("pmg-api", "usr/bin/pmgversion")):
        if package in m.packages:
            t.add(tool)
            t.add(f"var/lib/dpkg/info/{package}.list")
            t.add(f"var/lib/dpkg/info/{package}.md5sums")
    if m.name.startswith("mx"):
        # Nothing in a dump tells MX Linux from Debian.
        t.add("etc/mx-version")
        m.templates.append("etc/mx-version")
    resume = (m.boot.get("initramfs") or {}).get("resume")
    if resume and "initramfs-tools" in made:
        t.add("etc/initramfs-tools/conf.d/resume", f"RESUME={resume}\n")
    conf = m.storage.get("mdadm_conf")
    if conf:
        text = "".join(f"{k.upper()} {v}\n" for k, v in conf["settings"].items()
                       if isinstance(v, str))
        for a in conf["arrays"]:
            text += "ARRAY " + a["device"] + "".join(
                f" {k}={a[j]}" for k, j in (("metadata", "metadata"), ("UUID", "uuid"),
                                             ("name", "name")) if a.get(j)) + "\n"
        t.add("etc/mdadm/mdadm.conf" if m.family == "debian" else "etc/mdadm.conf", text)
    if any("seclabel" in (x.get("super_options") or "") for x in m.mounts):
        t.add("etc/selinux/config", "SELINUX=enforcing\nSELINUXTYPE=targeted\n")
        m.templates.append("etc/selinux/config")
    for g in m.groups:
        t.add("etc/lvm/backup/" + g["name"], lvm_backup(m, g))
    if m.groups:
        m.templates.append("the frame of etc/lvm/backup")
        if m.family == "redhat":
            text = f"HOSTNAME={m.dump['host'].get('hostname')}\nVERSION=1.1.5\n"
            for p in (p for g in m.groups for p in g["physical_volumes"] if p.get("device")):
                x = m.devices[p["device"]]
                part = f" PART={x['number']}" if x.get("number") else ""
                path = m.path(p["device"])
                text += (f"IDTYPE=devname IDNAME={path} DEVNAME={path}"
                         f" PVID={p['id'].replace('-', '')}{part}\n")
            t.add("etc/lvm/devices/system.devices", text)
            m.templates.append("etc/lvm/devices/system.devices")


def boot_files(m, t):
    """/boot, its kernels and loaders."""
    kernels = (m.boot.get("kernels") or {}).get("installed") or []
    grub = m.boot.get("grub") or {}
    cfg = grub.get("grub_cfg") or {}
    # The processor's microcode can be before the initramfs.
    initrds = [os.path.basename(n) for n in (cfg.get("default_initrd") or "").split()]
    versions = [k["version"] for k in kernels]
    pattern, old = next(((n, v) for n in initrds for v in versions if v in n), ("", None))
    for n in initrds:
        if n != pattern:
            t.add("boot/" + n)
    if not old:
        pattern, old = ("initramfs-V.img" if m.family == "redhat" else "initrd.img-V"), "V"
    big = lambda n: (n or 0) // KIB > 64 * KIB  # my-stuff.h, BIGGIEMAXSIZE
    images = {}
    for k in kernels:
        v = k["version"]
        if k.get("vmlinuz_bytes"):
            t.add(f"boot/vmlinuz-{v}", big=big(k["vmlinuz_bytes"]))
        if k.get("initrd_bytes"):
            images[v] = pattern.replace(old, v)
            t.add("boot/" + images[v], big=big(k["initrd_bytes"]))
        if k.get("config"):
            t.add(f"boot/config-{v}")
        if k.get("modules_installed"):
            t.add(f"usr/lib/modules/{v}")
    # Arch's kernels are called by their package, `vmlinuz-linux`, their modules by the
    # version, and a dump has that of the running one.
    if m.family == "arch" and kernels and m.os.get("kernel_release") not in versions:
        t.add(f"usr/lib/modules/{m.os['kernel_release']}")
    for name in (m.boot.get("kernels") or {}).get("symlinks") or {}:
        if name.startswith("/boot/"):
            t.add(name[1:])
            # linux-update-symlinks makes both; a dump looks for these two in / only.
            if m.family == "debian":
                t.add(name[1:] + ".old")
    folder = (grub.get("dir") or "").strip("/")
    if folder:
        t.add(folder)
        for p in grub.get("installed_platforms") or []:
            t.add(f"{folder}/{p}/normal.mod")
        running = [v for v in versions if v == m.os.get("kernel_release")]
        first = next((v for v in versions if v in (cfg.get("default_linux") or "")), None)
        order = [v for v in [first, *running, *versions] if v and v in images]
        t.add(folder + "/grub.cfg", grub_cfg(m, list(dict.fromkeys(order)), images))
        m.templates.append(f"the frame of {folder}/grub.cfg")
        # Only where it says something of the file system.
        noted = grub.get("grubenv") or {}
        if noted.get("env_block"):
            t.add(folder + "/grubenv", "# GRUB Environment Block\n" + "".join(
                f"{k}={v}\n" for k, v in noted.items()) + "#" * 900)
    settings = grub.get("default_grub") or {}
    if settings:
        # The dump has the values in force, those of /etc/default/grub.d among them.
        # One that adds to itself must be from there; of the others nobody knows.
        more = {k: v for k, v in settings.items() if re.search(rf"\${{?{k}\b", str(v))}
        text = lambda all_: "".join(f"{k}={quoted(str(v))}\n" for k, v in all_.items())
        t.add("etc/default/grub", text({k: v for k, v in settings.items() if k not in more}))
        if more:
            t.add("etc/default/grub.d/model.cfg", text(more))
    if m.boot.get("kernel_cmdline_file"):
        line = m.boot["kernel_cmdline_file"]
        t.add("etc/kernel/cmdline", (line if isinstance(line, str) else line.get("raw", "")) + "\n")
    if "blscfg" in (cfg.get("modules") or []):
        for e in (m.boot.get("systemd_boot") or {}).get("entries") or []:
            t.add("boot/loader/entries/" + e["file"], loader_entry(e))
    seen = {}
    for esp in m.boot.get("esps") or []:
        at = (esp.get("mounted_at") or "").strip("/")
        if not at:
            continue
        files = (esp.get("contents") or {}).get("files") or []
        for f in files:
            name = f"{at}/{f['path']}"
            base, folder = os.path.basename(name).lower(), f["path"].split("/")
            data = None
            on_esp = len(folder) == 3 and folder[0].lower() == "efi"
            if on_esp and base == "bootx64.csv":
                data = csv(m, folder[1], f.get("size"))
                m.templates.append(name)
            elif on_esp and base == "grub.cfg":
                data = esp_grub_cfg(m, esp, "/".join(folder[:2]))
                m.templates.append("the frame of " + name)
            elif name.startswith("boot/loader/entries/") and base.endswith(".conf"):
                # An ESP at /boot has the entries as well.
                all_ = (m.boot.get("systemd_boot") or {}).get("entries") or []
                e = next((e for e in all_ if e.get("file") == os.path.basename(name)), {})
                data = loader_entry(e)
            t.add(name, data)
            if re.fullmatch(r"(shim|grub)[^/]*\.efi|bootx64\.efi|bootmgfw\.efi", base):
                # No sum in a dump, but it says which files are the same.
                same = min([f["path"], *([f["same_as"]] if f.get("same_as") else [])])
                same = seen.setdefault(same, same)
                digest = hashlib.sha256(f"{f['size']} {same}".encode()).hexdigest()
                t.loaders.append(f"{f['size']} {digest} {name}")


def counts(m, t):
    """How many names are below each directory that is a mount point, and below
    /usr, /etc and /var.  A dump has only the inodes of each file system."""
    dirs = {"", "usr", "etc", "var"}
    dirs |= {l[1].strip("/") for l in m.fstab if l[1].startswith("/")}
    dirs |= {x["target"].strip("/") for x in m.mounts}
    below = dict.fromkeys(dirs, 0)
    for x in m.mounts:
        at = x["target"].strip("/")
        if x["target"] == WORK:
            continue
        got = inodes(m, x)
        if got and got[0]:
            # Ten of an ext's inodes are its own, / among them, then lost+found, and
            # the list of orphans where it has one; of an XFS's three, with /.
            more = (m.devices[x["device"]].get("content") or {}).get("features") or []
            own = 11 + ("orphan_file" in more) if x["fstype"].startswith("ext") else 3
            n = got[0] - got[1] - own
        elif x["fstype"] == "vfat":
            # It has no inodes, but of an ESP the dump has every file.
            n = sum(name.startswith(at + "/") for name in t.names)
        else:
            n = 100_000 if (x.get("used_bytes") or 0) > (1 << 20) else 0
            m.templates.append("below: how many files " + x["fstype"] + " has")
        below[at] = max(n, 0)
    # / has the others in it, unless they are file systems of their own.
    mounted = {x["target"].strip("/") for x in m.mounts}
    n = below[""]
    for d, share in (("usr", 80), ("etc", 5), ("var", 10)):
        if d not in mounted:
            below[d] = n * share // 100
            below[""] -= below[d]
    m.templates.append("below: how the files of / are shared out")
    bigs = {}
    for name, where in t.names.items():
        if where == "-":
            at = max((d for d in dirs if not d or name.startswith(d + "/")), key=len)
            bigs[at] = bigs.get(at, 0) + 1
    return below, bigs


# ---- all of it -------------------------------------------------------------

ARCH = """arch artix biglinux cachyos endeavouros garuda manjaro omarchy pearos""".split()


def family(m):
    """Which names its files have.  Not `layout`'s families: this only says
    whose tools are there."""
    if "dpkg" in m.packages or m.os.get("debian_version") or "initramfs-tools" in m.packages:
        return "debian"
    if any(p.startswith(("grub2-", "selinux-policy")) for p in m.packages):
        return "redhat"
    if m.os["id"] in ARCH:
        return "arch"
    return "other"


def write(out, name, dump, link_tool):
    m = Machine(dump)
    m.name, m.family, m.excluded = name, family(m), []
    m.lvm = "lvm2" in m.packages or bool(m.groups)
    files = {}
    fdisk = fdisk_l(m)
    tab = raidtab(m, fdisk)
    pvs = None
    if m.lvm:
        files["records/tmp/i-want-my-lvm"], pvs = want_my_lvm(m, link_tool)
    try:
        files["records/tmp/mountlist.txt"] = mountlist(m, tab, pvs)
    except Die as why:
        # Nothing more is made.  An empty list is what is left of it.
        m.stops.append(str(why))
        files["records/tmp/mountlist.txt"] = ""
    loader, device = boot_loader(m, fdisk)
    files["records/tmp/mondorestore.cfg"] = config(m, loader, device)
    if m.uefi and all(x["target"] != "/boot/efi" or x["fstype"] != "vfat" for x in m.mounts):
        # mindi, "Is there an ESP": `df -T | grep /boot/efi | grep vfat`.
        m.stops.append("UEFI, and no FAT at /boot/efi")
    t = Tree(m)
    system_files(m, t)
    boot_files(m, t)
    if tab:
        t.add("etc/raidtab", tab)
        files["records/etc/raidtab"] = tab
    for f in ("etc/fstab", "etc/mke2fs.conf"):
        files["records/" + f] = t.files[f]
    if not m.uefi:
        one = next((d for d in m.disks if d["path"] == device), None)
        if one:
            files["records/BOOTLOADER.MBR"] = mbr(one)
            m.templates.append("the code in BOOTLOADER.MBR")
    below, bigs = counts(m, t)
    files["log"] = log(m, fdisk, tab, t.files.get("etc/mdadm.conf", b"").decode())
    files["serial"] = hashlib.sha1(name.encode()).hexdigest() + "...word."
    files["names"] = "".join(f"{s} {n}\n" for n, s in sorted(t.names.items()))
    files["odd"] = "".join(l + "\n" for l in t.odd)
    files["loaders"] = "".join(l + "\n" for l in t.loaders)
    files["below"] = "".join(f"{n} /{d}\n" for d, n in sorted(below.items()))
    files["bigs"] = "".join(f"{n} /{d}\n" for d, n in sorted(bigs.items()))
    files["templates"] = "".join(l + "\n" for l in dict.fromkeys(m.templates))
    files["stops"] = "".join(l + "\n" for l in m.stops)
    files.update(("files/" + n, d) for n, d in t.files.items())
    top = os.path.join(out, name)
    shutil.rmtree(top, ignore_errors=True)
    for f, data in files.items():
        path = os.path.join(top, f)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as h:
            h.write(data.encode("utf-8", "surrogateescape") if isinstance(data, str) else data)


def main(args):
    link_tool = "--no-link-tool" not in args
    out, *rest = [a for a in args if a != "--no-link-tool"]
    if not rest or len(rest) % 2:
        sys.exit(__doc__)
    for name, dump in zip(rest[::2], rest[1::2]):
        with open(dump, encoding="utf-8") as f:
            write(out, name, json.load(f), link_tool)


if __name__ == "__main__":
    main(sys.argv[1:])
