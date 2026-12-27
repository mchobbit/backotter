#!/usr/bin/env python3
"""Holds the records that make.py writes against those of a real backup of the
same machine from the same boot, as text.

usage: python3 -I calibrate.py [--keep DIR] [--note FILE] GUEST-DIR...
       python3 -I calibrate.py --self-test DUMP.json...

GUEST-DIR is named as the guest and has, there or in a directory below:

  a medium    unpacked (with archives/ and images/), or its .iso
  dump.json   `bko-holt dump` from the same boot
  facts       what a backup with `-I /etc` leaves out: names or names.gz (type,
              size and path, by find), files/, odd and loaders, all of them as
              in ../fixtures/layout.  Without these the medium's own are taken

or is such a backup already, as --keep leaves it.

For each record it says `same`, `same but for` with the reasons, `not compared`
with the reason, or DIFFERENT with the lines, and ends with 1 if there is one that
is different.  A difference is allowed only by ALLOWED below, where each has its
reason; what it hides may never hold a UUID, a kernel's version or a size of the
machine's (`guard`).  What isn't compared at all is in SKIPPED, and a file that is
neither there nor in FORMS counts as different.

--keep DIR   leaves each real backup in DIR/GUEST in the form of
             ../fixtures/layout, with dump.json and without its machine-id: a
             fixture for tier 2, and for
             `BKO_MONDO_JUDGE=DIR cargo test --lib judge_these -- --ignored`
--note FILE  adds the guests without a difference to FILE, calibrated.tsv

This and make.py don't share code with bko-mondo's own reader.
"""
import gzip, json, os, re, shutil, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
CUT = os.path.join(HERE, "../fixtures/layout/cut.py")
MAKE = os.path.join(HERE, "make.py")
WORK = "/mnt/work"  # as in make.py
BIG = 64 * 1024     # KiB: my-stuff.h, BIGGIEMAXSIZE

VIRTUAL = """autofs binfmt_misc bpf cgroup cgroup2 configfs debugfs devpts devtmpfs efivarfs
    fuse.gvfsd-fuse fuse.portal fuse.snapfuse fusectl hugetlbfs mqueue nsfs overlay proc pstore
    ramfs rpc_pipefs securityfs selinuxfs squashfs sysfs tmpfs tracefs""".split()
NO_DISK = r"(?:ram|loop|fd|sr|zram)\d+"

COMMENT = "a dump has no comments"
MEMTEST = "a dump has the kernels of /boot alone, and memtest86+ is none, for `layout` neither"

# The files beside os-release that name one: names.rs has them as RELEASES.
RELEASES = (r"etc/(?:debian_version|(?:lsb|redhat|rocky|almalinux|centos)-release)"
            r"|usr/lib/fedora-release")
RELEASE = "`layout` asks it only where no os-release says what the system is, and make.py leaves it out"

# What may be different: the record, what is taken out of its lines on both
# sides, and why.  A pattern with a group hides the group alone, one without
# hides the whole line.  Nothing may be on it that a layout goes by.
ALLOWED = [
    ("mondorestore.cfg", r"(?:media-size|files-in-filelist|last-filelist-number"
     r"|internal-tape-block-size|use-\w+|total-slices|iso-dev|iso-mnt|iso-prefix|iso-dir"
     r"|backup-media-type|differential|datestamp) ?(.*)",
     "how and when the backup was made: the user's choice"),
    ("mondorestore.cfg", r"keymap-lives-here .*", "a dump doesn't have the console's keyboard"),
    ("fstab", r"\s*(?:#.*)?", COMMENT),
    ("log mounts", rf"\S+ on .* type (?:{'|'.join(map(re.escape, VIRTUAL))}) \(.*\)",
     "a dump leaves out what is on no disk"),
    ("log swaps", r"\S+ \S+ \d+ (\d+) -?\d+", "how much is in use changes all the time"),
    ("log mdstat", r"Personalities :(.*)", "it depends on the kernel modules that are loaded"),
    ("log mdstat", r"\s*bitmap: .*|\s*", "a dump doesn't have the state of the bitmap"),
    ("log partitions", rf"\d+ \d+ \d+ {NO_DISK}",
     "Mindi's own RAM disks, and drives that a dump leaves out"),
    ("log df", rf"\S+ (?:{'|'.join(map(re.escape, VIRTUAL))}|-) .*",
     "a dump leaves out what is on no disk"),
    ("log df", r"\S+ \S+ \d+ (\d+ \d+ +\d+%) /.*", "files are written all the time"),
    ("log df_inodes", rf"(?:{'|'.join(map(re.escape, VIRTUAL))}) .*",
     "a dump leaves out what is on no disk"),
    ("log df_inodes", r"(?:f2fs|nilfs2) .*", "a dump doesn't say how many inodes these have"),
    ("log df_inodes", r"\S+ /\S+ \d+ (\d+ \d+ +\d+%) /.*", "files are written all the time"),
    ("log fdisk", r"Disk model: .*", "the name of the drive, which no layout uses"),
    ("os-release", r"(?!(?:ID|VERSION_ID|VERSION_CODENAME|PRETTY_NAME)=).*",
     "a dump has only four of its lines"),
    ("default/grub", r"(?!GRUB_).*", "a dump has GRUB's own names only"),
    ("mdadm.conf", r"\s*(?:#.*)?", COMMENT),
    ("crypttab", r"\s*(?:#.*)?", COMMENT),
    ("resume", r"\s*(?:#.*)?", COMMENT),
    ("odd", r"d .*", "directories: a dump lists files"),
    ("odd", rf"l (?:{RELEASES})", RELEASE),
    ("grub.cfg", r"kernel memtest86\+\S*", MEMTEST),
    ("system.devices", r"\s*(?:#.*)?", COMMENT),
    ("system.devices", r"VERSION=(.*)", "it counts how often LVM wrote the file"),
    ("log remarks", r"include_paths.*", "how the backup was made: the user's choice"),
]

# What isn't compared by itself, by its name, and why.
SKIPPED = [
    (r"dump\.json", "it is the dump itself"),
    (r"templates|stops", "make.py's own notes, not Mondo's"),
    (r"serial", "Mondo makes up a new one for each backup"),
    (r"room", "how full Mondo made each set: a dump has nothing of it, and make.py leaves it out"),
    (r"log", "its parts are, as `log ...`; `layout` reads nothing else in it"),
    (r"(?:records|files)/etc/mke2fs\.conf",
     "a dump doesn't have it, and make.py takes another machine's"),
    (r"files/etc/default/grub\.d/.*",
     "what it sets is, with default/grub; a dump doesn't have its name"),
    (rf"files/(?:{RELEASES})", RELEASE),
]

# Of these only a part is compared: that part, and why no more.
PARTS = {
    "grub.cfg": "only its modules, UUIDs, kernels and language are compared: a dump has no more",
    "lvm backup": "only its values are compared: its frame and its times aren't in a dump",
    "BOOTLOADER.MBR": "only its first 16 bytes, where GRUB's core is, and the disk's signature are"
                      " compared: a dump has no more",
    "grubenv": "only its env_block is compared: make.py leaves out one without it",
    "kernel/cmdline": "only its words are compared: a dump doesn't have the space at the end",
}

# Where the databases of packages are, as cut.py has them since 2026-12-26: the one that
# each manager's always has, and all.
DATABASE = {"dpkg": "var/lib/dpkg/status", "rpm": "usr/lib/sysimage/rpm"}
DATABASES = (*DATABASE.values(), "var/lib/rpm")

# What is no size of a device though it can have the number of one, by the record.
COUNTS = {"log mounts": r"nr_inodes=\d+", "log df_inodes": r"\b\d+\b"}

UUID = re.compile(r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}"
                  r"|[0-9a-f]{8}(?::[0-9a-f]{8}){3}|\b[0-9A-F]{4}-[0-9A-F]{4}\b"
                  r"|[A-Za-z0-9]{6}(?:-[A-Za-z0-9]{4}){5}-[A-Za-z0-9]{6}")


class Machine:
    """What may never be hidden: the kernels, and the sizes of all devices."""

    def __init__(self, dump):
        s = dump["storage"]
        self.kernels = {k["version"] for k in
                        ((dump["boot"].get("kernels") or {}).get("installed") or [])}
        self.kernels.add(dump["os"].get("kernel_release") or "?")
        # Arch's packages: `vmlinuz-linux`.  The word alone is in GRUB's `linux.mod` too.
        self.kernels = {k if re.search(r"\d", k) else "-" + k for k in self.kernels}
        self.uuids = {plain_uuid(u) for u in UUID.findall(json.dumps(dump))}
        self.sizes = set()
        for d in [*s["disks"], *(s.get("dm_devices") or []), *(s.get("md_arrays") or [])]:
            if re.fullmatch(NO_DISK, d["name"]):
                continue
            for x in [d, *(d.get("partitions") or [])]:
                n = x.get("size_bytes") or 0
                self.sizes |= {n, n // 1024, n // 512}
        # A small number is a size by chance, as in "tmpfs 1024 0 1024".
        self.sizes = {str(n) for n in self.sizes if n >= 10000}

    def guard(self, record, hidden, comment=False):
        """Stops if HIDDEN, what an entry of ALLOWED takes out, has one.  In a COMMENT a
        UUID may be an example; the machine's own may not."""
        bad = next((u for u in UUID.findall(hidden)
                    if not comment or plain_uuid(u) in self.uuids), None)
        bad = bad or next((k for k in self.kernels if k in hidden), None)
        numbers = re.sub(COUNTS.get(record, "$^"), "", hidden)
        bad = bad or next((n for n in re.findall(r"\d+", numbers) if n in self.sizes), None)
        if bad:
            raise Hidden(f"{record}: ALLOWED would hide {bad}")


class Hidden(Exception):
    pass


def plain_uuid(u):
    return re.sub("[:-]", "", u).lower()


def take_out(record, lines, machine, why):
    """LINES without what ALLOWED has for RECORD; WHY gets the reasons."""
    out = []
    for line in lines:
        for of, pattern, reason in ALLOWED:
            m = re.fullmatch(pattern, line) if of == record else None
            if not m:
                continue
            hidden = m[1] if m.re.groups else line
            machine.guard(record, hidden, reason.startswith(COMMENT) and hidden[:1] == "#")
            if hidden:
                why[reason] = why.get(reason, 0) + 1
            line = line[:m.start(1)] + "…" + line[m.end(1):] if m.re.groups else None
            break
        if line is not None:
            out.append(line)
    return out


# ---- the forms of the records ----------------------------------------------

def text(data):
    return data.decode("utf-8", "surrogateescape")


def plain(data):
    return text(data).split("\n")


def columns(data):
    """A table: how wide a column is depends on the widest line in it."""
    return [" ".join(l.split()) for l in plain(data)]


def fields(data):
    """fstab: a dump has the fields, and the two last also if they are left out."""
    out = []
    for l in plain(data):
        f = l.split()
        if f and f[0][0] != "#":
            l = " ".join(f + ["0"] * (6 - len(f)) if len(f) >= 4 else f)
        out.append(l)
    return out


def settings(data):
    """NAME=value: which quotes are around it doesn't matter."""
    out = []
    for l in plain(data):
        k, eq, v = l.partition("=")
        out.append(k + eq + v.strip().strip("\"'") if eq and l[:1] != "#" else l)
    return out


def in_force(data):
    """The settings by their names, each as it was set last: a dump has neither their
    order nor which file of /etc/default/grub.d one is from."""
    last = {}
    for l in settings(data):
        k, eq, v = l.partition("=")
        if eq and re.fullmatch(r"\w+", k):
            last[k] = v
    return [f"{k}={v}" for k, v in sorted(last.items())]


def env_block(data):
    """All that `layout` reads in grubenv."""
    return [l for l in text(data).split("\n") if l.startswith("env_block=")]


def in_any_order(data):
    """Of a file with settings and arrays, whose order a dump doesn't have."""
    return sorted(columns(data))


SECTIONS = {"mounts": ("mount result:", plain), "cmdline": ("cat /proc/cmdline", plain),
            "swaps": ("cat /proc/swaps:", columns), "mdstat": ("cat /proc/mdstat:", plain),
            "partitions": ("cat /proc/partitions:", columns), "df": ("df result:", columns),
            "df_inodes": ("df -i result:", columns), "fdisk": ("Full fdisk info", columns)}


def sections(data):
    """The parts of Mondo's log that count.  Each begins with a title, and a
    line of dashes ends it; `mount`'s ends at the file that is shown next."""
    lines, out = text(data).split("\n"), {}
    for name, (title, _) in SECTIONS.items():
        for i, l in enumerate(lines[:-1]):
            if l.removeprefix("INFO: ") == title and re.fullmatch("-{10,}", lines[i + 1]):
                end = i + 2
                while end < len(lines) and not re.match("-{10,}$|No (pseudo )?file /", lines[end]):
                    end += 1
                out["log " + name] = "\n".join(lines[i + 2:end]).encode("utf-8", "surrogateescape")
                break
    return out


def typed(sections):
    """`df -i` has no types: the one that `df` has for the same mount before each row."""
    kinds = {}
    for l in columns(sections.get("log df", b"")):
        f = l.split(" ", 6)
        if len(f) == 7:
            kinds[f[0], f[6]] = f[1]
    rows = []
    for l in columns(sections.get("log df_inodes", b"")):
        f = l.split(" ", 5)
        rows.append(f"{kinds.get((f[0], f[-1]), '?')} {l}" if len(f) == 6 else l)
    if rows:
        sections["log df_inodes"] = "\n".join(rows).encode("utf-8", "surrogateescape")
    return sections


def options(lines):
    """The options of a mount in one order: a dump has the file system's own
    apart from the mount's."""
    out = []
    for l in lines:
        m = re.fullmatch(r"(.* type \S+ \()(.*)\)", l)
        out.append(m[1] + ",".join(sorted(m[2].split(","))) + ")" if m else l)
    return sorted(out)


def members(lines, why):
    """The members of an array without the numbers that md gives them."""
    out = []
    for l in lines:
        if re.match(r"md\S* :", l):
            new = re.sub(r"\[\d+\]", "[…]", l)
            head, _, rest = new.partition(" : ")
            words = rest.split()
            l = head + " : " + " ".join(sorted(words))
            why["a dump doesn't have md's own numbers of the members, nor their order"] = 1
        out.append(l.rstrip())
    return out


def blocks(lines):
    """fdisk's: one for each disk, without those that aren't in the machine."""
    out, block = [], []
    for l in [*lines, "Disk /dev/end:"]:
        if l.startswith("Disk /dev/") and block:
            if not re.match(rf"Disk /dev/{NO_DISK}:", block[0]):
                out += [x for x in block if x]
            block = []
        block.append(l)
    return out


def grub(data):
    """What make.py takes from the dump of a grub.cfg: the rest is a template."""
    t = text(data)
    out = {f"insmod {m}" for m in re.findall(r"^\s*insmod (\S+)", t, re.M)}
    # Each with the command it is for: `search`, `linux`, `cryptomount`.
    for line in t.replace("submenu", "menuentry").split("\n"):
        out |= {f"{line.split()[0]} {u}" for u in UUID.findall(line)}
    out |= {f"lang {l}" for l in re.findall(r"^\s*set lang=(\S+)", t, re.M)}
    out |= {f"kernel {k}" for k in re.findall(r"^\s*linux(?:efi)?\s+(?:\S*/)?(\S+)", t, re.M)}
    return sorted(out)


def lvm(data):
    """The values of LVM's text; its comments and its times are of one day."""
    keys = ("id|extent_size|dev_size|pe_start|pe_count|start_extent|extent_count|type|stripe_count"
            "|stripe_size|status|flags|max_lv|max_pv|segment_count|format")
    values = re.findall(rf"^\s*({keys}) = (.*?)\s*(?:#.*)?$", text(data), re.M)
    return [f"{k} = {re.sub(r'\\s+', ' ', v)}" for k, v in values]


def mbr(data):
    """Its first 16 bytes, where GRUB's core is, and the disk's signature: a
    dump has no other."""
    return [data[:16].hex(), data[0x5C:0x65].hex(), data[440:444].hex()]


def as_is(data):
    return [repr(l) for l in text(data).split("\n")]


def utf16(data):
    return as_is(data.decode("utf-16-le", "replace").encode())


# By the name: how it is read.
FORMS = [
    ("records/tmp/mountlist.txt", "mountlist.txt", as_is),
    ("records/tmp/mondorestore.cfg", "mondorestore.cfg", plain),
    ("records/tmp/i-want-my-lvm", "i-want-my-lvm", as_is),
    ("records/etc/fstab", "fstab", fields),
    ("records/etc/raidtab", "raidtab", as_is),
    ("records/BOOTLOADER.MBR", "BOOTLOADER.MBR", mbr),
    ("files/etc/fstab", "fstab", fields),
    ("files/etc/raidtab", "raidtab", as_is),
    ("files/usr/lib/os-release", "os-release", in_force),
    ("files/etc/hostname", "hostname", as_is),
    ("files/etc/crypttab", "crypttab", columns),
    ("files/etc/mdadm.conf", "mdadm.conf", in_any_order),
    ("files/etc/mdadm/mdadm.conf", "mdadm.conf", in_any_order),
    ("files/etc/default/grub", "default/grub", in_force),
    ("files/etc/initramfs-tools/conf.d/resume", "resume", settings),
    ("files/etc/kernel/cmdline", "kernel/cmdline", columns),
    ("files/etc/selinux/config", "selinux/config", in_force),
    ("files/etc/lvm/devices/system.devices", "system.devices", plain),
    ("files/boot/grub/grub.cfg", "grub.cfg", grub),
    ("files/boot/grub2/grub.cfg", "grub.cfg", grub),
    ("files/boot/grub/grubenv", "grubenv", env_block),
    ("files/boot/grub2/grubenv", "grubenv", env_block),
    ("odd", "odd", plain),
]


def forms(name):
    for path, record, form in FORMS:
        if name == path:
            return record, form
    if name.startswith("files/etc/lvm/backup/"):
        return "lvm backup", lvm
    if name.startswith("files/boot/loader/entries/"):
        return "loader entry", columns
    on_esp = re.fullmatch(r"files/(?:.+/)?EFI/[^/]+/(grub\.cfg|bootx64\.csv)", name, re.I)
    if on_esp:
        return ("ESP's grub.cfg", as_is) if on_esp[1].lower() == "grub.cfg" else ("BOOTX64.CSV", utf16)
    return None, None


DROP_INS = "files/etc/default/grub.d/"


def with_drop_ins(files):
    """FILES with what GRUB reads after /etc/default/grub at the end of that one."""
    files = dict(files)
    main = "files/etc/default/grub"
    for name in sorted(n for n in files if n.startswith(DROP_INS)):
        files[main] = files.get(main, b"") + b"\n" + files.pop(name)
    return files


def read(top):
    """All files below TOP by their names."""
    out = {}
    for d, _, names in os.walk(top):
        for n in names:
            path = os.path.join(d, n)
            with open(path, "rb") as f:
                out[os.path.relpath(path, top)] = f.read()
    return out


# ---- the comparison --------------------------------------------------------

def difference(real, model):
    """The lines that only one of them has; if there are none, whether they are
    in the same order."""
    left, new = list(model), []
    for l in real:
        if l in left:
            left.remove(l)
        else:
            new.append(l)
    if new or left:
        return [f"real:  {l}" for l in new] + [f"model: {l}" for l in left]
    return [] if real == model else ["the same lines in another order"]


def remarks(data):
    """The other lines of the log that `layout` reads, from the word that counts on."""
    lines = (re.search(r"(?:in|ex)clude_paths (?:is now|=) '.*|Excluding paths = '.*"
                       "|Excluding .* from mountlist.*", l) for l in plain(data))
    # Six letters by mkstemp in the names of Mondo's own directories.
    return [re.sub(r"(/mondo\.(?:tmp|scratch)\.)\w{6}(?=\|)", r"\1…", m[0]) for m in lines if m]


def numbers(data):
    """`below` and `bigs`: how many, by the directory."""
    return {d: int(n) for n, _, d in (l.partition(" ") for l in plain(data) if l)}


# The directories that are counted by themselves without being file systems.
OWN = ["/", "/usr", "/etc", "/var"]


def counted(real, model, dump, why):
    """`below`: how many files there are.  A dump has the inodes of each file system,
    so those must fit exactly; but of / it has those in the superblock, which is old
    while the system runs, and nothing tells how they are shared out."""
    a, b = numbers(real), numbers(model)
    mounts = {m["target"]: m["fstype"] for m in dump["storage"]["mounts"]}
    out = []
    for d in sorted(a.keys() | b.keys()):
        if d in OWN and (d == "/" or d not in mounts):
            continue
        kind = mounts.get(d, "")
        if kind and not re.fullmatch("ext[234]|xfs|vfat", kind):
            why[f"a dump doesn't say how many files {kind} has"] = 1
        elif a.get(d) != b.get(d):
            out += [f"real:  {a.get(d)} files below {d}", f"model: {b.get(d)} files below {d}"]
    here = [d for d in OWN if d == "/" or d not in mounts]
    x, y = (sum(n.get(d, 0) for d in here) for n in (a, b))
    if not re.fullmatch("ext[234]|xfs", mounts.get("/", "")):
        why[f"a dump doesn't say how many files {mounts.get('/')} has"] = 1
    elif not x / 2 <= y <= x * 2:
        out += [f"real:  {x} files in the file system of /", f"model: {y} files in the file system of /"]
    else:
        why["a dump has an old number of inodes for /, so that the files there are only the same"
            " to a factor of two, and nothing of how many each directory has"] = 1
    return out


def big_ones(real, model, dump, why):
    """`bigs`: a dump lists the files in /boot, and no others."""
    a, b = numbers(real), numbers(model)
    mounts = {m["target"] for m in dump["storage"]["mounts"]}
    out = []
    for d in sorted(a.keys() | b.keys()):
        x, y = a.get(d, 0), b.get(d, 0)
        if d in OWN and x > y:
            why["a dump lists the big files of /boot alone"] = 1
        elif x != y:
            out += [f"real:  {x} big files below {d}", f"model: {y} big files below {d}"]
    return out


def compare(real, model, dump):
    """REAL and MODEL are files by their names.  The result: record, the
    lines that differ (None: it isn't compared), and the reasons that were needed
    with their counts."""
    machine, out = Machine(dump), []
    drop_ins = sorted(n for n in real.keys() | model.keys() if n.startswith(DROP_INS))
    real, model = with_drop_ins(real), with_drop_ins(model)

    def one(name, record, a, b, sort=False, form=None):
        why = {}
        if record == "log mdstat":
            a, b = members(a, why), members(b, why)
        try:
            a, b = (take_out(record, x, machine, why) for x in (a, b))
        except Hidden as e:
            out.append((name, [str(e)], why))
            return
        if form:
            a, b = form(a), form(b)
        if sort:
            a, b = sorted(a), sorted(b)
        while a and a[-1] in ("", "''"):
            a.pop()
        while b and b[-1] in ("", "''"):
            b.pop()
        out.append((name, difference(a, b), why))

    for name in sorted({*real, *model, *drop_ins} - {"names", "loaders", "below", "bigs"}):
        record, form = forms(name)
        if not record:
            reason = next((why for of, why in SKIPPED if re.fullmatch(of, name)), None)
            new = ["neither FORMS nor SKIPPED in calibrate.py has it"]
            out.append((name, None, {reason: 1}) if reason else (name, new, {}))
            continue
        if name not in real or name not in model:
            who = "model" if name in model else "real"
            # An empty file and none are the same to `layout`.
            has = (real.get(name) or model.get(name) or b"").strip()
            if record == "grubenv":
                has = env_block(has)
            out.append((name, [f"{who}:  only there"] if has else [], {}))
            continue
        one(name, record, form(real[name]), form(model[name]))
        if record in PARTS:
            out[-1][2][PARTS[record]] = 1
    a, b = remarks(real["log"]), remarks(model["log"])
    told = [l.startswith("Excluding paths") for l in a]
    if not any(told):
        b = [l for l in b if not l.startswith("Excluding paths")]
    one("log remarks", "log remarks", a, b)
    if not any(told):
        out[-1][2]["cut.py left out the line `Excluding paths` until 2026-12-24"] = 1
    a, b = (typed(sections(x["log"])) for x in (real, model))
    for name in sorted(a.keys() | b.keys()):
        form = SECTIONS[name.removeprefix("log ")][1]
        x, y = form(a.get(name, b"")), form(b.get(name, b""))
        after = {"log mounts": options}.get(name)
        if name == "log fdisk":
            x, y = blocks(x), blocks(y)
        one(name, name, x, y, sort=name in ("log df", "log df_inodes"), form=after)
    why = {}
    try:
        names = [others(f["names"], dump, machine, why) for f in (real, model)]
        out.append(("names", difference(*map(sorted, names)), why))
    except Hidden as e:
        out.append(("names", [str(e)], why))
    loaders = [sorted(re.sub(r" [0-9a-f]{64} ", " ", l) for l in plain(f["loaders"]) if l)
               for f in (real, model)]
    one("loaders", "loaders", *loaders)
    # Mondo backs up what is in a mounted snap; a dump leaves those mounts out.
    images = re.findall(r" on (/.*) type squashfs \(", text(real["log"]))
    for name, how in (("below", counted), ("bigs", big_ones)):
        why = {}
        lines = plain(real[name])
        left = [l for l in lines if l.partition(" ")[2] not in images]
        if left != lines:
            why["a dump leaves out the images that are mounted: snaps"] = len(lines) - len(left)
        out.append((name, how("\n".join(left).encode(), model[name], dump, why), why))
    return out


def others(data, dump, machine, why):
    """The names without those that a dump doesn't list.  Kernels, their files
    and modules and all that is on the ESP are listed."""
    on_esp = {f["path"] for e in dump["boot"].get("esps") or []
              for f in ((e.get("contents") or {}).get("files") or [])}
    names = []
    for l in plain(data):
        where, _, name = l.partition(" ")
        if name:
            # Which set a file is in is Mondo's affair.
            names.append(("- " if where == "-" else "") + name)
    kernels = {m[1] for m in (re.search(r"boot/vmlinuz-(.+)", n) for n in names) if m}
    out = []
    for name in names:
        m = re.match(r"(?:- )?boot/(?:System\.map-|symvers-|\.vmlinuz-|initramfs-(?=.*(?:kdump|fallback)))"
                     r"(.+?)(?:kdump\.img|-fallback\.img|\.\wz|\.hmac|\.zst)?$", name)
        if m and m[1] in kernels:
            reason = "a dump has not all files of a kernel; the kernel itself is compared"
        elif re.match(r"(?:- )?boot/grub2?/", name) and not name.endswith("/grub.cfg"):
            reason = "a dump doesn't list GRUB's modules, fonts and languages"
            machine.guard("names", name)
        elif re.match(r"(?:- )?boot/memtest86\+", name):
            reason = MEMTEST
            machine.guard("names", name)
        elif name in DATABASES and name != DATABASE.get(dump["boot"].get("package_db")):
            reason = "a dump names one database of packages, and none before 2026-12-19"
        elif name.startswith("etc/default/grub.d/"):
            reason = "a dump has what these files set, not their names; what they set is compared"
            machine.guard("names", name)
        elif re.fullmatch(RELEASES, name):
            reason = RELEASE
        elif name in ("boot/efi", "boot/lost+found", "boot/loader", "boot/loader/entries",
                      "boot/grub", "boot/grub2") or \
                re.fullmatch(r"(?:boot/efi|efi|boot)/EFI(?:/[^/]+)?", name, re.I) or \
                any(("/" + p).startswith("/" + name.split("/", 2)[-1] + "/") for p in on_esp):
            reason = "a dump has no directories"
            if not any(n.startswith(name + "/") for n in names):
                machine.guard("names", name)
        else:
            out.append(name)
            continue
        why[reason] = why.get(reason, 0) + 1
    return out


# ---- a real backup ---------------------------------------------------------

def find(top, want):
    """The first path below TOP for which WANT says yes, the highest first."""
    level = [top]
    while level:
        for p in level:
            if want(p):
                return p
        level = [os.path.join(p, n) for p in level if os.path.isdir(p) and not os.path.islink(p)
                 for n in sorted(os.listdir(p))]
    return None


def named(top, *names):
    return find(top, lambda p: os.path.basename(p) in names)


def bsdtar(*args):
    subprocess.run(["bsdtar", *args], check=True)


def cut(top, out, scratch):
    """The backup in the directory TOP as a fixture in OUT."""
    if all(os.path.exists(os.path.join(top, n)) for n in ("records", "log", "dump.json")):
        shutil.copytree(top, out)
        return
    medium = find(top, lambda p: os.path.exists(os.path.join(p, "images/all.tar.gz")))
    if not medium:
        iso = find(top, lambda p: p.endswith(".iso"))
        if not iso:
            sys.exit(f"{top}: neither a medium nor an .iso")
        medium = os.path.join(scratch, "medium")
        os.makedirs(medium)
        bsdtar("-xf", iso, "-C", medium, "archives", "images")
    subprocess.run([sys.executable, "-I", CUT, medium, out], check=True)
    listed = find(top, lambda p: os.path.basename(p) in ("names", "names.gz") and os.path.isfile(p))
    if listed:
        facts(listed, os.path.dirname(listed), out)
    dump = named(top, "dump.json")
    if not dump:
        sys.exit(f"{top}: no dump.json")
    shutil.copy(dump, os.path.join(out, "dump.json"))


WANTED = re.compile("(boot|efi)/.+|(usr/)?lib/modules/[^/]+|etc/lvm/backup/[^/]+"
                    r"|etc/default/grub\.d/[^/]+\.cfg"
                    "|etc/cryptsetup-keys.d/.+|etc/initramfs-tools/conf.d/cryptroot"
                    "|crypto_keyfile.bin")


def facts(listed, top, out):
    """In place of what a backup of /etc alone has: all names of the system,
    and its small files, as they were read in the guest."""
    with (gzip.open if listed.endswith(".gz") else open)(listed, "rb") as f:
        rows = [l.split(" ", 2) for l in text(f.read()).split("\n") if l]
    if not rows or not all(len(r) == 3 and len(r[0]) == 1 and r[1].isdigit() for r in rows):
        sys.exit(f"{listed}: not lines of type, size and path, as `find -printf '%y %s %p\\n'` has")
    with open(CUT, encoding="utf-8") as f:
        source = f.read()
    # The lists of cut.py itself, so that there is only one of each.
    small, there = (re.search(rf'^{n} = """(.*?)"""', source, re.M | re.S)[1].split()
                    for n in ("SMALL", "THERE"))
    real = read(out)
    dirs = {l.split(" ", 1)[1].strip("/") for l in text(real["below"]).split("\n") if l}
    below, bigs, names = dict.fromkeys(dirs, 0), {}, []
    for kind, size, path in rows:
        name = path.strip("/")
        if not name or name == WORK.strip("/"):
            continue
        big = kind == "f" and int(size) // 1024 > BIG
        up = name
        while up:
            up = up.rpartition("/")[0]
            if up in dirs:
                below[up] += name != (up + "/lost+found").lstrip("/")
                if big:
                    bigs[up] = bigs.get(up, 0) + 1
                break
        if WANTED.fullmatch(name) or name in small + there:
            names.append(f"{'-' if big else 0} {name}\n")
    # find was told not to look at what the running system mounts there.  Mondo has the
    # directories by name, in every backup of a whole system.
    listed = {l.split(" ", 1)[1] for l in names}
    names += [f"0 {n}\n" for n in ("dev", "proc", "run", "sys", "tmp") if n + "\n" not in listed]
    put = {"names": "".join(sorted(names, key=lambda l: l.split(" ", 1)[1])),
           "below": "".join(f"{n} /{d}\n" for d, n in sorted(below.items())),
           "bigs": "".join(f"{n} /{d}\n" for d, n in sorted(bigs.items())),
           # `-I /etc` is so of this test alone: without it Mondo writes one line, with `/`.
           "log": re.sub("(include_paths = ').*'", r"\1/'", re.sub(
               r"^.*include_paths is now '.*\n", "", text(real["log"]), flags=re.M))}
    leafs = {n.split(" ", 1)[1].rstrip("\n") for n in names}
    kinds = {p.strip("/"): k for k, _, p in rows}
    odd = {f"{kinds[n]} {n}\n" for n in leafs if kinds.get(n) in ("l", "d")
           and (n in small or re.fullmatch("(boot/efi|efi|boot)/efi/.+", n, re.I))
           and not any(o.startswith(n + "/") for o in leafs)}
    put["odd"] = "".join(sorted(odd))
    # The medium's sets are those of /etc alone.
    os.remove(os.path.join(out, "room"))
    for name, data in put.items():
        with open(os.path.join(out, name), "wb") as f:
            f.write(data.encode("utf-8", "surrogateescape"))
    if os.path.isdir(os.path.join(top, "files")):
        # The files of /etc are on the medium too, and the same.
        medium = read(os.path.join(out, "files"))
        for name, data in read(os.path.join(top, "files")).items():
            if medium.get(name, data) != data:
                sys.exit(f"{name} isn't the same on the medium and in the guest")
        shutil.copytree(os.path.join(top, "files"), os.path.join(out, "files"), dirs_exist_ok=True)
        shutil.copy(os.path.join(top, "loaders"), os.path.join(out, "loaders"))


# What bko-holt's own dumps of the corpus have for it (holt/src/redact).
MACHINE_ID = "bd000000000040008000000000000001"


def blank(out):
    """The fixture in OUT without the machine-id of its guest, in the names of files
    too: Red Hat has it in those of its loader entries and its rescue kernel."""
    dump = os.path.join(out, "dump.json")
    with open(dump, encoding="utf-8") as f:
        own = (json.load(f).get("host") or {}).get("machine_id")
    if not own or own == MACHINE_ID:
        return
    for where, _, files in os.walk(out):
        for name in files:
            path = os.path.join(where, name)
            with open(path, "rb") as f:
                data = f.read()
            if own.encode() in data:
                with open(path, "wb") as f:
                    f.write(data.replace(own.encode(), MACHINE_ID.encode()))
            if own in name:
                os.rename(path, os.path.join(where, name.replace(own, MACHINE_ID)))
    names = os.path.join(out, "names")
    with open(names, encoding="utf-8", errors="surrogateescape") as f:
        lines = sorted(f, key=lambda l: l.split(" ", 1)[1])
    with open(names, "w", encoding="utf-8", errors="surrogateescape") as f:
        f.writelines(lines)


def model(name, dump, scratch, more=()):
    """make.py's records of the machine NAME."""
    out = tempfile.mkdtemp(dir=scratch)
    subprocess.run([sys.executable, "-I", MAKE, *more, out, name, dump], check=True)
    return read(os.path.join(out, name))


def show(name, result, real):
    bad = 0
    for record, lines, why in result:
        reasons = "; ".join(f"{r} ({n})" for r, n in why.items())
        if lines is None:
            print(f"{name}\t{record}\tnot compared: {'; '.join(why)}")
        elif lines:
            bad += 1
            print(f"{name}\t{record}\tDIFFERENT")
            for l in lines[:20]:
                print(f"\t{l[:200]}")
            if len(lines) > 20:
                print(f"\tand {len(lines) - 20} more")
        else:
            print(f"{name}\t{record}\tsame{' but for: ' + reasons if reasons else ''}")
    stops = text(real.get("stops", b""))
    if stops:
        print(f"{name}\tmake.py: Mondo wouldn't have made this backup: {stops.strip()}")
    return bad


def main(args):
    keep = note = None
    while args and args[0] in ("--keep", "--note"):
        if args[0] == "--keep":
            keep = args[1]
        else:
            note = args[1]
        args = args[2:]
    if not args:
        sys.exit(__doc__)
    worst = 0
    for top in args:
        name = os.path.basename(os.path.abspath(top))
        with tempfile.TemporaryDirectory(prefix="bko-calibrate-") as scratch:
            out = os.path.join(keep or scratch, name)
            cut(top, out, scratch)
            if keep:
                blank(out)
            real = read(out)
            with open(os.path.join(out, "dump.json"), encoding="utf-8") as f:
                dump = json.load(f)
            # Whether Mindi had its Perl tool can't be known beforehand.
            lvm_text = text(real.get("records/tmp/i-want-my-lvm", b""))
            more = ["--no-link-tool"] if "cannot find LV file" in lvm_text else []
            made = model(name, os.path.join(out, "dump.json"), scratch, more)
            bad = show(name, compare(real, made, dump), made)
        worst |= bool(bad)
        if note and not bad:
            with open(note, "r+", encoding="utf-8") as f:
                old = [l for l in f if l.split("\t")[0] != name]
                f.seek(0)
                f.writelines([*old, f"{name}\t{time.strftime('%Y-%m-%d')}\n"])
                f.truncate()
    return int(worst)


# ---- the test of all this --------------------------------------------------

def noise(real):
    """REAL, a model's records, with what a real backup has besides."""
    real = dict(real)
    log = text(real["log"])
    log = log.replace("mount result:\n-------------\n", "mount result:\n-------------\n"
                      "ramfs on /run/credentials/x type ramfs (ro,mode=700)\n", 1)
    rams = "".join(f"   1 {n:8} {16384:10} ram{n}\n" for n in range(16))
    log = re.sub(r"(cat /proc/partitions:\n-+\n.*?)(\n-{10})", lambda m: m[1] + "\n" + rams.rstrip()
                 + m[2], log, count=1, flags=re.S)
    log = re.sub(r"(Full fdisk info\n-+\n.*?)(\n-{10}|\Z)", lambda m: m[1]
                 + "\n\n\nDisk /dev/ram0: 16 MiB, 16777216 bytes, 32768 sectors\nUnits: x\n" + m[2],
                 log, count=1, flags=re.S)
    real["log"] = log.encode("utf-8", "surrogateescape")
    for name in ("records/etc/fstab", "files/etc/fstab"):
        real[name] = b"# a comment\n" + real[name].replace(b" ", b"\t")
    real["records/tmp/mondorestore.cfg"] = re.sub(
        rb"total-slices \d+", b"total-slices 77", real["records/tmp/mondorestore.cfg"])
    return real


def tenth(data, dirs):
    """`below` with a tenth of the files in each of DIRS."""
    return "".join(f"{n // 10 if d in dirs else n} {d}\n" for d, n in numbers(data).items()).encode()


# Faults that must be seen in every machine that has the record: its name, and what
# makes one.
FAULTS = [
    ("BOOTX64.CSV", lambda d: d.replace("shimx64".encode("utf-16-le"), "shimx65".encode("utf-16-le"))),
    ("ESP's grub.cfg", lambda d: d.replace(b"configfile $prefix", b"configfile $root")),
    ("kernel/cmdline", lambda d: d.replace(b"root=", b"boot=")),
    ("selinux/config", lambda d: d.replace(b"enforcing", b"disabled")),
    ("system.devices", lambda d: d.replace(b"IDTYPE=devname", b"IDTYPE=crypt_uuid")),
    ("default/grub", lambda d: d + b"\nGRUB_ENABLE_CRYPTODISK=maybe\n"),
    ("odd", lambda d: d + b"l boot/vmlinuz\n"),
    ("grub.cfg", lambda d: d + b"\ninsmod luks9\n"),
    ("grubenv", lambda d: d.replace(b"env_block=512", b"env_block=640")),
    ("lvm backup", lambda d: d.replace(b"extent_count = ", b"extent_count = 1")),
    ("BOOTLOADER.MBR", lambda d: b"\0" + d[1:]),
]


def self_test(dumps):
    """Noise is allowed; a UUID, a kernel or a size is not, wherever it is."""
    if not dumps:
        sys.exit("--self-test needs dumps\n" + __doc__)
    tried, seen = 0, set()
    for path in dumps:
        with open(path, encoding="utf-8") as f:
            dump = json.load(f)
        name = os.path.basename(os.path.dirname(os.path.abspath(path)))
        with tempfile.TemporaryDirectory(prefix="bko-calibrate-") as scratch:
            made = model(name, path, scratch)
        real = noise(made)
        for record, lines, _ in compare(real, made, dump):
            assert not lines, f"{name}: {record}: {lines[:3]}"
        machine = Machine(dump)

        def caught(file, new):
            return any(l for _, l, _ in compare({**real, file: new}, made, dump))

        first = tried
        assert caught("files/etc/new.conf", b"x"), f"{name}: a new record isn't seen"
        for file, data in real.items():
            for record, fault in FAULTS:
                if forms(file)[0] == record:
                    assert fault(data) != data, f"{name}: {record} hasn't got what is to be changed"
                    assert caught(file, fault(data)), f"{name}: {file} can be {record} with a fault"
                    seen.add(record)
        mounts = {m["target"]: m["fstype"] for m in dump["storage"]["mounts"]}
        n = numbers(real["below"])
        for dirs in [[d] for d in n if d not in OWN and n[d]] + [OWN]:
            if all(re.fullmatch("ext[234]|xfs|vfat", mounts.get(d, "ext4")) for d in dirs):
                less = tenth(real["below"], dirs)
                assert caught("below", less), f"{name}: {dirs} can have a tenth of the files"
                seen.add("below" if len(dirs) == 1 else "below /")
        # One big file more in /boot, or below any other mount point.
        big = numbers(real["bigs"])
        big["/boot"] = big.get("/boot", 0) + 1
        more = "".join(f"{n} {d}\n" for d, n in big.items()).encode()
        assert caught("bigs", more), f"{name}: /boot can have another number of big files"

        for file, data in real.items():
            record, _ = forms(file)
            if not record and file not in ("log", "loaders", "names"):
                continue
            found = [m.span() for m in UUID.finditer(text(data))] if file != "loaders" else []
            for k in machine.kernels:
                found += [m.span() for m in re.finditer(re.escape(k), text(data))]
            for n in machine.sizes:
                found += [m.span() for m in re.finditer(rf"(?<!\d){n}(?!\d)", text(data))]
            # A comment that make.py made up isn't compared, nor the other
            # copies of a line in a menu.
            t = text(data)
            for a, b in found:
                line = t[t.rfind("\n", 0, a) + 1:].split("\n")[0]
                if re.match("#|Units: |Disk /dev/ram", line):
                    continue
                # The version in a title and the like: `linux` has it.
                if record == "grub.cfg" and re.match(r"menuentry|\s*initrd", line):
                    continue
                if file == "log" and not any(line in text(s).split("\n")
                                             for s in sections(data).values()):
                    continue
                # In a made up dump the next number can be another file system's.
                last = next(c for c in "123456789" if t[a:b - 1] + c not in t)
                new = (t[:b - 1] + last + t[b:]).encode("utf-8", "surrogateescape")
                tried += 1
                assert caught(file, new), f"{name}: {file}: {line!r} can be {last!r} at the end"
        assert tried >= first + 10, f"{name}: {tried - first} changes"
    for entry in (*ALLOWED, *SKIPPED, *PARTS.items()):
        assert len(entry[-1]) > 10, entry
    missed = {"below", "below /", *(f[0] for f in FAULTS)} - seen
    print("no machine here has: " + ", ".join(sorted(missed)) if missed else "every kind of fault was tried")
    print(f"{len(dumps)} machines, {tried} changes, each seen")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--self-test"]:
        self_test(sys.argv[2:])
    else:
        sys.exit(main(sys.argv[1:]))
