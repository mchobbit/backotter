"""GuestTest2's judge (contract 1.3, 2.1): what a guest's hook output, logs and rules mean.
No I/O: every function takes text and dicts, so the judge is a key input and unit-testable.

    parse_sections(text)           a hook's output as Sections (=== file PATH, === cmd NAME, === end)
    check_hook(text, required)     (ok, why): empty, cut off, or a section missing
    required_image(checks), required_after(checks)
    judge_image(sec, checks, policy, updates)    {need: Need}: step 2, S-*, L-*, K-*, free space, #20
    after_lines(sec, checks, steps)              {need: [line] or None (SKIP)}, step 3's readings
    judge_after(before, after, checks, classed, steps)   {need: Need}: standing lines LIMIT, new ones FAIL
    merge_gate(before, after, checks, classed, hooks_ok, hook_why, steps)   (ok, why, new lines)
    new_guest_needs(sec, checks), probe_need(sec)    step 4
    normalize(line), known_filter(known, pm), sweep_lines(...)    step 5, the log sweep (host: every guest)
    apply_limits(needs, standing, classed)       LIMIT or LIMIT-NEW, line by line
    verdict_of(needs, harness_why)               (verdict, class, to_class_only)
    match_flake(guest, tail, flakes)             only vm-update's failure tail
    grade(...)                                   step 6
"""

import fnmatch
import functools
import json
import re

END = "=== end"
HEAD = re.compile(r"=== (file|cmd) (.+)\Z")
IMAGE_NEEDS = ("image:sources", "image:loader", "image:zfs-cache", "image:free", "image:kernels")
AFTER_NEEDS = ("after:boot-state", "after:failed-units", "after:fstab", "after:shadow", "after:newest-kernel")
NEW_NEEDS = ("new:firmware", "new:ssh", "new:restic", "new:rustic", "new:smoke")
KERNELS_MAX = {"K-deb": 3, "K-fed": 5, "K-ostree": 2, "K-pac": 2, "K-apk": 3, "K-void": 2, "K-moss": 3, "K-nix": 3, "K-fbsd": 3,
               "K-nbsd": 3, "K-obsd": 4, "K-dfly": 3, "K-ill": 4, "K-haiku": 2, "K-alpbsd": 3,
               "K-gentoo": 3, "K-anduinos": 3, "K-pve": 3, "K-pika": 3, "K-cbm": 3,
               "K-slackware": 2, "K-sdbu": 3, "K-mga": 2, "K-pclos": 2, "K-uki": 2}
NO_RULE = "no rule for it"
# K-pve (Proxmox VE, proxmox.md): Debian's /boot/vmlinuz-K, every one Proxmox's own (K-pve).
NOT_PVE = "a kernel that isn't Proxmox's (vmlinuz-K-pve)"
# K-abroot (Vanilla OS, vanillaos.md V5): check-image.sh lists "LABEL vmlinuz-K" for each kernel
# in the init LV's LABEL/ (one directory a root), "LABEL none" for a root with none.  Both roots
# boot, so each needs one; an upgrade writes the other root's afresh, so a root holds a few at most.
ABROOT_KERNELS_PER_ROOT = 2
ABROOT_ROOTS = "the init LV holds no directory for one of the two roots"
ABROOT_NOT_DEFAULT = "the booted root isn't the one the master grub.cfg's default boots"
# K-steamos (SteamOS 3, steamos.md): check-image.sh lists "SLOT vmlinuz-K" for the kernel in each
# slot's rootfs's /boot ("no-initrd" without its initramfs-K.img, "SLOT none" for a rootfs with
# none).  Both slots boot, each image has one.  check-after.sh: the booted slot's modules, the
# slot booted and its build, and the one that boots next, which must be it; an update's step
# names the slot and the build it wrote.
STEAMOS_KERNELS_PER_SLOT = 1
STEAMOS_SLOTS = "a slot's rootfs can't be read"
STEAMOS_NO_INITRD = "a kernel without its initramfs-K.img in the slot's /boot"
STEAMOS_NOT_SELECTED = "the booted slot isn't the one the boot records choose"
STEAMOS_STEP = re.compile(r"SteamOS: slot ([AB]) rewritten with (\S+);")
STEAMOS_NOT_UPDATED = "the booted slot and build aren't the update's"
# K-anduinos: check-image.sh marks a /boot/vmlinuz-K without dracut's /boot/initrd.img-K (the
# name Debian's dracut.conf.d gives it, which GRUB's 10_linux looks for).
NO_INITRD_MARK = "no-initrd"
NO_INITRD = "a kernel without its dracut image /boot/initrd.img-K"
# K-pika (PikaOS, pikaos.md): Debian's /boot/vmlinuz-K (kernel-pika), each with booster's
# /boot/booster.img-K; check-image.sh marks one without it.  The update keeps the newest two.
NO_BOOSTER_MARK = "no-booster"
NO_BOOSTER = "a kernel without its booster image /boot/booster.img-K"
# K-mga (Mageia, mageia.md): /boot/vmlinuz-K, each with its /boot/initrd-K.img (no-initrd), and
# the links /boot/vmlinuz and /boot/initrd.img (check-image.sh's "link NAME TARGET"), which
# installkernel points at the newest.  remove-old-kernels -n 2 keeps two.
MGA_NO_INITRD = "a kernel without its initrd /boot/initrd-K.img"
MGA_LINK = "/boot/%s doesn't link to the newest kernel's file"
# K-cbm (Solus, solus.md): clr-boot-manager keeps the running, the newest and the last-booted
# kernel, /usr/lib64/kernel/com.solus-project.TYPE.VER-REL, each with the initrd-NAME its package
# ships; check-image.sh marks one without it (no-initrd).  uname -r gives it as VER-REL.TYPE.
CBM_KERNEL = re.compile(r"com\.solus-project\.([^.]+)\.(.+)\Z")
CBM_NO_INITRD = "a kernel without its initrd /usr/lib64/kernel/initrd-com.solus-project.K"
CBM_NOT_INSTALLED = "the running kernel isn't in /usr/lib64/kernel"
# K-sdbu (Aeon, aeon.md): sdbootutil copies each kernel of a snapshot to the ESP's TOKEN/KVER/
# (linux-HASH, initrd-HASH) and boots it from there; /boot has no vmlinuz.  check-image.sh lists
# the running snapshot's /usr/lib/modules/KVER/ that hold a vmlinuz, marking one without its ESP
# copy (no-esp).  zypper's multiversion.kernels keeps latest, latest-1 and running.
NO_ESP_MARK = "no-esp"
NO_ESP = "a kernel without its copy on the ESP (ESP/TOKEN/KVER/linux-*)"
# K-snapcore (Ubuntu Core, ubuntu-core.md U4): the kernels are modeenv's current_kernels
# (pc-kernel_REV.snap), each extracted to ubuntu-boot's EFI/ubuntu/K/kernel.efi, and the run GRUB
# boots EFI/ubuntu/kernel.efi, a link to one of them.  check-image.sh lists "kernel K" (or "kernel
# K no-kernel-efi") and "link K" ("link none"); check-after.sh "installed K" for each current
# kernel, "link K", "booted K" (the kernel snap's current revision) and "status S" (the run
# grubenv's kernel_status, "-" when empty).  One current kernel, two while a new one is on trial.
SNAPCORE_KERNELS_MAX = 2
SNAPCORE_NO_EFI = "a current kernel without its kernel.efi on ubuntu-boot"
SNAPCORE_LINK = "ubuntu-boot's EFI/ubuntu/kernel.efi isn't a link to a current kernel's"
SNAPCORE_NOT_CURRENT = "the booted kernel snap isn't one of modeenv's current_kernels"
SNAPCORE_TRYING = "a kernel refresh hasn't settled: two current kernels, or the run grubenv's kernel_status set"
# K-uki (KDE Linux, kde-linux.md; GNOME OS, gnome-os.md): systemd-sysupdate's versions, each an OS
# image and the UKI on the ESP (EFI/Linux) that boots it.  check-image.sh lists "uki NAME OSREL"
# (OSREL: its .osrel's IMAGE_VERSION), "version JSON" (systemd-sysupdate's own: its "contents"
# are the version's files and partitions, whatever the transfers make them) and "part TYPE PATH"
# (blkid's TYPE of each of those partitions, "-" for none).  Each UKI must be a version's, with
# that version in its .osrel, and each version must have its UKI and its image: a file that is
# neither the UKI nor a chunk index (.caibx) nor a system or configuration extension (KDE Linux),
# or a pair of partitions, a dm-verity hash partition (UKI_VERITY) and the filesystem it hashes
# (GNOME OS: usr-verity and usr; either alone, or one blkid finds nothing in, is no image).  No
# more than InstancesMax (2: the guests' own sysupdate.d).
# check-after.sh lists "booted V", "installed V" and "uki-of-V NAME": the newest is booted, its
# UKI blessed (no boot counter in the name).
UKI_NO_IMAGE = "a UKI whose version has no OS image"
UKI_STRAY = "a UKI on the ESP that no installed version has"
UKI_OSREL = "a UKI whose .osrel isn't its version's"
UKI_MISSING = "an installed version with no UKI on the ESP"
UKI_UNFINISHED = "an update cut off: a version only partly downloaded or not installed yet"
UKI_NOT_NEWEST = "the booted version isn't the newest installed"
UKI_UNBLESSED = "the booted version's UKI still has a boot counter"
UKI_COUNTER = re.compile(r"\+\d+(-\d+)?\.efi\Z")
UKI_VERITY = "DM_verity_hash"      # libblkid's name for a dm-verity hash partition's superblock
UKI_EXTENSION = re.compile(r"/(extensions|confexts|portables)/")
# K-tinyhat (Tiny Hat, tinyhat.md): one kernel, TINYHAT's boot/vmlinuz (p2: the image's, no package
# of the root's), with boot/initramfs.img beside it, and its modules only in the squashfs
# (/usr/lib/modules/V).  check-image.sh lists "kernel V [no-initrd] [no-modules]" ("kernel none":
# p2 or its kernel unreadable); check-after.sh "running R", "boot V" ("boot none") and "installed
# M" for each modules directory.  A release replaces all three at once (a rebuild: vm-update
# refuses tinyhat64), so the running kernel must be TINYHAT's, with its modules.
TINYHAT_UNREAD = "TINYHAT's boot/vmlinuz can't be read"
TINYHAT_NO_INITRD = "no boot/initramfs.img beside TINYHAT's boot/vmlinuz"
TINYHAT_NO_MODULES = "TINYHAT's kernel has no modules in the squashfs (/usr/lib/modules/V)"
TINYHAT_NOT_BOOT = "the running kernel isn't TINYHAT's boot/vmlinuz"
# K-slackware (Slackware, slackware.md): /boot/vmlinuz-TYPE-VERSION (huge or generic: upgradepkg
# replaces a kernel package in place, so one of each at most), and the one the loader boots must
# be the newest: LILO's /boot/map written after it (the map holds the kernel's sectors), or
# ELILO's EFI/Slackware copy byte-identical to it.
SLACK_KERNEL = re.compile(r"vmlinuz-(?:huge|generic)-(.+)\Z")
SLACK_MAP_STALE = "LILO's /boot/map is older than the newest kernel: lilo wasn't run after it"
SLACK_ESP_STALE = "ELILO's EFI/Slackware kernel isn't the newest /boot kernel"
SLACK_ESP_MISSING = "an image= of EFI/Slackware/elilo.conf isn't on the ESP"
SLACK_NO_LOADER = "neither LILO's /boot/map nor an ELILO kernel on the ESP"
# K-pclos (PCLinuxOS, pclinuxos.md): /boot/vmlinuz-K, each with the /boot/initrd-K.img that mkinitrd
# (its init nash runs) or dracut made; check-image.sh marks one without (no-initrd, unknown-maker).
# Each kernel version is a package of its own name, so in-guest.sh removes those beyond the newest
# two.  That GRUB's default is the newest one's is L-grub's (GRUB_DEFAULT=saved: grubenv's saved_entry).
UNKNOWN_MAKER_MARK = "unknown-maker"
PCLOS_NO_INITRD = "a kernel without its image /boot/initrd-K.img"
PCLOS_UNKNOWN_MAKER = "a kernel whose /boot/initrd-K.img is neither mkinitrd's nor dracut's"
U0 = "not updated yet (u0): frozen by its builder"


class Need:
    """One need's result: V (PASS FAIL LIMIT SKIP), WHY (a SKIP's reason, a PASS's note), LINES
    (what failed, one finding a line, stable between runs: limits.json classes by line)."""

    def __init__(self, v, why=None, lines=None, standing=None, new=None):
        self.v, self.why, self.lines = v, why, list(lines or [])
        self.standing, self.new = list(standing or []), list(new or [])

    def __repr__(self):
        return f"Need({self.v}, {self.why!r}, {self.lines!r})"


def skip(why):
    return Need("SKIP", why)


def verdict_lines(lines, note=None):
    return Need("FAIL", None, lines) if lines else Need("PASS", note)


# --- hook output ---------------------------------------------------------------------------

class Sections:
    """A hook's output.  .ended: it reached === end.  .file(PATH) the lines of a file that
    was there, or None; .glob(PATTERN) {path: lines}; .cmd(NAME) a command's lines, or None."""

    def __init__(self):
        self.files, self.cmds = {}, {}
        self.ended, self.empty = False, True

    def file(self, path):
        return self.files.get(path)

    def text(self, path):
        x = self.files.get(path)
        return None if x is None else "\n".join(x)

    def glob(self, pattern):
        return {p: v for p, v in self.files.items() if fnmatch.fnmatchcase(p, pattern)}

    def first(self, *paths):
        for p in paths:
            if p in self.files:
                return p
        return None

    def cmd(self, name):
        return self.cmds.get(name)


def parse_sections(text):
    s = Sections()
    cur = None
    for raw in (text or "").splitlines():
        line = raw.rstrip("\r")
        if line.strip():
            s.empty = False
        if line == END:
            s.ended = True
            cur = None
            continue
        m = HEAD.match(line)
        if m:
            s.ended = False   # output after an === end isn't the end
            cur = []
            (s.files if m.group(1) == "file" else s.cmds)[m.group(2)] = cur
            continue
        if cur is not None:
            cur.append(line)
    return s


def check_hook(text, required=()):
    """(True, None), or (False, why) for output that is empty, cut off or lacks a section."""
    s = parse_sections(text) if not isinstance(text, Sections) else text
    if s.empty:
        return False, "empty output"
    if not s.ended:
        return False, "cut off: no === end"
    miss = [n for n in required if n not in s.cmds]
    if miss:
        return False, "no section " + ", ".join(miss)
    return True, None


def rules_of(checks):
    return (checks or {}).get("rules") or {}


def required_image(checks):
    r = rules_of(checks)
    out = ["image-rules", "df"]
    if r.get("kernel") not in (None, "K-none"):
        out.append("kernels")
    if r.get("mounts") == "M-zfs":
        out += ["zfs-list", "zfs-list-cache"]
    return out


def required_after(checks):
    r = rules_of(checks)
    out = ["after-rules", "fstab-check", "mounts"]
    if r.get("boot") not in (None, "B-none"):
        out.append("boot-state")
    if r.get("kernel") not in (None, "K-none", "K-haiku"):
        out.append("kernel")
    return out


def _active(lines, comment="#"):
    return [x.strip() for x in lines or () if x.strip() and not x.strip().startswith(comment)]


def _os_release(sec):
    out = {}
    for x in sec.file("/etc/os-release") or ():
        k, eq, v = x.partition("=")
        if eq:
            out[k.strip()] = v.strip().strip("'\"")
    return out


# --- version order ---------------------------------------------------------------------------

def version_key(s):
    """A sort key: numbers as numbers, the rest as text ("6.1.0-54" is newer than "6.1.0-9")."""
    return [(1, int(t), "") if t.isdigit() else (0, 0, t) for t in re.findall(r"\d+|[A-Za-z]+", str(s))]


def newest(versions):
    return max(versions, key=version_key) if versions else None


UAPI_VALID = set("0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ~-^.")


def uapi_vercmp(a, b):
    """-1, 0 or 1: systemd's strverscmp_improved, the UAPI version format's order, by which
    systemd-boot sorts entries.  Characters outside [A-Za-z0-9~^.-] are dropped; "~" is older than
    anything, even the end; at an end the longer string is newer; a "-", "^" or "." where the
    other has none is older; a number beats letters and numbers compare as numbers; letters as bytes.
    (So "M-7.1.8-arch1-3-fallback.conf" is older than "M-7.1.8-arch1-3.conf".)"""
    cmp = lambda x, y: (x > y) - (x < y)
    i = j = 0
    while True:
        while i < len(a) and a[i] not in UAPI_VALID:
            i += 1
        while j < len(b) and b[j] not in UAPI_VALID:
            j += 1
        ca, cb = a[i:i + 1], b[j:j + 1]
        if ca == "~" or cb == "~":
            r = cmp(ca != "~", cb != "~")
            if r:
                return r
            i, j = i + 1, j + 1
            continue
        if not ca or not cb:
            return cmp(bool(ca), bool(cb))
        for sep in "-^.":
            if ca == sep or cb == sep:
                r = cmp(ca != sep, cb != sep)
                if r:
                    return r
                i, j = i + 1, j + 1
                break
        else:
            if ca.isdigit() or cb.isdigit():
                r = cmp(ca.isdigit(), cb.isdigit())
                if r:
                    return r
                ea, eb = i, j
                while ea < len(a) and a[ea].isdigit():
                    ea += 1
                while eb < len(b) and b[eb].isdigit():
                    eb += 1
                na, nb = int(a[i:ea]), int(b[j:eb])
                r = cmp(na, nb)
            else:
                ea, eb = i, j
                while ea < len(a) and a[ea].isalpha() and a[ea].isascii():
                    ea += 1
                while eb < len(b) and b[eb].isalpha() and b[eb].isascii():
                    eb += 1
                r = cmp(a[i:ea], b[j:eb])
            if r:
                return r
            i, j = ea, eb


# --- S-*: package sources (#19) ----------------------------------------------------------------

def _apt_entries(sec):
    """[(uri, suite)] of the enabled apt sources."""
    out = []
    for p, lines in sorted(sec.glob("/etc/apt/sources.list*").items()):
        if p.endswith(".sources"):
            stanza = {}
            for x in list(lines) + [""]:
                if not x.strip():
                    if stanza and stanza.get("enabled", "yes").lower() not in ("no", "false", "0") \
                            and "deb" in stanza.get("types", "deb").split():
                        out += [(u, s) for u in stanza.get("uris", "").split() for s in stanza.get("suites", "").split()]
                    stanza = {}
                    continue
                if x.startswith("#"):
                    continue
                k, c, v = x.partition(":")
                if c:
                    stanza[k.strip().lower()] = v.strip()
        else:
            for x in _active(lines):
                f = re.sub(r"\[[^\]]*\]", " ", x).split()
                if len(f) >= 3 and f[0] == "deb":
                    out.append((f[1], f[2]))
    return out


def s_apt(sec):
    e = _apt_entries(sec)
    if not e:
        return ["no enabled apt source"]
    out = []
    if any("snapshot.ubuntu.com" in u for u, _ in e):
        out.append("apt still points at snapshot.ubuntu.com")
    if all(u.startswith(("cdrom:", "file:")) for u, _ in e):
        out.append("apt has only the install DVD")
    elif not any(s.endswith("-security") or "/updates" in s for _, s in e):
        out.append("no -security suite in apt's sources")
    return out


def _ini(lines):
    """[(section, {key: value})] of an INI-style file."""
    out, cur = [], None
    for x in lines or ():
        x = x.strip()
        m = re.match(r"\[([^\]]+)\]", x)
        if m:
            cur = {}
            out.append((m.group(1), cur))
        elif cur is not None and "=" in x and not x.startswith("#"):
            k, _, v = x.partition("=")
            cur[k.strip()] = v.strip()
    return out


def s_dnf(sec):
    fed = sec.file("/etc/yum.repos.d/fedora-updates.repo")
    rocky = sec.glob("/etc/yum.repos.d/rocky*.repo")
    if fed is not None:
        u = dict(_ini(fed)).get("updates")
        return [] if u is not None and u.get("enabled") == "1" else ["Fedora's updates repository isn't enabled"]
    if rocky:
        out = []
        enabled = 0
        for lines in rocky.values():
            for _, kv in _ini(lines):
                if kv.get("enabled") == "1":
                    enabled += 1
                    if "dl.rockylinux.org/vault/" in kv.get("baseurl", ""):
                        out.append("an enabled Rocky repository is still the vault")
        if not enabled:
            out.append("no enabled Rocky repository")
        return sorted(set(out))
    return ["no Fedora or Rocky repository file"]


# S-dnf-pclos (PCLinuxOS, pclinuxos.md): dnf's reposdir is /etc/repo.d; default.repo's main
# repository (x86_64) on, its test and unstable ones off.  Nothing is signed (gpgcheck=0), so every
# repository that is on is read over https.  No apt-rpm sources: dnf took its place in 2026.
PCLOS_NO_REPO = "no /etc/repo.d/default.repo"
PCLOS_NO_MAIN = "PCLinuxOS's main repository (x86_64) isn't enabled"
PCLOS_TESTING = "a PCLinuxOS test or unstable repository is enabled"
PCLOS_NOT_HTTPS = "an enabled PCLinuxOS repository isn't read over https"
PCLOS_APT = "apt-rpm still has sources (/etc/apt/sources.list)"


def s_dnf_pclos(sec):
    if sec.file("/etc/repo.d/default.repo") is None:
        return [PCLOS_NO_REPO]
    on = [(name, kv) for lines in sec.glob("/etc/repo.d/*.repo").values() for name, kv in _ini(lines) if kv.get("enabled") == "1"]
    main = dict(_ini(sec.file("/etc/repo.d/default.repo"))).get("x86_64", {})
    out = [] if main.get("enabled") == "1" else [PCLOS_NO_MAIN]
    if any(name in ("test", "unstable") for name, _ in on):
        out.append(PCLOS_TESTING)
    if any(not kv.get("baseurl", "").startswith("https://") for _, kv in on):
        out.append(PCLOS_NOT_HTTPS)
    apt = dict(sec.glob("/etc/apt/sources.list"), **sec.glob("/etc/apt/sources.list.d/*.list"))
    if any(_active(lines) for lines in apt.values()):
        out.append(PCLOS_APT)
    return out


def _servers(sec, path):
    return [x.split("=", 1)[1].strip() for x in _active(sec.file(path)) if re.match(r"Server\s*=", x)]


def s_pac(sec):
    ident = _os_release(sec).get("ID", "")
    main = _servers(sec, "/etc/pacman.d/mirrorlist")
    out = []
    if not main:
        out.append("no Server in /etc/pacman.d/mirrorlist")
    if any("archive.archlinux.org" in x for x in main):
        out.append("pacman still points at archive.archlinux.org")
    if ident.startswith("artix") and main and not any("artix" in x for x in main):
        out.append("Artix's mirrorlist has no Artix mirror")
    if ident == "endeavouros" and not _servers(sec, "/etc/pacman.d/endeavouros-mirrorlist"):
        out.append("no Server in /etc/pacman.d/endeavouros-mirrorlist")
    if ident == "cachyos" and not _servers(sec, "/etc/pacman.d/cachyos-mirrorlist"):
        out.append("no Server in /etc/pacman.d/cachyos-mirrorlist")
    if ident == "garuda" and not _servers(sec, "/etc/pacman.d/chaotic-mirrorlist"):
        out.append("no Server in /etc/pacman.d/chaotic-mirrorlist")
    return out


def s_zyp(sec):
    urls = [kv.get("baseurl", "") for lines in sec.glob("/etc/zypp/repos.d/*.repo").values()
            for _, kv in _ini(lines) if kv.get("enabled", "1") == "1"]
    out = []
    if not urls:
        out.append("no enabled zypper repository")
    if any("download.opensuse.org/history/" in u for u in urls):
        out.append("a zypper repository is still openSUSE's history")
    if any(u.startswith(("cd:", "dvd:")) for u in urls):
        out.append("a zypper repository is the install DVD")
    return out


def s_moss(sec):
    fs = sec.glob("/etc/moss/repo.d/*.kdl")
    sm = sec.file("/etc/moss/system-model.kdl")
    if sm is not None:
        fs = dict(fs, **{"/etc/moss/system-model.kdl": sm})
    if not fs:
        return ["no moss repository file"]
    if any(re.match(r'\s*version\s+"tag/', x) for lines in fs.values() for x in lines):
        return ["a moss repository is still pinned at a tag"]
    return []


APK_TYPES = ("ndx", "v2", "v3")
APK_LIB_DIR = "/lib/apk/repositories.d/"


def apk_repositories(sec):
    """The repositories apk would use, as URLs: /etc/apk/repositories, then the repositories.d
    *.list files by name (apk-repositories(5), apk-tools 3), a name in /etc/apk/repositories.d
    hiding the same name in /lib/apk/repositories.d (Chimera's /usr/lib/apk/repositories.d, by its
    /lib -> usr/lib; apk reads no /usr/lib path itself, so neither does this).  Lines are "# comment",
    "set [-default] KEY=VALUE" and "[ndx|v2|v3] [@tag] URL [COMPONENT...]" (one URL per component,
    URL/COMPONENT); ${KEY} is expanded in values, URLs and components, an unknown one left as is.
    Tagged repositories count: the old rule counted every active line."""
    lists = {}
    for d in (APK_LIB_DIR, "/etc/apk/repositories.d/"):
        lists.update({p[len(d):]: v for p, v in sec.glob(d + "*.list").items() if "/" not in p[len(d):]})
    env = {}

    def expand(x):
        return re.sub(r"\$\{([A-Za-z][A-Za-z0-9_]*)\}", lambda m: env.get(m.group(1), m.group(0)), x)

    out = []
    for lines in [sec.file("/etc/apk/repositories") or []] + [lists[n] for n in sorted(lists)]:
        for x in _active(lines):
            w = x.split()
            if w[0] == "set":
                dflt = len(w) > 1 and w[1] == "-default"
                k, eq, v = " ".join(w[2 if dflt else 1:]).partition("=")
                if eq and not (dflt and k in env):
                    env[k] = expand(v)
                continue
            if w[0] in APK_TYPES:
                w = w[1:]
            if w and w[0].startswith("@"):
                w = w[1:]
            if not w:
                continue
            url = expand(w[0])
            out += [url.rstrip("/") + "/" + expand(c) for c in w[1:]] or [url]
    return out


def s_apk(sec):
    rep = apk_repositories(sec)
    if not rep:
        return ["no enabled apk repository"]
    osr = _os_release(sec)
    if osr.get("ID") == "alpine":
        m = re.match(r"(\d+\.\d+)", osr.get("VERSION_ID", ""))
        if m and not any(f"/v{m.group(1)}/" in x or "/edge/" in x for x in rep):
            return ["no apk repository of its branch"]
    return []


def s_xbps(sec):
    n = sum(1 for lines in list(sec.glob("/usr/share/xbps.d/*").values()) + list(sec.glob("/etc/xbps.d/*").values())
            for x in _active(lines) if x.startswith("repository="))
    return [] if n else ["no xbps repository"]


def s_portage(sec):
    """Gentoo: the binhost in binrepos.conf (gentoo.sh's guests take every package they can from it),
    make.conf's getbinpkg, and the gentoo repository's sync-uri (/etc/portage/repos.conf over the
    default in /usr/share/portage/config/repos.conf)."""
    out = []
    bins = [kv.get("sync-uri", "") for lines in list(sec.glob("/etc/portage/binrepos.conf/*").values())
            + [sec.file("/etc/portage/binrepos.conf") or []] for _, kv in _ini(lines)]
    if not any(u.startswith(("https://", "http://")) for u in bins):
        out.append("no binary package host in /etc/portage/binrepos.conf")
    feats = " ".join(x.split("=", 1)[1] for x in _active(sec.file("/etc/portage/make.conf")) if re.match(r"FEATURES\s*=", x))
    if "getbinpkg" not in re.findall(r"[-\w]+", feats):
        out.append("make.conf's FEATURES has no getbinpkg")
    repo = None
    for lines in [sec.file("/usr/share/portage/config/repos.conf") or []] + \
            [v for _, v in sorted(sec.glob("/etc/portage/repos.conf/*").items())] + [sec.file("/etc/portage/repos.conf") or []]:
        for name, kv in _ini(lines):
            if name == "gentoo" and kv.get("sync-uri"):
                repo = kv["sync-uri"]
    if not repo:
        out.append("no sync-uri for the gentoo repository")
    return out


def s_nix(sec):
    t = sec.text("/etc/nixos/configuration.nix")
    if t is None:
        return ["no /etc/nixos/configuration.nix"]
    if "channels.nixos.org" not in t:
        return ["nixPath isn't channels.nixos.org"]
    return []


def _pkg_repos(sec, patterns=("/etc/pkg/*.conf", "/usr/local/etc/pkg/repos/*.conf")):
    """{name: {url, enabled}} of FreeBSD-style pkg repository files, later files over earlier."""
    repos = {}
    for pat in patterns:
        for _, lines in sorted(sec.glob(pat).items()):
            text = "\n".join(x for x in lines if not x.strip().startswith("#"))
            text = re.sub(r"\$\{[^}]*\}", "X", text)   # the ${ABI} in a url isn't a block's end
            for m in re.finditer(r"([A-Za-z0-9_.-]+)\s*:\s*\{(.*?)\}", text, re.S):
                r = repos.setdefault(m.group(1), {})
                # UCL takes a url quoted or bare (DragonFly's df-latest.conf: `url : https://...,`)
                u = re.search(r'\burl\s*[:=]\s*(?:"([^"]*)"|([^\s",;}]+))', m.group(2))
                e = re.search(r"enabled\s*[:=]\s*\"?(yes|no|true|false)\"?", m.group(2), re.I)
                if u:
                    r["url"] = u.group(1) if u.group(1) is not None else u.group(2)
                if e:
                    r["enabled"] = e.group(1).lower() in ("yes", "true")
    return repos


def _enabled_repos(repos):
    return {k: v for k, v in repos.items() if v.get("enabled", True) and v.get("url")}


def s_fbsd(sec):
    en = _enabled_repos(_pkg_repos(sec))
    if not en:
        return ["no enabled pkg repository"]
    if (sec.cmd("pkgbase") or [""])[0:1] == ["yes"] and not any("base" in k.lower() for k in en):
        return ["a pkgbase system with no enabled base repository"]
    return []


def s_gbsd(sec):
    en = _enabled_repos(_pkg_repos(sec))
    if not any("ghostbsd" in (k + v.get("url", "")).lower() for k, v in en.items()):
        return ["no enabled GhostBSD pkg repository"]
    if not any("base" in k.lower() for k in en):
        return ["no enabled GhostBSD base repository"]
    return []


def s_hbsd(sec):
    return [] if any(re.match(r"dnsrec=.+", x) for x in _active(sec.file("/etc/hbsd-update.conf"))) \
        else ["no dnsrec in /etc/hbsd-update.conf"]


def s_nbsd(sec):
    out = []
    if not any(x.startswith("http") for x in _active(sec.file("/usr/pkg/etc/pkgin/repositories.conf"))):
        out.append("no pkgin repository")
    if not any(x.startswith("RELEASEDIR=") for x in _active(sec.file("/usr/pkg/etc/sysupgrade.conf"))):
        out.append("no RELEASEDIR in sysupgrade.conf")
    return out


def s_obsd(sec):
    return [] if any(x.startswith("http") for x in _active(sec.file("/etc/installurl"))) else ["no URL in /etc/installurl"]


def s_dfly(sec):
    en = _enabled_repos(_pkg_repos(sec, ("/usr/local/etc/pkg/repos/*.conf", "/etc/pkg/*.conf")))
    return [] if en else ["no enabled pkg repository"]


def s_ips(sec):
    return [] if any("http" in x for x in sec.cmd("pkg-publisher") or ()) else ["no IPS publisher with an origin"]


def s_haiku(sec):
    return [] if _active(sec.cmd("pkgman-repos")) else ["pkgman lists no repository"]


# S-eopkg (Solus, solus.md): `eopkg lr -N` prints "NAME [active]" (or [inactive]), then the
# repository's URL indented.  The one Solus ships is Polaris, its stable repository.
POLARIS = "cdn.getsol.us/repo/polaris"
EOPKG_NO_REPO = "eopkg lists no repository"
EOPKG_NO_POLARIS = "no eopkg repository is Polaris (cdn.getsol.us/repo/polaris)"
EOPKG_POLARIS_OFF = "eopkg's Polaris repository isn't active"


def _eopkg_repos(lines):
    """[(name, active, url)] of `eopkg lr` (colour codes or not)."""
    out = []
    for raw in lines or ():
        x = re.sub(r"\x1b\[[0-9;]*m", "", raw).rstrip()
        m = re.match(r"(\S.*?)\s+\[(active|inactive)\]\Z", x)
        if m:
            out.append([m.group(1), m.group(2) == "active", None])
        elif out and x.strip() and x[:1].isspace() and out[-1][2] is None:
            out[-1][2] = x.strip()
    return [tuple(r) for r in out]


def s_eopkg(sec):
    repos = _eopkg_repos(sec.cmd("eopkg-lr"))
    if not repos:
        return [EOPKG_NO_REPO]
    polaris = [r for r in repos if r[2] and POLARIS in r[2]]
    if not polaris:
        return [EOPKG_NO_POLARIS]
    return [] if any(r[1] for r in polaris) else [EOPKG_POLARIS_OFF]


# S-slackpkg (Slackware, slackware.md): slackpkg takes the one uncommented line of
# /etc/slackpkg/mirrors, which must be this release's tree (slackware64-VERSION_ID/, never
# -current's), with slackpkg.conf's signature and checksum checks left on.
SLACKPKG_NO_MIRROR = "slackpkg has no mirror in /etc/slackpkg/mirrors"
SLACKPKG_MIRRORS = "slackpkg has more than one mirror in /etc/slackpkg/mirrors"
SLACKPKG_NOT_RELEASE = "the slackpkg mirror isn't this release's tree (slackware64-VERSION/)"
SLACKPKG_NO_GPG = "slackpkg.conf turns CHECKGPG off"
SLACKPKG_NO_MD5 = "slackpkg.conf turns CHECKMD5 off"


def s_slackpkg(sec):
    mirrors = _active(sec.cmd("slackpkg-mirrors"))
    if not mirrors:
        return [SLACKPKG_NO_MIRROR]
    out = [SLACKPKG_MIRRORS] if len(mirrors) > 1 else []
    ver = _os_release(sec).get("VERSION_ID")
    if not ver or not all(re.search(r"/slackware(?:64)?-" + re.escape(ver) + r"/?\Z", m) for m in mirrors):
        out.append(SLACKPKG_NOT_RELEASE)
    conf = {}
    for x in _active(sec.cmd("slackpkg-conf")):
        k, eq, v = x.partition("=")
        if eq:
            conf[k.strip()] = v.strip().strip("'\"").lower()
    if conf.get("CHECKGPG", "on") != "on":
        out.append(SLACKPKG_NO_GPG)
    if conf.get("CHECKMD5", "on") != "on":
        out.append(SLACKPKG_NO_MD5)
    return out


# S-mga (Mageia, mageia.md): urpmi.cfg's blocks, "NAME [URL] {", options one a line, "}", with
# blanks escaped in NAME; an `ignore` line turns a medium off.  Active and online: Core Release
# and Core Updates (urpmi.addmedia --distrib's names).  dnf5's mageia*.repo, which must exist when
# dnf does: core release and core updates on and online.  mageia10's are mageia-x86_64.repo's
# [mageia-x86_64] and [updates-x86_64], by mirrorlist (section=core, repo=release or updates), but
# a section is known by its URLs, not its name: media/core/release of the mirrors' layout, or the
# mirror list's section=core and repo=release; a debug, source or other-arch one doesn't count.
# Neither half may name a local source (the DVD, file:, a path) in what is on.
MGA_MEDIA = ("Core Release", "Core Updates")
MGA_NO_CFG = "no /etc/urpmi/urpmi.cfg"
MGA_NO_MEDIUM = "urpmi's medium %s is missing, ignored or not online"
MGA_LOCAL_MEDIUM = "an active urpmi medium is local (the install DVD, a file: URL or a path)"
MGA_DNF_NO_FILE = "dnf is installed, but no /etc/yum.repos.d/mageia*.repo"
MGA_DNF_REPOS = ("release", "updates")
MGA_DNF_NO_REPO = "dnf's Mageia core %s repository is missing, disabled or not online"
MGA_DNF_LOCAL = "an enabled Mageia dnf repository is local (the install DVD, a file: URL or a path)"
MGA_DNF_OTHER = re.compile(r"debug|srpms|\bsources?\b|\bi[3-6]86\b|\baarch64\b|\barmv7hl\b", re.I)
MGA_ONLINE = re.compile(r"(https?|ftp|rsync)://", re.I)
MGA_LOCAL = re.compile(r"(cdrom|file):|/", re.I)


def _unquote(v):
    """V without the one pair of quotes around it, if it has one."""
    return v[1:-1] if len(v) > 1 and v[0] in "'\"" and v[-1] == v[0] else v


def _urpmi_media(lines):
    """[(name, url, {option: value})] of urpmi.cfg, the global block (no name) left out."""
    out, cur = [], None
    for raw in lines or ():
        x = raw.strip()
        if not x or x.startswith("#"):
            continue
        if x == "}":
            cur = None
        elif x.endswith("{"):
            f = [re.sub(r"\\(.)", r"\1", w) for w in re.findall(r"(?:\\.|\S)+", x[:-1])]
            cur = {}
            if f:
                out.append((f[0], _unquote(f[1]) if len(f) > 1 else "", cur))
        elif cur is not None:
            k, _, v = x.partition(":")
            cur[k.strip()] = _unquote(v.strip())
    return out


def _mga_dnf(lines):
    """[(section, [baseurl's URLs], [mirrorlist and metalink])] of a .repo file's enabled sections,
    [main] left out.  baseurl may list several, after blanks, commas or on indented lines."""
    whole = []
    for x in lines or ():
        if not x.strip() or x.strip()[0] in "#;":
            continue
        if x[0] in " \t" and whole and not whole[-1].startswith("["):
            whole[-1] += " " + x.strip()
        else:
            whole.append(x)
    return [(name, re.split(r"[\s,]+", kv.get("baseurl", "").strip()),
             [kv[k] for k in ("mirrorlist", "metalink") if k in kv]) for name, kv in _ini(whole)
            if name.lower() != "main" and kv.get("enabled", "1").lower() not in ("0", "false", "no", "off")]


def _mga_core(repo, kind):
    """Whether REPO (_mga_dnf's) is Mageia's core KIND, online."""
    name, base, lists = repo
    def core(u):
        return MGA_ONLINE.match(u) and not MGA_DNF_OTHER.search(u.split("://", 1)[1].partition("/")[2]) and (
            re.search(rf"/media/core/{kind}(/|\Z)", u, re.I)
            or all(re.search(rf"[?&]{p}(&|\Z)", u, re.I) for p in ("section=core", f"repo={kind}")))
    return not MGA_DNF_OTHER.search(name) and any(core(u) for u in base + lists)


def s_mga(sec):
    cfg = sec.file("/etc/urpmi/urpmi.cfg")
    if cfg is None:
        return [MGA_NO_CFG]
    active = [m for m in _urpmi_media(cfg) if "ignore" not in m[2]]
    online = {n for n, url, o in active
              if MGA_ONLINE.match(url) or (not url and (o.get("mirrorlist") == "$MIRRORLIST"
                                                        or MGA_ONLINE.match(o.get("mirrorlist", ""))))}
    out = [MGA_NO_MEDIUM % n for n in MGA_MEDIA if n not in online]
    if any(MGA_LOCAL.match(url) for _, url, _ in active):
        out.append(MGA_LOCAL_MEDIUM)
    repos = sec.glob("/etc/yum.repos.d/mageia*.repo")
    if not repos:
        return out + [MGA_DNF_NO_FILE] if any(x.startswith("dnf ") for x in sec.cmd("mga-dnf") or ()) else out
    on = [r for lines in repos.values() for r in _mga_dnf(lines)]
    out += [MGA_DNF_NO_REPO % k for k in MGA_DNF_REPOS if not any(_mga_core(r, k) for r in on)]
    if any(MGA_LOCAL.match(u) for _, base, _ in on for u in base):
        out.append(MGA_DNF_LOCAL)
    return out


SOURCE_RULES = {"S-apt": s_apt, "S-dnf": s_dnf, "S-pac": s_pac, "S-zyp": s_zyp, "S-moss": s_moss, "S-apk": s_apk,
                "S-xbps": s_xbps, "S-nix": s_nix, "S-fbsd": s_fbsd, "S-gbsd": s_gbsd, "S-hbsd": s_hbsd,
                "S-nbsd": s_nbsd, "S-obsd": s_obsd, "S-dfly": s_dfly, "S-ips": s_ips, "S-haiku": s_haiku,
                "S-portage": s_portage, "S-eopkg": s_eopkg, "S-slackpkg": s_slackpkg, "S-mga": s_mga,
                "S-dnf-pclos": s_dnf_pclos}


# --- L-*: the loader's default entry (#18) -------------------------------------------------------

# grub.d scripts whose "set default=" applies only on a boot after a failed
# one: openSUSE's health-checker (MicroOS, Aeon) puts a "Previous boot
# failed" entry first and "set default=1" under "if health_checker_flag".
# Fedora's 08_fallback_counting (Mageia has it) does so under boot_success=0
# and a boot_counter of 0 or -1: both in grubenv, so it counts when they say so.
GRUB_FALLBACK_SECTIONS = ("05_health_check", "08_fallback_counting")


def _grub_unconditional(lines, env):
    """grub.cfg's LINES less the sections in GRUB_FALLBACK_SECTIONS, 08_fallback_counting kept when
    grubenv's ENV sets it off."""
    skip = None
    armed = env.get("boot_success") == "0" and env.get("boot_counter") in ("0", "-1")
    for x in lines:
        m = re.match(r"### (BEGIN|END) /etc/grub\.d/(\S+) ###", x.strip())
        if m and m.group(2) in GRUB_FALLBACK_SECTIONS and not (armed and m.group(2) == "08_fallback_counting"):
            skip = m.group(2) if m.group(1) == "BEGIN" else None
            continue
        if skip is None:
            yield x


def l_grub(sec):
    path = sec.first("/boot/grub/grub.cfg", "/boot/grub2/grub.cfg", "/grub/grub.cfg", "/boot/efi/EFI/grub/grub.cfg")
    if path is None:
        cand = sec.glob("/*/grub.cfg")
        path = sorted(cand)[0] if cand else None
    if path is None:
        return ["no grub.cfg"]
    lines = sec.file(path)
    env = dict((x.split("=", 1) + [""])[:2] for x in sec.file(sec.first("/boot/grub/grubenv", "/boot/grub2/grubenv") or "") or ()
               if "=" in x and not x.startswith("#"))
    val = None
    for x in _grub_unconditional(lines, env):
        m = re.match(r'\s*set default="?([^"\s]*)"?\s*$', x)
        if m and "next_entry" not in m.group(1):
            val = m.group(1)
    if val is None or val.startswith("$") or val == "saved":
        val = env.get("saved_entry") or "0"
    vers = [m.group(1) for m in (re.search(r"/vmlinuz-([0-9][^\s]*)", x) for x in lines
                                 if re.match(r"\s*linux(efi)?\s", x)) if m]
    top = newest(vers)
    if re.fullmatch(r"\d+", val):
        if int(val) != 0:
            return ["GRUB's default entry isn't the first"]
        if vers and vers[0] != top and version_key(vers[0]) != version_key(top):
            return ["GRUB's first entry isn't the newest kernel"]
        return []
    if ">" in val and re.match(r"\d", val) and top:
        return ["GRUB's default is a sub-menu entry"]
    named = re.search(r"([0-9]+\.[0-9]+[0-9A-Za-z.+~-]*)", val)
    if named and top and version_key(named.group(1).rstrip("-")) < version_key(top) and top not in val:
        return ["GRUB's saved default isn't the newest kernel"]
    return []


def _rescue(name):
    return "rescue" in name


def l_bls(sec):
    entries = [x.strip() for x in sec.cmd("bls-entries") or () if x.strip() and not _rescue(x)]
    entries = [x[:-5] if x.endswith(".conf") else x for x in entries]
    if not entries:
        return ["no boot entries in /boot/loader/entries"]
    top = max(entries, key=version_key)
    p = sec.first("/boot/grub2/grubenv", "/boot/grub/grubenv")
    env = dict((x.split("=", 1) + [""])[:2] for x in sec.file(p) or () if "=" in x and not x.startswith("#")) if p else {}
    saved = env.get("saved_entry")
    if not saved:
        return []
    if saved not in entries:
        return ["saved_entry names no boot entry"]
    return [] if saved == top else ["saved_entry isn't the newest boot entry"]


OLD_ENTRY = re.compile(r"(oldkern|-old\b|previous|fallback)", re.I)


SD_COUNTER = re.compile(r"\+(\d+)(-\d+)?\Z")


def _sd_order(name):
    """A sort key for a systemd-boot entry's NAME (no ".conf"): the larger, the earlier it boots."""
    m = SD_COUNTER.search(name)
    spent = bool(m) and int(m.group(1)) == 0
    ident = (name[:m.start()] if m else name) + ".conf"
    return (not spent, functools.cmp_to_key(uapi_vercmp)(ident))


def l_sd(sec):
    entries = [x.strip() for x in sec.cmd("sd-entries") or () if x.strip()]
    # (A UKI, NAME.efi, is an entry of that id: check-image.sh lists them for K-uki.)
    entries = [x[:-5] if x.endswith(".conf") else x[:-4] if x.endswith(".efi") else x for x in entries]
    if not entries:
        return ["no systemd-boot entries"]
    conf = sec.first("/boot/efi/loader/loader.conf", "/efi/loader/loader.conf", "/boot/loader/loader.conf")
    dflt = None
    for x in _active(sec.file(conf) if conf else ()):
        m = re.match(r"default\s+(.+)", x)
        if m:
            dflt = m.group(1).strip().strip('"')
    if dflt is not None:
        dflt = dflt[:-5] if dflt.endswith(".conf") else dflt[:-4] if dflt.endswith(".efi") else dflt
        hits = [e for e in entries if fnmatch.fnmatchcase(e, dflt)]
        if not hits:
            return ["loader.conf's default matches no entry"]
        return ["loader.conf's default is an old entry"] if all(OLD_ENTRY.search(h) for h in hits) else []
    if len(entries) == 1:
        return []
    # No default: systemd-boot boots the entry it sorts first.  sd-entries gives names only, so
    # this is its order by id (the file name with ".conf", less a boot counter "+LEFT[-DONE]"),
    # newest first (uapi_vercmp), an entry with no tries left last.
    chosen = max(entries, key=_sd_order)
    return ["no default in loader.conf, and the sort's top is an old entry"] if OLD_ENTRY.search(chosen) else []


def l_limine(sec):
    lines = sec.file("/boot/limine.conf")
    if lines is None:
        return ["no /boot/limine.conf"]
    n = sum(1 for x in lines if re.match(r"\s*/[^/+]|\s*/\+", x))
    m = next((re.match(r"\s*default_entry:\s*(\d+)", x) for x in lines if re.match(r"\s*default_entry:", x)), None)
    if not n:
        return ["no entries in limine.conf"]
    if m and int(m.group(1)) > n:
        return ["limine's default_entry is past the last entry"]
    return []


def _loader_kernel_override(lines):
    for x in _active(lines):
        m = re.match(r'kernel\s*=\s*"?([^"\s]*)"?', x)
        if m and m.group(1) != "kernel":
            return True
    return False


def l_fbsd(sec):
    out = []
    if _loader_kernel_override(sec.file("/boot/loader.conf")):
        out.append("loader.conf overrides the kernel")
    z = dict((x.split(None, 1) + [""])[:2] for x in sec.cmd("zfs-boot") or () if x.strip())
    if z.get("bootfs") and z.get("root") and z["bootfs"] != z["root"]:
        out.append("the pool's bootfs isn't the running root")
    return out


def l_nbsd(sec):
    lines = sec.file("/boot.cfg")
    if lines is None:
        return []
    act = _active(lines)
    menus = [x for x in act if x.startswith("menu=")]
    d = next((x.split("=", 1)[1] for x in act if x.startswith("default=")), "1")
    if not re.fullmatch(r"\d+", d) or not 1 <= int(d) <= max(len(menus), 1):
        return ["boot.cfg's default names no menu entry"]
    if menus and re.search(r"onetbsd|boot\s+-s|prompt", menus[int(d) - 1]):
        return ["boot.cfg's default entry isn't the normal boot"]
    return []


def l_obsd(sec):
    for x in _active(sec.file("/etc/boot.conf")):
        m = re.match(r"(?:boot|set image)\s+(\S+)", x)
        if m and not re.search(r"(^|:)/bsd$", m.group(1)):
            return ["/etc/boot.conf boots another kernel"]
    return []


def l_dfly(sec):
    return ["loader.conf overrides the kernel"] if _loader_kernel_override(sec.file("/boot/loader.conf")) else []


def _beadm(lines):
    """[(name, flags, created)] of `beadm list -H` (name;uuid;flags;mountpoint;space;policy;created)."""
    out = []
    for x in lines or ():
        f = x.split(";")
        if len(f) >= 7:
            try:
                created = int(f[6])
            except ValueError:
                created = 0
            out.append((f[0], f[2], created))
    return out


BE_BACKUP = re.compile(r"(.+)-backup-\d+$")


def _newest_be(bes):
    """The newest of BES that isn't a backup: pkg update, when it updates the running BE in place,
    first clones it as NAME-backup-N (omnios58, t2v-20261117T1639-dc6b), which is never to boot."""
    names = {b[0] for b in bes}

    def backup(name):
        m = BE_BACKUP.match(name)
        return bool(m) and m.group(1) in names
    return max([b for b in bes if not backup(b[0])] or bes, key=lambda b: b[2])


def l_ill(sec):
    bes = _beadm(sec.cmd("beadm"))
    if not bes:
        return ["beadm lists no boot environment"]
    top = _newest_be(bes)
    return [] if "R" in top[1] else ["the newest boot environment isn't the one to boot next"]


# L-pve (Proxmox VE, proxmox.md): proxmox-boot-tool copies /boot's kernels and systemd-boot's
# entries onto every ESP in /etc/kernel/proxmox-boot-uuids (refresh, its kernel hook); none is
# mounted, so check-image.sh's pve-esps lists what each holds.  Every ESP holds the same.
PVE_UUIDS = "/etc/kernel/proxmox-boot-uuids"
PVE_NO_ESP = "proxmox-boot-uuids lists no ESP"
PVE_MISSING = "an ESP in proxmox-boot-uuids has no device"
PVE_UNREADABLE = "an ESP in proxmox-boot-uuids can't be mounted read-only"
PVE_KERNELS = "the ESPs hold different kernels"
PVE_ENTRIES = "the ESPs hold different loader entries"
PVE_NEWEST = "the newest /boot kernel isn't on every ESP"
PVE_NEWEST_ENTRY = "the newest /boot kernel has no loader entry on every ESP"
PVE_NO_INITRD = "a kernel on an ESP without its initrd.img"
PVE_DEFAULT = "an ESP's loader.conf default matches no entry"


def l_pve(sec):
    if sec.file(PVE_UUIDS) is None:
        return [f"no {PVE_UUIDS}"]
    if not _active(sec.file(PVE_UUIDS)):
        return [PVE_NO_ESP]
    boot, esps, bad = [], {}, []
    for x in sec.cmd("pve-esps") or ():
        f = x.split()
        if len(f) == 2 and f[0] == "boot":
            boot.append(f[1])
        elif len(f) == 2 and f[1] in ("missing", "unreadable"):
            bad.append(PVE_MISSING if f[1] == "missing" else PVE_UNREADABLE)
        elif len(f) >= 3:
            e = esps.setdefault(f[0], {"mode": None, "kernels": set(), "entries": set(), "defaults": [], "noinitrd": False})
            if f[1] == "mode":
                e["mode"] = f[2]
            elif f[1] == "kernel":
                e["kernels"].add(f[2])
                e["noinitrd"] |= f[3:] == [NO_INITRD_MARK]
            elif f[1] == "entry":
                e["entries"].add(f[2])
            elif f[1] == "default":
                e["defaults"].append(f[2])
    out = sorted(set(bad))
    if not esps:
        return out or [PVE_NO_ESP]
    if len({frozenset(e["kernels"]) for e in esps.values()}) > 1:
        out.append(PVE_KERNELS)
    sd = [e for e in esps.values() if e["mode"] == "systemd-boot"]
    if len({frozenset(e["entries"]) for e in sd}) > 1:
        out.append(PVE_ENTRIES)
    if any(e["noinitrd"] for e in esps.values()):
        out.append(PVE_NO_INITRD)
    if boot:
        top = newest(boot)
        if any(top not in e["kernels"] for e in esps.values()):
            out.append(PVE_NEWEST)
        if any(f"proxmox-{top}" not in e["entries"] for e in sd):
            out.append(PVE_NEWEST_ENTRY)
    for e in sd:
        dflt = e["defaults"][-1] if e["defaults"] else None
        if dflt is not None:
            dflt = dflt[:-5] if dflt.endswith(".conf") else dflt
            if not any(fnmatch.fnmatchcase(n, dflt) for n in e["entries"]):
                out.append(PVE_DEFAULT)
                break
    return out


# L-cbm (Solus, solus.md): clr-boot-manager's ESP, which nothing mounts at boot; check-image.sh's
# cbm-esp reads it (file, sha256, kind, entry, default and kernel lines).  Shim boots from
# EFI/com.solus-project/bootloaderx64.efi and, byte-equal, the removable path; systemd-boot is
# shim's grubx64.efi; each kernel CBM keeps has its Solus-TYPE-VER-REL entry, whose files are there.
CBM_DIR = "efi/com.solus-project/"
CBM_SHIM = CBM_DIR + "bootloaderx64.efi"
CBM_FALLBACK = "efi/boot/bootx64.efi"
CBM_SDBOOT = CBM_DIR + "grubx64.efi"
CBM_NO_ESP = "the ESP can't be found or mounted read-only"
CBM_NO_SHIM = "EFI/com.solus-project/bootloaderx64.efi isn't shim"
CBM_NO_FALLBACK = "the fallback EFI/BOOT/BOOTX64.EFI isn't shim"
CBM_FALLBACK_DIFFERS = "EFI/BOOT/BOOTX64.EFI isn't byte-equal to EFI/com.solus-project/bootloaderx64.efi"
CBM_NO_SDBOOT = "EFI/com.solus-project/grubx64.efi isn't systemd-boot"
CBM_NO_ENTRIES = "no loader/entries/Solus-*.conf on the ESP"
CBM_NO_ENTRY = "a kernel CBM keeps has no loader/entries/Solus-*.conf"
CBM_NO_LINUX = "a loader entry's kernel isn't on the ESP"
CBM_NO_ENTRY_INITRD = "a loader entry's initrd isn't on the ESP"
CBM_DEFAULT = "loader.conf's default matches no entry"


def cbm_entry(name):
    """com.solus-project.TYPE.VER-REL -> the entry CBM writes for it, Solus-TYPE-VER-REL (or None)."""
    m = CBM_KERNEL.match(name)
    return f"Solus-{m.group(1)}-{m.group(2)}" if m else None


def cbm_uname(name):
    """com.solus-project.TYPE.VER-REL -> uname -r's VER-REL.TYPE (or None)."""
    m = CBM_KERNEL.match(name)
    return f"{m.group(2)}.{m.group(1)}" if m else None


def l_cbm(sec):
    files, sha, kind, entries, dflt, kernels, bad = set(), {}, {}, {}, None, [], False
    for x in sec.cmd("cbm-esp") or ():
        f = x.split(None, 1)
        if len(f) < 2:
            continue
        key, rest = f[0], f[1].strip()
        if key == "esp":
            bad = True
        elif key == "file":
            files.add(rest.lower())
        elif key == "sha256" and len(rest.split(None, 1)) == 2:
            h, p = rest.split(None, 1)
            sha[p.lower()] = h
        elif key == "kind" and len(rest.rsplit(None, 1)) == 2:
            p, k = rest.rsplit(None, 1)
            kind[p.lower()] = k
        elif key == "entry" and len(rest.split(None, 2)) == 3:
            n, what, p = rest.split(None, 2)
            entries.setdefault(n, {}).setdefault(what, []).append(p.lstrip("/").lower())
        elif key == "default":
            dflt = rest
        elif key == "kernel":
            kernels.append(rest)
    if bad or not files:
        return [CBM_NO_ESP]
    out = []
    if kind.get(CBM_SHIM) != "shim":
        out.append(CBM_NO_SHIM)
    if kind.get(CBM_FALLBACK) != "shim":
        out.append(CBM_NO_FALLBACK)
    elif CBM_SHIM in sha and sha.get(CBM_FALLBACK) != sha[CBM_SHIM]:
        out.append(CBM_FALLBACK_DIFFERS)
    if kind.get(CBM_SDBOOT) != "systemd-boot":
        out.append(CBM_NO_SDBOOT)
    solus = {n: e for n, e in entries.items() if fnmatch.fnmatchcase(n, "Solus-*")}
    have = {p[len("loader/entries/"):-len(".conf")] for p in files
            if p.startswith("loader/entries/solus-") and p.endswith(".conf")}
    if not solus and not have:
        out.append(CBM_NO_ENTRIES)
    names = {n.lower() for n in solus} | have
    if any((cbm_entry(k) or k).lower() not in names for k in kernels):
        out.append(CBM_NO_ENTRY)
    if any(not e.get("linux") or any(p not in files for p in e["linux"]) for e in solus.values()):
        out.append(CBM_NO_LINUX)
    if any(p not in files for e in solus.values() for p in e.get("initrd", ())):
        out.append(CBM_NO_ENTRY_INITRD)
    if dflt is not None:
        d = dflt[:-5] if dflt.endswith(".conf") else dflt
        if not any(fnmatch.fnmatchcase(n, d) for n in entries):
            out.append(CBM_DEFAULT)
    return out


# L-lilo (Slackware, BIOS; slackware.md): lilo.conf names the boot= disk, whose first sector is
# LILO's, and images that are there; lilo has written /boot/map; root= is fstab's / device (both
# name devices: the kernel finds / by that name, with no initrd).
LILO_NO_CONF = "no /etc/lilo.conf"
LILO_NO_BOOT = "lilo.conf names no boot= device"
LILO_NO_MBR = "the boot= device's first sector isn't LILO's"
LILO_NO_MAP = "no /boot/map: lilo hasn't run"
LILO_NO_IMAGE = "lilo.conf names no image="
LILO_IMAGE_MISSING = "a lilo.conf image= file is missing"
SLACK_ROOT = "the loader's root= isn't fstab's / device"
# L-elilo (Slackware, UEFI; slackware.md): eliloconfig's EFI/Slackware (elilo.efi, elilo.conf and
# the image= and initrd= files it names) and its fallback copy EFI/BOOT (elilo.efi as BOOTX64.EFI,
# the rest by name), byte-equal, on the ESP at /boot/efi; append's root= is fstab's / device.
ELILO_NO_ESP = "nothing is mounted at /boot/efi"
ELILO_NO_EFI = "no EFI/Slackware/elilo.efi on the ESP"
ELILO_NO_CONF = "no EFI/Slackware/elilo.conf on the ESP"
ELILO_NO_IMAGE = "elilo.conf names no image="
ELILO_FILE_MISSING = "an image= or initrd= of elilo.conf isn't in EFI/Slackware"
ELILO_NO_FALLBACK = "the fallback EFI/BOOT/BOOTX64.EFI isn't EFI/Slackware/elilo.efi"
ELILO_FALLBACK_DIFFERS = "a file of EFI/Slackware differs from (or is missing in) the fallback EFI/BOOT"


def _slack_conf(lines):
    """[(key, value)] of a lilo.conf or elilo.conf (key = value, quotes stripped, comments out)."""
    out = []
    for x in lines or ():
        x = x.split("#", 1)[0].strip()
        k, eq, v = x.partition("=")
        if eq:
            out.append((k.strip().lower(), v.strip().strip('"')))
        elif x:
            out.append((x.lower(), ""))
    return out


def _cmdline_root(append):
    """root=DEV in a kernel command line (the last one wins, as the kernel takes it)."""
    roots = [w[5:] for w in (append or "").split() if w.startswith("root=")]
    return roots[-1] if roots else None


def _kv_lines(lines):
    return [x.split(None, 1) for x in lines or () if len(x.split(None, 1)) == 2]


def l_lilo(sec):
    conf = sec.file("/etc/lilo.conf")
    if conf is None:
        return [LILO_NO_CONF]
    kv = _slack_conf(conf)
    st = _kv_lines(sec.cmd("lilo-state"))
    out = []
    if not any(k == "boot" and v for k, v in kv):
        out.append(LILO_NO_BOOT)
    elif ["mbr", "lilo"] not in st:
        out.append(LILO_NO_MBR)
    if ["map", "yes"] not in st:
        out.append(LILO_NO_MAP)
    images = [f[1].split() for f in st if f[0] == "image"]
    if not images:
        out.append(LILO_NO_IMAGE)
    elif any(len(i) != 2 or i[1] != "yes" for i in images):
        out.append(LILO_IMAGE_MISSING)
    # root= per image= stanza, else the global one; append's root= over either, as the kernel reads it
    fstab = next((f[1].strip() for f in st if f[0] == "fstab-root"), None)
    roots, glob, cur = [], {}, None
    for k, v in kv:
        if k in ("image", "other"):
            cur = {"kind": k}
            roots.append(cur)
        elif k in ("root", "append"):
            (cur if cur is not None else glob)[k] = v
    for r in roots:
        if r["kind"] != "image":
            continue
        root = _cmdline_root(r.get("append", glob.get("append"))) or r.get("root") or glob.get("root")
        if fstab and root != fstab:
            out.append(SLACK_ROOT)
            break
    return out


def l_elilo(sec):
    lines = sec.cmd("elilo-esp") or ()
    if any(x.strip() == "esp unmounted" for x in lines):
        return [ELILO_NO_ESP]
    sha, conf, fstab = {}, [], None
    for x in lines:
        f = x.split(None, 1)
        if len(f) == 2 and f[0] == "sha256" and len(f[1].split(None, 1)) == 2:
            h, p = f[1].split(None, 1)
            sha[p.strip().lower()] = h
        elif f and f[0] == "conf":
            conf.append(x[5:] if len(x) > 5 else "")
        elif len(f) == 2 and f[0] == "fstab-root":
            fstab = f[1].strip()
    out = []
    if "efi/slackware/elilo.efi" not in sha:
        out.append(ELILO_NO_EFI)
    if "efi/slackware/elilo.conf" not in sha:
        return out + [ELILO_NO_CONF]
    kv = _slack_conf(conf)
    images = [v for k, v in kv if k == "image" and v]
    if not images:
        out.append(ELILO_NO_IMAGE)
    named = images + [v for k, v in kv if k == "initrd" and v]
    if any("efi/slackware/" + n.lstrip("/").lower() not in sha for n in named):
        out.append(ELILO_FILE_MISSING)
    if "efi/slackware/elilo.efi" in sha and sha.get("efi/boot/bootx64.efi") != sha["efi/slackware/elilo.efi"]:
        out.append(ELILO_NO_FALLBACK)
    mine = [p for p in sha if p.startswith("efi/slackware/") and p != "efi/slackware/elilo.efi"]
    if any(sha.get("efi/boot/" + p[len("efi/slackware/"):]) != sha[p] for p in mine):
        out.append(ELILO_FALLBACK_DIFFERS)
    appends = [v for k, v in kv if k == "append"]
    if fstab and appends and any(_cmdline_root(a) not in (None, fstab) for a in appends):
        out.append(SLACK_ROOT)
    return out


# L-zbm (ZFSBootMenu, zfsbootmenu.md): ZBM is an EFI image the OS never rebuilds, so the ESP's
# EFI/ZBM images must be the builder's (checks.zbm_images pins each by SHA-256; without a pin they
# must at least agree).  ZBM lists every dataset with mountpoint=/ as a boot environment and
# boots the newest kernel in the chosen BE's own /boot, so each BE holds kernels, each with its
# dracut initramfs-K.img; the booted BE is the pool's bootfs, on its newest kernel; and hostid(1)
# is 00bab10c, the spl.spl_hostid ZBM's release image hands every BE.  check-image.sh's zbm lists
# "image NAME SHA256", "esp unmounted", "root DATASET", "bootfs DATASET", "running KVER",
# "hostid H", and per BE "be DATASET kernel K [no-initrd]", "be DATASET none" or "... unreadable".
ZBM_HOSTID = "00bab10c"
ZBM_NO_ESP = "nothing is mounted at /boot/efi"
ZBM_NO_IMAGE = "no ZFSBootMenu image in the ESP's EFI/ZBM"
ZBM_IMAGES_DIFFER = "the ESP's EFI/ZBM images differ"
ZBM_NO_BE = "the pool has no boot environment (a dataset with mountpoint=/)"
ZBM_BE_UNREADABLE = "a boot environment can't be mounted read-only"
ZBM_BE_NO_KERNEL = "a boot environment has no kernel in its /boot"
ZBM_BE_NO_INITRAMFS = "a kernel in a boot environment's /boot without its initramfs-K.img"
ZBM_NOT_BOOTFS = "the booted boot environment isn't the pool's bootfs"
ZBM_NOT_NEWEST = "the running kernel isn't the newest in the booted boot environment's /boot"
ZBM_HOSTID_WRONG = f"hostid isn't ZFSBootMenu's {ZBM_HOSTID}"


def l_zbm(sec, checks=None):
    kv, images, bes, bad = {}, {}, {}, set()
    for x in sec.cmd("zbm") or ():
        f = x.split()
        if len(f) == 3 and f[0] == "image":
            images[f[1]] = f[2]
        elif len(f) >= 3 and f[0] == "be":
            ks = bes.setdefault(f[1], [])
            if f[2] == "kernel" and len(f) >= 4:
                ks.append(f[3])
                if f[4:] == [NO_INITRD_MARK]:
                    bad.add(ZBM_BE_NO_INITRAMFS)
            elif f[2] == "none":
                bad.add(ZBM_BE_NO_KERNEL)
            elif f[2] == "unreadable":
                bad.add(ZBM_BE_UNREADABLE)
        elif f == ["esp", "unmounted"]:
            bad.add(ZBM_NO_ESP)
        elif len(f) == 2:
            kv[f[0]] = f[1]
    out = []
    pins = (checks or {}).get("zbm_images") or {}
    if ZBM_NO_ESP not in bad:
        if not images:
            out.append(ZBM_NO_IMAGE)
        for n, h in sorted(pins.items()):
            if n not in images:
                out.append(f"no EFI/ZBM/{n} on the ESP")
            elif images[n] != h:
                out.append(f"EFI/ZBM/{n} isn't the builder's image (its SHA-256 changed)")
        if not pins and len(set(images.values())) > 1:
            out.append(ZBM_IMAGES_DIFFER)
    if not bes:
        out.append(ZBM_NO_BE)
    out += sorted(bad)
    root = kv.get("root")
    if not root or root != kv.get("bootfs"):
        out.append(ZBM_NOT_BOOTFS)
    if bes.get(root) and kv.get("running") != newest(bes[root]):
        out.append(ZBM_NOT_NEWEST)
    if kv.get("hostid") != ZBM_HOSTID:
        out.append(ZBM_HOSTID_WRONG)
    return out


LOADER_RULES = {"L-grub": l_grub, "L-bls": l_bls, "L-sd": l_sd, "L-limine": l_limine, "L-fbsd": l_fbsd,
                "L-nbsd": l_nbsd, "L-obsd": l_obsd, "L-dfly": l_dfly, "L-ill": l_ill, "L-pve": l_pve,
                "L-cbm": l_cbm, "L-lilo": l_lilo, "L-elilo": l_elilo, "L-zbm": l_zbm}
LOADER_TAKES_CHECKS = {"L-zbm"}   # (its pins are the guest's: checks.zbm_images)


# --- the other image checks --------------------------------------------------------------------

PSEUDO_SRC = re.compile(r"^(tmpfs|devtmpfs|none|udev|proc|procfs|sysfs|devfs|fdescfs|fdesc|swap|ctfs|mnttab|objfs|sharefs|"
                        r"ptyfs|kernfs|linprocfs|linsysfs|overlay|efivarfs|/dev/loop\d+|/devices/.*|mfs:\d+|bootfs)$")
PSEUDO_TARGET = re.compile(r"^/(proc|sys|dev|run|snap|system/(contract|object)|etc/(mnttab|dfs/sharetab|svc/volatile)|"
                           r"lib/libc\.so\.1|usr/lib/libc/.*|compat/linux/(proc|sys)|var/run)(/|$)")


def _mib(num, unit):
    unit = (unit or "").lower()
    n = float(num)
    return n / 1024 if unit.startswith("k") else n * 1024 if unit.startswith("g") else n * 1048576 \
        if unit.startswith("t") else n / 1048576 if unit in ("", "b", "bytes") else n


def parse_df(lines):
    """[(target, used_pct, free_mib or None)] of the real file systems in `df -Pk`, or of Haiku's
    two-line df (a mount point, then TYPE TOTAL UNIT FREE UNIT FLAGS USED% DEVICE)."""
    out, pend = [], None
    for raw in lines or ():
        x = re.sub(r"\x1b\[[0-9;]*[A-Za-z]", "", raw).rstrip()
        f = x.split()
        if len(f) >= 6 and re.fullmatch(r"\d+%", f[4]) and f[1].isdigit():
            target = " ".join(f[5:])
            if PSEUDO_SRC.match(f[0]) or PSEUDO_TARGET.match(target) or int(f[1]) == 0:
                continue
            out.append((target, int(f[4][:-1]), int(f[3]) / 1024))
            continue
        if x and x[0] == "/" and len(f) == 1:
            pend = f[0]
            continue
        if pend:
            m = re.match(r"\s*(\S+)\s+([\d.]+)\s*(\w+)\s+([\d.]+)\s*(\w+)\s+\S+\s+(\d+)%", x)
            if m and m.group(1) != "packagefs":
                out.append((pend, int(m.group(6)), _mib(m.group(4), m.group(5))))
            pend = None
    return out


def judge_free(sec, policy):
    p = policy or {}
    fail_at, note_at = int(p.get("free_fail_pct", 90)), int(p.get("free_note_pct", 80))
    boot_min = float(p.get("boot_free_min_mib", 200))
    rows = parse_df(sec.cmd("df"))
    if not rows:
        return Need("FAIL", None, ["df gave no file system"])
    lines, notes = [], []
    for target, pct, free in rows:
        if pct >= fail_at:
            lines.append(f"{target} is at least {fail_at}% full")
        elif pct >= note_at:
            notes.append(f"{target} {pct}% full")
        if (target == "/boot" or target in ("/efi", "/boot/efi") or target.startswith("/boot/efi")) \
                and free is not None and free < boot_min and not (target == "/boot" and sec.cmd("haiku")):
            lines.append(f"{target} has under {boot_min:g} MiB free")
    return verdict_lines(lines, "; ".join(notes) or None)


def judge_kernels(sec, checks):
    rule = rules_of(checks).get("kernel")
    if rule in (None, "K-none"):
        return skip(NO_RULE)
    limit = (checks or {}).get("kernels_max") or KERNELS_MAX.get(rule)
    ks = [x.strip() for x in sec.cmd("kernels") or () if x.strip()]
    links = {}
    if rule == "K-mga":
        links = {f[1]: f[2] for f in (x.split(None, 2) for x in ks) if len(f) == 3 and f[0] == "link"}
        ks = [x for x in ks if not x.startswith("link ")]
    if not ks:
        return Need("FAIL", None, ["no kernel found"])
    if rule == "K-abroot":
        return _abroot_kernels(ks, (checks or {}).get("kernels_max") or ABROOT_KERNELS_PER_ROOT)
    if rule == "K-steamos":
        return _steamos_kernels(ks, (checks or {}).get("kernels_max") or STEAMOS_KERNELS_PER_SLOT)
    if rule == "K-snapcore":
        return _snapcore_kernels(ks, (checks or {}).get("kernels_max") or SNAPCORE_KERNELS_MAX)
    if rule == "K-uki":
        return _uki_kernels(ks, limit)
    if rule == "K-tinyhat":
        return _tinyhat_kernels(ks)
    if limit and len(ks) > int(limit):
        return Need("FAIL", None, ["more kernels than the updater keeps"])
    if rule == "K-pve" and any(not x.endswith("-pve") for x in ks):
        return Need("FAIL", None, [NOT_PVE])
    if rule == "K-anduinos" and any(x.endswith(" " + NO_INITRD_MARK) for x in ks):
        return Need("FAIL", None, [NO_INITRD])
    if rule == "K-pika" and any(x.endswith(" " + NO_BOOSTER_MARK) for x in ks):
        return Need("FAIL", None, [NO_BOOSTER])
    if rule == "K-sdbu" and any(x.endswith(" " + NO_ESP_MARK) for x in ks):
        return Need("FAIL", None, [NO_ESP])
    if rule == "K-cbm" and any(x.endswith(" " + NO_INITRD_MARK) for x in ks):
        return Need("FAIL", None, [CBM_NO_INITRD])
    if rule == "K-mga":
        if any(x.endswith(" " + NO_INITRD_MARK) for x in ks):
            return Need("FAIL", None, [MGA_NO_INITRD])
        lines = _mga_link_lines(ks, links)
        if lines:
            return Need("FAIL", None, lines)
    if rule == "K-pclos":
        lines = [why for mark, why in ((NO_INITRD_MARK, PCLOS_NO_INITRD), (UNKNOWN_MAKER_MARK, PCLOS_UNKNOWN_MAKER))
                 if any(x.endswith(" " + mark) for x in ks)]
        if lines:
            return Need("FAIL", None, lines)
    if rule == "K-slackware":
        lines = slackware_boot_lines(sec.cmd("slackware-boot"))
        if lines:
            return Need("FAIL", None, lines)
    return Need("PASS", f"{len(ks)} kernel{'s' if len(ks) != 1 else ''}")


def _mga_link_lines(ks, links):
    """K-mga: /boot/vmlinuz and /boot/initrd.img are links to the newest kernel's files."""
    top = newest([x[len("/boot/vmlinuz-"):] for x in ks])
    want = {"vmlinuz": f"vmlinuz-{top}", "initrd.img": f"initrd-{top}.img"}
    return [MGA_LINK % n for n, t in want.items() if links.get(n, "-") not in (t, "/boot/" + t)]


def slackware_boot_lines(lines):
    """K-slackware: the loader boots the newest /boot/vmlinuz-TYPE-VERSION (check-image.sh's
    slackware-boot: kernel NAME MTIME SHA256, map MTIME, esp-image NAME SHA256|missing)."""
    kernels, mapt, esp = [], None, []
    for x in lines or ():
        f = x.split()
        if len(f) == 4 and f[0] == "kernel" and f[2].isdigit():
            m = SLACK_KERNEL.match(f[1])
            if m:
                kernels.append((m.group(1), int(f[2]), f[3]))
        elif len(f) == 2 and f[0] == "map" and f[1].isdigit():
            mapt = int(f[1])
        elif len(f) == 3 and f[0] == "esp-image":
            esp.append(f[2])
    if not kernels:
        return ["kernel unverified: no /boot/vmlinuz-TYPE-VERSION listed"]
    top = version_key(newest([k[0] for k in kernels]))
    new = [k for k in kernels if version_key(k[0]) == top]
    out = []
    if mapt is not None and mapt < max(k[1] for k in new):
        out.append(SLACK_MAP_STALE)
    if any(e == "missing" for e in esp):
        out.append(SLACK_ESP_MISSING)
    elif esp and any(e not in {k[2] for k in new} for e in esp):
        out.append(SLACK_ESP_STALE)
    if mapt is None and not esp:
        out.append(SLACK_NO_LOADER)
    return out


def _abroot_kernels(ks, per_root):
    roots = {}
    for x in ks:
        f = x.split()
        if len(f) == 2:
            roots.setdefault(f[0], [])
            if f[1] != "none":
                roots[f[0]].append(f[1])
    lines = [ABROOT_ROOTS] if len(roots) < 2 else []
    lines += [f"no kernel in init/{r}/" for r in sorted(roots) if not roots[r]]
    if any(len(k) > int(per_root) for k in roots.values()):
        lines.append("more kernels than the updater keeps")
    n = sum(len(k) for k in roots.values())
    return Need("FAIL", None, lines) if lines else Need("PASS", f"{n} kernels in {len(roots)} roots")


def _steamos_kernels(ks, per_slot):
    """K-steamos's image check: check-image.sh's "SLOT vmlinuz-K [no-initrd]" and "SLOT none"."""
    slots, missing = {}, False
    for x in ks:
        f = x.split()
        if len(f) in (2, 3) and f[0] in ("A", "B"):
            slots.setdefault(f[0], [])
            if f[1] != "none":
                slots[f[0]].append(f[1])
            missing |= len(f) == 3
    lines = [STEAMOS_SLOTS] if len(slots) < 2 else []
    lines += [f"no kernel in slot {s}'s /boot" for s in sorted(slots) if not slots[s]]
    if missing:
        lines.append(STEAMOS_NO_INITRD)
    if any(len(k) > int(per_slot) for k in slots.values()):
        lines.append("more kernels than the updater keeps")
    n = sum(len(k) for k in slots.values())
    return verdict_lines(lines, f"{n} kernels in {len(slots)} slots")


def _snapcore_kernels(ks, limit):
    """K-snapcore's image check: check-image.sh's "kernel K [no-kernel-efi]" and "link K" lines."""
    kernels, missing, link = [], False, None
    for x in ks:
        f = x.split()
        if f[0] == "kernel" and len(f) in (2, 3):
            kernels.append(f[1])
            missing |= len(f) == 3
        elif f[0] == "link" and len(f) == 2:
            link = f[1]
    if not kernels:
        return Need("FAIL", None, ["no kernel found"])
    lines = [SNAPCORE_NO_EFI] if missing else []
    if link not in kernels:
        lines.append(SNAPCORE_LINK)
    if len(kernels) > int(limit):
        lines.append("more kernels than the updater keeps")
    return verdict_lines(lines, f"{len(kernels)} kernel{'s' if len(kernels) != 1 else ''}")


def _tinyhat_kernels(ks):
    """K-tinyhat's image check: check-image.sh's one "kernel V [no-initrd] [no-modules]" line."""
    kernels = [x.split() for x in ks if x.split()[0] == "kernel" and len(x.split()) >= 2]
    if not kernels:
        return Need("FAIL", None, ["no kernel found"])
    if len(kernels) > 1:
        return Need("FAIL", None, ["more kernels than the updater keeps"])
    f = kernels[0]
    if f[1] == "none":
        return Need("FAIL", None, [TINYHAT_UNREAD])
    lines = [why for mark, why in (("no-initrd", TINYHAT_NO_INITRD), ("no-modules", TINYHAT_NO_MODULES))
             if mark in f[2:]]
    return verdict_lines(lines, f"1 kernel ({f[1]})")


def _tinyhat_kernel_lines(kv, installed):
    """K-tinyhat after the update: the running kernel is TINYHAT's boot/vmlinuz, with its modules."""
    run, boot = kv.get("running"), kv.get("boot")
    if not run:
        return ["kernel unverified: no running kernel listed"]
    if not boot or boot == "none":
        return [f"kernel unverified: {TINYHAT_UNREAD}"]
    out = [] if run == boot else [TINYHAT_NOT_BOOT]
    if run not in installed:
        out.append(NO_MODULES)
    return out


def _uki_kernels(ks, limit):
    """K-uki's image check: check-image.sh's "uki NAME OSREL", "version JSON" and "part TYPE PATH" lines."""
    ukis, versions, parts, bad, unfinished = {}, {}, {}, False, False
    for x in ks:
        f = x.split(None, 1)
        if f[0] == "uki" and len(f) == 2 and len(f[1].split()) == 2:
            name, osrel = f[1].split()
            ukis[name] = osrel
        elif f[0] == "part" and len(f) == 2 and len(f[1].split(None, 1)) == 2:
            typ, path = f[1].split(None, 1)
            parts[path] = typ
        elif f[0] == "version":
            try:
                j = json.loads(f[1])
                contents = [(c.get("type") or "", c.get("path") or "") for c in j["contents"]]
                if j.get("partial") or j.get("pending"):
                    unfinished = True
                else:
                    versions[j["version"]] = contents
            except (IndexError, KeyError, TypeError, AttributeError, ValueError):
                bad = True
    if not ukis:
        return Need("FAIL", None, ["no kernel found"])
    if bad or not versions:
        return Need("FAIL", None, ["kernel unverified: systemd-sysupdate listed no versions or contents"])
    lines, owner = {UKI_UNFINISHED} if unfinished else set(), {}
    for v, contents in versions.items():
        mine = [p.rsplit("/", 1)[1] for t, p in contents if t == "regular-file" and re.search(r"/EFI/Linux/[^/]+\.efi\Z", p)]
        owner.update(dict.fromkeys(mine, v))
        if not any(n in ukis for n in mine):
            lines.add(UKI_MISSING)
        elif not any(t != "partition" and not re.search(r"\.(efi|caibx)\Z", p) and not UKI_EXTENSION.search(p)
                     for t, p in contents):
            kinds = [parts.get(p, "-") for t, p in contents if t == "partition"]
            if UKI_VERITY not in kinds or not any(k not in ("-", UKI_VERITY) for k in kinds):
                lines.add(UKI_NO_IMAGE)
    for name, osrel in ukis.items():
        if name not in owner:
            lines.add(UKI_STRAY)
        elif osrel != owner[name]:
            lines.add(UKI_OSREL)
    if limit and len(ukis) > int(limit):
        lines.add("more kernels than the updater keeps")
    return verdict_lines(sorted(lines), f"{len(ukis)} UKI{'s' if len(ukis) != 1 else ''}, each with its image")


def judge_zfs_cache(sec):
    """A ZFS dataset (not /) mounted above an fstab mount needs its pool's zfs-list.cache (#20)."""
    tabs = [f[1] for f in (x.split() for x in _active(sec.file("/etc/fstab"))) if len(f) >= 2 and f[1].startswith("/")]
    have = {x.strip() for x in sec.cmd("zfs-list-cache") or () if x.strip()}
    pools = set()
    if not any(x.strip() for x in sec.cmd("zfs-list") or ()):   # zfs answered nothing: no evidence of a clean cache
        return Need("FAIL", None, ["zfs list gave no dataset"])
    for x in sec.cmd("zfs-list") or ():
        f = x.split()
        if len(f) < 2 or not f[1].startswith("/") or f[1] == "/":
            continue
        if any(t.startswith(f[1].rstrip("/") + "/") for t in tabs):
            pools.add(f[0].split("/")[0])
    miss = sorted(p for p in pools if p not in have)
    return verdict_lines([f"no /etc/zfs/zfs-list.cache/{p}" for p in miss],
                         None if pools else "no fstab mount under a ZFS mount")


def judge_image(sec, checks, policy=None, updates=None):
    """Step 2.  {need: Need} for sec (check-image.sh's sections).  UPDATES: image-state's count (0
    or None: never updated, so its sources are as its builder froze them)."""
    r = rules_of(checks)
    out = {}
    src = r.get("source")
    if src in (None, "S-none"):
        out["image:sources"] = skip(NO_RULE)
    elif not updates:
        out["image:sources"] = skip(U0)
    elif src not in SOURCE_RULES:
        out["image:sources"] = Need("FAIL", None, [f"unknown rule {src}"])
    else:
        out["image:sources"] = verdict_lines(SOURCE_RULES[src](sec))
    ld = r.get("loader")
    if ld in (None, "L-none"):
        out["image:loader"] = skip(NO_RULE)
    elif ld not in LOADER_RULES:
        out["image:loader"] = Need("FAIL", None, [f"unknown rule {ld}"])
    else:
        rule = LOADER_RULES[ld]
        out["image:loader"] = verdict_lines(rule(sec, checks) if ld in LOADER_TAKES_CHECKS else rule(sec))
    if r.get("mounts") == "M-zfs":
        out["image:zfs-cache"] = judge_zfs_cache(sec)
    out["image:free"] = judge_free(sec, policy)
    out["image:kernels"] = judge_kernels(sec, checks)
    return out


# --- step 3: after a boot ------------------------------------------------------------------------

def parse_mounts(lines):
    """[(target, source, fstype)] in mount order, from check-after.sh's mounts section: its first
    line says the format (mountinfo, mount-p, vfstab-p or mount).  Corpus lists are handed over
    directly to shadowed()."""
    lines = list(lines or ())
    if not lines:
        return []
    fmt = lines[0].split()[1] if lines[0].startswith("format ") and len(lines[0].split()) > 1 else "auto"
    out = []
    for x in lines[1:] if lines[0].startswith("format ") else lines:
        f = x.split()
        if not f:
            continue
        if fmt == "mountinfo" or (fmt == "auto" and " - " in x and len(f) >= 9):
            if " - " not in x:
                continue
            left, right = x.split(" - ", 1)
            lf, rf = left.split(), right.split()
            if len(lf) >= 5 and len(rf) >= 2:
                out.append((lf[4].replace("\\040", " "), rf[1], rf[0]))
        elif fmt == "vfstab-p":   # illumos: device - mountpoint fstype - no options
            if len(f) >= 4:
                out.append((f[2], f[0], f[3]))
        elif fmt == "mount-p":   # FreeBSD: device mountpoint fstype options 0 0
            if len(f) >= 3:
                out.append((f[1], f[0], f[2]))
        else:   # "SRC on TARGET type T (...)" or "SRC on TARGET (T, ...)"
            m = re.match(r"(\S+) on (\S+)(?: type (\S+)| \((\w+))?", x)
            if m:
                out.append((m.group(2), m.group(1), m.group(3) or m.group(4) or ""))
    return out


def shadowed(mounts):
    """Findings for a mount list in mount order: entry i is shadowed when a later entry has the
    same target, or a target that is a parent of i's (/ aside).  An autofs and what it mounts
    on the spot isn't: that is the automount working."""
    out = []
    for i, (t, _src, fs) in enumerate(mounts):
        if fs == "autofs":
            continue
        for tj, _sj, _fj in mounts[i + 1:]:
            if tj == t or (tj != "/" and t.startswith(tj.rstrip("/") + "/")):
                out.append(f"{t} is shadowed by a later mount on {tj}")
                break
    return out


BSD_B = ("B-bsd", "B-obsd", "B-ill", "B-alpbsd")


NO_STATE = "boot-state printed no state line"
NO_SERVICE_LIST = "the service listing printed no ok line"
NO_FSTAB_OK = "the fstab check printed no ok line"
NO_MOUNTS = "the mount list is empty"


def after_lines(sec, checks, steps=None):
    """{need: [line]}, or {need: None} where no rule applies (SKIP), from one reading.  Every
    reading must be positive: a check that printed nothing is a finding, never all clear.
    STEPS: in-guest.sh's steps of the update this reading follows (None for a pre-update one)."""
    r = rules_of(checks)
    out = {n: None for n in AFTER_NEEDS}
    boot, mounts, kernel = r.get("boot"), r.get("mounts"), r.get("kernel")
    bs = sec.cmd("boot-state") or []
    if boot == "B-lin":
        st, fl = [], []
        for x in bs:
            f = x.split(None, 1)
            if len(f) == 2 and f[0] == "state" and f[1] != "running":
                st.append(x)
            elif len(f) == 2 and f[0] == "init" and f[1] == "unknown":
                st.append(x)
            elif len(f) == 2 and f[0] == "failed":
                fl.append(x)
        if not any(x.startswith("state ") for x in bs):
            st.append(NO_STATE)
        out["after:boot-state"], out["after:failed-units"] = st, fl
    elif boot in BSD_B:
        found = [x.strip() for x in bs if x.startswith(("down ", "error "))]
        if not any(x.startswith(("ok ", "error ")) for x in bs):
            found.append(NO_SERVICE_LIST)
        out["after:boot-state"] = found
        out["after:failed-units"] = "boot-state"
    if mounts and mounts != "M-none":
        fc = [x.strip() for x in sec.cmd("fstab-check") or () if x.strip()]
        out["after:fstab"] = [x for x in fc if not x.startswith("ok ")]
        if not any(x.startswith("ok ") for x in fc) and not out["after:fstab"]:
            out["after:fstab"] = [NO_FSTAB_OK]
        if mounts == "M-haiku":
            out["after:shadow"] = "haiku"
        else:
            parsed = parse_mounts(sec.cmd("mounts"))
            out["after:shadow"] = shadowed(parsed) if parsed else [NO_MOUNTS]
    if kernel not in (None, "K-none", "K-haiku"):
        out["after:newest-kernel"] = newest_kernel_lines(sec.cmd("kernel") or [], kernel, sec, steps)
    return out


NOT_NEWEST = "the running kernel isn't the newest installed"
NO_MODULES = "the running kernel has no modules installed"
# K-ostree: /usr/lib/modules is the booted deployment's alone, so running against installed says
# nothing.  What boots is the deployment, so the after-check is which one did (bazzite.md, B7 fix).
OSTREE_NOT_DEFAULT = "the booted deployment isn't the default one"
OSTREE_NOT_STAGED = "the booted deployment isn't the one the update staged"
OSTREE_STAGED = re.compile(r"ostree: deployment ([0-9a-f]+) staged\b")
GRUBENV_KEY = {"default": "grubenv has a default key, which bootupd's grub.cfg boots",
               "next_entry": "grubenv has a next_entry key"}


def _ostree_lines(kv, run, installed, keys, steps):
    out = []
    if run not in installed:
        out.append(NO_MODULES)
    booted, dflt = kv.get("booted"), kv.get("default")
    if not booted or not dflt:
        return out + ["kernel unverified: rpm-ostree status gave no booted or default deployment"]
    if booted != dflt:
        out.append(OSTREE_NOT_DEFAULT)
    staged = [m.group(1) for m in (OSTREE_STAGED.match(s or "") for s in steps or ()) if m]
    if staged and booted.split(".", 1)[0] != staged[-1]:
        out.append(OSTREE_NOT_STAGED)
    out += [GRUBENV_KEY[k] for k in sorted(set(keys)) if k in GRUBENV_KEY]
    return out


def newest_kernel_lines(lines, rule, sec=None, steps=None):
    kv = {}
    installed, keys = [], []
    for x in lines:
        f = x.split(None, 1)
        if len(f) == 2 and f[0] == "installed":
            installed.append(f[1].strip())
        elif len(f) == 2 and f[0] == "grubenv-key":
            keys.append(f[1].strip())
        elif len(f) == 2:
            kv[f[0]] = f[1].strip()
    if "unverified" in kv:
        return [f"kernel unverified: {kv['unverified']}"]
    if rule == "K-cbm":
        return _cbm_kernel_lines(kv.get("running"), installed)
    if rule == "K-snapcore":
        return _snapcore_kernel_lines(kv, installed)
    if rule == "K-uki":
        return _uki_kernel_lines(kv, installed)
    if rule == "K-tinyhat":
        return _tinyhat_kernel_lines(kv, installed)
    if rule in ("K-deb", "K-fed", "K-void", "K-moss", "K-ostree", "K-gentoo", "K-anduinos", "K-abroot", "K-pve", "K-pika", "K-steamos",
                "K-slackware", "K-sdbu", "K-mga", "K-pclos"):
        run = kv.get("running")
        if not run or not installed:
            return ["kernel unverified: no running or installed kernel listed"]
        if rule == "K-ostree":
            return _ostree_lines(kv, run, installed, keys, steps)
        if rule == "K-abroot":
            # The present root's own modules; what boots is the root the master grub.cfg's
            # default leads to (after an upgrade the new one), and that one has to be running.
            out = [] if run in installed else [NO_MODULES]
            if not kv.get("present") or not kv.get("default"):
                return out + ["kernel unverified: no present or default root"]
            return out + ([] if kv["present"] == kv["default"] else [ABROOT_NOT_DEFAULT])
        if rule == "K-steamos":
            out = [] if run in installed else [NO_MODULES]
            if not kv.get("booted") or not kv.get("selected") or not kv.get("build"):
                return out + ["kernel unverified: no booted or selected slot, or no build"]
            if kv["booted"] != kv["selected"]:
                out.append(STEAMOS_NOT_SELECTED)
            wrote = [m.groups() for m in (STEAMOS_STEP.match(s or "") for s in steps or ()) if m]
            if wrote and (kv["booted"], kv["build"]) != wrote[-1]:
                out.append(STEAMOS_NOT_UPDATED)
            return out
        if run not in installed:
            return [NO_MODULES]
        return [] if version_key(run) == version_key(newest(installed)) else [NOT_NEWEST]
    if rule == "K-ill":
        bes = _beadm(sec.cmd("beadm-after") if sec is not None else None)
        if not bes:
            return ["kernel unverified: beadm lists no boot environment"]
        top = _newest_be(bes)
        return [] if "N" in top[1] and "R" in top[1] else [NOT_NEWEST]
    if rule == "K-fbsd":
        if kv.get("k") and kv.get("r"):
            return [] if kv["k"] == kv["r"] else [NOT_NEWEST]
        return ["kernel unverified: freebsd-version gave nothing"]
    m = kv.get("match")
    if m == "yes":
        return []
    if m == "no":
        return [NOT_NEWEST]
    return ["kernel unverified: no match line"]


def _cbm_kernel_lines(run, installed):
    """K-cbm: the running kernel is in /usr/lib64/kernel and the newest of its type there (CBM's
    default is the newest kernel of the running one's type: current and lts don't compete)."""
    names = [u for u in (cbm_uname(x) for x in installed) if u]
    if not run or not names:
        return ["kernel unverified: no running or installed kernel listed"]
    if run not in names:
        return [CBM_NOT_INSTALLED]
    typ = run.rsplit(".", 1)[-1]
    same = [u for u in names if u.rsplit(".", 1)[-1] == typ]
    return [] if version_key(run) == version_key(newest(same)) else [NOT_NEWEST]


def _snapcore_kernel_lines(kv, installed):
    """K-snapcore after the update: the kernel snap booted is modeenv's one current kernel, the
    run GRUB's kernel.efi links to it, and no trial is left (kernel_status empty).  The newest is
    snapd's choice, made by the refresh: what boots after it is the check."""
    booted = kv.get("booted")
    if not installed or not booted:
        return ["kernel unverified: no current or booted kernel snap listed"]
    out = [] if booted in installed else [SNAPCORE_NOT_CURRENT]
    if kv.get("link") not in installed:
        out.append(SNAPCORE_LINK)
    if len(installed) > 1 or kv.get("status", "-") != "-":
        out.append(SNAPCORE_TRYING)
    return out


def _uki_kernel_lines(kv, installed):
    """K-uki after the update: the version booted is the newest installed (by the order systemd-boot
    sorts by), and its UKI's name has no boot counter: its boot was blessed."""
    booted = kv.get("booted")
    if not booted or not installed:
        return ["kernel unverified: no booted or installed version listed"]
    newest_v = max(installed, key=functools.cmp_to_key(uapi_vercmp))
    out = [] if booted == newest_v else [UKI_NOT_NEWEST]
    if kv.get("unfinished"):
        out.append(UKI_UNFINISHED)
    name = kv.get(f"uki-of-{booted}")
    if not name:
        out.append(UKI_MISSING)
    elif UKI_COUNTER.search(name):
        out.append(UKI_UNBLESSED)
    return out


SKIP_WHY = {"boot-state": "this OS's service state is one list: after:boot-state", "haiku": "no stacked mounts on Haiku"}


def judge_after(before, after, checks, classed=None, steps=None):
    """Step 3.  BEFORE and AFTER are Sections (BEFORE None: a probe, one reading, every line
    standing).  {need: Need}: a line present in both is standing (LIMIT); new after the update,
    FAIL, unless limits.json classes that line (CLASSED {need: {"lines": [...]}}).  STEPS: the
    update's steps (result.json's merge.steps), which AFTER is judged against; never BEFORE."""
    a = after_lines(after, checks, steps if before is not None else None)
    b = after_lines(before, checks) if before is not None else None
    out = {}
    for n in AFTER_NEEDS:
        v = a[n]
        if v is None:
            out[n] = skip(NO_RULE)
        elif isinstance(v, str):
            out[n] = skip(SKIP_WHY.get(v, v))
        else:
            cl = _classed_lines(classed, n)
            old = set(b[n] if b is not None and isinstance(b[n], list) else ())
            standing = [x for x in v if b is None or x in old]
            new = [x for x in v if b is not None and x not in old]
            bad = [x for x in new if x not in cl]
            if bad:
                out[n] = Need("FAIL", None, bad + standing, standing=standing, new=bad)
            elif standing or new:
                out[n] = Need("LIMIT", None, standing + new, standing=standing + new)
            else:
                out[n] = Need("PASS")
    return out


def _classed_lines(classed, need):
    e = (classed or {}).get(need)
    return set((e or {}).get("lines") or ()) if isinstance(e, dict) else set()


def merge_gate(before, after, checks, classed=None, hooks_ok=True, hook_why=None, steps=None):
    """(ok, why, new lines): may this update merge?  No when a hook failed, or an after:* line is
    new against the pre-update boot and limits.json doesn't class it."""
    if not hooks_ok:
        return False, "a hook failed: " + (hook_why or "see hook-*.out"), []
    res = judge_after(before, after, checks, classed, steps)
    new = [f"{n}: {x}" for n in AFTER_NEEDS for x in res[n].new]
    if new:
        return False, "new against the pre-update boot: " + "; ".join(new[:5]), new
    return True, None, []


# --- step 4: new guests ----------------------------------------------------------------------------

FW_SEEN = {"bios": "bios", "q35": "bios", "uefi": "uefi", "uefi-sb": "uefi+secure-boot"}


def fw_matches(claim, seen):
    """The firmware a guest claims in the spec (facts' fw) against FIRMWARE_PROBE's answer."""
    return claim in FW_SEEN and FW_SEEN[claim] == seen


def new_guest_needs(sec, checks):
    """new:firmware (the firmware the guest claims is the one it booted), new:ssh (the hook ran
    at all), new:restic and new:rustic (--version), new:smoke (a backup of /etc and check)."""
    out = {"new:ssh": Need("PASS")}
    fw = (sec.cmd("firmware") or [""])[0].strip()
    claim = (checks or {}).get("fw")
    out["new:firmware"] = Need("PASS", fw) if fw_matches(claim, fw) \
        else Need("FAIL", None, [f"claims {claim}, booted {fw or 'nothing readable'}"])
    for tool, need in (("restic", "new:restic"), ("rustic", "new:rustic")):
        v = _active(sec.cmd(f"{tool}-version"))
        ok = bool(v) and not any(x.startswith("failed") for x in v)
        out[need] = Need("PASS", v[0][:80]) if ok else Need("FAIL", None, [f"{tool}-bko --version failed"])
    sm = [x.strip() for x in sec.cmd("smoke") or () if x.strip()]
    bad = [x for x in sm if x.startswith("failed")]
    out["new:smoke"] = Need("FAIL", None, bad) if bad or not sm else Need("PASS")
    return out


def probe_need(sec):
    """new:probe of a console guest (probe-redox.sh, probe-sculpt.sh, probe-qubes.sh)."""
    p = [x.strip() for x in sec.cmd("probe") or () if x.strip()]
    if any(x == "ok" for x in p):
        return Need("PASS")
    return Need("FAIL", None, [x for x in p if x != "ok"] or ["the probe said nothing"])


UPDATE_CHECK_EXIT = re.compile(r"exit (\d+)\Z")


def update_check_need(sec):
    """image:current of Sculpt (probe-sculpt.sh's `sculpt-update --check`, read only): a finding,
    never a FAIL.  PASS: the newest pc image of its release is installed; PASS with a note: exit 10,
    a newer one of its release is out (GuestTest2 update installs it), or exit 11, a newer Sculpt
    release is out (a new guest's job); SKIP: the check didn't run or failed (the index unreachable)."""
    lines = [x.strip() for x in sec.cmd("update-check") or () if x.strip()]
    if not lines:
        return skip("no sculpt-update --check ran")
    m = UPDATE_CHECK_EXIT.match(lines[0])
    rc = int(m.group(1)) if m else None
    said = re.sub(r"^sculpt-update: ", "", lines[-1]) if len(lines) > 1 else ""
    if rc == 0:
        return Need("PASS")
    if rc == 10:
        return Need("PASS", f"stale: a newer pc image of its release is out; GuestTest2 update installs it ({said})"[:200])
    if rc == 11:
        return Need("PASS", f"a newer Sculpt release is out, a new guest's job ({said})"[:200])
    return skip(f"sculpt-update --check {lines[0] if m else 'said nothing'}" + (f": {said}" if said else ""))


def release_check_need(sec):
    """image:current of Qubes OS (probe-qubes.sh's `make-qubes.sh --check`, read only): a finding,
    never a FAIL.  PASS: the guest's pinned ISO is the newest stable 4.x; PASS with a note: exit 10, a
    newer point release of its 4.N is out (a reinstall: docs/design/qubes.md Decision 5), or exit 11, a
    newer 4.N (a new guest's job); SKIP: the check didn't run or couldn't tell (the index unreachable)."""
    lines = [x.strip() for x in sec.cmd("update-check") or () if x.strip()]
    if not lines:
        return skip("no make-qubes.sh --check ran")
    m = UPDATE_CHECK_EXIT.match(lines[0])
    rc = int(m.group(1)) if m else None
    said = re.sub(r"^make-qubes: ", "", lines[-1]) if len(lines) > 1 else ""
    if rc == 0:
        return Need("PASS")
    if rc == 10:
        return Need("PASS", f"stale: a newer Qubes point release is out, a reinstall's job ({said})"[:200])
    if rc == 11:
        return Need("PASS", f"a newer Qubes release is out, a new guest's job ({said})"[:200])
    return skip(f"make-qubes.sh --check {lines[0] if m else 'said nothing'}" + (f": {said}" if said else ""))


# --- step 5: the log sweep --------------------------------------------------------------------------

# Whole escape sequences: CSI (with any of its parameter bytes 0-9:;<=>?, as OVMF's ESC [=3h), OSC,
# a charset pick and the one-byte ones (DECSC/DECRC, keypad, RIS's ESC c).  An ESC that starts none
# of them is dropped alone, but only once they are out (escapes).  _ESC_OLD: before escapes, what
# old baselines were normalized with (an ESC alone dropped at once, ESC c and ESC [=3h left).
_ESC_SEQ = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[()][A-Za-z0-9]|\x1b[78=>c]")
_ESC_OLD = re.compile(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[()][A-Za-z0-9]|\x1b[78=>]|\x1b")
# The BSD loaders' dual console (efi and comconsole) writes the same screen twice to the one serial
# port, interleaved byte by byte as fast as the host runs it, so a sequence of one is cut by the
# other's: "\x1b[H\x1b[-\x1b[01;01H\x1b[0;30m\x1b[2JJ" (freebsd15) is comconsole's ESC [ J with
# OVMF's own sequences and a spinner character inside it; dropping its ESC alone left "[-J", and
# which fragments were left changed from boot to boot.  Two more of the efi console's: OVMF draws
# an ESC that the loader prints through it as "←", so its RIS is "←c" ("\x1b←cc" is the two RIS
# interleaved: every freebsd, ghostbsd and hardenedbsd guest's "←cc"), and it backs over a spinner
# character by moving the cursor, in its own two-digit form ("-\x1b[01;01H"), not by a backspace
# (ghostbsd26-zfs's "←cc-[" in t2v-20261120T0601-2cfb).  escapes takes them out until nothing
# changes, so a sequence that one cut in two comes whole again once what was inside it is gone.
_EFI_ESC = re.compile(r"←(?=\x1b*c)")
_EFI_BS = re.compile(r"[|/\\-]\x1b\[\d\d;\d\dH")
_CTRL = re.compile(r"[\x00-\x08\x0b-\x1f\x7f]")
# A progress run of dots ("Building module(s)........ done.", zypper's "[....done]", a line of them
# alone) is as long as the host was slow: four or more are "...", which _DOTS leaves alone.
_DOTS = re.compile(r"\.{4,}")
# systemd's name for a running unit whose file became an alias ("Synthesized orphan unit
# 'orphaned-r6f2c...'", on an update from systemd 258 to 259) is a random 128-bit ID each boot; N
# for what _NUM made of its digits, so normalize stays stable.
_ORPHAN = re.compile(r"\borphaned-r[0-9a-fN]{16,}")
_BRK = re.compile(r"\[\s*\d+\.\d+\]")
_ISO = re.compile(r"\b\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:[.,]\d+)?(?:Z|[+-]\d{2}:?\d{2})?")
_SYSLOG = re.compile(r"\b(?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec) +\d{1,2} \d{2}:\d{2}:\d{2}\b")
_CLOCK = re.compile(r"\b\d{2}:\d{2}:\d{2}\b")
# A date's weekday and month names, and a TIME's AM or PM, change from day to day (or noon to
# noon) as its digits do, so an accepted line came back new the next day (aeon's snapper line
# "Thu 19 Nov 2026 03:21:07 PM UTC <3> Btrfs.cc(evalConfigInfo):115 ...", t2v-20261119T1609-5ed5;
# date(1)'s "Wed Nov 18 ... UTC 2026" in hwclock's lines, cloud-init's "Tue, 17 Nov 2026", a
# kernel's build date).  Only in a date's shape: a weekday before a number, a TIME or a month
# name; a month before a number or a TIME (_SYSLOG takes "Nov 19 03:21:07" whole) or after a
# number (19 Nov, 19-Nov-2026); AM or PM right after a TIME, never "PM:" (the kernel's).  Case as
# written, so "Monitor", "Marking", "may", "Sun's" stay.  Each takes N for a number too, so a
# line normalized before ("Thu N Nov N TIME AM UTC") comes out as the raw line does now, and
# WDAY and MONTH never match again: normalize stays stable.
_DAYS = (r"(?:Monday|Tuesday|Wednesday|Thursday|Friday|Saturday|Sunday"
         r"|Mon|Tues|Tue|Wed|Thurs|Thur|Thu|Fri|Sat|Sun)")
_MONTHS = (r"(?:January|February|March|April|May|June|July|August|September|October|November|December"
           r"|Jan|Feb|Mar|Apr|Jun|Jul|Aug|Sept|Sep|Oct|Nov|Dec)")
_DNUM = r"(?:\d{1,4}|N)\b"
_WEEKDAY = re.compile(rf"\b{_DAYS}\b(?=\.?,?[ \t]+(?:{_DNUM}|TIME\b|{_MONTHS}\b))")
_MONTH = re.compile(rf"\b{_MONTHS}\b(?=\.?,?[ \t-]+(?:{_DNUM}|TIME\b))")
_MONTH_AFTER = re.compile(rf"(\b(?:\d{{1,4}}|N)[ -]){_MONTHS}\b")
_AMPM = re.compile(r"\bTIME[ \t]+(?:AM|PM|am|pm)(?![\w:])")
_UUID = re.compile(r"\b[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\b")
# vm-update's host mount point (TMPDIR/vm-update-mount.GUEST.RANDOM) comes first and stops at the
# end of its own name, so what follows (/boot/efi) and a trailing ":" stay: mount points differ.
_RUNDIR = re.compile(r"(?:/[^\s/]+)*/vm-update-mount\.[\w.-]*\w"
                     r"|(?:/mnt/bko-ram/vm-update\.[^\s/]+|\S*/\.vm-update-run\.[^\s/]+|\S*/runs/t2v-[^\s/]+)\S*")
# Test2's copy of the repo on the host (COPY_ROOT/ID, ID a commit and maybe .DIRTY: t2/copy/c64cebe,
# t2/copy/3b00344.de67709fd) is in vm-update's own lines ("host mount: .../vm-mount --ro ...") and
# changes with every commit: every guest had them new each run.  Its tN/ form is an old baseline's.
_COPYDIR = re.compile(r"(?:/[^\s/]+)*/t[2N]/copy/[^\s/]+")
# A guest's own mktemp names under /tmp or /var/tmp (transactional-update's
# /tmp/transactional-update-l6Umk2, mktemp's /tmp/tmp.Va12wyap) are random each run, so their
# suffix is XXXXXX: after tmp. and the other known mktemp names (_MKTEMP_NAMES) any 6-12 letters and
# digits, after another name's last . or - only a suffix with a digit or a capital in it (so
# /tmp/foo-update stays).  A known name takes an all-lowercase suffix too: transactional-update's
# six of [A-Za-z0-9] are all lowercase about 0.5% of the time (aeon's transactional-update-yqdnwt
# was a new line, 2026-11-20).  Before _HEX and _NUM, and XXXXXX matches itself, so normalize stays
# stable and an old baseline's lNUmkN (or yqdnwt) comes out the same.
_MKTEMP_NAMES = ("tmp.", "transactional-update-", "grub-btrfs.")
_MKTEMP = re.compile(r"(/(?:var/)?tmp/(?:" + "|".join(re.escape(n) for n in _MKTEMP_NAMES)
                     + r"|[\w-]*[.-](?=[A-Za-z]*[A-Z\d])))[A-Za-z\d]{6,12}(?![\w.-])")
# SSH host keys made on a run's first boot (cloud-init's on ubuntu26-luks and -raid, FreeBSD's
# sshd on freebsd15-mirror, an update's new MLDSA key on pikaos4: images frozen by their builder)
# are new each run: a SHA256: fingerprint's base64, a public key's AAAA... and ssh-keygen's
# randomart rows (17 of " .o+=*BOX@%&#/^SE" between bars, alone on the line or after a "prog: ")
# go.  Each also takes what the normalizer made of it before (SHAN:..., a row's spaces squeezed),
# and what it leaves never matches again, so normalize stays stable.
_SSH_FP = re.compile(r"\bSHA(?:256|N):[A-Za-z0-9+/]{20,}={0,2}")
_SSH_KEY = re.compile(r"\bAAAA[A-Za-z0-9+/]{20,}={0,3}")
_RANDOMART = re.compile(r"(^\s*|:\s+)\|[ .o+=*BOX@%&#/^SE]{1,17}\|\s*$")
# Nix's base32 hashes after /nix/store/ and in gcroots/auto/ (whose names hash each run's
# /tmp/nix-build-PID-RANDOM/result): 32 of 0-9 a-z less e o t u; N for what _NUM made of digits.
_NIXHASH = re.compile(r"(/nix/store/|/gcroots/auto/)[0-9a-df-np-sv-zN]{16,32}(?=[-\"'/\s]|$)")
# 0x9aa000 has no word boundary after its x, so _HEX alone never sees it and _NUM made "NxNaaN"
# of it: every guest memory layout (e820, [mem 0x...], efi: SMBIOS=0x...) was new each boot.
# A zero count of errors or failures ("0 errors occurred", "Fail: 0", "failed=0") stays ZERO, not N:
# an accepted zero must never let a later real count through.
_COUNT_WORD = r"(?:errors?|failures?|failed|fails?|fatal|warnings?|problems?|critical)"
_ZERO_BEFORE = re.compile(r"(?i)(?<![\w.])0(\s+(?:[a-z]+\s+)?" + _COUNT_WORD + r"\b)")
_ZERO_AFTER = re.compile(r"(?i)(\b" + _COUNT_WORD + r"(?:\s*[:=]\s*|\s+))0(?![\w.])")
_HEX0X = re.compile(r"\b0[xX][0-9a-fA-F]+\b")
_HEX = re.compile(r"\b(?=[0-9a-fA-F]*\d)[0-9a-fA-F]{6,}\b")
_NUM = re.compile(r"\d+")
# What _NUM leaves of such a number (and of what was normalized before _HEX0X: old baselines):
# "Nx" then hex or N, whole.  After _NUM, so normalize stays stable (a 1920x1080 is HEX too).
_HEXNX = re.compile(r"\bN[xX][0-9a-fA-FN]+\b")
# The kernel prints a page frame number in hex without 0x ("CPA detected W^X violation: ... PFN
# 2f5a3"), so one under six digits came out of _NUM as NfNaN, NdN, Nfe or N, a new line whenever
# the PFN changed (proxmox9 in t2v-20261120T0601-2cfb, its W^X WARN accepted before as PFN N).
# After _HEXNX: it takes N for digits, so normalize stays stable and an old PFN NfN is HEX too.
_PFN = re.compile(r"\bPFN (?=[0-9a-fA-FN]*[\dN])[0-9a-fA-FN]+\b")
LINE_MAX = 300
LINES_MAX = 20000


def escapes(s):
    """S less its escape sequences, the BSD loaders' cut ones too (_EFI_ESC, _EFI_BS): whole ones
    out again and again until nothing changes, then any ESC still alone."""
    if "\x1b" not in s and "←" not in s:
        return s
    while True:
        t = _ESC_SEQ.sub("", _EFI_BS.sub("", _EFI_ESC.sub("\x1b", s)))
        if t == s:
            return s.replace("\x1b", "")
        s = t


def overstrike(s):
    """S as a terminal shows it: a backspace erases the character before it.  The BSD and illumos
    boot loaders spin "|", "/", "-" and a backslash, each followed by a backspace, on the serial
    console, between and inside what they print, as fast as the host loads them; with the
    backspaces only dropped (_CTRL), each boot's loader lines were new ones ("|/-/boot/kernel/zfs.ko
    \\size HEX at HEX")."""
    if "\b" not in s:
        return s
    out = []
    for ch in s:
        if ch == "\b":
            if out:
                out.pop()
        else:
            out.append(ch)
    return "".join(out)


def normalize(line, run_dirs=(), erase=True, rejoin=True):
    """A log line with what differs from boot to boot taken out, or "" for a line with nothing
    left (escape sequences, the BSD loaders' cut ones too, timestamps and a date's weekday, month
    and AM/PM, [ 12.345], UUIDs, 0x numbers, hex of 6 or more, a kernel's PFN,
    numbers but a zero count of errors or failures (ZERO), the run's directories and Test2's copy
    of the repo, mktemp suffixes under /tmp, SSH key fingerprints, public keys and randomart, Nix
    store hashes, systemd's orphaned-r IDs, what a backspace erases (a boot loader's spinner),
    progress dots past three).  Stable: normalize(normalize(x)) == normalize(x), and a line
    normalized before 0x numbers were HEX ("NxNaaN") comes out as the raw line does now.  ERASE
    false: backspaces are only dropped, as before overstrike; REJOIN false: escape sequences as
    before escapes (an ESC alone dropped at once, RIS's c left): sweep_lines' old baselines."""
    s = escapes(line) if rejoin else _ESC_OLD.sub("", line)
    if erase:
        s = overstrike(s)
    s = _CTRL.sub("", s)
    if rejoin and "←" in s:
        s = escapes(s)   # a "←c" that a backspace or a control character kept apart
    for d in run_dirs or ():
        if d:
            s = s.replace(d, "RUN")
    s = _RUNDIR.sub("RUN", s)
    s = _COPYDIR.sub("COPYDIR", s)
    s = _MKTEMP.sub(r"\1XXXXXX", s)
    s = _SSH_FP.sub("SHA256:KEY", s)
    s = _SSH_KEY.sub("KEY", s)
    s = _NIXHASH.sub(r"\1NIXHASH", s)
    s = _BRK.sub("", s)
    s = _RANDOMART.sub(r"\1|RANDOMART|", s)
    s = _ISO.sub("TIME", s)
    s = _SYSLOG.sub("TIME", s)
    s = _CLOCK.sub("TIME", s)
    s = _AMPM.sub("TIME", s)
    s = _WEEKDAY.sub("WDAY", s)
    s = _MONTH.sub("MONTH", s)
    s = _MONTH_AFTER.sub(r"\1MONTH", s)
    s = _UUID.sub("UUID", s)
    s = _ORPHAN.sub("orphaned-rHEX", s)
    s = _ZERO_BEFORE.sub(r"ZERO\1", s)
    s = _ZERO_AFTER.sub(r"\1ZERO", s)
    s = _HEX0X.sub("HEX", s)
    s = _HEX.sub("HEX", s)
    s = _NUM.sub("N", s)
    s = _HEXNX.sub("HEX", s)
    s = _PFN.sub("PFN HEX", s)
    s = _DOTS.sub("...", s)
    return " ".join(s.split())[:LINE_MAX]


# A kernel line that comes late, from its own thread, while a boot script writes a line: OpenBSD's
# floppy probe ("fd0 at fdc0 drive 1: density unknown", QEMU's) lands inside /etc/rc's lines on
# some hosts, anywhere in them ("reordering: ld.so ... smtpd-controlfd0 at fdc0 drive 1: density
# unknown", then the kernel's newline, the tty's \r and the rest " smtpd-dispatcher ... sshd."),
# so each boot made two new lines (openbsd8, openbsd8-crypt in t2v-20261120T0601-2cfb; they were
# accepted line by line).  Digits or N, so a baseline's normalized lines are read the same way.
# Only with its "\n\r" ending, the kernel's own: a line that merely has a prefix before the probe
# (a syslog file's "Nov 20 12:00:01 host /bsd: fd0 at ...\n", NetBSD's "[   1.0101218] fd0 at
# ...\r\n" on its console) is whole, and its prefix isn't glued onto the next line.
_LATE = (r"fd(?:\d+|N) at fdc(?:\d+|N) drive (?:\d+|N): ",)
_SPLICE = re.compile(r"(?<![^\r\n])([^\r\n]+?)((?:" + "|".join(_LATE) + r")[^\r\n]*)\n\r")
_SPLICED = re.compile(r".+?((?:" + "|".join(_LATE) + r").*)\Z")


def unsplice(text):
    """TEXT with each late kernel line (_LATE) that landed inside another line put on a line of its
    own before it, and the line it cut joined up again.  Stable: a late line alone stays."""
    if not text or not _SPLICE.search(text):
        return text
    return _SPLICE.sub(r"\2\n\1", text)


def normalized_set(text, run_dirs=()):
    out = set()
    for x in unsplice(text or "").splitlines()[-LINES_MAX:]:
        n = normalize(x, run_dirs)
        if n:
            out.add(n)
    return out


class Known(list):
    """known_filter's compiled patterns.  .lists: those of them that also head a list, whose
    indented lines (package names, wrapped) are dropped with them."""
    lists = ()


LIST_MARK = "list:"


# known-lines.json's sections every guest takes, whatever its package manager: "all", and "host"
# (what the host it was placed on prints through it: CPU, firmware, clocks).
EVERY_GUEST = ("all", "host")


def known_filter(known, pm=None):
    """The compiled patterns of known-lines.json: EVERY_GUEST's and PM's."""
    pats, heads = Known(), []
    for name in EVERY_GUEST + (pm,):
        for p in (known or {}).get(name) or ():
            is_list = p.startswith(LIST_MARK)
            try:
                rx = re.compile(p[len(LIST_MARK):] if is_list else p)
            except re.error:
                continue
            pats.append(rx)
            if is_list:
                heads.append(rx)
    pats.lists = heads
    return pats


def drop_lists(text, heads):
    """TEXT less the indented lines under a line that a list: pattern matches."""
    if not heads:
        return text
    out, inside = [], False
    for raw in (text or "").splitlines()[-LINES_MAX:]:
        if inside and raw[:1] in (" ", "\t") and raw.strip():
            continue
        out.append(raw)
        n = normalize(raw)
        inside = bool(n) and any(h.search(n) for h in heads)
    return "\n".join(out)


# The (erase, rejoin) forms a raw line had before overstrike and escapes, by whether it has a
# backspace in it and whether an ESC or OVMF's "←".
OLD_FORMS = {(False, False): (), (True, False): ((False, True),), (False, True): ((True, False),),
             (True, True): ((False, True), (True, False), (False, False))}


def sweep_lines(sources, known, baseline, older=()):
    """Step 5.  SOURCES {name: text}, KNOWN the compiled patterns, BASELINE the accepted lines or
    None (no baseline yet: every line is new), OLDER texts of the same guest's earlier logs on
    this host (for the seen_before tag only).  [{line, source, seen_before}], sorted.  A baseline
    line counts as normalize makes it now too, so a normalizer that learns a pattern keeps lines
    accepted before it (and a late kernel line accepted inside another line counts alone too,
    unsplice); a line with a backspace or an escape sequence in it is accepted as the baseline has
    it from before overstrike and escapes too (OLD_FORMS), since a stored line can't be erased or
    rejoined again."""
    base = set(baseline or ())
    base |= {normalize(x) for x in base}
    base |= {m.group(1) for m in map(_SPLICED.match, list(base)) if m}   # a late line accepted spliced
    seen = set()
    for t in older or ():
        seen |= normalized_set(t)
    out = {}
    heads = getattr(known, "lists", ())
    for src, text in sorted((sources or {}).items()):
        text = drop_lists(unsplice(text), heads)
        before = {}
        if base and any(c in (text or "") for c in "\b\x1b←"):
            for x in text.splitlines()[-LINES_MAX:]:
                forms = {normalize(x, erase=e, rejoin=r) for e, r in OLD_FORMS[("\b" in x, "\x1b" in x or "←" in x)]}
                if forms:
                    before.setdefault(normalize(x), set()).update(forms)
        for n in sorted(normalized_set(text)):
            if n in base or before.get(n, set()) & base or any(p.search(n) for p in known or ()):
                continue
            if n not in out:
                out[n] = {"line": n, "source": src, "seen_before": n in seen}
    return [out[k] for k in sorted(out)]


# --- limits and verdicts ---------------------------------------------------------------------------

def apply_limits(needs, details, classed):
    """NEEDS {need: value}: a LIMIT, or a FAIL of image checks, whose every line limits.json
    classes is LIMIT; any other LIMIT is LIMIT-NEW."""
    out = {}
    for n, v in needs.items():
        cl = _classed_lines(classed, n)
        d = details.get(n)
        lines = list(getattr(d, "lines", None) or [])
        if v == "LIMIT":
            out[n] = "LIMIT" if lines and all(x in cl for x in lines) else "LIMIT-NEW"
        elif v == "FAIL" and n.startswith("image:") and lines and all(x in cl for x in lines):
            out[n] = "LIMIT"
        else:
            out[n] = v
    return out


def verdict_of(needs, harness_why=None):
    """(verdict, class, to_class_only).  To be classed: a FAIL whose only causes are logs: DIFF and
    LIMIT-NEW standing lines; it never reruns and feeds no stop rule."""
    if harness_why:
        return "HARNESS", "harness", False
    bad = {n: v for n, v in needs.items() if v in ("FAIL", "LIMIT-NEW", "DIFF")}
    if not bad:
        return "PASS", "pass", False
    only = all(v in ("DIFF", "LIMIT-NEW") for v in bad.values())
    return "FAIL", "fail", only


def match_flake(guest, tail, flakes):
    """The known flake whose pattern matches vm-update's failure TAIL (result.json's last lines,
    never the whole log, where in-guest.sh's retry loops leave such lines behind)."""
    text = "\n".join(tail) if isinstance(tail, (list, tuple)) else (tail or "")
    for f in flakes or ():
        if f.get("guest") not in (guest, "*"):
            continue
        try:
            if re.search(f.get("pattern") or r"(?!)", text, re.M):
                return f
        except re.error:
            continue
    return None


def only_fail_needs(needs):
    """What the runner feeds StopEngine: FAIL needs only (a LIMIT-NEW doesn't stop a family)."""
    return {n: v for n, v in (needs or {}).items() if v == "FAIL"}


# --- step 6: grades -----------------------------------------------------------------------------------

OFFLINE = ("redox", "sculpt2610", "qubes43")


def grade(guest, row, has_check, backup_ok, generation_pass):
    """The guest's grade (contract 2.1's table).  ROW its newest decisive row at the current key
    (or None); HAS_CHECK testvm/stictest1/G/check.sh exists; BACKUP_OK its stic and holt cells
    have a PASS at their current keys; GENERATION_PASS a PASS at this generation exists."""
    needs = (row or {}).get("needs") or {}
    v = (row or {}).get("verdict")
    if needs.get("try") == "FAIL" or needs.get("new:probe") == "FAIL" or needs.get("new:ssh") == "FAIL":
        return "unusable"
    if guest in OFFLINE:
        return "offline-only"
    if not has_check:
        return "not covered"
    if not generation_pass or v != "PASS":
        return "unverified"
    limit = any(x in ("LIMIT", "LIMIT-NEW") for x in needs.values())
    return "solid" if backup_ok and not limit else "usable"
