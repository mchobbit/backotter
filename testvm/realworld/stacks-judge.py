#!/usr/bin/env python3
"""stick-stacks judge (20261210b): one stick backup of a stacks guest, restored twice, by the
OLD bko-holt and by the NEW one, every tree recorded with fsmeta.py and dumped, then judged.

Usage: stacks-judge.py run TEST_IMG GUEST WORK_DIR OUT_DIR --old OLD_HOLT --new NEW_HOLT
                           [--vms DIR] [--port N] [--work-max GIB] [--backup-by-each]
                           [--save-repos DIR]
       stacks-judge.py compare OUT_DIR [--json OUT.json]

run (on a farm host, under cmp-run.sh --reserve; everything in WORK_DIR, the records in OUT_DIR;
every stick boots GRUB's serial-console BackOtter menu by itself, BOOT_ENV, a release image too):
  boot O  GUEST's disks (overlays) beside a stick, opened read-only by OLD's `bko-holt source
          open` and dumped in a chroot as bko-stick-lib's chroot_dump does (dump-src-oldopen),
          closed; how many bytes each overlay took is logged (an md bitmap's rewrite: F2/E1);
          refused on uncovered ESPs alone (F1), opened again with --allow-uncovered (F8);
          on the NVRAM boot A boots on (a copy of the guest's own store, if it has one), so
          both dumps of the source read the same boot entries;
  boot A  the same with NEW: the source recorded (fsmeta-src, the ESP copies' records
          fsmeta-src-esp-KEY, dump-src), closed, then bko-stick-backup's first backup of
          GUEST (stick-backup-qemu.py's stack_run: NEW on the stick, this checkout's
          scripts), its checks as Q35's;
  boot B  for H in OLD, NEW: bko-stick-restore (H in BACKOTTER's backotter/bin, where
          copy_tools takes it, and in /usr/local/bin) onto blank disks of the guest's
          serials and sizes, --passphrase-file as Q40 gives it; its RESULT, D8's compare and
          root-compare kept; then the restored disks, before they ever boot, opened
          read-only by NEW and recorded as boot A recorded the source (fsmeta-H,
          fsmeta-H-esp-KEY, dump-H); the restored disks deleted.
--backup-by-each (a change to what the BACKUP records, as H3's ESP masks): boot O is left
out and boot A runs twice, OLD's first: OLD on its own stick (rt-stick0-old) opens and
records the source with fsmeta (src-oldopen, as boot A records src) and makes its own
backup (stack_run's label GUEST-oldbk: backup-old.out); then NEW's as above.  Each boot B
restores its own bko-holt's backup.  --save-repos DIR: each backup's machine folder and
test password (stick-backup-qemu.py's save_repo: DIR/GUEST for NEW's, DIR/GUEST-oldbk for
OLD's), for stacks-d11-compare.py; put DIR in the RAM disk.
The source is never booted: every record of it reads the same bytes.  Nothing outside
WORK_DIR and OUT_DIR is written; WORK_DIR is emptied at the end unless the run failed
(--keep is the caller's: move WORK_DIR to /bkoscratch then).

compare (anywhere with python3; testvm/compare/fsmeta.py and testvm/holttest1d/judge.py):
  1. judge.py fs SRC NEW (fsjudge: what load's boot stage writes excused, judge.py's
     BOOT_STAGE) and judge.py fs SRC OLD, each with its DIFF lines;
  2. OLD against NEW (fsmeta.differences): each difference sorted as
       intended   a path of a change named for the guest (INTENDED: E2-E4, N3, H3, and F4's
                  atimes under the root's own /dev and /run), where NEW has the source's
                  metadata (no difference of that kind between SRC and NEW there);
       boot stage a rule of BOOT_STAGE for that kind and path (each restore's own time);
       unexpected anything else;
     and, on leap16, NEW's atime and mtime of the mount points the root shows bare in its
     own slot (ALIAS_DIRS) are the source's: no rule excuses those;
  3. the ESP copies (esp_copy, E2) of SRC and NEW, fsmeta compare;
  4. the dumps: judge.py SRC NEW and OLD NEW (layout: md members and slots, E1), and
     judge.py on the source as OLD opened it and as NEW opened it.  There alone, excused:
     the ESP copies OLD left out when it was opened with --allow-uncovered
     (excuse_uncovered_esps), and "discard" lost by an md NEW assembled from snapshots and by
     the LVs on it (excuse_md_discard).  In OLD NEW, intended: F5's FAT geometry and F6's
     hostids and inactive boot environments' files (DUMP_INTENDED), each only where NEW has
     the source's value (SRC NEW has no DIFF at that path).
Exit 0 when NEW's fsjudge passes, nothing unexpected is between OLD and NEW and the dumps
agree; 1 otherwise.
"""

from __future__ import annotations

import argparse
import glob
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
TESTVM = os.path.dirname(HERE)
FSMETA = os.path.join(TESTVM, "compare", "fsmeta.py")
JUDGE = os.path.join(TESTVM, "holttest1d", "judge.py")
SBQ = os.path.join(HERE, "stick-backup-qemu.py")

# What 20261210's decisions change in a restore, by guest (path regexes on fsmeta's
# paths, relative to the root, "." for the root itself).  Any kind of difference there
# is intended, if NEW has the source's metadata at that path.
# A third element, a set of fsmeta's kinds, holds a rule to those kinds alone.
E3 = (r"^(\.snapshots/\d+/snapshot/)?\.bko-holt(/source-open\.json)?$", "E3: /.bko-holt/source-open.json left out")
# F4 (705f7ae9, 1397d521): load lists the atimes under T/dev and T/run apart (atimes_cmd_in
# prunes both) and puts them back, so NEW's symlinks there (dev/fd, dev/stdin, ...) keep the
# source's atimes where OLD's took the restore's.  Every guest; atimes only.
F4 = (r"^(\.snapshots/\d+/snapshot/)?(dev|run)/.+$", "F4: the atimes under the root's own /dev and /run",
      {"atime", "atime (dirs)", "atime (symlinks)"})
INTENDED: dict[str, list[tuple]] = {
    "rocky10-raid5": [E3, F4],
    "ubuntu26-raid": [E3, (r"^run(/.*)?$", "E2: the root's own /run"), F4],
    "ubuntu26-luks": [E3, F4],
    "leap16": [E3, F4, (r"^(\.snapshots/1/snapshot/)?(\.snapshots|home|var|opt|root|srv|usr/local|usr|boot|boot/efi|"
                    r"boot/grub2|boot/grub2/i386-pc|boot/grub2/x86_64-efi)$", "E4: the alias's mount-point dirs")],
    "solus49": [E3, F4],
    "void-zbm-enc": [E3, (r"^run$", "N3: /run's times kept"), (r"^run/bko-be(/.*)?$", "N3: no /run/bko-be"), F4],
    "arch-gptauto": [E3, (r"^boot(/.*)?$", "H3: the gpt-auto ESP's masks (fmask=0177,dmask=0077 on systemd 262)"), F4],
}


def intended_rules(g: str) -> list[tuple[re.Pattern, str, set | None]]:
    """INTENDED's rules for guest G: (regex, why, kinds, None for any kind)."""
    return [(re.compile(r[0]), r[1], set(r[2]) if len(r) > 2 else None) for r in INTENDED.get(g, [])]


def sort_old_new(g: str, on: dict, sn_pairs: set, so_pairs: set, boot_stage: list) -> tuple[dict, dict]:
    """Each (kind, path) of ON (fsmeta.differences of OLD and NEW) by cause: "intended" (a rule
    of G's INTENDED for that path and kind, and no difference of that kind there between the
    source and NEW, SN_PAIRS), "boot stage" (a BOOT_STAGE rule, for X too when the path is a
    snapper alias .snapshots/N/snapshot/X), "both differ from the source" (in SN_PAIRS and
    SO_PAIRS), else "unexpected".  Returns the buckets and the intended count by rule."""
    rules = intended_rules(g)
    alias = re.compile(r"^\.snapshots/\d+/snapshot/")
    by: dict[str, dict[str, list[str]]] = {"intended": {}, "boot stage": {}, "both differ from the source": {},
                                          "unexpected": {}}
    whys: dict[str, int] = {}
    for kind, paths in on.items():
        for p in paths:
            hit = next((why for r, why, kinds in rules if r.search(p) and (kinds is None or kind in kinds)), None)
            q = alias.sub("", p)
            if hit and (kind, p) not in sn_pairs:
                where = "intended"
                whys[hit] = whys.get(hit, 0) + 1
            elif any(kind in kinds and (re.search(r, p) or re.search(r, q)) for r, kinds, _ in boot_stage):
                where = "boot stage"
            elif (kind, p) in sn_pairs and (kind, p) in so_pairs:
                where = "both differ from the source"
            else:
                where = "unexpected"
            by[where].setdefault(kind, []).append(p)
    return by, whys

# What a change to `source open` itself changes in the source's dump as OLD and NEW open it
# (boot O or --backup-by-each's src-oldopen against src): DIFF line regexes, by guest.
INTENDED_OPEN: dict[str, list[tuple[str, str]]] = {
    "arch-gptauto": [(r"^DIFF storage\.mounts\.\d+\.super_options: \"[^\"]*\bfmask=0077,dmask=0077\b[^\"]*\" -> "
                      r"\"[^\"]*\bfmask=0177,dmask=0077\b", "H3: the gpt-auto ESP mounted with systemd 262's masks")],
}

# What F5 and F6 (the user, 2026-12-16) change in the restored layout, every guest: "dump old
# new" DIFF lines (regex, why, test).  A line is intended only where NEW has the source's
# value there ("dump src new" has no DIFF at that path, nor above or below it) and TEST(path,
# old, new) holds on the two normalized dumps; any other line stays a FAIL.
#   F5 (3da3122c, 92e60dbd): a restored FAT keeps the source's geometry and size, where OLD's
#      filled its partition: the vfat content's geometry fields alone.
#   F6b (f7a617a0, 71b30bc2): restored pools carry the source's hostid (the pool labels').
#   F6a (f7a617a0): an inactive ZFS boot environment (bootfs false in NEW's dump) is backed up
#      and restored, so its kernels and initramfs, absent in OLD's, are there in NEW's.
F5_FIELDS = r"(clusters|heads|sectors_per_track|size_bytes|total_sectors)"


def _vfat(path: str, old: dict, new: dict) -> bool:
    content = path.rsplit(".", 1)[0]
    return all((dump_at(d, content) or {}).get("type") == "vfat" for d in (old, new))


def _inactive_be(path: str, old: dict, new: dict) -> bool:
    be = re.match(r"^boot\.zfsbootmenu\.bes\.\d+", path).group(0)
    return (dump_at(new, be) or {}).get("bootfs") is False


DUMP_INTENDED: list[tuple[str, str, object]] = [
    (rf"^DIFF storage\.disks\.\d+\.partitions\.\d+\.content\.{F5_FIELDS}: ",
     "F5: the restored FAT's geometry and size are the source's", _vfat),
    (r"^DIFF storage\.(disks\.\d+\.partitions\.\d+\.content|zfs\.pools_from_labels\.\d+)\.hostid: ",
     "F6: the restored pool's hostid is the source's", None),
    (r"^DIFF boot\.zfsbootmenu\.bes\.\d+\.(kernels|initramfs)\.\d+: \"<absent>\" -> ",
     "F6: the inactive boot environment's kernels and initramfs restored", _inactive_be),
]


# The D9 filesystems stick-backup-qemu.py's STACKS expects that only a bko-holt with a given
# change mounts: --backup-by-each's OLD backup (label GUEST-oldbk) isn't held to them.  OLD may
# be older than the change; Q35's and Q40's runs (NEW's) still expect them.
NEW_ONLY_EXTRA = {"zfs_be": "F6: an inactive ZFS boot environment (f7a617a0)"}


def want_extra(stacks, g: str, bk: str) -> tuple[str, ...]:
    """The D9 kinds boot A's backup by BK ("old" or "new") must mount for guest G: STACKS's,
    less NEW_ONLY_EXTRA's for OLD."""
    want = dict(stacks).get(g, ())
    return want if bk == "new" else tuple(k for k in want if k not in NEW_ONLY_EXTRA)


def dump_at(d, path: str):
    """The value at PATH (judge.py's dotted path, list indexes as numbers) in dump D; None if
    there is none."""
    for k in path.split("."):
        if isinstance(d, list) and k.isdigit() and int(k) < len(d):
            d = d[int(k)]
        elif isinstance(d, dict) and k in d:
            d = d[k]
        else:
            return None
    return d


def diff_path(line: str) -> str:
    """The path of a judge.py "DIFF PATH: A -> B" line."""
    return line.removeprefix("DIFF ").split(": ", 1)[0]


def sort_dump_old_new(lines: list[str], src_new: list[str] | None, old: dict, new: dict
                      ) -> tuple[list[tuple[str, str]], list[str]]:
    """LINES ("dump old new"'s DIFF lines) split by DUMP_INTENDED: the intended ones (line,
    why) and the rest.  SRC_NEW: every DIFF line of "dump src new" (pre-existing ones too);
    None (no such dump) excuses nothing.  OLD, NEW: the normalized dumps."""
    if src_new is None:
        return [], list(lines)
    bad = {diff_path(ln) for ln in src_new}
    rules = [(re.compile(r), why, test) for r, why, test in DUMP_INTENDED]
    meant, rest = [], []
    for ln in lines:
        p = diff_path(ln)
        as_src = not any(b == p or b.startswith(p + ".") or p.startswith(b + ".") for b in bad)
        why = next((why for r, why, test in rules if r.search(ln) and (test is None or test(p, old, new))), None)
        if why and as_src:
            meant.append((ln, why))
        else:
            rest.append(ln)
    return meant, rest


# The mount points a snapper root shows bare in its own slot (leap16's E4, the alias of /).
# Checked by themselves (alias_dir_times): judge.py excuses the times of any directory with
# nothing below it there, and step 2 puts a path where both restores are wrong in a bucket of
# its own, so a wrong atime passed until load put these back (the user's B1, 2026-12-14).
ALIAS_DIRS = {"leap16": tuple(f".snapshots/1/snapshot/{d}" for d in (
    ".snapshots", "home", "var", "opt", "root", "srv", "usr/local", "boot/efi", "boot/grub2/i386-pc",
    "boot/grub2/x86_64-efi"))}


def alias_dir_times(dirs: tuple[str, ...], src: dict, new: dict) -> tuple[bool, str]:
    """Whether each of DIRS is a directory with an atime and an mtime in both records, SRC (the
    source's) and NEW (the restore's), and those are the same: a record without one fails."""
    bad = []
    for p in dirs:
        s, n = src.get(p) or {}, new.get(p) or {}
        for who, e in (("the source's", s), ("the restore's", n)):
            if e.get("type") != "dir":
                bad.append(f"{p}: no directory in {who} record")
            else:
                bad += [f"{p}: no {k} in {who} record" for k in ("atime", "mtime") if e.get(k) is None]
        if s.get("type") == n.get("type") == "dir":
            bad += [f"{k} {p}" for k in ("atime", "mtime") if s.get(k) != n.get(k)]
    return not bad, (f"{len(dirs)} mount points the root shows bare in its slot, {len(bad)} difference(s) of atime or mtime"
                     + (f": {', '.join(bad[:12])}" if bad else ""))


def log(msg: str) -> None:
    print(time.strftime("%H:%M:%S ") + msg, flush=True)


def load(name: str, path: str):
    spec = importlib.util.spec_from_file_location(name, path)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    return m


# ---- run --------------------------------------------------------------------------------

# The BKOS disks opened read-only by /run/jrec/bin/bko-holt, recorded under LABEL in
# /run/jrec/out, closed again.  FSMETA=1: fsmeta.py of the tree and of each ESP copy
# mounted outside it ("extra" entries with "at"), before the chroot dump.
RECORD = r"""set -u
OU='@ONLY_UNCOVERED@'
J=/run/jrec; O=$J/out; mkdir -p -m 700 $J $O $J/bin
findmnt -rn $J/bin >/dev/null || mount -t tmpfs -o mode=700,size=256M tmpfs $J/bin
install -m 755 /tmp/jrec-holt $J/bin/bko-holt
H=$J/bin/bko-holt; L=LABEL; S=/mnt/bko-src
disks=; only=
for n in $(lsblk -dnro NAME,SERIAL | awk '$2 ~ /^BKOS1D/ {print $1}'); do disks="$disks --disk /dev/$n"; only="$only --only-disk /dev/$n"; done
keys=; for k in /run/sbk-keys/*; do [ -f "$k" ] && keys="$keys --key-file ${k##*/}=$k"; done
$H --version | head -n 1
$H source open $disks $keys --altroot $S --json >$O/open-$L.json; rc=$?
if [ $rc -ne 0 ] && [ RETRY = 1 ] && python3 -c "$OU" $O/open-$L.json; then
    # Refused on uncovered ESPs alone (OLD and a root whose /run has contents, F1/F8):
    # the layout is still a baseline, so open again listing them instead.
    mv $O/open-$L.json $O/open-$L-refused.json
    echo "open-refused=$rc (uncovered only: again with --allow-uncovered)"
    $H source open $disks $keys --altroot $S --allow-uncovered --json >$O/open-$L.json; rc=$?
fi
echo "open=$rc"
if [ $rc -eq 0 ]; then
    if [ FSMETA = 1 ]; then
        python3 /tmp/fsmeta.py record $S $O/fsmeta-$L.json.gz >$O/fsmeta-$L.log 2>&1; echo "fsmeta=$?"
        python3 - $O/open-$L.json >$O/esps-$L.txt <<'EOF'
import json, sys
d = json.load(open(sys.argv[1]))
for e in d.get("extra") or []:
    if e.get("at"):
        print(e["target"].rstrip("/").rsplit("/", 1)[-1], e["at"])
EOF
        while read -r key at; do
            python3 /tmp/fsmeta.py record "$at" $O/fsmeta-$L-esp-$key.json.gz >>$O/fsmeta-$L.log 2>&1; echo "esp $key=$?"
        done <$O/esps-$L.txt
    fi
    ok=1
    for b in dev proc sys run; do mount --rbind --make-rslave /$b $S/$b || ok=0; done
    if [ $ok = 1 ]; then
        env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin chroot $S $H dump $only >$O/dump-$L.json 2>$O/dump-$L.err; echo "dump=$?"
    else
        echo "dump=bind-failed"
    fi
    for b in run sys proc dev; do findmnt -rn $S/$b >/dev/null && umount --recursive $S/$b; done
else
    head -c 3000 $O/open-$L.json
fi
$H source close --json >$O/close-$L.json; echo "close=$?"
"""

# Exit 0 when the open document (argv[1]) was refused and every refusal is "uncovered".
# No single quotes: it goes into RECORD inside '...'.
ONLY_UNCOVERED_PY = """import json, sys
try:
    r = json.load(open(sys.argv[1])).get("refused") or []
except Exception:
    sys.exit(1)
sys.exit(0 if r and all(x.get("code") == "uncovered" for x in r) else 1)
"""


# Which GRUB entry every boot of the judge's sticks takes: the BackOtter menu on the serial
# console, ssh up and no run started.  A --test image (dev.20261212) made it the default
# with a 3 s countdown; a release image (dev.20261217 on) has no default and no timeout
# (boot-menu.md D3), so GRUB waited at "Restore this PC".  backotter/boot.env on the config
# partition, as `bko-holt stick --boot-default` writes it and ImgTest2's uefi-boot-env and
# bios-boot-env check it, takes a harmless default by itself under UEFI and BIOS alike.  The
# entry's path of the menu before Other Options, which every image that reads boot.env
# (f8bba166, 2026-12-11, on) takes: as itself up to Other Options, as an alias of
# other>bko-rescue-serial since (boot-test.py's BOOT_ENV_ALIASES).  The image is unchanged.
BOOT_ENV = {"bko_default": "advanced>more>bko-rescue-serial", "bko_timeout": "1"}


def grub_env_block(values: dict) -> bytes:
    """GRUB's 1024-byte environment block holding VALUES (stick/boot-test.py's)."""
    body = ("# GRUB Environment Block\n" + "".join(f"{k}={v}\n" for k, v in values.items())).encode()
    if len(body) > 1024:
        raise ValueError("more than GRUB's 1024-byte environment block holds")
    return body + b"#" * (1024 - len(body))


def put_boot_env(raw: str) -> None:
    """BOOT_ENV as backotter/boot.env in RAW's config partition (BACKOTTER, partition 3),
    with mtools as put_holt writes bko-holt there."""
    sfdisk = shutil.which("sfdisk") or "/sbin/sfdisk"
    j = json.loads(subprocess.run([sfdisk, "-J", raw], capture_output=True, text=True, check=True).stdout)
    start = next(p["start"] for p in j["partitiontable"]["partitions"] if p["node"].endswith("3"))
    target = f"{raw}@@{start * 512}"
    env = dict(os.environ, MTOOLS_SKIP_CHECK="1")
    blk = f"{raw}.boot.env"
    with open(blk, "wb") as f:
        f.write(grub_env_block(BOOT_ENV))
    try:
        subprocess.run(["mcopy", "-o", "-i", target, blk, "::/backotter/boot.env"], check=True, capture_output=True,
                       env=env)
    finally:
        os.remove(blk)


def record_script(label: str, fsmeta: bool, uncovered_retry: bool = False) -> str:
    """RECORD for LABEL.  UNCOVERED_RETRY (boot O, OLD's open only): a refusal on uncovered
    ESPs alone is opened again with --allow-uncovered, the refusal kept as open-LABEL-refused."""
    assert "'" not in ONLY_UNCOVERED_PY
    return (RECORD.replace("LABEL", label).replace("FSMETA", "1" if fsmeta else "0")
            .replace("RETRY", "1" if uncovered_retry else "0").replace("@ONLY_UNCOVERED@", ONLY_UNCOVERED_PY))


def boot_o_vm(q, ns: argparse.Namespace, g: str, gdir: str, tag: str, disks: list, stick_base: str):
    """Boot O's VM (not started): the stick (an overlay TAG-ostick.qcow2 of STICK_BASE) and an
    overlay TAG-o<I>.qcow2 of each of DISKS, on the NVRAM store boot A boots on (Q, the
    stick-backup-qemu module: stack_run's boot_a_vars, a fresh copy TAG-o-vars.fd of the
    guest's own store, the disks with a bootindex after the stick's; else NS.vars), so the
    two dumps of the source, src-oldopen and src, read the same boot entries (void-zbm-enc,
    20261216og1a: on a fresh store src-oldopen had no ZFSBootMenu entries).
    Returns the VM, the overlays by index and the store's copy (None: NS.vars)."""
    ov = {i: q.overlay(f"{tag}-o{i}.qcow2", d) for i, d in enumerate(disks)}
    own = q.boot_a_vars(gdir, f"{tag}-o")
    vm = q.VM(ns, f"J-{g}-oldopen", [q.usb("stick", q.overlay(f"{tag}-ostick.qcow2", stick_base))]
              + [(q.bkos_boot if own else q.bkos)(i, p) for i, p in ov.items()], vars_file=own)
    return vm, ov, own


def run(a: argparse.Namespace) -> int:
    q = load("sbq", SBQ)
    os.makedirs(a.work, exist_ok=True)
    os.makedirs(a.out, exist_ok=True)
    w, g = os.path.abspath(a.work), a.guest
    gdir = os.path.join(a.vms, g)
    ns = argparse.Namespace(img=os.path.abspath(a.img), work=w, key=f"{w}/stick_key", vars=f"{w}/vars.fd",
                            vms=os.path.abspath(a.vms), holt=os.path.abspath(a.new), port=a.port,
                            keep_failed=False, keep_max=None, work_max=a.work_max,
                            save_repos=os.path.abspath(a.save_repos) if a.save_repos else None,
                            stack_guests=None, roundtrip_guests=None, holt_only_disk=True)
    ns.holt_sha = subprocess.run(["sha256sum", ns.holt], capture_output=True, text=True, check=True).stdout.split()[0]
    res = q.Results(w)
    q.JANITOR = jan = q.Janitor(ns, res)
    jan.case = "J"
    holts = {"old": os.path.abspath(a.old), "new": os.path.abspath(a.new)}
    shas = {}
    for k, p in holts.items():
        shas[k] = sha = subprocess.run(["sha256sum", p], capture_output=True, text=True, check=True).stdout.split()[0]
        log(f"{k} bko-holt {p}: sha256 {sha}")
    by_each = bool(a.backup_by_each)
    if ns.save_repos:
        os.makedirs(ns.save_repos, exist_ok=True)
    summary: dict = {"guest": g, "holts": holts, "shas": shas, "backup_by_each": by_each, "steps": {}}

    def step(name: str, ok: bool, what: str) -> bool:
        res.check("J", ok, f"{name}: {what}")
        summary["steps"][name] = {"ok": ok, "what": what}
        return ok

    # The stick: the image with an SSH key, NEW in BACKOTTER and BOOT_ENV, as a 64 GiB qcow2
    # (--backup-by-each: OLD's too, rt-stick0-old).
    raw = f"{w}/stick.raw"
    bases = {"new": f"{w}/rt-stick0.qcow2", "old": f"{w}/rt-stick0-old.qcow2"}
    if not os.path.exists(ns.key):
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", ns.key], check=True)
    for k in (("old", "new") if by_each else ("new",)):
        if not os.path.exists(bases[k]):
            subprocess.run(["cp", "--sparse=always", ns.img, raw], check=True)
            subprocess.run([q.ADD_KEY, raw, ns.key + ".pub"], check=True, capture_output=True)
            q.put_holt(raw, holts[k])
            put_boot_env(raw)
            q.qimg("convert", "-O", "qcow2", raw, bases[k])
            q.qimg("resize", "-q", bases[k], "64G")
            os.remove(raw)
            log(f"stick {bases[k]}: {k} bko-holt in BACKOTTER")
    shutil.copy(f"{q.OVMF}/{q.VARS}", ns.vars)
    disks = q.spike().guest_disks(gdir, g)

    def scp(vm, *files: str) -> None:
        subprocess.run(["timeout", "120", "scp", *q.SSH_OPTS, "-i", ns.key, "-P", str(vm.port), *files,
                        "backotter@127.0.0.1:/tmp/"], check=True, capture_output=True)

    def record(vm, label: str, holt: str, fsmeta: bool, uncovered_retry: bool = False) -> bool:
        """The BKOS disks opened by HOLT, recorded as LABEL, the files fetched to OUT_DIR."""
        tmp = f"{w}/jrec-holt"
        shutil.copy(holt, tmp)
        scp(vm, FSMETA)
        subprocess.run(["timeout", "120", "scp", *q.SSH_OPTS, "-i", ns.key, "-P", str(vm.port), tmp,
                        "backotter@127.0.0.1:/tmp/jrec-holt"], check=True, capture_output=True)
        os.remove(tmp)
        r = vm.root(record_script(label, fsmeta, uncovered_retry), 7200)
        with open(f"{a.out}/record-{label}.out", "w") as f:
            f.write(r.stdout + r.stderr)
        want = ["open", "dump", "close"] + (["fsmeta"] if fsmeta else [])
        ok = all(f"{s}=0" in r.stdout for s in want) and not re.search(r"^esp \S+=[1-9]", r.stdout, re.M)
        names = vm.root("ls /run/jrec/out").stdout.split()
        for n in names:
            if n.endswith((".json", ".gz", ".err", ".log", ".txt")):
                q.fetch(vm, f"/run/jrec/out/{n}", f"{a.out}/{n}")
        vm.root("rm -rf /run/jrec/out")
        return step(f"record {label}", ok, f"opened by {os.path.basename(holt)}, recorded"
                    f"{' (fsmeta, dump)' if fsmeta else ' (dump)'}, closed: "
                    + " ".join(x for x in r.stdout.split() if re.match(r"^(open|fsmeta|dump|close|esp)", x) or "=" in x)[:300])

    ok = True
    tag = f"{w}/j-{g}"
    try:
        if not by_each:
            # Boot O: the source as OLD opens it, on the NVRAM boot A boots on.
            vm, ov, own = boot_o_vm(q, ns, g, gdir, tag, disks, f"{w}/rt-stick0.qcow2")
            summary["oldopen_nvram"] = "own" if own else "fresh"
            try:
                if step("boot O", vm.wait_ssh(), "the stick boots"):
                    vm.inject()
                    q.put_keys(vm, gdir)
                    ok &= record(vm, "src-oldopen", holts["old"], fsmeta=False, uncovered_retry=True)
            finally:
                vm.stop()
            writes = {i: q.own_data(p) for i, p in ov.items()}
            summary["oldopen_overlay_bytes"] = writes
            log(f"   OLD's open: overlay bytes per disk {writes}")
            for p in list(ov.values()) + [f"{tag}-ostick.qcow2"] + ([own] if own else []):
                os.remove(p)

        # Boot A: the source as NEW opens it, recorded, then the backup (--backup-by-each:
        # OLD's first, on its own stick, the source recorded as src-oldopen).
        sticks = {}
        for bk in (("old", "new") if by_each else ("new",)):
            label = "src" if bk == "new" else "src-oldopen"
            who = g if bk == "new" else f"{g}-oldbk"
            nsk = argparse.Namespace(**vars(ns))
            nsk.holt, nsk.holt_sha = holts[bk], shas[bk]

            def during(vm, names, label=label, bk=bk):
                nonlocal ok
                ok &= record(vm, label, holts[bk], fsmeta=True, uncovered_retry=bk == "old")
            for k in sorted(set(dict(q.STACKS).get(g, ())) - set(want_extra(q.STACKS, g, bk))):
                log(f"   {bk.upper()}'s backup not held to D9's {k}: {NEW_ONLY_EXTRA[k]} is NEW's")
            facts, out = q.stack_run(nsk, res, "J", g, during=during, stick_base=bases[bk],
                                     want_extra=want_extra(q.STACKS, g, bk), label=None if bk == "new" else who)
            with open(f"{a.out}/backup{'' if bk == 'new' else '-old'}.out", "w") as f:
                f.write(out)
            summary["backup_facts" + ("" if bk == "new" else "_old")] = {k: facts.get(k) for k in ("id", "tags", "snapshots")}
            if not step("backup" if bk == "new" else "backup old", bool(facts.get("id")),
                        f"{bk.upper()}'s backup, snapshot {facts.get('id')}, holt sha256 {shas[bk][:12]} "
                        f"in the log: {shas[bk] in out}"):
                return 1
            sticks[bk] = f"{w}/j-{who}-stick.qcow2"

        # Boots B: the restores (--backup-by-each: each of its own bko-holt's backup).
        for k in ("old", "new"):
            stick = sticks[k] if by_each else sticks["new"]
            rtag = f"{tag}-{k}"
            blanks = {}
            for i, d in enumerate(disks):
                blanks[i] = f"{rtag}-r{i}.qcow2"
                q.qimg("create", "-q", "-f", "qcow2", blanks[i], str(q.virtual_size(d)))
            vars_fd = f"{rtag}-vars.fd"
            shutil.copy(f"{q.OVMF}/{q.VARS}", vars_fd)
            vm = q.VM(ns, f"J-{g}-{k}", [q.usb("stick", q.overlay(f"{rtag}-stick.qcow2", stick))]
                      + [q.bkos(i, p) for i, p in blanks.items()], uefi=q.guest_uefi(gdir), vars_file=vars_fd)
            try:
                if not step(f"boot B {k}", vm.wait_ssh(), "the stick boots"):
                    ok = False
                    continue
                vm.inject()
                q.put_keys(vm, gdir)
                # H in BACKOTTER's backotter/bin (copy_tools) and /usr/local/bin.
                shutil.copy(holts[k], f"{w}/jrec-holt")
                subprocess.run(["timeout", "120", "scp", *q.SSH_OPTS, "-i", ns.key, "-P", str(vm.port),
                                f"{w}/jrec-holt", "backotter@127.0.0.1:/tmp/restore-holt"], check=True, capture_output=True)
                os.remove(f"{w}/jrec-holt")
                put = vm.root(q.STICK_DEV + "; ! findmnt -rn -S ${s}3 >/dev/null || { echo BACKOTTER-mounted; exit 9; }; "
                              "mkdir -p /mnt/jcfg && mount -t vfat ${s}3 /mnt/jcfg && "
                              "cp /tmp/restore-holt /mnt/jcfg/backotter/bin/bko-holt && sync && umount /mnt/jcfg && "
                              "install -m 755 /tmp/restore-holt /usr/local/bin/bko-holt && "
                              "sha256sum /usr/local/bin/bko-holt")
                step(f"holt {k}", put.returncode == 0, f"{k} bko-holt put on the stick: {put.stdout.split()[:1]}")
                rc, rout = vm.restore_tool("J", "--password-file /run/sbk-pw" + q.restore_key_args(gdir), "ERASE\n", 14400)
                with open(f"{a.out}/restore-{k}.out", "w") as f:
                    f.write(rout)
                files = ("RESULT", "compare.txt", "compare-unexpected.txt", "compare-expected.txt", "root-compare.txt",
                         "status.txt")
                vm.root("d=$(ls -d /run/backotter/stick-restore/2*/ | tail -n 1); mkdir -p -m 700 /run/jout && "
                        f"for n in {' '.join(files)}; do [ -f \"$d$n\" ] && cp \"$d$n\" /run/jout/; done; true")
                for n in files:
                    q.fetch(vm, f"/run/jout/{n}", f"{a.out}/restore-{k}-{n}")
                vm.root("rm -rf /run/jout")
                m = re.search(q.COMPARED, rout)
                hsha = subprocess.run(["sha256sum", holts[k]], capture_output=True, text=True).stdout.split()[0]
                used = re.search(r"bko-holt: from BACKOTTER's backotter/bin", rout) is not None and hsha in rout
                summary.setdefault("restores", {})[k] = {"rc": rc, "pass": "RESULT: PASS" in rout,
                                                        "d8": m.group(0) if m else None, "holt_from_backotter": used}
                step(f"restore {k}", "every stage is done" in open(f"{a.out}/restore-{k}-status.txt", errors="replace").read()
                     if os.path.exists(f"{a.out}/restore-{k}-status.txt") else False,
                     f"exit {rc}, {'PASS' if 'RESULT: PASS' in rout else 'not PASS'}, D8 {m.group(0) if m else '?'}, "
                     f"holt from BACKOTTER: {used}; load's every stage done")
                ok &= record(vm, k, holts["new"], fsmeta=True)
            finally:
                vm.stop()
            for p in list(blanks.values()) + [f"{rtag}-stick.qcow2", vars_fd]:
                if os.path.exists(p):
                    os.remove(p)
    except q.WorkFull as e:
        step("bound", False, str(e))
        ok = False
    finally:
        for v in q.VM.running:
            if v.proc.poll() is None:
                v.proc.kill()
                v.proc.wait()
        jan.stop.set()
        summary["peak_gib"] = round(jan.peak / 2**30, 2)
        summary["fails"] = res.fails.get("J", [])
        with open(f"{a.out}/run.json", "w") as f:
            json.dump(summary, f, indent=1)
        log(f"peak use of WORK_DIR: {jan.peak / 2**30:.1f} GiB")
        shutil.copy(f"{w}/results.txt", f"{a.out}/results.txt") if os.path.exists(f"{w}/results.txt") else None
        for f in glob.glob(f"{w}/console-*.log") + glob.glob(f"{w}/ssh-*.log") + glob.glob(f"{w}/J.out"):
            shutil.copy(f, a.out)
        if ok and not res.fails.get("J"):
            for f in glob.glob(f"{w}/*"):
                if os.path.isfile(f):
                    os.remove(f)
    return 0 if ok and not res.fails.get("J") else 1


# ---- compare ----------------------------------------------------------------------------

def rec(out: str, name: str) -> str | None:
    p = os.path.join(out, f"fsmeta-{name}.json.gz")
    return p if os.path.exists(p) else None


def judge_fs(src: str, dst: str) -> tuple[int, list[str], str]:
    r = subprocess.run([sys.executable, JUDGE, "fs", FSMETA, src, dst], capture_output=True, text=True)
    lines = r.stdout.splitlines()
    return r.returncode, [ln for ln in lines if ln.startswith("DIFF")], (lines[-1] if lines else r.stderr[-300:])


def compare(a: argparse.Namespace) -> int:
    out = a.out
    run_json = json.load(open(os.path.join(out, "run.json")))
    g = run_json["guest"]
    fm = load("fsmeta", FSMETA)
    jd = load("judge", JUDGE)
    res: dict = {"guest": g, "checks": {}}
    good = True

    def check(name: str, ok: bool, what: str) -> None:
        nonlocal good
        print(f"{'ok  ' if ok else 'FAIL'} {name}: {what}")
        res["checks"][name] = {"ok": ok, "what": what}
        good = good and ok

    src, old, new = rec(out, "src"), rec(out, "old"), rec(out, "new")
    if not (src and old and new):
        check("records", False, f"fsmeta records: src {src}, old {old}, new {new}")
        return 1
    # 1. fsjudge.
    for k, p in (("new", new), ("old", old)):
        rc, diffs, last = judge_fs(src, p)
        res[f"fsjudge_{k}"] = {"rc": rc, "diffs": diffs[:200], "last": last}
        if k == "new":
            check("fsjudge src new", rc == 0, f"judge.py fs: {last}")
        else:
            print(f"info fsjudge src old: rc {rc}: {last}")
        for ln in diffs[:25]:
            print(f"     {k}: {ln}")
    # --backup-by-each: OLD's own pipeline, the source as OLD opened it against OLD's restore.
    srco = rec(out, "src-oldopen")
    if srco:
        rc, diffs, last = judge_fs(srco, old)
        res["fsjudge_oldopen_old"] = {"rc": rc, "diffs": diffs[:200], "last": last}
        print(f"info fsjudge src-oldopen old (OLD's backup and restore): rc {rc}: {last}")
        for ln in diffs[:25]:
            print(f"     old: {ln}")
    S, O, N = fm.load_record(src), fm.load_record(old), fm.load_record(new)
    vfat_modes(out, {"src-oldopen": fm.load_record(srco) if srco else None, "src": S, "old": O, "new": N}, res)
    sn = fm.differences(S, N)
    so = fm.differences(S, O)
    sn_pairs = {(k, p) for k, v in sn.items() for p in v}
    so_pairs = {(k, p) for k, v in so.items() for p in v}
    # 2. OLD against NEW, each (kind, path) by cause.  A snapper default root's alias
    # (.snapshots/N/snapshot/X is X's subvolume) is held to BOOT_STAGE as X.
    on = fm.differences(O, N)
    by, whys = sort_old_new(g, on, sn_pairs, so_pairs, jd.BOOT_STAGE)
    n = {k: sum(map(len, v.values())) for k, v in by.items()}
    res["old_new"] = {k: {kind: {"count": len(v), "paths": v[:40]} for kind, v in d.items()} for k, d in by.items()}
    res["intended_by_change"] = whys
    check("old vs new", not by["unexpected"], f"{n['intended']} intended ({whys}), {n['boot stage']} the boot stage's, "
          f"{n['both differ from the source']} where both restores differ from the source (each its own way), "
          f"{n['unexpected']} unexpected")
    for label, key in (("intended", "intended"), ("boot stage", "boot stage"), ("both", "both differ from the source"),
                       ("UNEXPECTED", "unexpected")):
        for kind, paths in sorted(by[key].items()):
            print(f"     {label:10} {kind:18} {len(paths):6}  e.g. {', '.join(repr(p) for p in paths[:6])}")
    # NEW against the source, every difference (fsjudge excuses some by its own rules).
    res["src_new_all"] = {k: v[:40] for k, v in sn.items()}
    for kind, paths in sorted(sn.items()):
        print(f"     src-new    {kind:18} {len(paths):6}  e.g. {', '.join(repr(p) for p in paths[:6])}")
    # Each intended change seen where it should be, NEW as the source.
    for rx, why, kinds in intended_rules(g):
        in_src = sorted(p for p in S if rx.search(p))
        new_bad = sorted({p for k, p in sn_pairs if rx.search(p) and (kinds is None or k in kinds)})
        res.setdefault("intended_paths", {})[why] = {"in_source": in_src[:40], "new_differs": new_bad[:40]}
        print(f"info {why}: {len(in_src)} source path(s); NEW differs from the source at {len(new_bad)}: {new_bad[:8]}")
    if g in ALIAS_DIRS:
        check("alias dirs' times", *alias_dir_times(ALIAS_DIRS[g], S, N))
    # 3. The ESP copies.
    for p in sorted(glob.glob(os.path.join(out, "fsmeta-src-esp-*.json.gz"))):
        key = p.split("fsmeta-src-esp-")[1].removesuffix(".json.gz")
        for k in ("new", "old"):
            q = os.path.join(out, f"fsmeta-{k}-esp-{key}.json.gz")
            if not os.path.exists(q):
                check(f"esp copy {key} {k}", False, "no record of the restored copy")
                continue
            d = {kind: v for kind, v in fm.differences(fm.load_record(p), fm.load_record(q)).items()
                 if not kind.startswith("atime")}
            if k == "new":
                check(f"esp copy {key}", not d, f"NEW's restored ESP copy against the source's: "
                      f"{ {kind: v[:3] for kind, v in d.items()} or 'the same (atimes aside)'}")
            else:
                print(f"info esp copy {key} old: { {kind: v[:3] for kind, v in d.items()} or 'the same (atimes aside)'}")
    # 4. The dumps, each normalized first (normalized_dump: kernel names by disk serial,
    # the disks in serial order, device numbers, udev links and the recording boot's own
    # firmware and command line left out): the stick that recorded them is not the source.
    import tempfile
    if os.path.exists(os.path.join(out, "open-src-oldopen-refused.json")):
        res["oldopen_allow_uncovered"] = True
        print("info dump src-oldopen: OLD refused the source on uncovered ESPs alone (F1) and opened it again with "
              "--allow-uncovered: a baseline for the layout, none for the ESP copies")
    tmp = tempfile.mkdtemp(prefix="stacks-judge-")
    pre: set[str] = set()
    src_new_all: list[str] | None = None
    for name, x, y in (("dump src old", "src", "old"), ("dump src new", "src", "new"), ("dump old new", "old", "new"),
                       ("dump src oldopen newopen", "src-oldopen", "src")):
        px, py = os.path.join(out, f"dump-{x}.json"), os.path.join(out, f"dump-{y}.json")
        if not (os.path.exists(px) and os.path.getsize(px) and os.path.exists(py) and os.path.getsize(py)):
            check(name, False, f"no dump ({px} or {py})")
            continue
        nx, ny = os.path.join(tmp, f"{x}.json"), os.path.join(tmp, f"{y}.json")
        dx, dy = normalized_dump(px), normalized_dump(py)
        excused: list[str] = []
        if name == "dump src oldopen newopen":
            # What the two openers alone make differ: OLD's --allow-uncovered, E1's snapshots.
            o, n = open_doc(out, "src-oldopen"), open_doc(out, "src")
            if res.get("oldopen_allow_uncovered"):
                excused += excuse_uncovered_esps(dx, dy, o, n)
            excused += excuse_md_discard(dx, dy, o, n)
            for e in excused:
                print(f"     excused {e}")
        json.dump(dx, open(nx, "w"), indent=1)
        json.dump(dy, open(ny, "w"), indent=1)
        r = subprocess.run([sys.executable, JUDGE, nx, ny], capture_output=True, text=True)
        lines = [ln for ln in r.stdout.splitlines() if ln.startswith("DIFF")]
        md = md_members(dx), md_members(dy)
        res.setdefault("dumps", {})[name] = {"rc": r.returncode, "diffs": lines[:100], "md": {"a": md[0], "b": md[1]}}
        if excused:
            res["dumps"][name]["excused"] = excused
        if name == "dump src old":
            pre = set(lines)
            print(f"info {name}: {len(lines)} DIFF line(s) (the old restore's, against which the new one's are held)")
            continue
        if name == "dump src new":
            src_new_all = list(lines)
            same = [ln for ln in lines if ln in pre]
            res["dumps"][name]["pre_existing"] = same
            lines = [ln for ln in lines if ln not in pre]
            for ln in same[:20]:
                print(f"     pre-existing (the old restore's too) {ln[:250]}")
        if name == "dump old new":
            # F5's and F6's changes (DUMP_INTENDED), where NEW has the source's value.
            meant, lines = sort_dump_old_new(lines, src_new_all, dx, dy)
            dwhys: dict[str, int] = {}
            for _, why in meant:
                dwhys[why] = dwhys.get(why, 0) + 1
            res["dumps"][name]["intended"] = [ln for ln, _ in meant]
            res["dumps"][name]["intended_by_change"] = dwhys
            if meant:
                print(f"info {name}: {len(meant)} intended DIFF line(s) ({dwhys}), NEW as the source there")
            for ln, why in meant[:20]:
                print(f"     intended ({why}) {ln[:250]}")
        if name == "dump src oldopen newopen":
            # The opener's own change (INTENDED_OPEN): the source's mounts as each opener mounted them.
            rx = [(re.compile(r), why) for r, why in INTENDED_OPEN.get(g, [])]
            meant = [(ln, next((why for r, why in rx if r.search(ln)), None)) for ln in lines]
            res["dumps"][name]["intended"] = [ln for ln, why in meant if why]
            for ln, why in meant:
                if why:
                    print(f"     intended ({why}) {ln[:250]}")
            lines = [ln for ln, why in meant if not why]
            # The dump reads the boot's NVRAM, not what the opener did: boot O must run on
            # the store boot A ran on (the guest's own when it boots on one, boot_a_vars).
            # run.json's oldopen_nvram says which ("own" or "fresh"); a run without it is older.
            if (not run_json.get("backup_by_each") and "oldopen_nvram" not in run_json
                    and any(ln.startswith("DIFF boot.efi.") for ln in lines)):
                print("info boot.efi differs: this run's boot O ran on a fresh NVRAM store, before boot O took boot "
                      "A's; for a guest with its own store (vm-run-options --guest-vars), judge a newer run")
        more = f" (and {len(res['dumps'][name]['intended'])} intended)" if res["dumps"][name].get("intended") else ""
        check(name, not lines and md[0] == md[1], f"judge.py {x} {y} (normalized): exit {r.returncode}, {len(lines)} DIFF "
              f"line(s){more}; md members and slots {'the same' if md[0] == md[1] else 'DIFFER'} ({len(md[0])} arrays: "
              f"{ {k: v for k, v in md[1].items()} })"[:900])
        for ln in lines[:20]:
            print(f"     {ln[:300]}")
    shutil.rmtree(tmp, ignore_errors=True)
    res["ok"] = good
    if a.json:
        with open(a.json, "w") as f:
            json.dump(res, f, indent=1)
    print(f"judge {g}:", "PASS" if good else "FAIL")
    return 0 if good else 1


def vfat_modes(out: str, recs: dict, res: dict) -> None:
    """Each vfat mount's paths (open-src.json's mounts, fstype vfat) with their mode and owner
    in each record (None: no such record).  vfat stores no modes: a record shows the masks its
    opener mounted with (src-oldopen: OLD's open; src, old, new: NEW's)."""
    try:
        doc = json.load(open(os.path.join(out, "open-src.json")))
    except (OSError, ValueError):
        return
    for m in doc.get("mounts") or []:
        if m.get("fstype") != "vfat":
            continue
        t = str(m.get("target") or "").strip("/")
        opts = {k: str(next((x.get("options") for x in (json.load(open(os.path.join(out, f"open-{k}.json"))).get("mounts")
                                                     or []) if str(x.get("target") or "").strip("/") == t), "?"))
                for k in recs if os.path.exists(os.path.join(out, f"open-{k}.json"))}
        print(f"info vfat /{t} mounted with: " + "; ".join(f"{k} {v}" for k, v in opts.items()))
        names = [k for k, r in recs.items() if r is not None]
        print(f"     {'path':48} " + " ".join(f"{k:>11}" for k in names))
        rows = {}
        for p in sorted({p for r in recs.values() if r for p in r if p == t or p.startswith(t + "/")}):
            cells = [(f"{r[p]['mode']:04o} {r[p]['uid']}:{r[p]['gid']}" if p in r else "-") for k, r in recs.items()
                     if r is not None]
            rows[p] = dict(zip(names, cells))
            print(f"     {p:48} " + " ".join(f"{c:>11}" for c in cells))
        res.setdefault("vfat_modes", {})["/" + t] = {"options": opts, "paths": rows}


def canonical_names(text: str, disks: list | None) -> dict:
    """The JSON document TEXT with each NVMe disk's kernel name taken from its serial in DISKS."""
    canon = {}
    for x in disks or []:
        m = re.match(r"^BKOS1D(\d+)$", str(x.get("serial") or ""))
        k = re.match(r"^nvme(\d+)n1$", str(x.get("name") or ""))
        if m and k:
            canon[k.group(1)] = m.group(1)
    return json.loads(re.sub(r"nvme(\d+)n1", lambda m: f"nvme{canon.get(m.group(1), 'X' + m.group(1))}n1", text))


def open_doc(out: str, label: str) -> dict:
    """`source open`'s document open-LABEL.json, its disks named as normalized_dump names
    them; {} when there is none (then nothing is excused by it)."""
    try:
        with open(os.path.join(out, f"open-{label}.json")) as f:
            text = f.read()
        return canonical_names(text, json.loads(text).get("disks"))
    except (OSError, ValueError):
        return {}


def excuse_uncovered_esps(dx: dict, dy: dict, o: dict, n: dict) -> list[str]:
    """Take out of DY (the source as NEW opened it) the ESP copies OLD's --allow-uncovered left
    out of DX, and say which.  Only a vfat partition OLD's open document (O) lists as not
    mounted and NEW's (N) as an esp_copy, at that copy's own path, and only its boot.esps and
    storage.backup_sources entries, when DX has none for it.  The copies themselves are held
    by "esp copy KEY" and by the src, old and new dumps."""
    left = {os.path.basename(str(u.get("name"))) for u in o.get("unmounted") or []
            if u.get("kind") == "filesystem" and u.get("fstype") == "vfat"
            and str(u.get("why") or "").startswith("the installed system doesn't mount it")}
    copies = {os.path.basename(str(e.get("dev"))): e.get("target") for e in n.get("extra") or []
              if e.get("kind") == "esp_copy" and str(e.get("target") or "").startswith("/run/bko-esp/")}
    gone = {dev: at for dev, at in copies.items() if dev in left}
    said = []
    for sect, key, at_key in (("boot", "esps", "mounted_at"), ("storage", "backup_sources", "path")):
        have = {x.get("device") for x in (dx.get(sect) or {}).get(key) or []}
        rows = (dy.get(sect) or {}).get(key)
        if not isinstance(rows, list):
            continue
        out = [x for x in rows if x.get("device") in gone and x.get("device") not in have
               and x.get(at_key) == gone[x["device"]]]
        dy[sect][key] = [x for x in rows if not any(x is y for y in out)]
        said += [f"(OLD's --allow-uncovered left the ESP copy out) {sect}.{key}: {x['device']} at {x[at_key]}" for x in out]
    return said


def excuse_md_discard(dx: dict, dy: dict, o: dict, n: dict) -> list[str]:
    """Set "discard" in DX to DY's false, and say where, for what E1 changes: NEW assembles
    each md array from device-mapper snapshots of its members, which pass no discard on, so the
    array and the device-mapper devices on it say false where OLD's, on the members themselves,
    said true.  Only true -> false, only an array both open documents (O, N) assembled, and
    only device-mapper devices with nothing but such arrays under them.  A member disk's own
    "discard" is still compared."""
    def uuid(v) -> str:
        return str(v or "").replace(":", "").lower()

    def lost(a: dict, b: dict | None) -> bool:
        return b is not None and a.get("discard") is True and b.get("discard") is False

    sx, sy = dx.get("storage") or {}, dy.get("storage") or {}
    opened = [{uuid(s.get("uuid")) for s in d.get("opened") or [] if s.get("kind") == "md"} - {""} for d in (o, n)]
    mds = {uuid((m.get("md") or {}).get("uuid")): m for m in sy.get("md_arrays") or []}
    said, under = [], set()
    for m in sx.get("md_arrays") or []:
        u = uuid((m.get("md") or {}).get("uuid"))
        if u in opened[0] & opened[1] and lost(m, mds.get(u)):
            m["discard"] = False
            under.add(m.get("name"))
            said.append(f"(E1: md on snapshots of its members) storage.md_arrays {m.get('name')} ({u}) discard: true -> false")
    dms = {(m.get("dm") or {}).get("dm_name"): m for m in sy.get("dm_devices") or []}
    todo = list(sx.get("dm_devices") or [])
    while under:
        on = [m for m in todo if m.get("slaves") and set(m["slaves"]) <= under]
        if not on:
            break
        todo = [m for m in todo if not any(m is x for x in on)]
        for m in on:
            dm_name = (m.get("dm") or {}).get("dm_name")
            if dm_name and lost(m, dms.get(dm_name)):
                m["discard"] = False
                under.add(m.get("name"))
                said.append(f"(E1: on such an md) storage.dm_devices {dm_name} discard: true -> false")
    return said


def normalized_dump(path: str) -> dict:
    """A dump with each NVMe disk's kernel name taken from its serial (BKOS1D<J>: nvme<J>n1,
    partitions too), the disks sorted by serial, and what the recording boot alone decides
    left out: device numbers, udev links (by-path, by-id of the controller), host.dmi,
    the stick's kernel command line, generated."""
    text = open(path).read()
    d = canonical_names(text, (json.loads(text).get("storage") or {}).get("disks"))

    def strip(v):
        if isinstance(v, dict):
            return {k: strip(x) for k, x in v.items() if k not in ("devno", "links", "generated")}
        if isinstance(v, list):
            return [strip(x) for x in v]
        return v
    d = strip(d)
    (d.get("host") or {}).pop("dmi", None)
    (d.get("boot") or {}).pop("cmdline", None)
    st = d.get("storage") or {}
    if isinstance(st.get("disks"), list):
        st["disks"].sort(key=lambda x: str(x.get("serial") or x.get("name")))
    # Lists whose order is the kernel's enumeration (which NVMe disk came up first).
    for m in st.get("md_arrays") or []:
        if isinstance(m.get("slaves"), list):
            m["slaves"].sort()
        md = m.get("md") or {}
        if isinstance(md.get("members"), list):
            md["members"].sort(key=lambda x: (str(x.get("slot")), str(x.get("device"))))
    ld = (d.get("boot") or {}).get("loader") or {}
    if isinstance(ld.get("evidence"), list):
        ld["evidence"].sort()
    return d


def md_members(d: dict) -> dict:
    """Each md array's UUID: its members (canonical kernel names) and their slots and states."""
    out = {}
    for m in ((d.get("storage") or {}).get("md_arrays") or []):
        md = m.get("md") or {}
        out[str(md.get("uuid") or m.get("name"))] = sorted((x.get("device"), x.get("slot"), x.get("state"))
                                                           for x in md.get("members") or [])
    return out


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run")
    r.add_argument("img")
    r.add_argument("guest")
    r.add_argument("work")
    r.add_argument("out")
    r.add_argument("--old", required=True)
    r.add_argument("--new", required=True)
    r.add_argument("--vms", default=os.path.join(os.path.expanduser("~"), "backotter-work", "vms"))
    r.add_argument("--port", type=int, default=2791)
    r.add_argument("--work-max", type=float, metavar="GIB")
    r.add_argument("--backup-by-each", action="store_true",
                   help="OLD makes its own backup too, and each restore restores its own bko-holt's")
    r.add_argument("--save-repos", metavar="DIR", help="each backup's machine folder and test password to DIR")
    c = sub.add_parser("compare")
    c.add_argument("out")
    c.add_argument("--json")
    a = ap.parse_args()
    if a.cmd == "run":
        a.out = os.path.abspath(a.out)
        return run(a)
    return compare(a)


if __name__ == "__main__":
    sys.exit(main())
