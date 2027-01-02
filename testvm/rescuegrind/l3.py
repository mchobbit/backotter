#!/usr/bin/env python3
"""l3.py: RescueGrind1's L3, the stick flows (docs/design/rescuegrind1.md §4.3; build step RG1-5).

`rg l3 P` runs this under its reservation (`cmp-run.sh --reserve D M`); it is not for hands.

    l3.py run   --platform linux --img TEST_IMG --ram DIR --tree T [--sha256 H] [--parts PARTS]
                [--vms DIR] [--cases Q1,Q2,...] [--other-img IMG [--other-sha256 H]] [--old-img IMG]
                [--roundtrip-guests G,G] [--work-max GIB] [--width W] [--timeout S]
    l3.py cases                                 (the case list, Q1-Q50, as `stick` runs it)
    l3.py classify RECORDS                      (a run's records: each non-PASS case and its cause)

The stick tools ship on the Linux image only (§2.23), so every part is Linux's (D2: Linux
first; the other platforms when their images carry the tools).  Parts of `run`:

  stick   testvm/realworld/stick-backup-qemu.py (the tree's) on the grind test image, cases
          Q1-Q50: its own Q1-Q34 (backup at boot, restore at boot, the config partition, a
          wrong password, the stick pulled mid-backup, the console cases Q21-Q26 that type a
          password, which its order runs early) and the stacks cases Q35-Q50 (LUKS+LVM, LVM,
          btrfs, md, debian13-stack, ZFS round trips; degraded arrays and pools; a blkdebug
          member ending PARTIAL; raw volumes; ZFS volumes).  Q18 takes --other-img (the farm's current Linux test image,
          copied into the RAM dir: another image_id); Q17 takes --old-img (an image from before
          the two-stick fix) and is SKIP without it.  Its room: the script's own --room
          (rg l3's reservation), its --work-max that D.  Per case: PASS, FAIL (its first
          failed check), SKIP or NOT-RUN, from the "== results" block of its log.
  toram   stick/boot-modes.sh's six toram modes (bios-, uefi-, uefi-secureboot-toram and the
          three -toram-repo): the stick pulled once the copy is in RAM and plugged in again
          (replug-checks.sh, toram-repo-checks.sh), a restore from a second disk.  L1's modes
          part runs these too; the loop runs L3's toram only where L1's modes did not run on
          the same image (rescuegrind1.js).
  cross   one boot of the test image (the tree's boot-test.py, uefi) with L3's lines after the
          platform's checks: a small tree (a file of mode 0640, a hard link, a symlink, a
          dangling symlink, a fifo, a 0750 directory, a file owned 1234:4321, mtimes with
          nanoseconds, a user.* xattr where setfattr is) backed up by rustic-bko and restored
          by restic-bko, and backed up by restic-bko and restored by rustic-bko.  Judged for
          node values only (type, mode, owner, size, mtime, link target, the xattr): byte and
          dedup differences between the two tools are not bugs (CLAUDE.md, cross-tool
          compatibility is a courtesy), and a hard link's count is recorded, not judged.

Records in DIR/out/: results.json (verdict PASS or FAIL; per part, per case or mode or check),
stick/ (stick-backup-qemu.py's log and results.txt), toram/ (boot-modes.sh's), cross/ (the
boot's serial.log and boot.out).  Images and disks stay in DIR, which rg deletes.
"""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
PARTS = ("stick", "toram", "cross")
# stick-backup-qemu.py's ALL (its run order: the console and passphrase cases early) and its
# STACK_CASES.  test_l3.py holds this to the script's own lists.
STICK_CASES = ("Q6", "Q23", "Q7", "Q5", "Q21", "Q22", "Q24", "Q32", "Q25", "Q26", "Q27", "Q28", "Q29", "Q30",
               "Q31", "Q33", "Q34", "Q13", "Q16", "Q17", "Q18", "Q19", "Q1", "Q2", "Q8", "Q3", "Q14", "Q9", "Q4",
               "Q11", "Q12", "Q20", "Q15", "Q10")
STACK_CASES = ("Q35", "Q36", "Q37", "Q38", "Q39", "Q40", "Q41", "Q42", "Q43", "Q44", "Q45", "Q46",
               "Q47", "Q48", "Q49", "Q50")
ALL_CASES = STICK_CASES + STACK_CASES
# Cases that type a password or drive a console (CLAUDE.md: such runs go first in a series).
CONSOLE_CASES = ("Q5", "Q21", "Q22", "Q24", "Q25", "Q26")
TORAM_MODES = ("bios-toram", "uefi-toram", "uefi-secureboot-toram", "bios-toram-repo", "uefi-toram-repo",
               "uefi-secureboot-toram-repo")
STICK_SCRIPT = os.path.join("testvm", "realworld", "stick-backup-qemu.py")
GUEST = "ubuntu26-uefi"        # stick-backup-qemu.py's GUEST_DIR: a plain UEFI guest
LUKS_GUEST = "ubuntu26-luks"   # its LUKS_GUEST_DIR
PORT = 2681                    # stick-backup-qemu.py's base port (its default 2691 is by-hand runs')
CROSS_PASSWORD = "bko-l3-test"
CHECK_LINE = re.compile(rb"BKO-CHECK (\S+) (ok|FAIL) ?(.*?)\r?\n")
RESULT_LINE = re.compile(r"^(?:\d\d:\d\d:\d\d )?(Q\d+): (PASS|FAIL: .*|FAIL|not run|SKIP.*)$")
CROSS_CHECKS = ("l3-cross-setup", "l3-cross-rustic-to-restic", "l3-cross-restic-to-rustic")


def say(*a):
    print(*a, flush=True)


def read_text(p, n=1 << 20):
    try:
        with open(p, encoding="utf-8", errors="replace") as f:
            return f.read(n)
    except OSError:
        return ""


def read_json(p):
    try:
        with open(p, encoding="utf-8") as f:
            return json.load(f)
    except (OSError, ValueError):
        return None


def sha256_file(path, chunk=1 << 20):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for b in iter(lambda: f.read(chunk), b""):
            h.update(b)
    return h.hexdigest()


# --- stick: stick-backup-qemu.py ---------------------------------------------------------------

def want_cases(text):
    """--cases: 'all' (Q1-Q50) or a list; unknown names refused (ValueError)."""
    if not text or text == "all":
        return list(ALL_CASES)
    got = [c for c in text.split(",") if c]
    bad = [c for c in got if c not in ALL_CASES]
    if bad:
        raise ValueError(f"--cases: {', '.join(bad)}: not one of Q1-Q50")
    if "Q22" in got and "Q21" not in got:
        raise ValueError("--cases: Q22 needs Q21 (its stick is Q21's)")
    return [c for c in ALL_CASES if c in got]   # (the script's order, whatever was typed)


def stick_argv(tree, img, vms, work, cases, other_img=None, old_img=None, roundtrip=None, work_max=None,
               port=PORT):
    """The command `stick` runs: the tree's stick-backup-qemu.py on IMG with CASES.  Q17 without
    OLD_IMG and Q18 without OTHER_IMG are left out (the script would refuse them by name)."""
    run = [c for c in cases if not (c == "Q17" and not old_img or c == "Q18" and not other_img)]
    argv = [sys.executable, "-B", os.path.join(tree, STICK_SCRIPT), img, os.path.join(vms, GUEST),
            os.path.join(vms, LUKS_GUEST), work, "--port", str(port), "--vms", vms, "--cases", ",".join(run)]
    if other_img and "Q18" in run:
        argv += ["--other-img", other_img]
    if old_img and "Q17" in run:
        argv += ["--old-img", old_img]
    if roundtrip and "Q40" in run:
        argv += ["--roundtrip-guests", roundtrip]
    if work_max:
        argv += ["--work-max", f"{work_max:g}"]
    skipped = [c for c in cases if c not in run]
    return argv, run, skipped


def parse_stick_log(text, asked):
    """{CASE: {"verdict": PASS|FAIL|SKIP|NOT-RUN, "why": first failed check}} from the
    "== results" block of a stick-backup-qemu.py log; a case it never named is NOT-RUN (the
    script died first: its last lines say why)."""
    res = {}
    block = text.split("== results", 1)[1] if "== results" in text else ""
    for line in block.splitlines():
        m = RESULT_LINE.match(line.strip())
        if not m:
            continue
        c, v = m.group(1), m.group(2)
        if v == "PASS":
            res[c] = {"verdict": "PASS", "why": ""}
        elif v.startswith("FAIL"):
            res[c] = {"verdict": "FAIL", "why": v[len("FAIL: "):][:300] if v.startswith("FAIL: ") else ""}
        elif v.startswith("SKIP"):
            res[c] = {"verdict": "SKIP", "why": v[4:].strip(" :")[:200]}
        else:
            res[c] = {"verdict": "NOT-RUN", "why": "the script didn't run it"}
    tail = " ".join(text.strip().splitlines()[-2:])[:300]
    for c in asked:
        res.setdefault(c, {"verdict": "NOT-RUN", "why": ("no results block: " + tail) if not block else
                           "not in the results block"})
    return res


def stick_room(tree, cases, roundtrip=None):
    """(D, M) GiB of the stick part's reservation: the script's own --room."""
    argv = [sys.executable, "-B", os.path.join(tree, STICK_SCRIPT), "--room", "--cases", ",".join(cases)]
    if roundtrip:
        argv += ["--roundtrip-guests", roundtrip]
    p = subprocess.run(argv, capture_output=True, text=True, timeout=120)
    words = p.stdout.split()
    if p.returncode != 0 or len(words) != 2:
        raise ValueError(f"{STICK_SCRIPT} --room: exit {p.returncode}: {(p.stderr or p.stdout).strip()[-200:]}")
    return float(words[0]), float(words[1])


# --- toram: boot-modes.sh ----------------------------------------------------------------------

def toram_results(md, modes=TORAM_MODES):
    res = {}
    for m in modes:
        rc = read_text(os.path.join(md, f"boot-{m}.rc")).strip()
        bo = read_text(os.path.join(md, f"boot-{m}.out"))
        why = next((ln.strip() for ln in bo.splitlines() if " FAIL" in ln or ln.startswith(m + ":")), "")
        if rc == "":
            res[m] = {"verdict": "NOT-RUN", "why": "no boot-%s.rc" % m}
        else:
            res[m] = {"verdict": "PASS" if rc == "0" else "FAIL", "why": "" if rc == "0" else why[:200] or f"exit {rc}"}
    return res


# --- cross: rustic-bko <-> restic-bko ----------------------------------------------------------

def cross_lines():
    """L3's lines, typed after linux/checks.sh in the test image's root shell (boot-test.py's
    `check NAME 'CMD'`: one line each, CMD under `sh -c`, so no single quote in it: the CMDs
    quote with double quotes only)."""
    pw = CROSS_PASSWORD
    q = "</dev/null"
    ls = 'find . -printf "%y %m %U %G %s %T@ %l %p\\n" | LC_ALL=C sort'
    setup = ("rm -rf $X; mkdir -p $X/src/d && cd $X/src && echo hello >f && chmod 640 f && ln f hl && "
             "ln -s f sl && ln -s /nonexistent/bko dangling && mkfifo p && chmod 750 d && echo two >d/g && "
             "chown 1234:4321 d/g && touch -h -d @1700000000.123456789 f sl dangling d/g p && "
             "if command -v setfattr >/dev/null; then setfattr -n user.bko -v l3 f || exit 1; x=with; else x=no; fi && "
             "touch -d @1700000001.5 d . && echo \"tree made, $x xattr\"")

    def judge(dst):
        return (f's=$(find $X/{dst} -type d -path "*/bko-l3/src" | head -n 1); '
                f'test -n "$s" || {{ echo no restored src under $X/{dst}; exit 1; }}; '
                f'(cd $X/src && {ls}) >$X/a; (cd $s && {ls}) >$X/b-{dst}; '
                f'if ! cmp -s $X/a $X/b-{dst}; then diff $X/a $X/b-{dst} | grep "^[<>]" | head -n 4 | tr "\\n" " "; exit 1; fi; '
                f'if command -v getfattr >/dev/null; then v=$(getfattr -n user.bko --only-values $s/f 2>/dev/null); '
                f'test "$v" = l3 || {{ echo xattr user.bko lost; exit 1; }}; fi; '
                f'echo "nodes agree ($(wc -l <$X/a) nodes); hard links of f: $(stat -c %h $s/f)"')
    r2r = (f"export RESTIC_PASSWORD={pw} RUSTIC_PASSWORD={pw}; "
           f"o=$(rustic-bko -r $X/ru --no-cache --no-progress init {q} 2>&1 && "
           f"rustic-bko -r $X/ru --no-cache --no-progress backup $X/src {q} 2>&1 && "
           f"restic-bko -r $X/ru --no-cache restore latest --target $X/t1 {q} 2>&1) || "
           '{ echo "$o" | tail -n 2; exit 1; }; ' + judge("t1"))
    s2r = (f"export RESTIC_PASSWORD={pw} RUSTIC_PASSWORD={pw}; "
           f"o=$(restic-bko -r $X/re init --no-cache -q {q} 2>&1 && "
           f"restic-bko -r $X/re backup --no-cache -q $X/src {q} 2>&1 && "
           f"rustic-bko -r $X/re --no-cache --no-progress restore latest $X/t2 {q} 2>&1) || "
           '{ echo "$o" | tail -n 2; exit 1; }; ' + judge("t2"))
    lines = ["X=${TMPDIR:-/tmp}/bko-l3; export X; PATH=$PATH:/usr/local/bin; export PATH",
             f"check l3-cross-setup '{setup}'",
             f"check l3-cross-rustic-to-restic '{r2r}'",
             f"check l3-cross-restic-to-rustic '{s2r}'"]
    return "\n".join(lines) + "\n"


def cross_harness(stick, dest):
    """DEST: boot-test.py's harness as it finds it beside itself (links to stick/'s files), with
    DEST/linux/ linking stick/linux/'s entries but checks.sh: the tree's, then L3's lines."""
    pd = os.path.join(stick, "linux")
    if not os.path.isfile(os.path.join(stick, "boot-test.py")) or not os.path.isfile(os.path.join(pd, "checks.sh")):
        raise ValueError(f"no {stick}/boot-test.py or linux/checks.sh: --tree names the tree to test with")
    os.makedirs(os.path.join(dest, "linux"))
    for n in sorted(os.listdir(stick)):
        s = os.path.join(stick, n)
        if os.path.isfile(s):
            os.symlink(s, os.path.join(dest, n))
    for n in sorted(os.listdir(pd)):
        if n != "checks.sh":
            os.symlink(os.path.join(pd, n), os.path.join(dest, "linux", n))
    with open(os.path.join(pd, "checks.sh"), encoding="utf-8") as f:
        text = f.read()
    with open(os.path.join(dest, "linux", "checks.sh"), "w", encoding="utf-8") as f:
        f.write(text.rstrip("\n") + "\n" + cross_lines())
    return os.path.join(dest, "boot-test.py")


def judge_cross(log, rc):
    """{CHECK: {"verdict", "why"}} of the cross boot's serial log: each of L3's checks ok, else
    FAIL with its line; a boot that never reached them is FAIL "boot"."""
    got = {n.decode(errors="replace"): (r == b"ok", d.decode(errors="replace").strip())
           for n, r, d in CHECK_LINE.findall(log)}
    res = {}
    for c in CROSS_CHECKS:
        if c in got:
            ok, d = got[c]
            res[c] = {"verdict": "PASS" if ok else "FAIL", "why": d[:300]}
        else:
            res[c] = {"verdict": "FAIL", "why": f"no BKO-CHECK {c} line (boot-test.py exit {rc})"}
    return res


# --- the verdict ---------------------------------------------------------------------------------

def verdict_of(res):
    """PASS when every part asked ran and every case, mode and check in it passed (a SKIP for a
    case whose image wasn't given passes: it is listed); else FAIL."""
    if res.get("error"):
        return "FAIL"
    for part in PARTS:
        for v in (res.get(part) or {}).values():
            if isinstance(v, dict) and v.get("verdict") not in ("PASS", "SKIP"):
                return "FAIL"
    return "PASS"


def classify(res):
    """[(part, name, kind, why)] of every non-PASS entry: kind `case` (a stick case FAIL: the
    stick tools, bko-holt or the image), `harness` (NOT-RUN: the script died, or a part that
    never started), `cross` (a node value differs between the tools: a fork item, not fixed by
    the loop), `toram`."""
    out = []
    if res.get("error"):
        out.append(("run", "-", "harness", res["error"]))
    for part in PARTS:
        for name, v in sorted((res.get(part) or {}).items()):
            if not isinstance(v, dict) or v.get("verdict") in ("PASS", "SKIP"):
                continue
            if v.get("verdict") == "NOT-RUN":
                kind = "harness"
            elif part == "cross" and name != "l3-cross-setup":
                kind = "cross"
            elif part == "toram":
                kind = "toram"
            else:
                kind = "case"
            out.append((part, name, kind, v.get("why", "")))
    return out


# --- run ---------------------------------------------------------------------------------------

def copy_checked(src, dst, sha):
    shutil.copyfile(src, dst)
    if sha and sha256_file(dst) != sha:
        raise ValueError(f"the copy of {src} isn't {sha[:12]} (SHA256SUMS)")
    return dst


def run_main(a):
    out = os.path.join(a.ram, "out")
    os.makedirs(out, exist_ok=True)
    res = {"platform": a.platform, "parts": a.parts.split(","), "started": time.strftime("%Y-%m-%dT%H:%M:%SZ",
                                                                                         time.gmtime())}

    def save():
        with open(os.path.join(out, "results.json"), "w", encoding="utf-8") as f:
            json.dump(res, f, indent=1, sort_keys=True)
            f.write("\n")
    parts = res["parts"]
    if a.platform != "linux":
        res["error"] = f"L3 is Linux's: the stick tools ship on the Linux image only (rescuegrind1.md §4.3, D2)"
        res["verdict"] = "FAIL"
        save()
        say(f"l3 {a.platform}: FAIL: {res['error']}")
        return 1
    img = os.path.join(a.ram, "test.img")
    try:
        copy_checked(a.img, img, a.sha256)
        other = copy_checked(a.other_img, os.path.join(a.ram, "other.img"), a.other_sha256) if a.other_img else None
    except (OSError, ValueError) as e:
        res["error"] = str(e)
        res["verdict"] = "FAIL"
        save()
        say(f"l3 linux: FAIL: {e}")
        return 1
    tmp = os.path.join(a.ram, "tmp")
    os.makedirs(tmp, exist_ok=True)
    env = dict(os.environ, TMPDIR=tmp)
    if "stick" in parts:
        cases = want_cases(a.cases)
        sd = os.path.join(out, "stick")
        os.makedirs(sd, exist_ok=True)
        argv, run, skipped = stick_argv(a.tree, img, a.vms, os.path.join(a.ram, "stick-work"), cases, other, a.old_img,
                                        a.roundtrip_guests, a.work_max)
        say(f"l3 linux stick: {len(run)} cases ({', '.join(run)})" + (f"; SKIP {', '.join(skipped)}" if skipped else ""))
        with open(os.path.join(sd, "stick-backup-qemu.log"), "w", encoding="utf-8") as lf:
            p = subprocess.run(argv, env=env, stdout=lf, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL)
        text = read_text(os.path.join(sd, "stick-backup-qemu.log"), 64 << 20)
        r = parse_stick_log(text, run)
        for c in skipped:
            r[c] = {"verdict": "SKIP", "why": "--old-img not given" if c == "Q17" else "--other-img not given"}
        rt = os.path.join(a.ram, "stick-work", "results.txt")
        if os.path.isfile(rt):
            shutil.copy(rt, sd)
        res["stick"] = {c: r[c] for c in cases}
        res["stick_rc"] = p.returncode
        for c in cases:
            v = r[c]
            say(f"l3 linux stick {c}: {v['verdict']}" + (f": {v['why']}" if v["why"] else ""))
        save()
    if "toram" in parts:
        md = os.path.join(out, "toram")
        bm = os.path.join(a.tree, "stick", "boot-modes.sh")
        subprocess.run([bm, "--width", str(a.width), "linux", img, md] + list(TORAM_MODES),
                       stdout=subprocess.DEVNULL, stderr=subprocess.STDOUT, env=env, stdin=subprocess.DEVNULL)
        res["toram"] = toram_results(md)
        for m, v in res["toram"].items():
            say(f"l3 linux toram {m}: {v['verdict']}" + (f": {v['why']}" if v["why"] else ""))
        save()
    if "cross" in parts:
        cd = os.path.join(out, "cross")
        os.makedirs(cd, exist_ok=True)
        try:
            bt = cross_harness(os.path.join(a.tree, "stick"), os.path.join(a.ram, "harness"))
        except (ValueError, OSError) as e:
            res["cross"] = {c: {"verdict": "NOT-RUN", "why": f"harness: {e}"} for c in CROSS_CHECKS}
        else:
            log = os.path.join(cd, "serial.log")
            argv = [sys.executable, "-B", bt, img, "uefi", "--platform", "linux", "--log", log, "--timeout",
                    str(a.timeout)]
            try:
                with open(os.path.join(cd, "boot.out"), "w", encoding="utf-8") as o:
                    rc = subprocess.run(argv, env=env, stdout=o, stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                                        timeout=a.timeout + 1800).returncode
            except subprocess.TimeoutExpired:
                rc = 124
            try:
                with open(log, "rb") as f:
                    data = f.read()
            except OSError:
                data = b""
            res["cross"] = judge_cross(data, rc)
        for c, v in res["cross"].items():
            say(f"l3 linux cross {c}: {v['verdict']}" + (f": {v['why']}" if v["why"] else ""))
        save()
    for p in (img, os.path.join(a.ram, "other.img")):
        if os.path.exists(p):
            os.unlink(p)
    res["ended"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    res["verdict"] = verdict_of(res)
    res["findings"] = [list(x) for x in classify(res)]
    save()
    say(f"l3 linux: {res['verdict']}")
    return 0 if res["verdict"] == "PASS" else 1


def main(argv=None):
    ap = argparse.ArgumentParser(prog="l3.py", description="RescueGrind1 L3 (rescuegrind1.md §4.3)")
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run")
    r.add_argument("--platform", required=True)
    r.add_argument("--img", required=True)
    r.add_argument("--sha256", default="")
    r.add_argument("--ram", required=True)
    r.add_argument("--tree", required=True)
    r.add_argument("--parts", default="stick,toram,cross")
    r.add_argument("--vms", default=os.path.expanduser("~/backotter-work/vms"))
    r.add_argument("--cases", default="all")
    r.add_argument("--other-img")
    r.add_argument("--other-sha256", default="")
    r.add_argument("--old-img")
    r.add_argument("--roundtrip-guests")
    r.add_argument("--work-max", type=float)
    r.add_argument("--width", type=int, default=2)
    r.add_argument("--timeout", type=int, default=900)
    sub.add_parser("cases")
    c = sub.add_parser("classify")
    c.add_argument("records")
    a = ap.parse_args(argv)
    if a.cmd == "cases":
        for q in ALL_CASES:
            say(q + ("  (console or passphrase)" if q in CONSOLE_CASES else "")
                + ("  (stacks)" if q in STACK_CASES else ""))
        return 0
    if a.cmd == "classify":
        res = read_json(os.path.join(a.records, "results.json"))
        if not res:
            print(f"l3: no {a.records}/results.json", file=sys.stderr)
            return 2
        for part, name, kind, why in classify(res):
            say(f"{kind:8} {part}:{name}  {why}")
        return 0 if verdict_of(res) == "PASS" else 1
    bad = [p for p in a.parts.split(",") if p not in PARTS]
    if bad or not a.parts:
        print(f"l3: --parts: a list of {', '.join(PARTS)}, not {a.parts!r}", file=sys.stderr)
        return 2
    try:
        want_cases(a.cases)
    except ValueError as e:
        print(f"l3: {e}", file=sys.stderr)
        return 2
    return run_main(a)


if __name__ == "__main__":
    sys.exit(main())
