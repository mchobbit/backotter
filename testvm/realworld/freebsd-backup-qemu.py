#!/usr/bin/env python3
"""`bko-stick-backup` on the FreeBSD rescue stick, in QEMU, over the disks of
farm guests (docs/design/freebsd-stick-backup.md, step 5).

  freebsd-backup-qemu.py IMG BKO_HOLT RUSTIC_BKO WORK prepare
  freebsd-backup-qemu.py IMG BKO_HOLT RUSTIC_BKO WORK CASE...

IMG: a --test image (its first console is the serial port).  WORK: a directory
in /mnt/bko-ram.  `prepare` makes WORK/base.img, IMG with the two programs and
bko-stick-backup in it; every case needs it.  The guests' images (VMS, default
~/backotter-work/vms) are only read: each case works on an overlay.

Cases: check (by QEMU's count, the check at a backup's end reads from the stick
as much as the store holds, and a pack damaged on the stick is found by it);
pages (a terminal of 20 rows: folded lines, pages, and keys typed ahead);
full:GUEST:MODE (two backups, one with a folder left out, then a
restore onto a blank disk, booted, its files compared; MODE bios or uefi);
dry, wrong, small, unread, gone, pull, letgo, stops, two, partial, degraded, fullstick.
In each the PC's disks have 0 writes, by QEMU's count.  Exit 1 when a case
fails.  Run on a KVM host under cmp-run.sh --reserve 4 3 (fullstick: 11 3)."""

from __future__ import annotations

import json
import mmap
import os
import random
import re
import subprocess
import sys
import threading
import time
import traceback
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fsb_vm  # noqa: E402
from fsb_vm import BT, Vm, make_stick, sparse_copy  # noqa: E402

VMS = Path(os.environ.get("VMS", Path.home() / "backotter-work" / "vms"))
AT = "/mnt/bko-stick"
PW = "fsb-test-password"   # a test value
GUESTS = {"freebsd15": "zfs", "freebsd15-ufs": "ufs", "ghostbsd26": "", "ghostbsd26-zfs": "zfs", "freebsd14": "zfs",
          "hardenedbsd15": "", "hardenedbsd15-zfs": "zfs"}

# In the stick's shell: `src rw|ro` mounts the source's system at /mnt/s by the
# system's own tools; `srcend` ends it.  look and tree: fsb-root's, what a file
# system's top folder and all its files are.
HELP = r"""
root() { d=$1; gpart show -p $d | awk '$4 == "freebsd-zfs" {print "zfs " $3; exit} $4 == "freebsd-ufs" {print "ufs " $3; exit}'; }
src() { mkdir -p /mnt/s; set -- $1 $(root $2); K=$2
  if [ $K = ufs ]; then [ $1 = ro ] || fsck_ffs -p /dev/$3 >/dev/null; a=$(tunefs -p /dev/$3 2>&1 | awk '/POSIX.1e ACLs/ && /enabled/ {print ",acls"} /NFSv4 ACLs/ && /enabled/ {print ",nfsv4acls"}'); mount -t ufs -o $1,noatime$a /dev/$3 /mnt/s
  else kldload -n zfs; o=; [ $1 = ro ] && o="-o readonly=on"; P=$(zpool import -d /dev/$3 | awk '$1 == "pool:" {print $2}'); zpool import -f -N $o -o cachefile=none -R /mnt/s -d /dev/$3 $P && zfs mount $(zpool get -H -o value bootfs $P) && zfs mount -a; fi; }
srcend() { cd /; for i in 1 2 3 4 5 6; do if [ $K = ufs ]; then umount /mnt/s; else zpool export $P; fi && return; sleep 2; done; return 1; }
tree() {
  ( cd "$1" && mtree -c -k type,uid,gid,mode,nlink,size,link,time,flags,sha256digest -p . | awk '{ l = l $0 } /\\$/ { sub(/\\$/, "", l); next } { if (l !~ / type=socket( |$)/) print l; l = "" }' ) > $2.mtree
  ( cd "$1" && find . -acl -exec getfacl -hn {} + ; for ns in user system; do find . \( -type f -o -type d -o -type l \) -exec lsextattr -h $ns {} + | awk -F'\t' -v n=$ns 'NF > 1 && $2 != "" {print n "\t" $0}'; done ) | LC_ALL=C sort > $2.attrs
}
"""
# Files with metadata of every kind, in the source before the first backup.
PLANT = r"""
. /tmp/t/help.sh; set -- $1 $(root $1); [ $2 = zfs ] || tunefs -a enable /dev/$3 2>/dev/null
src rw $1 || exit 1; d=/mnt/s/usr/local/fsb; mkdir -p $d/dir /mnt/s/data; cd $d || exit 1
echo one > a; ln a b; ln -s a l; mkfifo p; truncate -s 40m sparse; echo x | dd of=sparse bs=1 seek=30m conv=notrunc 2>/dev/null
echo "a name" > "a name with spaces"; printf x > $(printf 'n\303\251e'); chmod 4711 a; chown 1001:1002 dir; chflags nodump dir
echo f > flag; setextattr user fsb "a value" flag; touch -d 2001-09-09T01:46:40.000000007Z flag; chflags schg flag
if [ $K = ufs ]; then setfacl -m u:1003:r--,m::r-- "a name with spaces"; else setfacl -m u:1003:r::allow "a name with spaces"; fi
dd if=/dev/random of=/mnt/s/data/film bs=1m count=40 2>/dev/null; dd if=/dev/random of=big bs=1m count=30 2>/dev/null
cd /; srcend
"""
CHANGE = r""". /tmp/t/help.sh; src rw $1 || exit 1; echo two > /mnt/s/usr/local/fsb/second; rm /mnt/s/usr/local/fsb/big; srcend"""
# The disk $1 as the installer makes it for UEFI too: an EFI partition, from the swap partition's room.
EFI = r""". /tmp/t/help.sh; swap=$(gpart show -p $1 | awk '$4 == "freebsd-swap" { print $3; exit }'); n=${swap##*p}; [ -n "$n" ] || exit 1
src rw $1 || exit 1; mkdir -p /mnt/s/boot/efi /tmp/e; if [ $K = zfs ]; then e=/dev/gpt/efiboot0; else e=/dev/${1}p9; fi
printf '%s\t/boot/efi\tmsdosfs\trw\t2\t2\n' $e >>/mnt/s/etc/fstab; cp /mnt/s/boot/loader.efi /tmp/loader.efi; srcend || exit 1
gpart delete -i $n $1 && gpart add -t efi -s 260m -i 9 -l efiboot0 $1 && gpart add -t freebsd-swap -i $n $1 || exit 1
newfs_msdos -F 32 -c 1 /dev/${1}p9 >/dev/null 2>&1 && mount -t msdosfs /dev/${1}p9 /tmp/e && mkdir -p /tmp/e/EFI/freebsd /tmp/e/EFI/BOOT || exit 1
cp /tmp/loader.efi /tmp/e/EFI/freebsd/loader.efi && cp /tmp/loader.efi /tmp/e/EFI/BOOT/BOOTX64.EFI && umount /tmp/e && gpart show -p $1"""
# $2 MiB that don't compress, in /data of the disk $1.
BIG = r""". /tmp/t/help.sh; src rw $1 && dd if=/dev/random of=/mnt/s/data/big bs=1m count=$2 2>/dev/null; r=$?; srcend && exit $r"""
# A name without its file, as a damaged folder has it: a / in the name /data/lost/fsbGONEname on the UFS of the disk $1.
GONE = r""". /tmp/t/help.sh; src rw $1 || exit 1; mkdir /mnt/s/data/lost && cd /mnt/s/data/lost && echo x >fsbGONEname && echo y >stays || exit 1
dir=$(stat -f %i .); srcend || exit 1; p=/dev/$(root $1 | cut -d' ' -f2)
printf "inode $dir\nblocks\n" | fsdb -r $p >/tmp/fsdb.out 2>&1; b=$(sed -n 's/.*blkno \([0-9][0-9]*\).*/\1/p' /tmp/fsdb.out | head -1); [ -n "$b" ] || { echo "$dir"; tail -5 /tmp/fsdb.out; exit 1; }
dd if=$p of=/tmp/blk bs=4k skip=$b count=1 2>/dev/null; o=$(grep -abo fsbGONEname /tmp/blk | cut -d: -f1); [ -n "$o" ] || { echo "no name in $b"; exit 1; }
printf / | dd of=/tmp/blk bs=1 seek=$((o + 7)) conv=notrunc 2>/dev/null; dd if=/tmp/blk of=$p bs=4k seek=$b conv=notrunc 2>/dev/null
src ro $1 && ls /mnt/s/data/lost; srcend"""
# Signal $1 to the run, $3 seconds after its log says $2.
KILL = r"""L=/var/run/bko-holt/stick-backup.log; rm -f $L; while ! grep -q "$2" $L 2>/dev/null; do sleep 0.1; done; sleep $3; kill -$1 $(cat /tmp/pid)"""
# The files of the disk $1, listed into /tmp/$2.*.
LIST = r""". /tmp/t/help.sh; src ro $1 || exit 1; tree /mnt/s /tmp/$2; srcend || exit 1; wc -l /tmp/$2.mtree /tmp/$2.attrs"""


def check(ok: bool, what: str) -> None:
    if not ok:
        raise AssertionError(what)


def tail(t: str, n: int = 1500) -> str:
    return t[-n:]


class Bench:
    def __init__(self, img: Path, holt: Path, rustic: Path, work: Path) -> None:
        self.img, self.holt, self.rustic, self.work = img, holt, rustic, work
        work.mkdir(parents=True, exist_ok=True)
        self.base = work / "base.img"
        self.n = 0

    def tar(self, name: str, files: dict[str, bytes]) -> Path:
        d = self.work / f"{name}.d"
        d.mkdir(exist_ok=True)
        for f, b in files.items():
            (d / f).write_bytes(b)
            (d / f).chmod(0o755)
        t = self.work / f"{name}.tar"
        subprocess.run(["tar", "-C", str(d), "-b", "128", "-cf", str(t), "."], check=True)
        return t

    def prepare(self) -> None:
        sparse_copy(self.img, self.base)
        wrap = Path(__file__).resolve().parents[2] / "stick" / "freebsd" / "bko-stick-backup"
        t = self.tar("programs", {"bko-holt": self.holt.read_bytes(), "rustic-bko": self.rustic.read_bytes(),
                                  "bko-stick-backup": wrap.read_bytes(), "help.sh": HELP.encode(),
                                  "plant.sh": PLANT.encode(), "change.sh": CHANGE.encode(), "list.sh": LIST.encode(),
                                  "kill.sh": KILL.encode(), "efi.sh": EFI.encode(),
                                  "big.sh": BIG.encode(), "gone.sh": GONE.encode()})
        with Vm(self.base, self.work / "prepare.log", extra=[t]) as v:
            v.shell()
            v.ok("mount -u -o rw / && mkdir -p /tmp/x && tar -xf /dev/vtbd0 -C /tmp/x")
            v.ok("cd /usr/local/bin && for f in bko-holt rustic-bko bko-stick-backup; do rm -f $f; cp /tmp/x/$f . && chmod 755 $f || exit 1; done; cd /")
            v.ok("mkdir -p /usr/local/fsbtest && cp /tmp/x/*.sh /usr/local/fsbtest/ && sync && mount -u -o ro /")
            print(v.ok("bko-stick-backup --help | head -3; rustic-bko --version; df -h / /tmp /var"), flush=True)
            v.poweroff()
        (self.work / "programs.tar").unlink()

    def stick(self, name: str, gib: float = 10) -> Path:
        p = self.work / f"{name}.raw"
        make_stick(self.base, p, gib)
        return p

    def pc(self, guest: str, name: str) -> Path:
        """An overlay of GUEST's image."""
        p = self.work / f"{name}.qcow2"
        p.unlink(missing_ok=True)
        base = next((VMS / guest).glob("*.qcow2")).resolve()
        subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", "-b", str(base), "-F", "qcow2", str(p)], check=True)
        return p

    def vm(self, stick: Path, disks: list[object], mode: str = "bios", **kw) -> Vm:
        what = [f"driver=qcow2,file.filename={d}" if isinstance(d, Path) else d for d in disks]
        v = Vm(stick, stick.with_suffix(".log"), mode=mode, extra=what, mem=kw.pop("mem", 2560), **kw)
        v.shell()
        v.ok("ln -s /usr/local/fsbtest /tmp/t")
        return v

    def planted(self, guest: str, name: str, efi: bool = False) -> Path:
        pc = self.pc(guest, name)
        s = self.work / "tool.raw"
        sparse_copy(self.base, s)
        with self.vm(s, [pc]) as v:
            v.ok("sh /tmp/t/plant.sh vtbd0", 300)
            if efi:
                print(v.ok("sh /tmp/t/efi.sh vtbd0", 300), flush=True)
            v.poweroff()
        s.unlink()
        return pc


class Talk:
    """bko-stick-backup at the console, as a person has it."""
    settled: list[Vm] = []

    def __init__(self, v: Vm, args: str = "", first: str = "", size: str = "rows 0 columns 1000") -> None:
        self.v = v
        v.con.buf = b""
        # (1000 columns: no line that a case looks for is folded.)
        # (As the console does first: bko-rescue on the PC's own screen looks at the stick's backups, and leaves them
        # mounted.  At the first run since the start it may still be at it.)
        times = "1" if v in Talk.settled else "1 2 3 4 5 6"
        Talk.settled.append(v)
        v.con.send(f"for i in {times}; do [ $i = 1 ] || sleep 2; bko-holt store release --all >/dev/null 2>&1; done; stty {size}; {first} sh -c 'echo $$ >/tmp/pid; exec bko-stick-backup {args}'; echo DO'NE':$?\n")

    def wait(self, pat: str, timeout: float = 300) -> str:
        """What came up to PAT, or the end of the run."""
        c = re.compile(rb"(?s).*?(?:" + pat.encode() + rb"|DONE:\d+\r?\n)")
        got: list[bytes] = []

        class Keep:
            pattern = c.pattern

            @staticmethod
            def search(b: bytes):
                m = c.search(b)
                if m:
                    got.append(m[0])
                return m
        self.v.con.expect(Keep, timeout=timeout)
        return got[0].decode(errors="replace").replace("\r", "")

    def answer(self, pat: str, text: str, timeout: float = 300) -> str:
        t = self.wait(pat, timeout)
        check(re.search(pat, t) is not None, f"no {pat!r}, but: {tail(t)}")
        time.sleep(0.5)
        self.v.con.send(text + "\n")
        return t

    def end(self, timeout: float = 1800) -> tuple[int, str]:
        t = self.wait(r"DONE:\d+\r?\n", timeout)
        return int(t.rsplit("DONE:", 1)[1]), t


ASK = r"(?:[Pp]assword[^\n]*|The same again): $"
YES = r"Type YES[^\n]*: ?$"


def backup(v: Vm, args: str = "", pw: str = PW, yes: bool = True, wrong: int = 0) -> tuple[int, str]:
    """A run with the password PW, after WRONG tries with another one."""
    t = Talk(v, args)
    said = "".join(t.answer(ASK, "not the password") for _ in range(wrong)) + t.answer(ASK, pw)
    if "New password" in said:
        said += t.answer(ASK, pw)
    if yes:
        said += t.answer(YES, "YES")
    rc, end = t.end()
    return rc, said + end


def closed(v: Vm, disks: int = 1) -> None:
    """Nothing of the run is left, and the PC's disks have had no write."""
    left = v.run(f"mount -p | grep -E '{AT}|bko-src|stick-config'; zpool list -H 2>/dev/null; ls -d /dev/*.nop /var/run/bko-holt/stick-backup 2>/dev/null; ps ax -o command | grep '[r]ustic-bko'")[1]
    left = "\n".join(x for x in left.splitlines() if "no pools" not in x)
    check(not left.strip(), f"left behind: {left}")
    unwritten(v, disks)


def unwritten(v: Vm, disks: int = 1) -> None:
    w = v.writes()
    check(len(w) >= disks and all(w[f"x{i}"] == 0 for i in range(disks)), f"the PC's disks were written to: {w}")


def flushed(v: Vm) -> None:
    """The stick was told to write out its own memory, and QEMU's took it."""
    out = v.run("grep 'own memory' /var/run/bko-holt/stick-backup.log")[1]
    n = [d["stats"].get("flush_operations", 0) for d in v.qmp("query-blockstats") if d.get("device") == "stick"]
    print(out.strip(), f"(flushes: {n})", flush=True)
    check("has written out" in out and n and n[0] > 0, f"not flushed: {out} {n}")


def edit(b: Bench, pc: Path, cmd: str) -> str:
    """CMD on another stick, with the PC's disk writable."""
    s = b.work / "tool.raw"
    sparse_copy(b.base, s)
    with b.vm(s, [pc]) as v:
        out = v.ok(cmd, 900)
        v.poweroff()
    s.unlink()
    return out


def repo(v: Vm) -> tuple[str, str]:
    """Partition 4 mounted read-only by the test; the machine's folder."""
    v.ok(f"mkdir -p {AT}; mount -t ufs -o ro /dev/da0s4 {AT}")
    d = v.ok(f"ls -d {AT}/backotter/machines/*").split()
    v.ok(f"(umask 077; echo {PW} >/tmp/pw)")
    return d[0], " ".join(d)


def snaps(v: Vm, tool: str = "rustic-bko --no-cache --no-progress") -> list[dict]:
    """The snapshots of the first machine, as TOOL reads them."""
    m, _ = repo(v)
    t = v.ok(f"cd /tmp; {tool} -r {m}/repo --password-file /tmp/pw snapshots --json 2>/dev/null", 120)
    v.ok(f"umount {AT}")
    doc = json.loads(t[t.index("["):])
    return [s for g in doc for s in g["snapshots"]] if doc and "snapshots" in doc[0] else doc


def restic_reads(v: Vm) -> None:
    """The restic-bko of the image, which reads a repository as stock restic does."""
    m, _ = repo(v)
    out = v.ok(f"restic-bko --no-cache --no-lock -r {m}/repo --password-file /tmp/pw check --read-data 2>&1 | tail -3", 900)
    check("no errors were found" in out, f"restic check: {out}")
    v.ok(f"umount {AT}")


def case_full(b: Bench, guest: str, mode: str) -> None:
    """MODE: how the stick starts.  efi: the PC starts by UEFI as well; the
    guests themselves have no EFI partition."""
    n = f"full-{guest}-{mode}"
    pc, s = b.planted(guest, n, mode == "efi"), b.stick(n, 16 if guest.startswith("hardened") else 10)
    how, mode = mode, "uefi" if mode == "efi" else mode
    with b.vm(s, [pc], mode) as v:
        rc, out = v.run("bko-stick-backup --dry-run", 400)
        check(rc == 0 and "DRY RUN" in out, f"dry run: {rc}: {tail(out)}")
        print(out, flush=True)
        closed(v)
        rc, out = backup(v)
        print(out, flush=True)
        check(rc == 0 and "RESULT: PASS" in out, f"first backup: {rc}: {tail(out)}")
        closed(v)
        flushed(v)
        v.poweroff()
    st = b.work / f"{n}-tool.raw"
    sparse_copy(b.base, st)
    with b.vm(st, [pc]) as v:   # The PC lives on: a file more, one less.
        v.ok("sh /tmp/t/change.sh vtbd0", 300)
        v.poweroff()
    st.unlink()
    with b.vm(s, [pc], mode) as v:
        rc, out = backup(v)
        check(rc == 0 and "RESULT: PASS" in out, f"second backup: {rc}: {tail(out)}")
        rc, out = backup(v, "--exclude /data")
        print(out, flush=True)
        check(rc == 3 and "RESULT: PARTIAL" in out and "/data" in out, f"with a folder left out: {rc}: {tail(out)}")
        closed(v)
        l = snaps(v)
        check(len(l) == 3 and [sorted(x.get("tags") or []) for x in l] == [[], [], ["excluded:/data"]],
              f"snapshots: {[(x['id'][:8], x.get('tags')) for x in l]}")
        restic_reads(v)
        # Somebody changes a tag: its ID is another, and nothing is lost.
        v.run(f"umount {AT}")
        v.ok(f"mount -t ufs /dev/da0s4 {AT}; restic-bko --no-cache -r $(ls -d {AT}/backotter/machines/*)/repo --password-file /tmp/pw tag --add mine {l[2]['id']}; r=$?; umount {AT}; (exit $r)", 300)
        rc, out = backup(v, "--exclude /data")
        check(rc == 3 and "RESULT: PARTIAL" in out, f"after a tag was changed: {rc}: {tail(out)}")
        closed(v)
        now = snaps(v)
        check(len(now) == 4 and l[2]["id"] not in [x["id"] for x in now], f"snapshots: {[(x['id'][:8], x.get('tags')) for x in now]}")
        v.run(f"umount {AT}")
        v.poweroff()
    restore(b, n, guest, s, pc, l[1]["id"], how)


def case_restore(b: Bench, guest: str, mode: str) -> None:
    """The last part of `full` again, with the stick and the PC it left."""
    n = f"full-{guest}-{mode}"
    pc, s = b.work / f"{n}.qcow2", b.work / f"{n}.raw"
    with b.vm(s, [pc], "uefi" if mode == "efi" else mode) as v:
        l = snaps(v)
        v.poweroff()
    restore(b, n, guest, s, pc, l[1]["id"], mode)


def restore(b: Bench, n: str, guest: str, s: Path, pc: Path, snap: str, mode: str) -> None:
    """The second backup onto a blank disk, by the way README.txt on the stick
    says; its files compared with the source's; then it boots by itself."""
    dst = b.work / f"{n}-dst.qcow2"
    size = json.loads(subprocess.run(["qemu-img", "info", "--output=json", str(pc)], check=True, capture_output=True).stdout)
    subprocess.run(["qemu-img", "create", "-q", "-f", "qcow2", str(dst), str(size["virtual-size"])], check=True)
    with b.vm(s, [pc, dst], "uefi" if mode == "efi" else mode) as v:
        print(v.ok("sh /tmp/t/list.sh vtbd0 src", 900), flush=True)
        m, _ = repo(v)
        v.ok(f"export M={m} S={snap}")
        r = "--archiver rustic-bko --repo $M/repo --password-file /tmp/pw --snapshot $S"
        v.ok(f"mkdir -m 700 /tmp/bko; bko-holt snapshot-layout /tmp/bko/layout.json {r}", 300)
        v.ok(f"echo 'bko-holt load /tmp/bko/layout.json --map vtbd0=/dev/vtbd1 --erase /dev/vtbd1 --only-disk vtbd1 {r} \"$@\"' >/tmp/load.sh")
        rc, out = v.run("sh /tmp/load.sh", 300)
        check(rc == 0, f"load's plan: {rc}: {tail(out)}")
        for how in ("--through restore --commit", "--through close --commit"):
            rc, out = v.run(f"sh /tmp/load.sh {how} >/tmp/load.out 2>&1; r=$?; tail -c 1500 /tmp/load.out; (exit $r)", 2400)
            check(rc == 0, f"load {how}: {rc}: {tail(out)}")
        print(v.ok("sh /tmp/t/list.sh vtbd1 dst", 900), flush=True)
        for k in ("mtree", "attrs"):
            print(f"== {k}, source and restored\n" + v.run(f"diff /tmp/src.{k} /tmp/dst.{k} | head -c 9000", 60)[1], flush=True)
        v.ok(f"umount {AT}")
        v.poweroff()
    boots(b, n, dst, mode)


def boots(b: Bench, n: str, dst: Path, mode: str) -> None:
    """The restored disk alone, by the farm's own way in (ssh)."""
    g = n.split("-", 1)[1].rsplit("-", 1)[0]
    key = VMS / g / "id_ed25519"
    port = 27000 + random.randrange(500)
    log = b.work / f"{n}-boot.log"
    sh = f"""set -u; export WORK={Path.home()}/backotter-work; . {Path(__file__).resolve().parents[1]}/vm-lib.sh; trap vm_halt EXIT
VM_IMAGE={dst} VM_IMAGE_KEY={key} vm_boot {g} {port} {b.work}/{n}-boot {"--uefi --no-secure-boot" if mode == "efi" else ""} || exit 1
T=120 vm_ssh 'uname -a; mount -p; cat /usr/local/fsb/second; ls -lo /usr/local/fsb/flag; zpool status -x 2>/dev/null; sysctl machdep.bootmethod; find /boot/efi -type f -exec sha256 {{}} +; true'"""
    r = subprocess.run(["bash", "-c", sh], capture_output=True, text=True, timeout=900)
    log.write_text(r.stdout + r.stderr)
    print(f"== the restored disk's own system ({"UEFI" if mode == "efi" else "BIOS"})\n" + r.stdout, flush=True)
    check(r.returncode == 0 and "two" in r.stdout, f"the restored disk didn't boot: {tail(r.stdout + r.stderr)}")


def case_dry(b: Bench) -> None:
    pc, s = b.pc("freebsd15-ufs", "dry"), b.stick("dry")
    was = b.work / "dry.was"
    sparse_copy(s, was)
    with b.vm(s, [pc]) as v:
        for a in ("--dry-run", "--dry-run --exclude /usr/src", "--dry-run --exclude /home"):
            rc, out = v.run(f"bko-stick-backup {a}", 400)
            print(rc, tail(out, 2500), flush=True)
            closed(v)
        for a in ("--exclude /etc", "--nonsense", "--leave-empty ada9p1"):
            rc, out = v.run(f"bko-stick-backup {a}", 400)
            check(rc in (1, 2), f"{a}: {rc}: {tail(out)}")
            print(rc, tail(out, 300), flush=True)
            closed(v)
        # (Another run's lock, as flock(2) holds it.)
        rc, out = v.run("mkdir -p /var/run/bko-holt; lockf -k /var/run/bko-holt/stick-backup.lock sleep 25 & sleep 1; bko-stick-backup --dry-run; r=$?; wait; (exit $r)", 400)
        check(rc == 2 and "another backup" in out, f"twice at once: {rc}: {tail(out)}")
        closed(v)
        t = Talk(v)
        t.answer(ASK, PW)
        t.answer(ASK, PW)
        t.answer(YES, "yes")
        rc, out = t.end()
        check(rc == 1 and "Nothing was written" in out, f"yes for YES: {rc}: {tail(out)}")
        closed(v)
        v.poweroff()
    check(subprocess.run(["cmp", str(s), str(was)]).returncode == 0, "the stick has changed")
    was.unlink()


def case_small(b: Bench) -> None:
    """A stick of 4.2 GiB has no room for partition 4; one of 8.1 GiB may not fit."""
    pc = b.pc("freebsd15-ufs", "small")
    for gib, words in ((4.2, "GB"), (8.1, "It may not fit")):
        s = b.stick("small", gib)
        with b.vm(s, [pc]) as v:
            t = Talk(v)
            out = t.wait(ASK + r"|Type a number[^\n]*: ?$")
            if gib == 8.1:
                check(words in out, tail(out))
                print(tail(out, 1200), flush=True)
                v.con.send("99\n")
                rc, out = t.end()
            else:
                rc = int(out.rsplit("DONE:", 1)[1]) if "DONE:" in out else -1
            print(gib, rc, tail(out, 500), flush=True)
            check(rc == 1 and "Nothing was written" in out, f"{gib} GiB: {rc}: {tail(out)}")
            closed(v)
            v.poweroff()


def first(b: Bench, name: str, guest: str = "freebsd15-ufs") -> tuple[Path, Path]:
    pc, s = b.planted(guest, name), b.stick(name)
    with b.vm(s, [pc]) as v:
        rc, out = backup(v)
        check(rc == 0, f"first backup: {rc}: {tail(out)}")
        closed(v)
        v.poweroff()
    return pc, s


def case_wrong(b: Bench) -> None:
    pc, s = first(b, "wrong")
    was = b.work / "wrong.was"
    sparse_copy(s, was)
    with b.vm(s, [pc]) as v:
        rc, out = backup(v, pw="not the password", yes=False, wrong=2)   # Three tries.
        print(rc, tail(out, 900), flush=True)
        check(rc == 1 and "that was the third try" in out and out.count("Try again.") == 2 and "Nothing was written" in out,
              f"{rc}: {tail(out)}")
        closed(v)
        v.poweroff()
    check(subprocess.run(["cmp", str(s), str(was)]).returncode == 0, "the stick has changed")
    # The same with the table entry gone, as after a new image.
    with s.open("r+b") as f, b.base.open("rb") as g:
        f.write(g.read(512))
    sparse_copy(s, was)
    with b.vm(s, [pc]) as v:
        rc, out = backup(v, pw="not the password", yes=False, wrong=2)
        print(rc, tail(out, 500), flush=True)
        check(rc == 1 and "password" in out, f"new image: {rc}: {tail(out)}")
        closed(v)
        v.poweroff()
    check(subprocess.run(["cmp", str(s), str(was)]).returncode == 0, "the stick has changed (new image)")
    with b.vm(s, [pc]) as v:
        rc, out = backup(v, wrong=1)
        check(rc == 0 and out.count("Try again.") == 1, f"after a new image: {rc}: {tail(out)}")
        check(len(snaps(v)) == 2, "the older backup is gone")
        v.poweroff()
    was.unlink()


def stick_read(v: Vm) -> int:
    """The bytes that the guest has read from the stick, by QEMU's count."""
    return next(d["stats"]["rd_bytes"] for d in v.qmp("query-blockstats") if d.get("device") == "stick")


def checked(v: Vm, new: bool) -> tuple[int, str, int]:
    """A backup: its status, what it said, and the bytes that its check read from the stick."""
    t = Talk(v)
    said = t.answer(ASK, PW)
    if new:
        said += t.answer(ASK, PW)
    said += t.answer(YES, "YES")
    said += t.wait("Checking the backup", 1800)
    a = stick_read(v)
    said += t.wait("Reading back what a restore needs", 1800)
    n = stick_read(v) - a
    rc = int(said.rsplit("DONE:", 1)[1]) if "DONE:" in said else None
    if rc is None:
        rc, end = t.end()
        said += end
    return rc, said, n


def case_check(b: Bench) -> None:
    """The check at a backup's end reads everything from the stick itself, and finds damage."""
    pc, s = b.planted("freebsd15-ufs", "check"), b.stick("check")
    packs = f"find {AT}/backotter/machines/*/repo/data -type f"
    with b.vm(s, [pc]) as v:
        for new in (True, False):
            rc, out, n = checked(v, new)
            repo(v)
            whole = sum(map(int, v.ok(f"{packs} | xargs stat -f %z").split()))
            print(f"{n} bytes read from the stick by the check, {whole} in the store's packs", flush=True)
            check(rc == 0 and n >= whole > 100 << 20, f"{rc}: {n} of {whole}: {tail(out)}")
            # The last line of each step has all of it: "366 MiB of 366 MiB".  (The second time, saving is over at once.)
            ends = re.findall(r"  100% \((.+?) of (.+?)\) *\n", out)
            check(len(ends) >= 1 + new and all(a == b for a, b in ends) and " left \n" not in re.sub(" +", " ", out), f"the steps' last lines: {ends}: {tail(out)}")
            v.ok(f"umount {AT}")
        repo(v)
        v.ok(f"mount -u -o rw {AT}; f=$({packs} | xargs ls -S | head -1); touch -r $f /tmp/was; "
             f"echo 'sixteen bad bytes' | dd of=$f bs=1 seek=1000000 conv=notrunc 2>/dev/null; touch -r /tmp/was $f; umount {AT}")
        rc, out, _ = checked(v, False)
        print(tail(out, 900), flush=True)
        check(rc == 1 and "doesn't read back from the stick" in out, f"a damaged pack: {rc}: {tail(out)}")
        unwritten(v)
        v.poweroff()


def case_pages(b: Bench) -> None:
    """A terminal of 20 rows and 80 columns: folded lines, pages, and keys typed ahead."""
    pc, s = b.planted("freebsd15-ufs", "pages"), b.stick("pages")
    page = r"-- Enter: go on --$"
    with b.vm(s, [pc]) as v:
        # Stopped while nothing that is typed shows: the terminal is as it was, also after a second Ctrl-C.
        shows = r"(?<!-)\becho\b"
        for where, keys in ((ASK, "\x03"), ("Looking at the stick", "\x03\x03")):
            t = Talk(v, first="stty echo;")
            t.wait(where)
            v.con.send(keys)
            time.sleep(10)
            check(re.search(shows, on := v.ok("stty -a -f /dev/tty")) is not None, f"no echo after {len(keys)} Ctrl-C: {on}")
        v.ok("stty -f /dev/tty -echo; bko-holt store release --all; true")
        t = Talk(v, size="rows 20 columns 80", first="stty echo;")
        early = t.wait("Looking at the stick")
        v.con.send("\nu\nu\n" + "early\n" * 3)       # While the disks are opened: no password.
        early += t.wait(ASK)
        check("New password" in early and "early" not in early and "\nu\n" not in early, f"what was typed early shows or counts: {early}")
        time.sleep(5)
        check(not v.con.buf.strip(), f"a key typed ahead answered the password question: {v.con.buf[-300:]!r}")
        v.con.send(PW + "\n")
        said = early + t.wait(ASK)
        v.con.send(PW + "\n")
        v.con.send("\nYES\nYES\n")      # Before the confirm screen is there.
        more = t.wait(page)
        check(re.search(page, more) is not None, f"no page: {tail(more)}")
        check(PW not in said + more, "a password typed at once shows on the screen")
        time.sleep(5)
        check(not v.con.buf.strip(), f"a key typed ahead answered the page: {v.con.buf[-300:]!r}")
        v.con.send("\n")
        again = t.wait("(?:" + page + "|" + YES + ")")
        while re.search(page, again):
            more += again
            v.con.send("\n")
            again = t.wait("(?:" + page + "|" + YES + ")")
        time.sleep(5)
        check(not v.con.buf.strip(), f"YES typed ahead started the backup: {v.con.buf[-300:]!r}")
        print(more + again, flush=True)
        last = again[again.index("Once more, before you type YES"):]
        for w in ("/dev/vtbd0 (", "The stick: /dev/da0 (QEMU ", ", serial ", "Partition 4 ", "Type YES"):
            check(w in last, f"{w!r} isn't above the question: {last}")
        check(last.count("\n") < 20, "the last page is higher than the terminal")
        v.con.send("YES\n")
        rc, end = t.end()
        print(tail(end, 900), flush=True)
        check(rc == 0, f"{rc}: {tail(end)}")
        for x in (said + more + again + end).splitlines():
            # (How far a step is writes over itself.)
            check(len(x) <= 80 or "echo DO" in x or re.match(r" +\d+% \(", x), f"wider than 80 columns: {x}")
        v.poweroff()


def case_unread(b: Bench) -> None:
    """A read error in the middle of a file."""
    pc, s = b.planted("freebsd15-ufs", "unread"), b.stick("unread")
    with b.vm(s, [pc]) as v:
        t = v.ok("gpart show -p vtbd0 | awk '$4 == \"freebsd-ufs\" {print $1, $3}'").split()
        start, part = int(t[0]), t[1]
        ino = v.ok(f"mount -t ufs -o ro /dev/{part} /mnt/s 2>/dev/null || {{ mkdir -p /mnt/s; mount -t ufs -o ro /dev/{part} /mnt/s; }}; stat -f %i /mnt/s/data/film; umount /mnt/s").split()[-1]
        blk = v.ok(f"printf 'inode {ino}\\nblocks\\n' | fsdb -r /dev/{part} 2>/dev/null; true")
        v.poweroff()
    a, z = re.findall(r"lbn [\d-]+ blkno (\d+)-(\d+)", blk)[-1]
    # (fsdb counts in fragments of 4 KiB.)
    sector = start + (int(a) + int(z)) // 2 * 8
    conf = b.work / "unread.blkdebug"
    conf.write_text(f'[inject-error]\nevent = "none"\niotype = "read"\nerrno = "5"\nsector = "{sector}"\nonce = "off"\n')
    disk = f"driver=blkdebug,config={conf},image.driver=qcow2,image.file.driver=file,image.file.filename={pc}"
    with b.vm(s, [disk]) as v:
        rc, out = backup(v)
        print(rc, tail(out, 1500), flush=True)
        check(rc == 3 and "RESULT: PARTIAL" in out and "/data/film" in out, f"{rc}: {tail(out)}")
        closed(v)
        l = snaps(v)
        check(l[0].get("tags") == ["partial:1"], f"tags: {l[0].get('tags')}")
        v.poweroff()


def case_gone(b: Bench) -> None:
    """A name whose file isn't there: rustic-bko itself says so and ends with 0."""
    pc, s = b.planted("freebsd15-ufs", "gone"), b.stick("gone")
    print(edit(b, pc, "sh /tmp/t/gone.sh vtbd0"), flush=True)
    with b.vm(s, [pc]) as v:
        rc, out = backup(v)
        print(rc, tail(out, 1500), flush=True)
        check(rc == 3 and "RESULT: PARTIAL" in out and "/data/lost/fsbGONE/ame isn't in the backup" in out, f"{rc}: {tail(out)}")
        closed(v)
        l = snaps(v)
        check(l[0].get("tags") == ["partial:1"], f"tags: {l[0].get('tags')}")
        v.poweroff()


def case_fullstick(b: Bench) -> None:
    """A stick that really fills up in the first run; then with the big folder
    left out.  And a run that had room, was killed, and has it again.  Then
    the store loses its snapshots: nothing of it is touched, and the commands
    that the program names set it aside."""
    pc, s = b.planted("freebsd15-ufs", "fullstick"), b.stick("fullstick", 8.1)
    edit(b, pc, "sh /tmp/t/big.sh vtbd0 3800")
    with b.vm(s, [pc]) as v:
        rc, out = backup(v, "--try-anyway")
        print(rc, tail(out, 1500), flush=True)
        check(rc == 1 and "the stick is full" in out and "stays on the stick" in out, f"{rc}: {tail(out)}")
        closed(v)
        rc, out = backup(v, "--try-anyway --exclude /data")
        print(rc, tail(out, 3500), flush=True)
        check(rc == 3 and "is removed, to make room" in out.split("Type YES")[0], f"/data left out: {rc}: {tail(out)}")
        closed(v)
        restic_reads(v)
        v.poweroff()
    s.unlink()
    # Room for all of it, by the estimate, and little more.
    t = b.stick("fullstick-b", 40)
    with b.vm(t, [pc]) as v:
        out = v.ok("bko-stick-backup --dry-run", 400)
        v.poweroff()
    t.unlink()
    n, unit = re.search(r"This PC's files take ([\d.]+) ([MG])iB", out).groups()   # type: ignore[union-attr]
    used = float(n) / (1024 if unit == "M" else 1)
    s = b.stick("fullstick-b", 4 + (used * 1.1 + 4) * 1.10 + 0.5)   # UFS keeps 8 % back.
    with b.vm(s, [pc]) as v:
        t2 = Talk(v, first="sh /tmp/t/kill.sh KILL 'Saving this PC.s files' 45 </dev/null >/dev/null 2>&1 &")
        t2.answer(ASK, PW)
        t2.answer(ASK, PW)
        said = t2.answer(YES, "YES")
        check("may not fit" not in said, f"the stick is too small for the test: {tail(said)}")
        rc, out = t2.end()
        check(rc != 0, f"killed, and {rc}")
        rc, out = backup(v)
        print(rc, tail(out, 3500), flush=True)
        check(rc == 0 and "may not fit" not in out and "is used again" in out and "that an earlier run stored" in out, f"the run after it: {rc}: {tail(out)}")
        closed(v)
        restic_reads(v)
        v.run(f"umount {AT}")
        look = f"mount -t ufs -o ro /dev/da0s4 {AT} && find {AT} -type f -exec ls -lT {{}} + | sort | sha256; ls -d {AT}/backotter/machines/*/cut-off 2>/dev/null; umount {AT}"
        v.ok(f"mount -t ufs /dev/da0s4 {AT} && rm {AT}/backotter/machines/*/repo/snapshots/*; umount {AT}")
        was = v.ok(look)
        check("cut-off" not in was, f"cut-off is still there: {was}")
        t2 = Talk(v, "--try-anyway --exclude /data")
        t2.answer(ASK, PW)
        rc, out = t2.end()
        print(rc, tail(out, 2500), flush=True)
        check(rc == 1 and "there was one" in out and "Nothing was written" in out, f"without its snapshots: {rc}: {tail(out)}")
        closed(v)
        check(v.ok(look) == was, "the damaged store was touched")
        cmds = re.findall(r"^  ((?:mount|mv|umount) /\S.*?)\s*$", out, re.M)
        check(len(cmds) == 4, f"the commands: {cmds}")
        for c in cmds:
            v.ok(c)
        rc, out = backup(v, "--try-anyway --exclude /data")
        print(rc, tail(out, 1500), flush=True)
        check(rc == 3 and "first backup on this stick" in out, f"after the commands: {rc}: {tail(out)}")
        closed(v)
        v.poweroff()


def case_pull(b: Bench) -> None:
    """The stick, which holds another PC's backup, pulled out while this PC's
    is written."""
    _, s = first(b, "pull")
    pc = b.pc("freebsd15", "pull-b")
    with b.vm(s, [pc], bps=6 << 20) as v:
        t = Talk(v)
        t.answer(ASK, PW)
        t.answer(ASK, PW)
        t.answer(YES, "YES")
        t.wait("Saving this PC.s files", 200)
        time.sleep(15)
        v.qmp("device_del", id="thestick")
        try:
            out = t.end(300)[1]
        except Exception as e:   # noqa: BLE001 - the stick holds the system too
            out = f"nothing more was said: {e}"
        print(tail(out, 1500), flush=True)
        try:   # Said by commands that are still in memory, if they are.
            print(v.run("ulimit -l; sysctl vm.max_user_wired; grep -a memory /var/run/bko-holt/stick-backup.log", 20)[1], flush=True)
        except Exception as e:   # noqa: BLE001
            print(f"no more commands: {e}", flush=True)
        check("RESULT: FAIL" in out and "the stick isn't there any more" in out, "it doesn't say that the stick is gone")
        unwritten(v)
        v.cut()
    with b.vm(s, [pc]) as v:   # Put back, and started again.
        rc, out = backup(v)
        print(tail(out, 1200), flush=True)
        check(rc == 0 and "RESULT: PASS" in out, f"the next run: {rc}: {tail(out)}")
        closed(v)
        m = repo(v)[1].split()
        v.ok(f"umount {AT}")
        check(len(m) == 2, f"machines: {m}")
        for d in m:
            v.ok(f"mount -t ufs -o ro /dev/da0s4 {AT}")
            v.ok(f"R={d}/repo")
            out = v.ok("rustic-bko --no-cache --no-progress -r $R --password-file /tmp/pw snapshots --json 2>/dev/null; restic-bko --no-cache --no-lock -r $R --password-file /tmp/pw check --read-data 2>&1 | tail -1", 900)
            v.ok(f"umount {AT}")
            check("no errors were found" in out, tail(out))
            print(d.rsplit("/", 1)[1], out.count('"original"'), "snapshots; restic: no errors", flush=True)
        v.poweroff()


NOT_SAID = "the stick didn't say that it has all that was written to it"
TAKEN = "the stick was taken out before it said that it has all that was written to it"
AGAIN = "Try again, and use another stick if it happens again"


def case_letgo(b: Bench) -> None:
    """The stick is told to write out its own memory: after the YES, before the read-back and at the end.  It gives up the
    command each time, and the person goes on or doesn't; it says once that it lost data, the first, second or third time; it is pulled out at the third
    (QEMU stops the PC at the error, until the stick is out); at the third it does it only when asked again, or is slow; it lost what was written last."""
    # (iotype: without it every read and write after the first flush fails too.)
    rule = '[inject-error]\nevent = "flush_to_disk"\niotype = "flush"\nerrno = "%d"\nonce = "%s"\n'

    def at(n: int) -> str:
        """The next rule is for the Nth flush."""
        step = '[set-state]\nevent = "flush_to_disk"\nstate = "%d"\nnew_state = "%d"\n'
        return "".join(step % (i, i + 1) for i in range(1, n))
    lost = "(medium error (MEDIUM ERROR asc:"
    # (QEMU's answers on a USB stick: EIO is ABORTED COMMAND, ENODATA is MEDIUM ERROR.)
    for name, conf, why in (
            ("medium1", rule % (61, "on"), f"STOPPED: the stick reports an error of its own: {lost[1:]}"),
            ("same-n", rule % (5, "off"), "STOPPED: you chose to stop, as this stick can't confirm that it has saved everything."),
            ("same-y", rule % (5, "off"), ""),
            ("medium2", at(2) + rule % (61, "on") + 'state = "2"\n', f"{NOT_SAID} {lost}"),
            ("medium3", at(3) + rule % (61, "on") + 'state = "3"\n', f"{NOT_SAID} {lost}"),
            ("again", at(3) + rule % (5, "on") + 'state = "3"\n', ""),
            ("slow", "", ""),
            ("lost-y", rule % (5, "off"), "what was written last doesn't read back from the stick as it was"),
            ("pulled", at(3) + rule % (5, "off") + 'state = "3"\n', TAKEN)):
        pc, s = b.planted("freebsd15-ufs", f"letgo-{name}"), b.stick(f"letgo-{name}")
        f = b.work / f"letgo-{name}.blkdebug"
        f.write_text(conf)
        policy = ",werror=stop" if name == "pulled" else ""
        with b.vm(s, [pc], stick_opts=f",file=blkdebug:{f}:{s}{policy}") as v:
            # (QEMU passes a flush on only after a write: the one after the YES too.)
            # (A raw one, the same bytes: a file system may have it flushed by the kernel, which takes the error.)
            v.ok("dd if=/dev/da0s3 of=/tmp/s3 bs=4096 count=1 2>/dev/null && dd if=/tmp/s3 of=/dev/da0s3 bs=4096 conv=notrunc 2>/dev/null")
            t = Talk(v)
            for _ in range(2):
                t.answer(ASK, PW)
            t.answer(YES, "YES")
            said = ""
            if name.endswith(("-n", "-y")):
                said = t.answer(r"Go on\?  y: go on   Enter: stop: ", name[-1], 120)
                print(said[-900:], flush=True)
                check("This stick can't confirm that it has saved everything: aborted (ABORTED COMMAND asc:0,6: " in said, name)
            if name == "pulled":
                said = t.wait("Reading back what a restore needs", 900)
                for _ in range(600):
                    if v.qmp("query-status")["status"] == "io-error":
                        break
                    time.sleep(0.2)
                else:
                    raise AssertionError(f"no flush: {tail(v.con.buf.decode(errors='replace'))}")
                check("RESULT" not in said + v.con.buf.decode(errors="replace"), "the result was said too early")
                v.qmp("device_del", id="thestick")
                time.sleep(1)
                v.qmp("cont")
            if name == "slow":
                said = t.wait("Reading back what a restore needs", 900)
                v.qmp("human-monitor-command", **{"command-line": 'qemu-io stick "break flush_to_disk A"'})
                said += t.wait(r"Waiting for the stick to answer \(up to 4 minutes\)", 60)
                check("up to 4" in said and "RESULT" not in said, tail(said))
                v.qmp("human-monitor-command", **{"command-line": 'qemu-io stick "resume A"'})
            if name == "lost-y":
                said += t.wait("waiting 10 seconds for it", 900)
                v.qmp("stop")
                # (In partition 4, from 4 GiB on: one byte of restorable.json.)
                with open(s, "r+b") as f4, mmap.mmap(f4.fileno(), 0) as m:
                    n = m.find(b'"format": "backotter-stick-restorable"', 4 << 30)
                    check(n > 0, "no restorable.json in the image")
                    m[n + 3] ^= 1
                v.qmp("cont")
            rc, out = t.end(900)
            said += out
            print(name, rc, tail(out, 1200), flush=True)
            unwritten(v)
            log = v.run("grep 'from the stick\\|first try' /var/run/bko-holt/stick-backup.log")[1]
            if not why:
                check(rc == 0 and "RESULT: PASS" in out and ("This run waited 10 seconds for it at the end." in out) == (name == "same-y"), f"{name}: {rc}")
                check(("what was written last reads back from the stick as it was" in log) == (name != "slow"), log)
                check(("but not at the first try: aborted" in log) == (name == "again"), log)
                v.cut()
                for p in (pc, s):
                    p.unlink()
                continue
            check(rc == 1, f"{name}: exit status {rc}")
            if name in ("medium1", "same-n"):
                check(why in out and "Nothing was written: the stick and this PC's disks are as they were." in out, name)
            else:
                check(f"RESULT: FAIL.  Don't rely on this backup: {why}" in out, name)
            check(("Put it back in, start the PC from it, and back up again." in out) == (name == "pulled"), name)
            check((AGAIN in out) == (name not in ("pulled", "same-n")), name)
            check("PASS" not in out and "turn this PC off" not in out and "WARNING" not in out, name)
            check(("Reading back what a restore needs" in said) == (name in ("medium3", "pulled", "lost-y")), f"{name}: the read-back")
            unwritten(v)
            v.cut()
        with b.vm(s, [pc]) as v:    # Put back, and started again.
            rc, out = backup(v)
            check(rc == 0, f"after {name}: {rc}: {tail(out)}")
            closed(v)
            restic_reads(v)
            v.poweroff()
        for p in (pc, s):
            p.unlink()


def case_mute(b: Bench) -> None:
    """A stick without the command, as FreeBSD takes one that failed it when it was plugged in."""
    pc, s = b.planted("freebsd15-ufs", "mute"), b.stick("mute")
    with b.vm(s, [pc]) as v:
        v.ok("mount -u -o rw / && echo 'hw.usb.quirk.0=\"0x46f4 0x0001 0x0000 0xffff UQ_MSC_NO_SYNC_CACHE\"' >>/boot/loader.conf && sync && mount -u -o ro /")
        v.poweroff()
    with b.vm(s, [pc]) as v:
        rc, out = backup(v)
        print(rc, tail(out, 1500), flush=True)
        log = v.run("grep 'own memory' /var/run/bko-holt/stick-backup.log")[1]
        check(rc == 0 and "RESULT: PASS" in out, f"{rc}")
        check(log.count("can't be told to write out its own memory") == 3, log)
        at = [out.index(x) for x in ("it has everything: waiting 10 seconds for it.", "RESULT: PASS", "This run waited 10 seconds for it at the end.")]
        check(at == sorted(at) and "WARNING" not in out, f"{at}")
        closed(v)
        v.poweroff()


def case_stops(b: Bench) -> None:
    """Ctrl-C, TERM, HUP and KILL at several points, each followed by a run."""
    pc, s = first(b, "stops")
    rng = random.Random(5)
    points = {"source": "Opening this PC", "ask": "Opening this PC.s backups", "write": "Saving this PC.s files", "check": "Checking the backup"}
    good = 1
    with b.vm(s, [pc], bps=20 << 20) as v:
        keys = {"INT": ("\x03", "Ctrl-C"), "QUIT": ("\x1c", "Ctrl-\\")}
        for how in ("INT", "KILL", "TERM", "KILL", "HUP", "KILL", "INT", "KILL", "QUIT"):
            where, delay = rng.choice(list(points)), rng.random() * 4
            kill = "" if how in keys else f"sh /tmp/t/kill.sh {how} '{points[where]}' {delay:.1f} </dev/null >/dev/null 2>&1 &"
            t = Talk(v, first=kill)
            if where != "source":
                t.answer(ASK, PW)
            if where in ("write", "check"):
                t.answer(YES, "YES")
            if how in keys:
                t.wait(points[where])
                time.sleep(delay)
                v.con.send("\x1a")      # (Ctrl-Z does nothing.)
                v.con.send(keys[how][0])
            rc, out = t.end(240)
            print(f"== {how} at {where}: {rc}\n{tail(out, 700)}", flush=True)
            check(rc != 0, f"{how} at {where} ended with 0")
            if how in keys:
                check(f"stopped by you ({keys[how][1]})" in out, tail(out))
            if how != "KILL":
                check("RESULT" in out or "Nothing was written" in out, tail(out))
                closed(v)
            unwritten(v)
            rc, out = backup(v)
            good += 1
            check(rc == 0, f"the run after {how} at {where}: {rc}: {tail(out)}")
            closed(v)
        l = snaps(v)
        n = len([x for x in l if not x.get("tags")])
        check(n == good, f"{n} whole backups, not {good}")
        restic_reads(v)
        v.poweroff()


def case_two(b: Bench) -> None:
    """Two PCs on one stick, and an external disk that is left alone."""
    pc, s = first(b, "two")
    ext = b.work / "two-ext.raw"
    ext.write_bytes(b"\xa5" * (16 << 20))
    was = ext.read_bytes()
    other = b.planted("freebsd15", "two-zfs")
    with b.vm(s, [other], usb=[ext]) as v:
        rc, out = backup(v)
        print(out, flush=True)
        check(rc == 0 and "Left alone" in out, f"the second PC: {rc}: {tail(out)}")
        closed(v)
        _, all_ = repo(v)
        check(len(all_.split()) == 2, all_)
        v.ok(f"umount {AT}")
        v.poweroff()
    check(ext.read_bytes() == was, "the external disk was written to")
    with b.vm(s, [pc]) as v:
        rc, out = backup(v)
        check(rc == 0, f"the first PC again: {rc}: {tail(out)}")
        closed(v)
        v.poweroff()


def case_partial(b: Bench) -> None:
    """Another boot environment, a ZFS volume, snapshots with a hold: named, PARTIAL."""
    pc, s = b.planted("freebsd15", "partial"), b.stick("partial")
    t = b.work / "tool.raw"
    sparse_copy(b.base, t)
    with b.vm(t, [pc]) as v:
        v.ok(". /tmp/t/help.sh; src rw vtbd0 && zfs create -V 64m zroot/vol && zfs snapshot zroot/ROOT/default@old && zfs hold keep zroot/ROOT/default@old && "
             "zfs clone -o canmount=noauto -o mountpoint=/ zroot/ROOT/default@old zroot/ROOT/older; r=$?; srcend; (exit $r)", 200)
        v.poweroff()
    t.unlink()
    with b.vm(s, [pc]) as v:
        rc, out = backup(v)
        print(rc, tail(out, 4000), flush=True)
        check(rc == 3 and all(out.rsplit("RESULT", 1)[1].count(w) for w in ("zroot/vol", "zroot/ROOT/older")), f"{rc}: {tail(out)}")
        check("snapshot" in out.split("Type YES")[0], "no word on snapshots before the YES")
        closed(v)
        print(snaps(v)[0].get("tags"), flush=True)
        v.poweroff()


def case_folders(b: Bench) -> None:
    """A dataset that isn't mounted, with only the empty folder where another one is mounted: nothing is missing, PASS."""
    pc, s = b.planted("freebsd15", "folders"), b.stick("folders")
    t = b.work / "tool.raw"
    sparse_copy(b.base, t)
    with b.vm(t, [pc]) as v:
        # (Mounted again at the end: the PC then has /tank/data in its root too, as after any start.)
        v.ok(". /tmp/t/help.sh; src rw vtbd0 && zfs create -o mountpoint=/tank zroot/tank && zfs create zroot/tank/data && zfs unmount zroot/tank/data && "
             "zfs unmount zroot/tank && zfs set canmount=off zroot/tank && mkdir -p /tmp/look && mount -t zfs -o ro zroot/tank /tmp/look && "
             "[ \"$(ls -A /tmp/look)\" = data ] && umount /tmp/look && zfs mount zroot/tank/data && zfs list -o name,canmount,mounted,mountpoint; r=$?; srcend; (exit $r)", 200)
        v.poweroff()
    t.unlink()
    with b.vm(s, [pc]) as v:
        rc, out = backup(v)
        print(rc, tail(out, 3000), flush=True)
        log = v.run("grep 'not mounted: ' /var/run/bko-holt/stick-backup.log")[1]
        check(rc == 0 and "RESULT: PASS" in out and "NOT saved" not in out, f"{rc}: {tail(out)}")
        check(re.search(r"not mounted: zroot/tank: .*\(canmount=off\): it holds no files", log) is not None, log)
        closed(v)
        v.poweroff()


def case_degraded(b: Bench) -> None:
    """A mirror of which one disk isn't there."""
    pc, s = b.pc("freebsd15-mirror", "degraded"), b.stick("degraded")
    with b.vm(s, [pc]) as v:
        rc, out = backup(v)
        print(rc, tail(out, 4000), flush=True)
        # (load refuses to make a mirror without one of its disks: said, and so PARTIAL.)
        check(rc == 3 and "will REFUSE" in out.split("Type YES")[0] and "DEGRADED" in out.split("Type YES")[0] and "DEGRADED" in out.rsplit("RESULT", 1)[1], f"{rc}: {tail(out)}")
        check(re.search(r"damaged \((\S+ [A-Z]+(, )?)+\)", out) is not None, "the disk that is missing isn't named")
        closed(v)
        print(snaps(v)[0].get("tags"), flush=True)
        v.poweroff()


def main() -> int:
    img, holt, rustic, work = map(Path, sys.argv[1:5])
    b, bad = Bench(img, holt, rustic, work), 0
    for c in sys.argv[5:]:
        name, *args = c.split(":")
        t = time.monotonic()
        try:
            {"prepare": lambda: b.prepare()}.get(name, lambda: globals()[f"case_{name}"](b, *args))()
            print(f"CASE {c}: PASS ({time.monotonic() - t:.0f} s)", flush=True)
        except Exception:   # noqa: BLE001 - the next case goes on
            bad += 1
            traceback.print_exc(file=sys.stdout)
            print(f"CASE {c}: FAIL ({time.monotonic() - t:.0f} s)", flush=True)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
