#!/usr/bin/env python3
"""Cuts a fixture for `bko-mondo layout` out of one unpacked medium.

usage: python3 -I cut.py MEDIUM-DIR OUTPUT-DIR

It shares nothing with bko-mondo's own reader, so that the two can be
compared: bsdtar opens the sets, and the names are sorted out anew here.
What it writes is described in README.
"""
import fnmatch, gzip, hashlib, os, re, subprocess, sys

medium, out = sys.argv[1:]
arch = os.path.join(medium, "archives")
RECORDS = ["tmp/mondorestore.cfg", "tmp/mountlist.txt", "tmp/i-want-my-lvm",
           "etc/fstab", "etc/mke2fs.conf", "etc/raidtab", "BOOTLOADER.MBR"]
SMALL = """etc/fstab etc/os-release usr/lib/os-release etc/hostname etc/crypttab
    etc/mdadm.conf etc/mdadm/mdadm.conf etc/raidtab etc/default/grub
    etc/kernel/cmdline etc/selinux/config etc/initramfs-tools/conf.d/resume
    etc/lvm/devices/system.devices etc/mke2fs.conf boot/grub/grub.cfg
    boot/grub2/grub.cfg""".split()
THERE = """ostree etc/multipath.conf etc/zfs/zpool.cache usr/bin/dracut
    usr/lib/dracut/dracut-init.sh usr/sbin/mkinitramfs
    usr/share/initramfs-tools/hooks var/lib/dpkg/info/dracut.md5sums
    var/lib/dpkg/info/initramfs-tools.md5sums usr/lib64/ld-linux-x86-64.so.2
    usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2 usr/bin/pveversion
    data/freenas-v1.db usr/local/bin/truenas-grub.py etc/mx-version""".split()
TITLES = ["mount result:", "cat /proc/cmdline", "cat /proc/swaps:",
          "cat /proc/mdstat:", "cat /proc/partitions:", "df result:",
          "df -i result:", "Full fdisk info"]


def put(name, data):
    path = os.path.join(out, name)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(data)


def tar(args, **more):
    return subprocess.run(["bsdtar", *args], capture_output=True, **more).stdout


# The records.
records = os.path.join(medium, "images/all.tar.gz")
there = tar(["-tf", records]).decode().split("\n")
for r in RECORDS:
    if "./" + r in there:
        put("records/" + r, tar(["-xOf", records, "./" + r]))

with open(os.path.join(arch, "SERIAL-STRING"), "rb") as f:
    put("serial", f.read())

# The log: the sections, with three lines around them, and the odd ones.
with open(os.path.join(arch, "0.mondoarchive.log"), "rb") as f:
    raw = f.read()
log = gzip.decompress(raw) if raw[:2] == b"\x1f\x8b" else raw
lines = log.decode("utf-8", "surrogateescape").split("\n")
keep = set()
for i, line in enumerate(lines[:-1]):
    if re.search(r"(in|ex)clude_paths (is now|=) '|Excluding .* from mountlist", line):
        keep.add(i)
    if re.sub("^INFO: ", "", line) in TITLES and re.fullmatch("-{10,}", lines[i + 1]):
        end = i + 2
        while not re.match("-{10,}$|No (pseudo )?file /", lines[end]):
            end += 1
        keep.update(range(max(i - 3, 0), end + 3))
cut = "".join(lines[i] + "\n" for i in sorted(keep))
put("log", cut.encode("utf-8", "surrogateescape"))

# The names.
sets = sorted(int(n[9:]) for n in os.listdir(arch) if re.fullmatch(r"filelist\.\d+", n))
names = []
for n in sets:
    with open(os.path.join(arch, "filelist.%d" % n), "rb") as f:
        text = f.read().decode("utf-8", "surrogateescape")
    names += [(l.removeprefix("/"), n) for l in text.removesuffix("\n").split("\n")]
for s in sorted(os.listdir(arch)):
    if fnmatch.fnmatch(s, "slice-*.00000.dat"):
        with open(os.path.join(arch, s), "rb") as f:
            name = f.read(512).split(b"\0")[0].decode()
        if not name.startswith("/dev/"):
            names.append((name.removeprefix("/"), None))
WANTED = re.compile("(boot|efi)/.+|(usr/)?lib/modules/[^/]+|etc/lvm/backup/[^/]+"
                    r"|etc/default/grub\.d/[^/]+\.cfg"
                    "|etc/cryptsetup-keys.d/.+|etc/initramfs-tools/conf.d/cryptroot"
                    "|crypto_keyfile.bin")
kept = {n: s for n, s in names if WANTED.fullmatch(n) or n in SMALL + THERE}
put("names", "".join(f"{'-' if s is None else s} {n}\n" for n, s in sorted(kept.items())).encode())

# How many are below each directory, for the deepest: all, and the big files.
fstab = tar(["-xOf", records, "./etc/fstab"]).decode().split("\n")
dirs = {"", "usr", "etc", "var"}
dirs |= {f[1].strip("/") for f in map(str.split, fstab)
         if len(f) > 2 and f[0][0] != "#" and f[1][0] == "/"}
# And of what was mounted by hand, from the log.
start = [re.sub("^INFO: ", "", l) for l in lines].index("mount result:") + 2
for line in lines[start:]:
    if re.match("-{10,}$|No (pseudo )?file /", line):
        break
    if m := re.fullmatch(r"(?:/dev/|//|[^/]\S*:/)\S* on (/.*) type \S+ \(.*\)", line):
        dirs.add(m[1].strip("/"))
below, bigs = dict.fromkeys(dirs, 0), {}
for n, s in names:
    up = n
    while up:
        up = up.rpartition("/")[0]
        if up in dirs:
            below[up] += n != (up + "/lost+found").lstrip("/")
            if s is None:
                bigs[up] = bigs.get(up, 0) + 1
            break
for file, counts in ("below", below), ("bigs", bigs):
    put(file, "".join(f"{c} /{d}\n" for d, c in sorted(counts.items())).encode())


def member(name):
    """The type letter of NAME in its set, and its data."""
    n = kept[name]
    path, = (os.path.join(arch, a) for a in os.listdir(arch)
             if re.match(r"%d\.(afio|star)" % n, a))
    # afio leaves the first slash out and packs each file by itself.
    for inside in ("/" + name, name, name + ".z"):
        row = tar(["-tvf", path, inside]).decode("utf-8", "replace")
        if row:
            data = tar(["-xOf", path, inside])
            return row[0], gzip.decompress(data) if inside.endswith(".z") else data
    return None, b""


odd, loaders = [], []
for n in sorted(k for k, s in kept.items() if s is not None):
    esp = re.fullmatch("(?:boot/efi|efi|boot)/efi/.+", n, re.I)
    small = (n in SMALL or re.fullmatch(r"etc/lvm/backup/[^/]+", n)
             or re.fullmatch(r"etc/default/grub\.d/[^/]+\.cfg", n)
             or re.fullmatch(r"boot/loader/entries/[^/]+\.conf", n)
             or esp and re.fullmatch(r".*/efi/[^/]+/(bootx64\.csv|grub\.cfg)", n, re.I))
    loader = esp and re.fullmatch(r".*/((shim|grub)[^/]*\.efi|bootx64\.efi|bootmgfw\.efi)", n, re.I)
    leaf = esp and not any(k.startswith(n + "/") for k in kept)
    if small or loader or leaf:
        kind, data = member(n)
        if kind != "-":
            odd.append(f"{kind} {n}\n")
        elif small:
            put("files/" + n, data)
        elif loader:
            loaders.append(f"{len(data)} {hashlib.sha256(data).hexdigest()} {n}\n")
put("odd", "".join(odd).encode())
put("loaders", "".join(loaders).encode())
