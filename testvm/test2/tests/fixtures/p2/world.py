"""A synthetic world for P2's tests (U2.2-U2.6): a fixture checkout (git), BKO_GIT's three
forks, both hosts' facts and a seeded ledger.  Nothing here touches a host or a default root.

    w = World(tmpdir)            the checkout: 47 SticTest checks, 92 HoltTest sources and 9
                                 variants, 13 gate cells, 100 guests, 7 images, with the real classes.json,
                                 drive.py, affected.sh and ram-sizes.tsv, and estimates of its own
                                 (like=made(): the same, copied)
    w.facts()                    {host: facts}, as facts_host.py gives them
    w.ctx(rows, facts=..., **options)   a plan.Ctx
    w.plan(text, rows, ...)      words.parse + plan.make
    w.seed(plan)                 PASS rows at each cell's current keys (one per distinct key)

All names, hashes and times are synthetic; the hosts' names are the only real ones.
"""

import atexit
import copy
import functools
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
TEST2 = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))     # testvm/test2
WT = os.path.dirname(os.path.dirname(TEST2))
sys.path.insert(0, TEST2)

from t2lib import ledger, plan, words   # noqa: E402

HOSTS = ("chopin", "cinqcent")
OSES = ("linux", "freebsd", "netbsd", "openbsd", "dragonfly", "omnios", "illumos", "haiku")
STIC_OS = {"freebsd15": "freebsd", "freebsd15-ufs": "freebsd", "hardenedbsd15": "freebsd", "ghostbsd26": "freebsd",
           "ghostbsd26-zfs": "freebsd", "hardenedbsd15-zfs": "freebsd", "freebsd14": "freebsd", "freebsd15-geli": "freebsd", "netbsd11": "netbsd",
           "alpinebsd": "netbsd", "openbsd8": "openbsd", "dragonfly6": "dragonfly", "omnios60": "omnios",
           "oi2610": "omnios", "haiku6": "haiku", "openbsd8-crypt": "openbsd"}
GUESTS = ("aerynos alpine324 alpinebsd arch artix-dinit artix-s6 cachyos debian12 debian13 debian13-stack debian13-zfs "
          "devuan6 dragonfly6 fedora44 fedora44-raid fedora44-uefi freebsd14 freebsd15 freebsd15-builder "
          "freebsd15-geli freebsd15-mirror freebsd15-ufs ghostbsd26 ghostbsd26-zfs haiku6 hardenedbsd15 hardenedbsd15-zfs mint22 mx25 "
          "netbsd11 nixos2605 omarchy omnios60 omnios60-mirror openbsd8 pop24 redox rocky10 rocky10-lvm "
          "rocky10-raid5 sculpt2610 tumbleweed ubuntu24 ubuntu26-raid ubuntu26-uefi ubuntu26-zfs ubuntu26-zfsmirror "
          "void-musl zorin18 endeavouros endeavouros-grub manjaro ubuntu26-luks chimera kinoite44 chimera-uefi "
          "chimera-zfs gentoo gentoo-systemd cachyos-zfs anduinos2 neon24 garuda biglinux vanilla3 oi2610 oi2610-bios pikaos4 pikaos4-luks proxmox9 proxmox9-mirror microos aeon ubuntu24-uefi ubuntu24-luks solus49 elementary8 elementary8-luks void-zbm void-zbm-enc freebsd15-geli-bios freebsd15-geli-ufs slackware15 slackware15-uefi").split()
UEFI = set("aerynos alpinebsd debian13-stack fedora44-raid fedora44-uefi freebsd15-geli omarchy pop24 ubuntu26-raid "
           "ubuntu26-uefi ubuntu26-zfs endeavouros endeavouros-grub manjaro ubuntu26-luks kinoite44 chimera-uefi "
           "chimera-zfs gentoo gentoo-systemd cachyos-zfs anduinos2 neon24 garuda biglinux vanilla3 oi2610 pikaos4 pikaos4-luks proxmox9 proxmox9-mirror microos aeon ubuntu24-uefi ubuntu24-luks solus49 elementary8 elementary8-luks void-zbm void-zbm-enc freebsd15-geli-ufs".split())
PLATS = words.PLATS
# The checkout's files copied from the real tree; the last two are drive.py's host table.  No cell's
# key may take one in whole: its golden would break with the next commit that edits the file
# (test_world_real.py).  estimates.tsv and the SticTest README aren't among them, as the goldens
# print the estimates (World.make_estimates).
REAL = ("testvm/stictest1/drive.py", "testvm/compare/affected.sh", "testvm/holttest1d/ram-sizes.tsv",
        "testvm/test2/classes.json", "testvm/hosts.json", "testvm/test2/t2lib/hosts.py")
UEFI.add("slackware15-uefi")
NEW_GUESTS = set("endeavouros endeavouros-grub manjaro ubuntu26-luks chimera kinoite44 fedora44-raid ubuntu26-raid rocky10-raid5 freebsd15-mirror "
                 "omnios60 omnios60-mirror chimera-uefi chimera-zfs gentoo gentoo-systemd cachyos-zfs anduinos2 neon24 garuda biglinux vanilla3 oi2610 oi2610-bios pikaos4 pikaos4-luks proxmox9 proxmox9-mirror microos aeon ubuntu24-uefi ubuntu24-luks solus49 elementary8 elementary8-luks hardenedbsd15-zfs void-zbm void-zbm-enc freebsd15-geli-bios freebsd15-geli-ufs slackware15 slackware15-uefi".split())
PM = {"apt": "debian12 debian13 debian13-stack debian13-zfs devuan6 mint22 mx25 pop24 ubuntu24 ubuntu26-raid ubuntu26-uefi "
             "ubuntu26-zfs ubuntu26-zfsmirror zorin18 ubuntu26-luks anduinos2 neon24 pikaos4 pikaos4-luks proxmox9 proxmox9-mirror ubuntu24-uefi ubuntu24-luks elementary8 elementary8-luks",
      "dnf": "fedora44 fedora44-raid fedora44-uefi rocky10 rocky10-lvm rocky10-raid5", "rpm-ostree": "kinoite44",
      "pacman": "arch artix-dinit artix-s6 cachyos omarchy endeavouros endeavouros-grub manjaro cachyos-zfs garuda biglinux",
      "zypper": "tumbleweed", "xbps": "void-musl void-zbm void-zbm-enc", "apk": "alpine324 chimera chimera-uefi chimera-zfs", "moss": "aerynos",
      "NixOS": "nixos2605", "portage": "gentoo gentoo-systemd", "abroot": "vanilla3", "tukit": "microos aeon", "eopkg": "solus49", "slackpkg": "slackware15 slackware15-uefi",
      "FreeBSD": "freebsd14 freebsd15 freebsd15-geli freebsd15-geli-bios freebsd15-geli-ufs freebsd15-mirror freebsd15-ufs ghostbsd26 ghostbsd26-zfs hardenedbsd15 hardenedbsd15-zfs",
      "NetBSD": "netbsd11 alpinebsd", "OpenBSD": "openbsd8", "DragonFly": "dragonfly6", "SunOS": "omnios60 omnios60-mirror oi2610 oi2610-bios",
      "Haiku": "haiku6", "Redox": "redox", "Sculpt": "sculpt2610"}
# guix15-luks (2026-11-24, docs/design/guix.md guix15-luks): GuestTest2's and a HoltTest2 source.
REG_GUESTS_GUIX_LUKS = ["guix15-luks"]
# guix15-lvm and guix15-zfs (2026-12-02, docs/design/guix.md "guix15-lvm and guix15-zfs"): the same.
REG_GUESTS_GUIX_NEW = ["guix15-lvm", "guix15-zfs"]
# qubes43 (2026-12-02, docs/design/qubes.md F3): GuestTest2's, a console probe; since 2026-12-27 (F8) a
# HoltTest2 source too (family Obscure), UEFI, read off its disks (kind offline, in the UEFI rescuer).
REG_GUESTS_QUBES = ["qubes43"]
# The guests registered on 2026-11-18 (the user's "add HoltTest2 and GuestTest2 to this loop"):
# all eleven are GuestTest2's; guix15, guix15-bios, kali, leap16, truenas25 and uc24 are
# HoltTest2 sources too, and GUEST_ONLY's aren't yet (no corpus dump: holt/tests/corpus/README.md).
REG_GUESTS = ("alpine324-uefi alpine324-lvm alpine324-luks guix15 guix15-bios kali leap16 openbsd8-crypt "
              "truenas25 truenas25-mirror uc24").split()
GUEST_ONLY = ("alpine324-uefi", "alpine324-lvm", "alpine324-luks", "openbsd8-crypt", "truenas25-mirror")
GUESTS += REG_GUESTS + REG_GUESTS_GUIX_LUKS + REG_GUESTS_GUIX_NEW + REG_GUESTS_QUBES
UEFI |= set("alpine324-uefi alpine324-lvm alpine324-luks guix15 guix15-luks guix15-lvm guix15-zfs kali leap16 truenas25 uc24 qubes43".split())
NEW_GUESTS |= set("alpine324-uefi alpine324-lvm alpine324-luks guix15 guix15-bios guix15-luks guix15-lvm guix15-zfs kali leap16 openbsd8-crypt uc24".split())
PM["apk"] += " alpine324-uefi alpine324-lvm alpine324-luks"
PM["apt"] += " kali"
PM["zypper"] += " leap16"
PM["OpenBSD"] += " openbsd8-crypt"
PM.update({"Guix": "guix15 guix15-bios guix15-luks guix15-lvm guix15-zfs", "truenas": "truenas25 truenas25-mirror", "snap": "uc24", "Qubes": "qubes43"})
PM_OF = {g: pm for pm, gs in PM.items() for g in gs.split()}
LINUX_PMS = ("apt", "dnf", "pacman", "zypper", "xbps", "apk", "moss", "rpm-ostree", "portage", "abroot", "tukit", "eopkg", "slackpkg")
SECTION = {"rpm-ostree": "ostree"}          # in-guest.sh's Linux.NAME, where it isn't the pm's
BSD_PLAT = {"freebsd15": "freebsd", "freebsd15-mirror": "freebsd", "freebsd15-geli": "freebsd",
            "freebsd15-geli-bios": "freebsd", "freebsd15-geli-ufs": "freebsd", "freebsd14": "freebsd", "ghostbsd26": "freebsd",
            "ghostbsd26-zfs": "freebsd", "hardenedbsd15": "freebsd", "hardenedbsd15-zfs": "freebsd", "netbsd11": "netbsd", "alpinebsd": "netbsd",
            "openbsd8": "openbsd", "dragonfly6": "dragonfly", "omnios60": "illumos", "omnios60-mirror": "illumos",
            "oi2610": "illumos", "oi2610-bios": "illumos", "haiku6": "haiku"}
BSD_RESCUER = {"freebsd15": "freebsd15-ufs", "freebsd15-mirror": "freebsd15-ufs", "freebsd15-geli": "freebsd15-ufs",
               "freebsd15-geli-bios": "freebsd15-ufs", "freebsd15-geli-ufs": "freebsd15-ufs", "freebsd14": "freebsd15-ufs",
               "ghostbsd26": "freebsd15-ufs", "ghostbsd26-zfs": "freebsd15-ufs", "hardenedbsd15": "freebsd15-ufs", "hardenedbsd15-zfs": "freebsd15-ufs",
               "netbsd11": "netbsd11", "alpinebsd": "netbsd11", "openbsd8": "openbsd8-newduid.qcow2",
               "dragonfly6": "dragonfly6-newfsid.qcow2", "omnios60": "omnios60-reguid.qcow2",
               "omnios60-mirror": "omnios60-reguid.qcow2", "oi2610": "omnios60-reguid.qcow2",
               "oi2610-bios": "omnios60-reguid.qcow2", "haiku6": "haiku6"}
BSD_PLAT["openbsd8-crypt"] = "openbsd"      # (a guest only: GUEST_ONLY)
BSD_RESCUER["openbsd8-crypt"] = "openbsd8-newduid.qcow2"
# OmniOS r151060 (2026-11-27, plan (b)): omnios60 and omnios60-mirror took omnios58's and
# omnios58-mirror's places in every family (HoltTest2's too since their corpus dumps,
# 1cf4eb38), and omnios60's copy is every illumos source's rescuer.  The r151058 two are
# guest/spec.json "excluded" only (RETIRED: in no family, not in the world's vms/).
RETIRED = ("omnios58", "omnios58-mirror")
LINUX_PMS += ("snap",)                      # uc24's Linux.snapcore
SECTION["snap"] = "snapcore"
# systemd-sysupdate (2026-12-09, docs/design/gnome-os.md GN5): in-guest.sh's Linux.sysupdate, the
# pm of KDE Linux and GNOME OS (pkgset.sh's "base pm sysupdate"); their guests come with GN8 and K8.
LINUX_PMS += ("sysupdate",)
# pclinuxos and pclinuxos-bios (2026-12-02, docs/design/pclinuxos.md PC4): SticTest2's and
# GuestTest2's, and HoltTest2 sources.
REG_GUESTS_PCLOS = ["pclinuxos", "pclinuxos-bios"]
GUESTS += REG_GUESTS_PCLOS
UEFI.add("pclinuxos")
NEW_GUESTS |= set(REG_GUESTS_PCLOS)
PM["dnf-pclos"] = " ".join(REG_GUESTS_PCLOS)
PM_OF.update({g: "dnf-pclos" for g in REG_GUESTS_PCLOS})
LINUX_PMS += ("dnf-pclos",)
SECTION["dnf-pclos"] = "pclos"              # in-guest.sh's Linux.pclos
# mageia10 (2026-12-03, docs/design/mageia.md F19): SticTest2's and GuestTest2's, and a HoltTest2 source.
GUESTS.append("mageia10")
UEFI.add("mageia10")
NEW_GUESTS.add("mageia10")
PM["urpmi"] = "mageia10"
PM_OF["mageia10"] = "urpmi"
LINUX_PMS += ("urpmi",)
# tinyhat64 (2026-12-08, docs/design/tinyhat.md TH7): SticTest2's, GuestTest2's (a probe) and a
# HoltTest2 source, with its +bigger and +smaller cells.
GUESTS.append("tinyhat64")
UEFI.add("tinyhat64")
PM["tinyhat"] = "tinyhat64"
PM_OF["tinyhat64"] = "tinyhat"
LINUX_PMS += ("tinyhat",)
# debian13-hostile and debian13-4kn (2026-12-04, OtterGrind1 r4 C-GUESTS): HoltTest2 sources
# only (HOLT_ONLY): no SticTest2 or GuestTest2 cell (vm-mount's 4Kn and PARTLABEL handling is
# HoltTest2's).
HOLT_ONLY = ("debian13-hostile", "debian13-4kn")
GUESTS += HOLT_ONLY
UEFI |= set(HOLT_ONLY)
NEW_GUESTS |= set(HOLT_ONLY)
PM["apt"] += " " + " ".join(HOLT_ONLY)
PM_OF.update({g: "apt" for g in HOLT_ONLY})
# alpine325 (2026-12-07): SticTest2's and GuestTest2's, and a HoltTest2 source; BIOS, like alpine324.
GUESTS.append("alpine325")
NEW_GUESTS.add("alpine325")
PM["apk"] += " alpine325"
PM_OF["alpine325"] = "apk"
# kubuntu2604 (2026-12-10, docs/design/kubuntu.md): GuestTest2's and a HoltTest2 source (family U),
# UEFI; no SticTest2 check yet (no stictest1/kubuntu2604).
GUESTS.append("kubuntu2604")
UEFI.add("kubuntu2604")
NEW_GUESTS.add("kubuntu2604")
PM["apt"] += " kubuntu2604"
PM_OF["kubuntu2604"] = "apt"
# pearos2611 (2026-12-12, docs/design/pearos.md): GuestTest2's and a HoltTest2 source (family A),
# UEFI; no SticTest2 check (no stictest1/pearos2611).
GUESTS.append("pearos2611")
UEFI.add("pearos2611")
NEW_GUESTS.add("pearos2611")
PM["pacman"] += " pearos2611"
PM_OF["pearos2611"] = "pacman"
# kdelinux (2026-12-12, docs/design/kde-linux.md K8): SticTest2's (K6), GuestTest2's and a HoltTest2
# source (1Obscure), UEFI; systemd-sysupdate (LINUX_PMS's sysupdate, above).
GUESTS.append("kdelinux")
UEFI.add("kdelinux")
NEW_GUESTS.add("kdelinux")
PM["sysupdate"] = "kdelinux"
PM_OF["kdelinux"] = "sysupdate"
# gentoo-btrfs (2026-12-13, docs/design/gentoo-finish.md GF4): GuestTest2's and a HoltTest2 source
# (family G), UEFI, held until built; SticTest2's too (testvm/stictest1/gentoo-btrfs).
GUESTS.append("gentoo-btrfs")
UEFI.add("gentoo-btrfs")
NEW_GUESTS.add("gentoo-btrfs")
PM["portage"] += " gentoo-btrfs"
PM_OF["gentoo-btrfs"] = "portage"
# gentoo-sdboot (2026-12-13, docs/design/gentoo-finish.md): GuestTest2's and a HoltTest2 source
# (family G), UEFI, held until built; no SticTest2 check (gentoo's and gentoo-systemd's file systems).
GUESTS.append("gentoo-sdboot")
UEFI.add("gentoo-sdboot")
NEW_GUESTS.add("gentoo-sdboot")
PM["portage"] += " gentoo-sdboot"
PM_OF["gentoo-sdboot"] = "portage"
# gentoo-uki (2026-12-13, docs/design/gentoo-finish.md): GuestTest2's and a HoltTest2 source
# (family G), UEFI, held until built; no SticTest2 check (gentoo's and gentoo-systemd's file systems).
GUESTS.append("gentoo-uki")
UEFI.add("gentoo-uki")
NEW_GUESTS.add("gentoo-uki")
PM["portage"] += " gentoo-uki"
PM_OF["gentoo-uki"] = "portage"
# gentoo-luks and gentoo-ugrd (2026-12-13, docs/design/gentoo-finish.md GF6a, GF7): GuestTest2's and
# HoltTest2 sources (family G), UEFI, held until built; no SticTest2 check (gentoo's file systems,
# and gentoo-btrfs's @ and @home).
for _g in ("gentoo-luks", "gentoo-ugrd"):
    GUESTS.append(_g)
    UEFI.add(_g)
    NEW_GUESTS.add(_g)
    PM["portage"] += " " + _g
    PM_OF[_g] = "portage"
# tuxedo (2026-12-13, docs/design/tuxedo.md): GuestTest2's and a HoltTest2 source (family U), UEFI,
# held until published; no SticTest2 check (no stictest1/tuxedo).
GUESTS.append("tuxedo")
UEFI.add("tuxedo")
NEW_GUESTS.add("tuxedo")
PM["apt"] += " tuxedo"
PM_OF["tuxedo"] = "apt"
# steamos3 (2026-12-14, docs/design/steamos.md S8): SticTest2's (S6), GuestTest2's and a HoltTest2
# source (1Obscure), UEFI; steamos-update (in-guest.sh's Linux.steamos).
GUESTS.append("steamos3")
UEFI.add("steamos3")
NEW_GUESTS.add("steamos3")
LINUX_PMS += ("steamos",)
PM["steamos"] = "steamos3"
PM_OF["steamos3"] = "steamos"
# deepin25 (2026-12-14, docs/design/deepin.md "The farm guest"): a HoltTest2 source only (family
# Obscure; HOLT_ONLY: immutable deepin has no vm-update path, so no GuestTest2 cell), UEFI, held
# until its corpus dump; no SticTest2 check.
HOLT_ONLY += ("deepin25",)
GUESTS.append("deepin25")
UEFI.add("deepin25")
NEW_GUESTS.add("deepin25")
PM["apt"] += " deepin25"
PM_OF["deepin25"] = "apt"
# ultramarine45 (2026-12-15, docs/design/ultramarine.md "The farm guest (ultramarine45)"): GuestTest2's
# and a HoltTest2 source (family F), UEFI, held until its corpus dump; no SticTest2 check.
GUESTS.append("ultramarine45")
UEFI.add("ultramarine45")
NEW_GUESTS.add("ultramarine45")
PM["dnf"] += " ultramarine45"
PM_OF["ultramarine45"] = "dnf"
# debian14 (2026-12-16, docs/design/debian14.md "The farm guest (debian14)"): GuestTest2's and a
# HoltTest2 source (family D), UEFI, held until its corpus dump; no SticTest2 check.
GUESTS.append("debian14")
UEFI.add("debian14")
NEW_GUESTS.add("debian14")
PM["apt"] += " debian14"
PM_OF["debian14"] = "apt"
# rocky10-thinlvm (2026-12-21, make-rocky.sh --thinlvm): GuestTest2's and a HoltTest2 source
# (family F), BIOS, held until built; no SticTest2 check (rocky10-lvm's file systems).
GUESTS.append("rocky10-thinlvm")
NEW_GUESTS.add("rocky10-thinlvm")
PM["dnf"] += " rocky10-thinlvm"
PM_OF["rocky10-thinlvm"] = "dnf"
# lubuntu2604 (2026-12-21, docs/design/lubuntu.md "Left for the main machine"): GuestTest2's and a
# HoltTest2 source (family U), UEFI, held until its corpus dump; no SticTest2 check.
GUESTS.append("lubuntu2604")
UEFI.add("lubuntu2604")
NEW_GUESTS.add("lubuntu2604")
PM["apt"] += " lubuntu2604"
PM_OF["lubuntu2604"] = "apt"
# peppermint (2026-12-23, docs/design/peppermint.md "What only the main machine can do"):
# GuestTest2's and a HoltTest2 source (family Obscure), UEFI, held until published and its
# corpus dump is in; no SticTest2 check.
GUESTS.append("peppermint")
UEFI.add("peppermint")
NEW_GUESTS.add("peppermint")
PM["apt"] += " peppermint"
PM_OF["peppermint"] = "apt"
# sparky (2026-12-23, docs/design/sparky.md "The farm guest (sparky)"): GuestTest2's and a
# HoltTest2 source (family Obscure), UEFI, held until published and its corpus dump is in; no
# SticTest2 check.
GUESTS.append("sparky")
UEFI.add("sparky")
NEW_GUESTS.add("sparky")
PM["apt"] += " sparky"
PM_OF["sparky"] = "apt"
# mageia10-luks (2026-12-26, docs/design/mageia.md "What F18b registered"): SticTest2's and
# GuestTest2's, and a HoltTest2 source; held (holds.json) until its corpus dump, which this
# world doesn't have.
GUESTS.append("mageia10-luks")
UEFI.add("mageia10-luks")
NEW_GUESTS.add("mageia10-luks")
PM["urpmi"] += " mageia10-luks"
PM_OF["mageia10-luks"] = "urpmi"
# openkylin (2026-12-26, docs/design/openkylin.md "HoltTest guest"): a HoltTest2 source only (family
# Obscure; HOLT_ONLY: no vm-update path for kylin's ostree yet), UEFI, held until its corpus dump;
# no SticTest2 check.
HOLT_ONLY += ("openkylin",)
GUESTS.append("openkylin")
UEFI.add("openkylin")
NEW_GUESTS.add("openkylin")
PM["apt"] += " openkylin"
PM_OF["openkylin"] = "apt"
# kinoite45 (2026-12-28, docs/design/bazzite45-aurora.md "What P4 did"): SticTest2's (kinoite44's
# check) and GuestTest2's, and a HoltTest2 source (family F), UEFI.
GUESTS.append("kinoite45")
UEFI.add("kinoite45")
NEW_GUESTS.add("kinoite45")
PM["rpm-ostree"] += " kinoite45"
PM_OF["kinoite45"] = "rpm-ostree"
# dragonfly6-uefi (2026-12-28, make-dragonfly.sh --uefi): GuestTest2's and a HoltTest2 source
# (family BSD), dragonfly6 on GPT started by UEFI, its rescuer dragonfly6's; held until its first
# PASS; no SticTest2 check.
GUESTS.append("dragonfly6-uefi")
UEFI.add("dragonfly6-uefi")
NEW_GUESTS.add("dragonfly6-uefi")
PM["DragonFly"] += " dragonfly6-uefi"
PM_OF["dragonfly6-uefi"] = "DragonFly"
BSD_PLAT["dragonfly6-uefi"] = "dragonfly"
BSD_RESCUER["dragonfly6-uefi"] = "dragonfly6-newfsid.qcow2"
# gnomeos51 and gnomeos51-tpm (2026-12-12, docs/design/gnome-os.md "What registration did"):
# HoltTest2 sources (family Obscure, UEFI) on GN7's HoltTest1 PASS; gnomeos51 is a SticTest2
# check too.  Not GuestTest2's yet: guest/spec.json has no entry and excludes neither, so,
# as kdelinux, the hosts' facts name them in no guest spec (NO_GUEST_SPEC).
NO_GUEST_SPEC = ("gnomeos51", "gnomeos51-tpm")
GUESTS += NO_GUEST_SPEC
UEFI |= set(NO_GUEST_SPEC)
NEW_GUESTS |= set(NO_GUEST_SPEC)
PM["sysupdate"] += " " + " ".join(NO_GUEST_SPEC)
PM_OF.update({g: "sysupdate" for g in NO_GUEST_SPEC})
T0 = 1793491200        # 2026-11-01T00:00:00Z
ENV = {"GIT_AUTHOR_NAME": "t2", "GIT_AUTHOR_EMAIL": "t2", "GIT_COMMITTER_NAME": "t2", "GIT_COMMITTER_EMAIL": "t2",
       "GIT_AUTHOR_DATE": "2026-11-01T00:00:00Z", "GIT_COMMITTER_DATE": "2026-11-01T00:00:00Z",
       "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_SYSTEM": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}


def H(s):
    return hashlib.sha256(s.encode()).hexdigest()


def git(repo, *args, date=None):
    env = dict(os.environ, **ENV)
    if date:
        env["GIT_AUTHOR_DATE"] = env["GIT_COMMITTER_DATE"] = date
    r = subprocess.run(["git", "-C", repo] + list(args), capture_output=True, text=True, env=env)
    if r.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)}: {r.stderr}")
    return r.stdout.strip()


def write(root, rel, text, mode=None):
    p = os.path.join(root, rel)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "w") as f:
        f.write(text)
    if mode:
        os.chmod(p, mode)


def stic_guests():
    return sorted(d for d in os.listdir(os.path.join(WT, "testvm", "stictest1"))
                  if os.path.isfile(os.path.join(WT, "testvm", "stictest1", d, "check.sh")))


def holt_kind(g):
    if g in BSD_PLAT:
        return "bsd"
    if g in ("redox", "sculpt2610", "qubes43"):
        return "offline"
    return "linux"


def panel_of(pc):
    """The rustic panels' cells that carried cell PC waits for."""
    return sorted({c for vo in pc.vouchers if vo.rule == "carry:rustic-panel" for c in vo.cells})


class World:
    def __init__(self, tmp, like=None):
        """A world in TMP: made there, or a copy of the files of LIKE, a world nothing has changed
        since (made())."""
        self.tmp = tmp
        self.repo = os.path.join(tmp, "repo")
        self.bko_git = os.path.join(tmp, "git")
        self.stic = stic_guests()
        if like is None:
            os.makedirs(self.repo)
            self.forks = {}
            self.make_repo()
            self.make_forks()
        else:
            shutil.copytree(like.repo, self.repo, symlinks=True)
            shutil.copytree(like.bko_git, self.bko_git, symlinks=True)
            self.forks = copy.deepcopy(like.forks)
        self.round_commits = {"rel4": dict(self.forks["c0"])}
        self._tick = 0

    # --- the checkout ---

    def make_repo(self):
        r = self.repo
        git(r, "init", "-q", "-b", "main")
        for rel in REAL:
            os.makedirs(os.path.dirname(os.path.join(r, rel)), exist_ok=True)
            shutil.copy(os.path.join(WT, rel), os.path.join(r, rel))
        for g in self.stic:
            osd = STIC_OS.get(g, "linux")
            write(r, f"testvm/stictest1/{g}/check.sh",
                  f"#!/usr/bin/env bash\n# check.sh BIN_DIR PORT PREFIX: BIN_DIR is roundN/bin/{osd}\n"
                  f"slot_take 3\n~/backotter-work/cmp-run.sh --reserve 2 4 true\n", 0o755)
            write(r, f"testvm/stictest1/{g}/inner.sh", f"# {g}'s inner phase\n")
        write(r, "testvm/stictest1/freebsd15/extra.sh", "# shared by the FreeBSD ZFS checks\n")
        for rel in ("testvm/compare/verdict.py", "testvm/compare/fsmeta.py", "testvm/compare/guest-slot.sh",
                    "testvm/compare/rt-common.sh", "testvm/compare/expected-coverage.json", "testvm/vm-run",
                    "testvm/vm-lib.sh", "testvm/vm-mount", "testvm/vm-umount", "testvm/console-boot.py",
                    "testvm/holttest1d/ht1.sh", "testvm/holttest1d/ht1-bsd.sh", "testvm/holttest1d/ht1-offline.sh",
                    "testvm/holttest1d/ht1-lib.sh", "testvm/holttest1d/ht1-queue.sh", "testvm/holttest1d/ram-size.sh",
                    "testvm/holttest1d/judge.py", "testvm/audit/fork-tests.sh", "testvm/test2/gate/holt-test.sh",
                    "testvm/test2/gate/bincheck.sh", "testvm/test2/gate/loop.sh", "testvm/test2/gate/baseline.json",
                    "testvm/redox/console.py", "testvm/sculpt-check.sh"):
            write(r, rel, f"# fixture {rel}\n")
        write(r, "testvm/update/in-guest.sh", self.in_guest_text())
        for rel in ("testvm/vm-update", "testvm/compare/boot-state.sh", "testvm/make-fixture.sh", "testvm/test2/guest/job.sh",
                    "testvm/test2/guest/check-image.sh", "testvm/test2/guest/check-after.sh", "testvm/test2/guest/new-guest.sh",
                    "testvm/test2/guest/probe-redox.sh", "testvm/test2/guest/probe-sculpt.sh", "testvm/test2/guest/probe-qubes.sh", "testvm/test2/t2lib/guest_judge.py",
                    "testvm/test2/img/boot.sh", "stick/boot-test.py", "testvm/holttest1d/img-boot.py",
                    "testvm/holttest1d/rescue-drive.py", "stick/layer/usr/lib/backotter/console", "stick/bsd/console",
                    "testvm/holttest1d/ht1-json.sh", "testvm/holttest1d/ht1-json.py", "testvm/rescue/holt_schema.py"):
            write(r, rel, f"# fixture {rel}\n")
        for p_ in PLATS:
            write(r, f"stick/{p_}/checks.sh", f"# fixture {p_}\n")
            write(r, f"stick/{p_}/manifest.sh", f"# fixture {p_}\n")
            write(r, f"testvm/holttest1d/img-boot.d/{p_}.json", "{}\n")
        write(r, "testvm/test2/guest/known-lines.json", json.dumps({"all": ["x"], **{m: [m] for m in PM}}, indent=1, sort_keys=True))
        write(r, "testvm/test2/guest/limits.json", "{}\n")
        write(r, "testvm/test2/guest/spec.json", json.dumps(self.guest_spec(), indent=1, sort_keys=True))
        write(r, "testvm/test2/img/spec.json", json.dumps(self.img_spec(), indent=1, sort_keys=True))
        write(r, "holt/Cargo.toml", '[package]\nname = "bko-holt"\nversion = "0.2.4"\nedition = "2021"\n')
        write(r, "holt/Cargo.lock", 'version = 4\n\n[[package]]\nname = "bko-holt"\nversion = "0.2.4"\n')
        write(r, "holt/LICENSE", "fixture licence text\n")
        write(r, "holt/src/main.rs", "fn main() {}\n")
        write(r, "holt/src/load/commands.rs", "// prints the plan\n")
        write(r, "holt/src/load/exec.rs", "// runs the plan\n")
        write(r, "holt/src/json.rs", "// --json's documents\n")
        write(r, "holt/src/load/jsonout.rs", "// load --json's events\n")
        for g in ("debian13", "mint22", "arch", "alpine324", "debian13-stack", "aerynos"):
            write(r, f"holt/tests/corpus/{g}/plan.txt", self.plan_text(g))
        for g in ("debian13-stack", "aerynos", "mint22"):
            write(r, f"holt/tests/corpus/{g}/plan+bigger.txt", self.plan_text(g + "+bigger"))
        write(r, "testvm/test2/stic/manifests.json", json.dumps(self.stic_spec(), indent=1, sort_keys=True))
        write(r, "testvm/test2/holt/spec.json", json.dumps(self.holt_spec(), indent=1, sort_keys=True))
        write(r, "testvm/test2/gate/layers.json", json.dumps(self.gate_spec(), indent=1, sort_keys=True))
        write(r, "testvm/test2/stic/flakes.json", json.dumps([{"guest": "ghostbsd26-zfs", "pattern": "ssh exit 255",
                                                                "why": "fixture", "ref": "fixture"}]))
        write(r, "testvm/test2/stic/limits.json", json.dumps({"debian12": {"selinux": "AppArmor keeps no labels"}}))
        self.make_estimates()
        git(r, "add", "-A")
        git(r, "commit", "-qm", "fixture world")

    def make_estimates(self):
        """estimates.tsv and the SticTest README's estimates: made-up figures, each from its cell's name
        alone, so that a cell more changes no other's.  Every source is there: a check of a guest in
        NEW_GUESTS has the README's figure only, and a HoltTest variant has none (the default)."""
        secs = lambda name: 60 + int(H(name), 16) % 900
        cells = [f"stic:{g}" for g in self.stic if g not in NEW_GUESTS]
        for spec in (self.holt_spec(), self.guest_spec(), self.img_spec(), self.gate_spec()):
            for n, e in sorted(spec["entries"].items()):
                cells += [f"{spec['family']}:{n}{at}" for at in ([f"@{h}" for h in HOSTS] if e.get("per_host") else [""])]
        rows = ["family\tcell\tgm\twall_s\tgb\tgb_disk\tsrc"]
        for c in cells:
            fam, s = c.split(":")[0], secs(c)       # (a gate layer runs no guest; it and a guest's update write)
            rows.append(f"{fam}\t{c}\t{0 if fam == 'gate' else s / 60:.2f}\t{s}\t{0.5 if fam in ('gate', 'guest') else 0:.2f}\t-\tfixture")
        write(self.repo, "testvm/test2/estimates.tsv", "\n".join(rows) + "\n")
        write(self.repo, "testvm/stictest1/README.md", "Estimates (seconds; fixture):\n" + ", ".join(f"{g} {secs('README ' + g)}" for g in self.stic) + ".\n")

    @staticmethod
    def plan_text(name, change=None):
        st = {s: f"cmd {s} for {name}" for s in ("partition", "assemble", "format", "mount", "restore", "boot", "close")}
        if change:
            for s in change:
                st[s] += " (changed)"
        return "# plan of " + name + "\n" + "".join(f"# ---- {s} ----\n{v}\n" for s, v in st.items())

    def stic_spec(self):
        entries = {}
        for g in self.stic:
            osd = STIC_OS.get(g, "linux")
            e = {"bins": [osd] + (["linux/restic-bko"] if g == "haiku6" else []),
                 "harness": [f"testvm/stictest1/{g}/**", "testvm/compare/fsmeta.py"],
                 "judge": ["testvm/compare/verdict.py", f"entry:testvm/test2/stic/limits.json#{g}"]}
            if g in ("freebsd15-geli", "ghostbsd26-zfs", "hardenedbsd15-zfs"):
                e["harness"].append("testvm/stictest1/freebsd15/extra.sh")
            if g == "alpinebsd":
                e["xguest"] = ["netbsd11"]
            entries[g] = e
        return {"v": 1, "family": "stic", "entries": entries,
                "plumbing": ["testvm/vm-run", "testvm/vm-lib.sh", "testvm/compare/guest-slot.sh",
                             "testvm/console-boot.py", "testvm/stictest1/drive.py", "shared:cmp-run.sh",
                             "shared:testvm/compare/iolog.sh"]}

    @staticmethod
    def in_guest_text():
        out = ["#!/bin/sh\n", "# t2-section: prologue\n", "say hello\n", "# t2-section: Linux.common\n", "linux common\n"]
        for pm in LINUX_PMS:
            out += [f"# t2-section: Linux.{SECTION.get(pm, pm)}\n", f"update with {pm}\n"]
        for osn in ("NixOS", "Guix", "FreeBSD", "NetBSD", "OpenBSD", "DragonFly", "SunOS", "Haiku", "Redox"):
            out += [f"# t2-section: {osn}\n", f"update on {osn}\n"]
        out += ["# t2-section: prologue\n", "say done\n"]
        return "".join(out)

    def guest_spec(self):
        kinds = {"ssh": {"try": True,
                         "harness": ["testvm/vm-update", "testvm/update/in-guest.sh#prologue", "testvm/test2/guest/job.sh",
                                     "testvm/test2/guest/check-image.sh", "testvm/test2/guest/check-after.sh",
                                     "testvm/make-fixture.sh"],
                         "judge": ["testvm/test2/t2lib/guest_judge.py", "entry:testvm/test2/guest/known-lines.json#all",
                                   "entry:testvm/test2/guest/limits.json#{guest}",
                                   "entry:testvm/test2/guest/spec.json#entries.{guest}.checks",
                                   "entry:testvm/test2/classes.json#policy.guest.judge"],
                         "host": ["qemu", "ovmf"], "update": True},
                 "probe": {"harness": ["testvm/vm-update", "testvm/update/in-guest.sh#prologue", "testvm/test2/guest/job.sh",
                                       "testvm/test2/guest/check-image.sh", "testvm/test2/guest/check-after.sh"],
                           "judge": ["testvm/test2/t2lib/guest_judge.py", "entry:testvm/test2/guest/limits.json#{guest}"],
                           "host": ["qemu", "ovmf"]},
                 "redox": {"harness": ["testvm/test2/guest/job.sh", "testvm/test2/guest/probe-redox.sh", "testvm/redox/console.py"],
                           "judge": ["testvm/test2/t2lib/guest_judge.py"], "host": ["qemu", "ovmf"], "update": False},
                 "sculpt": {"harness": ["testvm/test2/guest/job.sh", "testvm/test2/guest/probe-sculpt.sh",
                                        "testvm/sculpt-check.sh"],
                            "judge": ["testvm/test2/t2lib/guest_judge.py"], "host": ["qemu", "ovmf"], "update": True},   # sculpt-update
                 "qubes": {"harness": ["testvm/test2/guest/job.sh", "testvm/test2/guest/probe-qubes.sh"],
                           "judge": ["testvm/test2/t2lib/guest_judge.py"], "host": ["qemu", "ovmf"], "update": False}}
        entries = {}
        for g in GUESTS:
            if g == "freebsd15-builder" or g in HOLT_ONLY or g in NO_GUEST_SPEC:
                continue
            pm = PM_OF[g]
            e = {"kind": "ssh", "plat": BSD_PLAT.get(g, "linux"), "checks": {"pm": pm, "fw": "uefi" if g in UEFI else "bios",
                                                                              "established": g not in NEW_GUESTS}}
            if pm in LINUX_PMS:
                e["harness"] = ["testvm/update/in-guest.sh#Linux.common", f"testvm/update/in-guest.sh#Linux.{SECTION.get(pm, pm)}",
                                "testvm/compare/boot-state.sh"]
            elif pm not in ("Redox", "Sculpt", "Qubes"):
                e["harness"] = [f"testvm/update/in-guest.sh#{pm}"]
            if g in NEW_GUESTS:
                e.setdefault("harness", []).append("testvm/test2/guest/new-guest.sh")
            if g == "haiku6":
                e["kind"], e["update"] = "probe", "name-only"
            if pm == "Redox":
                e["kind"] = "redox"
            if pm == "Sculpt":
                e["kind"] = "sculpt"
            if pm == "Qubes":
                e["kind"], e["ram_gib"], e["memory"] = "qubes", 4, 10240
            if pm == "truenas":     # a probe boot only: no in-guest.sh, no update (docs/design/truenas.md)
                e["kind"], e["update"], e["harness"] = "probe", False, ["testvm/compare/boot-state.sh"]
            entries[g] = e
        return {"v": 1, "family": "guest", "kinds": kinds, "entries": entries,
                "excluded": {"freebsd15-builder": "a build helper", **{g: "OmniOS r151058, retired for omnios60" for g in RETIRED},
                             **{g: "a HoltTest2 source only" for g in HOLT_ONLY}},
                "plumbing": ["testvm/vm-run", "testvm/vm-lib.sh", "shared:cmp-run.sh", "shared:testvm/compare/iolog.sh"]}

    @staticmethod
    def img_spec():
        entries = {}
        for p_ in PLATS:
            entries[p_] = {"plat": p_, "bins_from_image": True,
                           "bins": ([] if p_ == "haiku" else ["PLAT/restic-bko"]) +
                                   ["PLAT/rustic-bko", "PLAT/bko-holt", "PLAT/test-image", "PLAT/release-image"],
                           "harness": ["stick/boot-test.py", "stick/PLAT/checks.sh", "stick/PLAT/manifest.sh",
                                       "?stick/PLAT/config-checks.sh", "testvm/test2/img/boot.sh"]}
        return {"v": 1, "family": "img", "entries": entries,
                "plumbing": ["shared:cmp-run.sh", "shared:testvm/compare/iolog.sh"]}

    def holt_spec(self):
        var = lambda replace: {"replace": replace, "bins_from_image": True, "bins": ["PLAT/bko-holt", "PLAT/rustic-bko"],
                               "rescuer": ["@image"],
                               "harness": ["testvm/holttest1d/img-boot.py", "testvm/holttest1d/img-boot.d/{plat}.json",
                                           "stick/boot-test.py"]}
        # +rescue: +img's, with the bko-rescue and the bko-holt the next image carries (rescue-bin's, CODE's).
        res = lambda replace, console: {"replace": replace, "bins": ["PLAT/bko-holt", "PLAT/bko-rescue"], "rescuer": ["@image"],
                                        "harness": var([])["harness"] + ["testvm/holttest1d/rescue-drive.py", console]}
        js = {"harness": ["testvm/holttest1d/ht1-json.sh", "testvm/holttest1d/ht1-json.py", "testvm/rescue/holt_schema.py"]}
        kinds = {"linux": {"plat": "linux", "bins": ["PLAT/bko-holt", "PLAT/rustic-bko"],
                           "harness": ["testvm/holttest1d/ht1.sh", "testvm/vm-mount", "testvm/vm-umount",
                                       "testvm/compare/fsmeta.py"],
                           "judge": ["testvm/holttest1d/judge.py"], "rescuer": ["@firmware", "bin/*.deb", "bin/bcachefs"],
                           "variants": {"img": var(["rescuer", "bins"]), "json": js,
                                        "rescue": res(["rescuer", "bins"], "stick/layer/usr/lib/backotter/console")}},
                 "bsd": {"bins": ["PLAT/bko-holt", "PLAT/rustic-bko"],
                         "harness": ["testvm/holttest1d/ht1.sh", "testvm/holttest1d/ht1-bsd.sh"],
                         "judge": ["testvm/holttest1d/judge.py"],
                         "variants": {"img": var(["bins"]), "json": js, "rescue": res(["bins"], "stick/bsd/console")}},
                 "offline": {"plat": "linux", "bins": ["PLAT/bko-holt", "PLAT/rustic-bko"],
                             "harness": ["testvm/holttest1d/ht1.sh", "testvm/holttest1d/ht1-offline.sh"],
                             "judge": ["testvm/holttest1d/judge.py"], "rescuer": ["rescuer.qcow2"]}}
        entries = {}
        for g in GUESTS:
            # (aeon: a SticTest check and a guest, no HoltTest2 source until its
            # golden plan: docs/design/aeon.md, A3.)
            if g in ("freebsd15-builder", "freebsd15-ufs", "aeon"):
                continue
            k = holt_kind(g)
            e = {"kind": k}
            if g in UEFI:
                e["firmware"] = "uefi"
            if k == "bsd":
                e["plat"] = BSD_PLAT[g]
                e["rescuer"] = [BSD_RESCUER[g]]
            if g == "redox":
                e["harness"] = ["testvm/redox/console.py"]
            if g == "sculpt2610":
                e["harness"] = ["testvm/sculpt-check.sh"]
            if g == "pclinuxos-bios":
                e["rescuer"] = ["rescuer-uefi.qcow2"]
            if g == "qubes43":
                e["replace"], e["rescuer"] = ["rescuer"], ["rescuer-uefi.qcow2"]
                e["harness"] = ["testvm/vm-mount", "testvm/vm-umount"]
            entries[g] = e
        for g in GUEST_ONLY:
            entries.pop(g, None)
        return {"v": 1, "family": "holt", "kinds": kinds, "entries": entries,
                "plumbing": ["testvm/holttest1d/ht1-lib.sh", "testvm/holttest1d/ht1-queue.sh",
                             "testvm/holttest1d/ram-size.sh", "testvm/holttest1d/ram-sizes.tsv", "testvm/vm-run",
                             "shared:cmp-run.sh", "shared:testvm/compare/iolog.sh"]}

    def gate_spec(self):
        e = {"holt": {"part": "fast", "pin": "chopin", "harness": ["holt/**", "testvm/test2/gate/holt-test.sh"],
                      "host": ["rustc"]},
             "fork:restic": {"part": "fast", "pin": "chopin", "harness": ["testvm/audit/fork-tests.sh"],
                             "gitrepos": ["restic"]},
             "fork:rustic_core": {"part": "fast", "pin": "cinqcent", "harness": ["testvm/audit/fork-tests.sh"],
                                  "gitrepos": ["rustic_core"]},
             "fork:rustic": {"part": "fast", "pin": "cinqcent", "harness": ["testvm/audit/fork-tests.sh"],
                             "gitrepos": ["rustic"]},
             "fork-root:restic": {"part": "fast", "pin": "chopin", "harness": ["testvm/audit/fork-tests.sh"],
                                  "gitrepos": ["restic"]},
             "bin:abi": {"part": "fast", "pin": "chopin", "bins": ["freebsd"], "harness": ["testvm/test2/gate/bincheck.sh"]},
             "bin:static": {"part": "fast", "pin": "chopin", "bins": ["linux"], "harness": ["testvm/test2/gate/bincheck.sh"]},
             "bin:version": {"part": "fast", "pin": "chopin", "bins": ["linux", "freebsd"],
                             "harness": ["testvm/test2/gate/bincheck.sh"]},
             "loop:linux": {"part": "slow", "per_host": True, "one_per_class": ["small"], "bins": ["linux"],
                            "harness": ["testvm/test2/gate/loop.sh", "testvm/compare/rt-common.sh"],
                            "judge": ["testvm/compare/verdict.py", "testvm/compare/expected-coverage.json"],
                            "host": ["kernel"]},
             "loop:sparse": {"part": "slow", "per_host": True, "one_per_class": ["small"], "bins": ["linux"],
                             "harness": ["testvm/test2/gate/loop.sh", "testvm/compare/rt-common.sh"],
                             "judge": ["testvm/compare/verdict.py"], "host": ["kernel"]},
             "selftest": {"part": "fast", "pin": "mac", "harness": ["testvm/test2/gate/baseline.json"]}}
        return {"v": 1, "family": "gate", "entries": e}

    # --- BKO_GIT ---

    def make_forks(self):
        os.makedirs(self.bko_git)
        files = {
            "restic": {"internal/global/global.go": 'package global\n\nconst Version = "0.19.1+backotter.5"\n',
                       "internal/fs/attrs_freebsd.go": "//go:build freebsd\n\npackage fs\n\nvar x = 1\n",
                       "internal/restorer/restorer.go": "package restorer\n\nvar y = 1\n",
                       "BACKOTTER.md": "notes\n"},
            "rustic_core": {"crates/core/Cargo.toml": '[package]\nname = "rustic_core"\nversion = "0.13.0+backotter.6"\n',
                            "Cargo.lock": 'version = 4\n\n[[package]]\nname = "rustic_core"\nversion = "0.13.0+backotter.6"\n',
                            "crates/core/src/backend/osattrs/freebsd.rs": "// freebsd attrs\n",
                            "crates/core/src/lib.rs": "// lib\n"},
            "rustic": {"Cargo.toml": '[package]\nname = "rustic-rs"\nversion = "0.11.4+backotter.7"\n',
                       "Cargo.lock": 'version = 4\n\n[[package]]\nname = "rustic-rs"\nversion = "0.11.4+backotter.7"\n',
                       "src/main.rs": "fn main() {}\n"},
        }
        c = {}
        for repo, fs in files.items():
            d = os.path.join(self.bko_git, repo)
            os.makedirs(d)
            git(d, "init", "-q", "-b", "backotter")
            for rel, text in fs.items():
                write(d, rel, text)
            git(d, "add", "-A")
            git(d, "commit", "-qm", "c0", date="2026-11-01T00:00:00Z")
            c.setdefault("c0", {})[repo] = git(d, "rev-parse", "HEAD")
            # c1: a version bump only
            for rel in fs:
                if rel.endswith(("Cargo.toml", "Cargo.lock", "global.go")):
                    p = os.path.join(d, rel)
                    with open(p) as fh:
                        t = fh.read().replace("backotter.5", "backotter.X").replace("backotter.6", "backotter.Y") \
                            .replace("backotter.7", "backotter.Z")
                    with open(p, "w") as fh:
                        fh.write(t)
            git(d, "commit", "-qam", "c1 version", date="2026-11-02T00:00:00Z")
            c.setdefault("c1", {})[repo] = git(d, "rev-parse", "HEAD")
            # c2: FreeBSD-only code (restic, rustic_core); rustic: its Cargo.lock takes rustic_core c2
            if repo == "restic":
                write(d, "internal/fs/attrs_freebsd.go", "//go:build freebsd\n\npackage fs\n\nvar x = 2\n")
            elif repo == "rustic_core":
                write(d, "crates/core/src/backend/osattrs/freebsd.rs", "// freebsd attrs, changed\n")
            else:
                write(d, "src/main.rs", "fn main() {}\n")   # unchanged
            git(d, "commit", "-qam", "c2 freebsd", "--allow-empty", date="2026-11-03T00:00:00Z")
            c.setdefault("c2", {})[repo] = git(d, "rev-parse", "HEAD")
            # c3: code every OS builds
            if repo == "restic":
                write(d, "internal/restorer/restorer.go", "package restorer\n\nvar y = 3\n")
            elif repo == "rustic_core":
                write(d, "crates/core/src/lib.rs", "// lib, changed\n")
            else:
                write(d, "src/main.rs", "fn main() { /* changed */ }\n")
            git(d, "commit", "-qam", "c3 all", date="2026-11-04T00:00:00Z")
            c.setdefault("c3", {})[repo] = git(d, "rev-parse", "HEAD")
            git(d, "checkout", "-q", c["c0"][repo])
            git(d, "branch", "-q", "-f", "backotter", c["c0"][repo])
            git(d, "checkout", "-q", "backotter")
        self.forks = c

    def set_heads(self, name):
        for repo, h in self.forks[name].items():
            d = os.path.join(self.bko_git, repo)
            if self.at(d, h):       # (most tests move no fork: 9 git runs saved after each, 2026-12-23)
                continue
            git(d, "checkout", "-q", h)
            git(d, "branch", "-q", "-f", "backotter", h)
            git(d, "checkout", "-q", "backotter")

    @staticmethod
    def at(d, h):
        """Whether fork D is on branch backotter, at commit H, by the two files git keeps that in."""
        try:
            with open(os.path.join(d, ".git", "HEAD")) as f, \
                    open(os.path.join(d, ".git", "refs", "heads", "backotter")) as g:
                return (f.read().strip(), g.read().strip()) == ("ref: refs/heads/backotter", h)
        except OSError:
            return False

    # --- facts ---

    def binset(self, tag, commits, digest_extra=None, only=None):
        sums, cm, dg, dt = {}, {}, {}, {}
        for o in OSES:
            for n in ("restic-bko", "rustic-bko"):
                if o == "haiku" and n == "restic-bko":
                    continue
                name = f"{o}/{n}"
                t = (only or {}).get(name, tag)
                sums[name] = H(f"bin {t} {name}")
                dg[name] = H(f"digest {t} {name}")
                extra = (digest_extra or {}).get(name, "")
                dt[name] = (f"{n} {o}\nsources {H('src ' + t)}\nprofile release\n{extra}"
                            f"digest {dg[name]}\n")
            cm[f"{o}/restic-bko"] = commits["restic"]
            cm[f"{o}/rustic-bko"] = {"commit": commits["rustic"], "rustic_core": commits["rustic_core"]}
        return {"path": f"/home/m/backotter-work/{tag}/bin", "sums": sums, "commits": cm, "digests": dg,
                "digest_texts": dt, "build_info": f"build {tag}"}

    def images(self, tag="i1", commit=None, only=None, pin_current=True):
        """facts.images: every platform (ONLY: those), its bko-holt's and its bko-rescue's commit COMMIT (default HEAD; "": none).
        i1's bko-rescue is the one facts() has in rescue-bin."""
        out = {}
        for p_ in (only or PLATS):
            names = ["rustic-bko", "bko-holt", "bko-rescue"] + ([] if p_ == "haiku" else ["restic-bko"])
            c = self.head() if commit is None else (commit or None)
            out[p_] = {"bins": {n: H(f"{tag} {p_} {n}") for n in names},
                       "release": {"name": f"{p_}.img", "sha256": H(f"release {tag} {p_}")},
                       "test": {"name": f"{p_}.img", "path": f"/x/{p_}.img", "size": 1, "mtime_ns": 1, "inode": 1},
                       "pin": {"sha256": H(f"pin {tag} {p_}"), "current": pin_current, "bins_stale": False},
                       "done_exit": 0, "holt_commit": c, "rescue_commit": c, "bko_bin_info": "fixture"}
        return out

    def fact_guests(self):
        """The guests the hosts' facts name: GUESTS, and a SticTest check's guest that isn't one
        yet (as kinoite44 was between docs/design/bazzite.md's B5 and B7)."""
        return GUESTS + [g for g in self.stic if g not in GUESTS]

    @staticmethod
    def fp(gen, holt="h1", stic="s1", fine="f1", holt_was=(), stic_was=(), rules="r"):
        """A guest's fingerprint record, as facts_host.py gives it, for generation number GEN of the guest."""
        return {"holt": H("holt " + holt), "stic": H("stic " + stic), "fine": H("fine " + fine),
                "holt_was": [H("holt " + x) for x in holt_was], "stic_was": [H("stic " + x) for x in stic_was],
                "rules": rules, "gen_of": gen}

    def facts(self, kernel="6.12.115", gens=None, plumb="p1", rescuer="r1", rustic_tag="bko", round_tag="rel4",
              round_commits=None, sets_extra=None, uefi_rescuer=("chopin", "cinqcent"), hosts=HOSTS, images=None,
              fps=None, qemu=None, rescue="i1", rescue_commit=None):
        """FPS: {guest: fp(...)}: its fingerprint record, generation filled in.  QEMU: {host: version}.
        RESCUE: the tag of images() whose bko-rescue the hosts' rescue-bin has, made from RESCUE_COMMIT
        (default HEAD: refreshed just now)."""
        out = {}
        rc = round_commits or self.round_commits["rel4"]
        rescue_commit = rescue_commit or self.head()
        for h in hosts:
            f = {"v": 1, "host": h, "t": "2026-11-08T05:00:00Z",
                 "versions": {"kernel": kernel, "zfs": "2.3.9", "qemu": (qemu or {}).get(h, "QEMU 10.0.2"), "ovmf": "2025.02-8",
                              "pkgs": {}, "rustc": "rustc 1.94.1"},
                 "preflight": {"tctl_c": 50.0, "ram": {"mounted": True, "free": 30 << 30}, "kvm": True,
                               "scratch_free_gb": 900.0, "pswpout": 0, "diskstats": {}},
                 "sets": {"bko-bin": self.binset(rustic_tag, self.forks["c0"]),
                          "roundrel4": self.binset(round_tag, rc)},
                 "rounds": {"rel4": {"path": "/home/m/backotter-work/roundrel4/bin", "restic": rc["restic"],
                                     "rustic": rc["rustic"], "rustic_core": rc["rustic_core"], "sums": True}},
                 "holt_bins": {},
                 "rescue_bin": {"path": "/home/m/backotter-work/rescue-bin", "commits": dict.fromkeys(PLATS, rescue_commit),
                                "sums": {p_: H(f"{rescue} {p_} bko-rescue") for p_ in PLATS}},
                 "guests": {g: {"generation": H(f"gen {g} {(gens or {}).get(g, 1)}"), "updates": 1,
                                "files": {"vm-run-options": H("opts " + g)},
                                "firmware": "uefi" if g in UEFI else "bios"} for g in self.fact_guests()},
                 "rescuers": {"images": {"rescuer.qcow2": {"sha256": H("rescuer " + rescuer)},
                                         "openbsd8-newduid.qcow2": {"sha256": H("ob")},
                                         "dragonfly6-newfsid.qcow2": {"sha256": H("df")},
                                         "omnios60-reguid.qcow2": {"sha256": H("om")}},
                              "bin": {"f2fs-tools_1.16.0-1_amd64.deb": H("f2fs"), "bcachefs": H("bcachefs")}},
                 "plumbing": {"shared:cmp-run.sh": H("cmp " + plumb), "shared:testvm/compare/iolog.sh": H("iolog")},
                 "host_inputs": {}, "synced": {}, "copies": []}
            if h in uefi_rescuer:
                f["rescuers"]["images"]["rescuer-uefi.qcow2"] = {"sha256": H("rescuer-uefi " + rescuer)}
            for k, v in (sets_extra or {}).items():
                f["sets"][k] = v
            f["images"] = images if images is not None else self.images()
            for g, rec in (fps or {}).items():
                f["guests"][g]["fingerprint"] = dict(rec, generation=H(f"gen {g} {rec['gen_of']}"))
            out[h] = f
        return out

    # --- plans and rows ---

    def ctx(self, rows=(), facts=None, hosts=HOSTS, **options):
        opts = dict(bko_git=self.bko_git, now=T0 + 8 * 86400)
        opts.update(options)
        return plan.Ctx(self.repo, hosts=list(hosts), facts=facts if facts is not None else self.facts(),
                        ledger=list(rows), copy_preview={"id": "fixture", "dirty": {}, "commit": None}, options=opts)

    def word(self, text, ctx=None):
        return words.parse(text.split(), plan.known_names(ctx or self.ctx()))

    def plan(self, text, rows=(), facts=None, hosts=HOSTS, **options):
        c = self.ctx(rows, facts, hosts, **options)
        self.last_facts = c.facts
        return plan.make(words.parse(text.split(), plan.known_names(c)), c)

    def row(self, pc, host, verdict="PASS", kind="run", age_h=0.0, needs=None, klass=None, inputs=None,
            committed=True, dirty=None, rule=None, extra=None, meta=None, via=None, attempt=1, valid=True, plan_=None):
        """A complete row for PlanCell PC at HOST's current inputs (or INPUTS)."""
        self._tick += 1
        res = pc.res[host]
        inp = copy.deepcopy(inputs if inputs is not None else res.inputs)
        t = T0 + 7 * 86400 - int(age_h * 3600) + self._tick
        stamp = lambda x: __import__("time").strftime("%Y-%m-%dT%H:%M:%SZ", __import__("time").gmtime(x))
        idst = __import__("time").strftime("%Y%m%dT%H%M%SZ", __import__("time").gmtime(t))
        cls = klass or {"PASS": "pass", "FAIL": "fail", "FLAKY-FAIL": "fail", "HARNESS": "harness", "LOST": "lost"}[verdict]
        r = {"id": f"{host}-{idst}-{self._tick:08x}", "t": stamp(t), "start": stamp(t - 100) if kind == "run" else None,
             "host": host, "origin": f"fixture:{self._tick}:{pc.cell}", "family": pc.family, "cell": pc.cell,
             "kind": kind, "run": "fixture", "word": "fixture", "rule": rule or "fixture", "reasons": [],
             "attempt": attempt, "inputs": inp, "spec": None, "planned_key": None, "valid": valid,
             "verdict": verdict, "class": cls, "needs": needs if needs is not None else {"seeded": "PASS"},
             "counts": {"PASS": 1}, "gm": 1.0, "wall_s": 100, "waits_s": 0, "wear": {},
             "commit": self.head(), "committed": committed, "dirty": dirty,
             "copy": "fixture", "meta": meta if meta is not None else self.meta_for(pc, host, plan_),
             "extra": extra or {}, "via": via}
        return ledger.complete(r, host=host)

    def meta_for(self, pc, host, p=None):
        if pc.family == "holt":
            return {"holt": {"code": None, "commit": self.head()}}
        if host not in HOSTS:
            return {}
        sets = (getattr(self, "last_facts", None) or self.facts())[host]["sets"]
        name = (p.set or {}).get("name") if p is not None else "roundrel4"
        s = sets.get(name or "roundrel4") or sets["roundrel4"]
        return {"bin": {"set": name, "commits": s["commits"], "digest_texts": s["digest_texts"]}}

    def seed(self, p, hosts=None, age=None, **kw):
        """PASS rows for every cell of plan P at its current keys (one per distinct key)."""
        out = []
        for pc in p.cells:
            seen = set()
            for h in sorted(pc.res):
                if hosts and h not in hosts:
                    continue
                if pc.keys[h] in seen:
                    continue
                seen.add(pc.keys[h])
                out.append(self.row(pc, h, age_h=(age or {}).get(pc.cell, 24.0), plan_=p, **kw))
        return out

    def derived(self, rows):
        """ROWS, a run's derived ones, at this world's time: after the rows made so far, before any later one (by the real
        clock, two runs' may have one second, and then either is the newer)."""
        self._tick += 1
        for n, r in enumerate(rows):
            r["t"] = __import__("time").strftime("%Y-%m-%dT%H:%M:%SZ", __import__("time").gmtime(T0 + 7 * 86400 + self._tick))
            r["id"] = f"mac-20261108T000000Z-{self._tick:06x}{n:02x}"
        return rows

    def edit(self, rel, text, commit=False):
        write(self.repo, rel, text)
        if commit:
            git(self.repo, "add", "-A")
            git(self.repo, "commit", "-qm", f"edit {rel}", date="2026-11-07T00:00:00Z")
            self._head = None

    def reset(self, commit):
        git(self.repo, "reset", "-q", "--hard", commit)
        git(self.repo, "clean", "-qfd")
        self._head = None

    def head(self):
        if getattr(self, "_head", None) is None:
            self._head = git(self.repo, "rev-parse", "HEAD")
        return self._head

    def read(self, rel):
        with open(os.path.join(self.repo, rel)) as f:
            return f.read()


@functools.lru_cache(maxsize=None)
def made():
    """This process's World as made, which nothing may change: a test class's own is a copy of it
    (making one is 42 git runs, 1.8 s of CPU on the Mac, a copy 0.3; test_plan has 14 classes,
    2026-12-23)."""
    tmp = tempfile.mkdtemp(prefix="t2p2-made-")
    atexit.register(shutil.rmtree, tmp, True)
    return World(tmp)
