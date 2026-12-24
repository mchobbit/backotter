"""`host-check`'s body (ottergrind2.md §7.3, §4.4; OG2-1): is each grind host ready, and which
sources may it grind?

Controller side (read-only on the hosts: one `bash -s` probe over ssh per host, never a signal):
  probe_host()      the probe's sections (toolchains, components, cargo-fuzz, cargo-mutants, the fuzz
                    vendor dir, Go and og2-plant's GOMODCACHE, ports 3600-3619, sudo -n, /mnt/bko-ram,
                    the kernel)
  judge()           one PASS, WARN or FAIL a check, the versions, the sources the host passed
  check_hosts()     every host; OG2_ROOT/host-check/HOST.json each (temp then rename)
  fault_guest()     §7.3 item 4 on one host: starts `host-check fault-guest-here` there detached
                    under `cmp-run.sh --reserve 5 3` (WEAR_TAG og2:og2-1:faultguest), polls its exit
                    file, writes OG2_ROOT/host-check/fault-guest.json

Host side:
  host_fault_guest()  boots debian13-stack twice through faultguest.Runner (console-boot.py over
                    `vm-run --snapshot`, the port claim, the scratch drives: og2-fault-guest's own
                    path), as m in /mnt/bko-ram/og2-og2-1-faultguest, and always cleans up

Sources (§7.1's "Does", §8.5's items): an item counts for a host when the host's lane takes some of
its units (lanes.CAPS, REFUSE_TAGS) and every such unit's needs PASS (CLASS_NEEDS; a `root` tag
also needs sudo).  A WARN check (GOMODCACHE, the fault guest) withholds what needs it, never fails
the host.
"""

import json
import os
import shlex
import shutil
import signal
import subprocess
import time

from . import Og2Error, og2_root, parse_utc, ram_root, read_json, sha256_hex, short_host, utc_now, \
    utc_stamp, write_json
from . import budgets as B
from . import jobs as J
from . import lanes as L
from . import local as LC
from . import remote as R

NIGHTLY = "nightly-2026-10-31"            # §2.16, §7.2 (fuzz.NIGHTLY)
STABLE = LC.STABLE                        # §7.2
GO_VERSION = "go1.26.10"                  # §2.18
GO_BIN = f"$HOME/sdk/{GO_VERSION}/bin/go"
GOMODCACHE = "/bkoscratch/og2/cache/gomod"    # og2-plant/build.sh's default
FUZZ_DIR = "$HOME/backotter-work/testvm/og2/fuzz"
PORTS = (3600, 3619)
RAM = "/mnt/bko-ram"
MAX_AGE_S = 7 * 86400                     # preflight-og2's HOST_CHECK_MAX_AGE_S
HOST_DIR_REMOTE = "/bkoscratch/og2/host-check"
REMOTE_TREE = "$HOME/backotter-work"
WEAR_TAG = "og2:og2-1:faultguest"
RESERVE = (5, 3)                          # §4.4 "room", jobs.CLASSES["faultguest"]
FG_RUN, FG_JOB = "og2-1", "faultguest"
FG_RAM_NAME = "og2-og2-1-faultguest"
PAT_BYTES = 16 * 1024 * 1024
DM_REQUIRED = ("error", "linear")         # built into the kernel: missing ones fail
DM_MODULES = ("flakey", "dust", "delay")  # §4.4: a missing one drops its rows (WARN)

# What a job class needs of a host (check names); a unit tagged `root` also needs sudo.
CLASS_NEEDS = {
    "fuzz": ("nightly", "nightly:llvm-tools", "cargo-fuzz", "fuzz-vendor"),
    "san": ("nightly", "nightly:miri", "nightly:rust-src"),
    "mutants": ("stable", "cargo-mutants"),
    "prop": (),
    "fault": ("sudo",),
    "faultguest": ("fault-guest", "ports", "bko-ram"),
    "rescuer": ("ports", "bko-ram"),
    "guest": ("gomod", "ports", "bko-ram"),
    "layout": (),
    "replay": ("nightly", "cargo-fuzz", "fuzz-vendor"),        # og2-fuzz rerun, tmin
    "minimize": ("nightly", "cargo-fuzz", "fuzz-vendor"),
    "build": (),
}

PASS, WARN, FAIL = "PASS", "WARN", "FAIL"


class HarnessError(Exception):
    """ssh or the rig failed: exit 3."""


# --- the probe -----------------------------------------------------------------------------------------

def probe_script():
    """Bash for `bash -s` on a host: read-only; each section `@@sec NAME`, its output, `@@rc N`.
    RUSTUP_AUTO_INSTALL=0 and the toolchain test keep `cargo +TC` from installing anything."""
    n, s = NIGHTLY, STABLE
    return f"""export LC_ALL=C RUSTUP_AUTO_INSTALL=0
export PATH="$HOME/.cargo/bin:$PATH"
R="$HOME/.cargo/bin/rustup"
C="$HOME/.cargo/bin/cargo"
have_tc() {{ "$R" toolchain list 2>/dev/null | grep -q "^$1\\(-\\| \\|$\\)"; }}
echo "@@sec toolchains"; "$R" toolchain list 2>&1; echo "@@rc $?"
echo "@@sec comp-nightly"; "$R" component list --installed --toolchain {n} 2>&1; echo "@@rc $?"
echo "@@sec comp-stable"; "$R" component list --installed --toolchain {s} 2>&1; echo "@@rc $?"
echo "@@sec cargo-fuzz"
if have_tc {n}; then (cd /tmp && timeout 120 "$C" +{n} fuzz --version) 2>&1; echo "@@rc $?"
else echo "no toolchain {n}"; echo "@@rc 1"; fi
echo "@@sec cargo-mutants"
if have_tc {s}; then (cd /tmp && timeout 120 "$C" +{s} mutants --version) 2>&1; echo "@@rc $?"
else echo "no toolchain {s}"; echo "@@rc 1"; fi
echo "@@sec fuzz-vendor"
if [ -d "{FUZZ_DIR}" ]; then d=$(cd "{FUZZ_DIR}" && sh ./og2-fuzz vendor-dir 2>&1); rc=$?
  printf '%s\\n' "$d"
  if [ $rc -eq 0 ]; then if [ -d "$d" ]; then echo "@@entries $(ls -A "$d" | wc -l)"; else echo "@@entries -1"; fi; fi
  echo "@@rc $rc"
else echo "no {FUZZ_DIR} (sync the branch head first)"; echo "@@rc 1"; fi
echo "@@sec go"; if [ -x "{GO_BIN}" ]; then "{GO_BIN}" version 2>&1; echo "@@rc $?"; else echo "no {GO_BIN}"; echo "@@rc 1"; fi
echo "@@sec gomod"; if [ -d {GOMODCACHE} ]; then ls -A {GOMODCACHE} | wc -l; echo "@@rc 0"; else echo "no {GOMODCACHE}"; echo "@@rc 1"; fi
echo "@@sec ports"; ss -ltnH 2>&1; echo "@@rc $?"
echo "@@sec sudo"; sudo -n true </dev/null 2>&1; echo "@@rc $?"
echo "@@sec bko-ram"
if [ -d {RAM} ]; then df -B1 --output=size,avail {RAM} | tail -n 1; [ -w {RAM} ] && echo writable || echo not-writable; echo "@@rc 0"
else echo "no {RAM}"; echo "@@rc 1"; fi
echo "@@sec kernel"; uname -r; echo "@@rc $?"
echo "@@done"
"""


def parse_sections(out):
    """{name: (rc, [lines])} of the probe's output; HarnessError when it never finished."""
    secs, cur, lines = {}, None, []
    done = False
    for ln in (out or "").splitlines():
        if ln.startswith("@@sec "):
            cur, lines = ln[6:].strip(), []
        elif ln.startswith("@@rc ") and cur is not None:
            try:
                rc = int(ln[5:].strip())
            except ValueError:
                rc = 1
            secs[cur] = (rc, lines)
            cur = None
        elif ln == "@@done":
            done = True
        elif cur is not None:
            lines.append(ln)
    if not done:
        raise HarnessError("the probe did not finish (no @@done)")
    return secs


def _tc_match(name, want):
    name = name.split()[0] if name.split() else ""
    return name == want or name.startswith(want + "-")


def components(lines):
    """Component names without their target triple (llvm-tools, miri, rust-src, ...)."""
    out = set()
    for ln in lines:
        w = ln.split()
        if not w:
            continue
        c = w[0]
        for base in ("llvm-tools-preview", "llvm-tools", "miri-preview", "miri", "rust-src", "rust-std", "rustc",
                     "cargo", "clippy", "rustfmt"):
            if c == base or c.startswith(base + "-"):
                out.add(base.replace("-preview", ""))
                break
        else:
            out.add(c)
    return out


def listening(lines, lo=PORTS[0], hi=PORTS[1]):
    """Ports in LO..HI that `ss -ltnH` lists as listening."""
    hit = set()
    for ln in lines:
        w = ln.split()
        if len(w) < 4:
            continue
        local = w[3]
        if ":" not in local:
            continue
        try:
            p = int(local.rsplit(":", 1)[1])
        except ValueError:
            continue
        if lo <= p <= hi:
            hit.add(p)
    return sorted(hit)


def last_word(lines):
    for ln in reversed(lines):
        if ln.split():
            return ln.split()[-1]
    return None


def needs_san(host, table=None):
    t = table or L.Table()
    return "san" in t.caps.get(host, ())


def may_fault_guest(host, table=None):
    """§7.1: cinqcent and the small hosts run fault guests, never chopin."""
    t = table or L.Table()
    return "faultguest" in t.caps.get(host, ())


def fault_guest_state(rec, now=None):
    """(status, detail) of the controller's fault-guest.json for a host that may run fault guests."""
    now = time.time() if now is None else now
    if not isinstance(rec, dict):
        return WARN, ("no fault-guest.json (`host-check fault-guest HOST`): the fault-guest units "
                      "(S4a, S4b's guest half, P7-mdlvm, RMvm) are withheld")
    t = parse_utc(rec.get("t"))
    if t is None or now - t > MAX_AGE_S:
        return WARN, f"fault-guest.json from {rec.get('t') or 'no time'} is older than 7 days: withheld"
    if not rec.get("ok"):
        return WARN, (f"fault-guest.json ({rec.get('host')}, {rec.get('t')}) not green: "
                      + "; ".join(str(x) for x in (rec.get("fails") or [])[:3]) + ": withheld")
    dropped = rec.get("dm_dropped") or []
    return PASS, (f"green on {rec.get('host')} {rec.get('t')}"
                  + (f"; dm targets dropped: {', '.join(dropped)}" if dropped else ""))


def judge(host, secs, fg_rec=None, table=None, now=None):
    """(checks [{check, status, detail}], versions) of a host's probe sections."""
    checks, ver = [], {}

    def add(name, status, detail):
        checks.append({"check": name, "status": status, "detail": detail})

    def sec(name):
        return secs.get(name, (1, [f"no section {name}"]))

    rc, tcs = sec("toolchains")
    tcs = [ln for ln in tcs if ln.strip()]
    ver["toolchains"] = [ln.split()[0] for ln in tcs if rc == 0]
    for name, want in (("nightly", NIGHTLY), ("stable", STABLE)):
        if rc == 0 and any(_tc_match(ln, want) for ln in tcs):
            add(name, PASS, f"{want} installed")
        else:
            add(name, FAIL, f"{want} not installed" if rc == 0 else f"rustup toolchain list: {' '.join(tcs)[-200:]}")
    rcn, cn = sec("comp-nightly")
    have = components(cn) if rcn == 0 else set()
    ver["nightly_components"] = sorted(have)
    want = ["llvm-tools"] + (["miri", "rust-src"] if needs_san(host, table) else [])
    for c in want:
        if c in have:
            add(f"nightly:{c}", PASS, f"{c} on {NIGHTLY}")
        else:
            add(f"nightly:{c}", FAIL, f"{c} not on {NIGHTLY}" + ("" if rcn == 0 else f" ({' '.join(cn)[-160:]})"))
    for name in ("cargo-fuzz", "cargo-mutants"):
        r, lines = sec(name)
        v = last_word(lines)
        if r == 0 and v:
            ver[name] = v
            add(name, PASS, f"{name} {v}")
        else:
            add(name, FAIL, f"`cargo +{NIGHTLY if name == 'cargo-fuzz' else STABLE} {name[6:]} --version` "
                            f"exit {r}: {' '.join(lines)[-200:]}")
    r, lines = sec("fuzz-vendor")
    ent = [ln for ln in lines if ln.startswith("@@entries ")]
    path = next((ln.strip() for ln in lines if ln.strip() and not ln.startswith("@@")), None)
    n = int(ent[-1].split()[1]) if ent else None
    if r == 0 and path:
        ver["fuzz_vendor"] = path
    if r == 0 and n and n > 0:
        add("fuzz-vendor", PASS, f"{path}: {n} entries")
    elif r == 0 and n == 0:
        add("fuzz-vendor", FAIL, f"{path}: empty (§7.3 step 3's fetch and rsync)")
    elif r == 0:
        add("fuzz-vendor", FAIL, f"{path}: not there (§7.3 step 3's fetch and rsync)")
    else:
        add("fuzz-vendor", FAIL, f"og2-fuzz vendor-dir: {' '.join(lines)[-200:]}")
    r, lines = sec("go")
    if r == 0 and GO_VERSION in " ".join(lines):
        ver["go"] = " ".join(lines).strip()
        add("go", PASS, " ".join(lines).strip())
    else:
        add("go", FAIL, f"{GO_BIN}: {' '.join(lines)[-200:]}")
    r, lines = sec("gomod")
    if r == 0:
        add("gomod", PASS, f"{GOMODCACHE}: {(lines or ['?'])[0].strip()} entries")
    else:
        add("gomod", WARN, f"no {GOMODCACHE}: S3's guest units are withheld on this host (not a FAIL)")
    r, lines = sec("ports")
    if r:
        add("ports", FAIL, f"ss -ltnH exit {r}: {' '.join(lines)[-200:]}")
    else:
        hit = listening(lines)
        if hit:
            add("ports", FAIL, f"listening in {PORTS[0]}-{PORTS[1]}: {', '.join(map(str, hit))}")
        else:
            add("ports", PASS, f"none listening in {PORTS[0]}-{PORTS[1]}")
    r, lines = sec("sudo")
    add("sudo", PASS if r == 0 else FAIL, "sudo -n true works" if r == 0 else
        f"sudo -n true exit {r}: {' '.join(lines)[-160:]}")
    r, lines = sec("bko-ram")
    if r == 0 and lines:
        w = lines[0].split()
        try:
            size, avail = int(w[0]), int(w[1])
        except (IndexError, ValueError):
            size = avail = None
        ver["bko_ram_bytes"] = size
        ver["bko_ram_avail"] = avail
        writable = "writable" in lines[1:2]
        detail = (f"{RAM}: {size / 2 ** 30:.1f} GiB, {avail / 2 ** 30:.1f} GiB free" if size is not None
                  else f"{RAM}: {lines[0]}")
        add("bko-ram", PASS if writable and size else FAIL, detail + ("" if writable else ", not writable by m"))
    else:
        add("bko-ram", FAIL, f"no {RAM}")
    r, lines = sec("kernel")
    ver["kernel"] = (lines or [""])[0].strip() or None
    add("kernel", PASS if r == 0 and ver["kernel"] else FAIL, ver["kernel"] or "uname -r failed")
    if may_fault_guest(host, table):
        st, d = fault_guest_state(fg_rec, now)
        add("fault-guest", st, d)
        if isinstance(fg_rec, dict):
            ver["fault_guest"] = {k: fg_rec.get(k) for k in ("t", "host", "ok", "dm_targets", "tmpfile_kind",
                                                             "overlay_bytes")}
    return checks, ver


def sources(host, checks, table=None):
    """(items granted, classes granted, {item: [why withheld]}): §8.5's items whose units the host's
    lane takes (§7.1's "Does"), granted when every such unit's needs PASS."""
    t = table or L.Table()
    st = {c["check"]: c["status"] for c in checks}

    def unit_ok(u):
        need = list(CLASS_NEEDS.get(u["cls"], ()))
        if "root" in (u.get("tags") or ()):
            need.append("sudo")
        return [n for n in need if st.get(n) != PASS]

    items, classes, withheld = [], set(), {}
    for item in B.ITEMS:
        runnable = [u for u in J.CATALOG.get(item, ()) if t.does(host, u)]
        if not runnable:
            continue
        why = set()
        for u in runnable:
            miss = unit_ok(u)
            if miss:
                why.add(f"{u['cls']} needs {', '.join(miss)}")
            else:
                classes.add(u["cls"])
        if why:
            withheld[item] = sorted(why)
        else:
            items.append(item)
    return items, sorted(classes), withheld


def record(host, checks, ver, now=None):
    items, classes, withheld = sources(host, checks)
    fails = [f"{c['check']}: {c['detail']}" for c in checks if c["status"] == FAIL]
    warns = [f"{c['check']}: {c['detail']}" for c in checks if c["status"] == WARN]
    return {"t": utc_now(now), "host": host, "ok": not fails, "fails": fails, "warns": warns, "checks": checks,
            "sources": items, "classes": classes, "withheld": withheld, "versions": ver}


def host_json(host):
    return os.path.join(og2_root(), "host-check", f"{host}.json")


def fault_guest_json():
    return os.path.join(og2_root(), "host-check", "fault-guest.json")


def check_host(host, remote, fg_rec=None, now=None):
    """HOST's record (also written to OG2_ROOT/host-check/HOST.json) and whether ssh failed."""
    try:
        rc, out, err = remote.run(host, "bash -s", input=probe_script())
        if rc in (124, 255) and "@@done" not in (out or ""):
            raise HarnessError(f"ssh exit {rc}: {(err or out).strip()[-200:]}")
        secs = parse_sections(out)
    except (HarnessError, Og2Error) as e:
        rec = {"t": utc_now(now), "host": host, "ok": False, "fails": [f"harness: {e}"], "warns": [],
               "checks": [{"check": "ssh", "status": FAIL, "detail": str(e)}], "sources": [], "classes": [],
               "withheld": {}, "versions": {}, "harness": str(e)}
        write_json(host_json(host), rec)
        return rec, True
    checks, ver = judge(host, secs, fg_rec, now=now)
    rec = record(host, checks, ver, now)
    write_json(host_json(host), rec)
    return rec, False


def check_hosts(hosts, remote, now=None):
    """[(host, record, harness)] and the exit: 3 any ssh/harness error, 1 any FAIL, else 0."""
    fg = read_json(fault_guest_json())
    out = []
    for h in hosts:
        rec, harness = check_host(h, remote, fg, now)
        out.append((h, rec, harness))
    if any(x[2] for x in out):
        return out, 3
    return out, (1 if any(not x[1]["ok"] for x in out) else 0)


# --- the fault guest: the controller's side ----------------------------------------------------------

def start_line(stamp, holt=None, tree=REMOTE_TREE, guest=None):
    """(the detached command, its log, its result file, its exit file) on the host."""
    d = f"{HOST_DIR_REMOTE}/fault-guest-{stamp}"   # (one dir a run, the janitor's unit: remote.start makes it)
    out, ex, log = f"{d}/result.json", f"{d}/exit", f"{d}/log"
    extra = (f" --holt {shlex.quote(holt)}" if holt else "") + (f" --guest {shlex.quote(guest)}" if guest else "")
    cmd = (f"cd \"$HOME/backotter-work\" && WEAR_TAG={WEAR_TAG} ./cmp-run.sh --reserve {RESERVE[0]} {RESERVE[1]} "
           f"python3 \"{tree}/testvm/og2/host-check\" fault-guest-here --out {out} --tree \"{tree}\"{extra}; "
           f"echo $? >{ex}")
    return cmd, log, out, ex


def fault_guest(host, remote, holt=None, tree=REMOTE_TREE, guest=None, wait_s=7200, poll_s=30,
                clock=time.time, sleep=time.sleep, say=print, table=None):
    """§7.3 item 4 on HOST; (exit, record): 0 green, 1 a FAIL, 3 harness.  Writes fault-guest.json."""
    if not may_fault_guest(host, table):
        raise Og2Error(f"{host} runs no fault guests (§7.1: cinqcent and the small hosts)")
    rc, out, err = remote.run(host, f"test -x \"{tree}/testvm/og2/host-check\" && test -f \"{tree}/testvm/console-boot.py\" "
                                    f"&& test -x \"$HOME/backotter-work/cmp-run.sh\" && echo ready")
    if rc or "ready" not in (out or ""):
        raise HarnessError(f"{host}: no {tree}/testvm/og2/host-check, console-boot.py or cmp-run.sh there (sync the "
                           f"branch head first): {(err or out or '').strip()[-200:]}")
    stamp = utc_stamp()
    cmd, log, res, ex = start_line(stamp, holt, tree, guest)
    rc, out, err = remote.start(host, cmd, log)
    if (rc or "started" not in out) and not (R.unsure(rc) and R.landed(remote, host, log)):
        maybe = f"; it may run there all the same: look at {log} before another start" if R.unsure(rc) else ""
        raise HarnessError(f"{host}: the start failed: {(err or out).strip()[-200:]}{maybe}")
    say(f"host-check: fault guest started on {host} (log {log}); polling every {poll_s:g} s, up to {wait_s:g} s")
    end = clock() + wait_s
    while True:
        rc, out, err = remote.run(host, f"cat {ex} 2>/dev/null; echo @@; cat {res} 2>/dev/null")
        head, _, body = (out or "").partition("@@\n")
        if rc == 0 and head.strip():
            break
        if clock() > end:
            raise HarnessError(f"{host}: no result after {wait_s:g} s; it may still run there (log {log}, "
                               f"exit file {ex}): nothing was stopped")
        sleep(poll_s)
    try:
        code = int(head.strip().split()[0])
    except (ValueError, IndexError):
        code = None
    try:
        rec = json.loads(body)
    except ValueError:
        rec = None
    if not isinstance(rec, dict):
        _, tail, _ = remote.run(host, f"tail -n 20 {log}")
        raise HarnessError(f"{host}: exit {code}, no result JSON; log tail: {tail.strip()[-600:]}")
    rec["host"] = host
    rec["exit"] = code
    rec["log"] = log
    write_json(fault_guest_json(), rec)
    if rec.get("harness"):
        return 3, rec
    return (0 if rec.get("ok") and code == 0 else 1), rec


# --- the fault guest: the host's side ----------------------------------------------------------------

class Stopped(Exception):
    pass


def _on_signal(sig, _frame):
    raise Stopped(f"signal {sig}")


def pattern(stamp, n=PAT_BYTES):
    line = f"og2-1 scratch pattern {stamp}\n".encode()
    return (line * (n // len(line) + 1))[:n]


def write_cmd(stamp, dev, n=PAT_BYTES):
    q = shlex.quote
    return (f"D=$(readlink -f {dev}) && [ -b \"$D\" ] && "
            f"yes {q(f'og2-1 scratch pattern {stamp}')} | head -c {n} | "
            f"dd of=\"$D\" bs=1M iflag=fullblock oflag=direct conv=fsync status=none && sync && "
            f"dd if=\"$D\" bs=1M count={n // (1024 * 1024)} iflag=direct status=none | sha256sum")


def read_cmd(dev, n=PAT_BYTES):
    return (f"D=$(readlink -f {dev}) && [ -b \"$D\" ] && "
            f"dd if=\"$D\" bs=1M count={n // (1024 * 1024)} iflag=direct status=none | sha256sum")


GUEST_PROBE = """export LC_ALL=C
echo "@@sec modprobe"; modprobe -a dm_flakey dm_dust dm_delay 2>&1; echo "@@rc $?"
echo "@@sec targets"; dmsetup targets 2>&1; echo "@@rc $?"
echo "@@sec lvm"; lvm version 2>&1; echo "@@rc $?"
echo "@@sec mdadm"; mdadm --version 2>&1; echo "@@rc $?"
echo "@@sec python3"; python3 --version 2>&1; echo "@@rc $?"
echo "@@done"
"""


def judge_guest(secs):
    """(fields, fails, warns) of the guest probe."""
    fails, warns = [], []
    rc, lines = secs.get("targets", (1, []))
    targets = sorted({ln.split()[0] for ln in lines if ln.split()}) if rc == 0 else []
    f = {"dm_targets": targets, "modprobe_rc": secs.get("modprobe", (1, []))[0]}
    if rc:
        fails.append(f"dmsetup targets exit {rc}: {' '.join(lines)[-160:]}")
    miss = [t for t in DM_REQUIRED if t not in targets]
    if miss and not rc:
        fails.append(f"dm targets missing: {', '.join(miss)}")
    dropped = [t for t in DM_MODULES if t not in targets]
    f["dm_dropped"] = dropped
    if dropped:
        warns.append(f"dm targets missing, their rows dropped (§4.4, no vm-update): {', '.join(dropped)} "
                     f"(modprobe exit {f['modprobe_rc']})")
    for name in ("lvm", "mdadm", "python3"):
        r, lines = secs.get(name, (1, []))
        text = " ".join(x.strip() for x in lines if x.strip())
        f[name] = text[:200] if r == 0 else None
        if r:
            fails.append(f"{name}: exit {r}: {text[-160:]}")
    return f, fails, warns


def tmpfile_report(pid, ram, keep_out=(), proc="/proc", stat=os.stat):
    """QEMU's temp files in RAM: [{fd, path, kind (O_TMPFILE, unlinked, linked), bytes, size}].  KEEP_OUT:
    paths that are ours (scratch files, logs, the socket)."""
    out = []
    if not pid:
        return out
    ram = ram.rstrip("/") + "/"
    d = os.path.join(proc, str(pid), "fd")
    try:
        names = sorted(os.listdir(d), key=lambda x: int(x) if x.isdigit() else 0)
    except OSError:
        return out
    for n in names:
        p = os.path.join(d, n)
        try:
            tgt = os.readlink(p)
        except OSError:
            continue
        deleted = tgt.endswith(" (deleted)")
        base = tgt[:-len(" (deleted)")] if deleted else tgt
        if not base.startswith(ram):
            continue
        if "/#" in base:
            kind = "O_TMPFILE"
        elif deleted:
            kind = "unlinked"
        elif base in keep_out or any(base.startswith(k.rstrip("/") + "/") for k in keep_out):
            continue
        else:
            kind = "linked"
        try:
            st = stat(p)
            b, size = getattr(st, "st_blocks", 0) * 512, st.st_size
        except OSError:
            b = size = None
        out.append({"fd": n, "path": base, "kind": kind, "bytes": b, "size": size})
    return out


def _stats(paths):
    out = {}
    for p in paths:
        try:
            st = os.stat(p)
            out[p] = [st.st_size, st.st_mtime_ns]
        except OSError:
            out[p] = None
    return out


def _tail(path, n=20):
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            return [ln.rstrip("\n") for ln in f.readlines()[-n:]]
    except OSError:
        return []


def host_fault_guest(out, tree, holt=None, guest=None, layer=None, ram=None, clock=time.time, sleep=time.sleep,
                     proc="/proc", stamp=None, boot_s=None, say=None):
    """§7.3 item 4 on this host (as m, under cmp-run.sh --reserve 5 3).  Writes OUT; exit 0 green,
    1 a FAIL, 3 harness.  Always: guest down, RAM dir removed, only our own QEMU (by its QMP socket)."""
    from . import faultguest as FG
    from . import faults as F
    say = say or (lambda m: print(f"host-check fault-guest: {m}", flush=True))
    guest = guest or FG.GUEST
    stamp = stamp or utc_stamp(clock())
    rec = {"t": utc_now(clock()), "host": short_host(), "ok": False, "fails": [], "warns": [], "harness": None,
           "guest": guest, "boots": [], "dm_targets": [], "dm_dropped": [], "tmpfile": None, "tmpfile_kind": None,
           "overlay_bytes": None, "overlay": {}, "allowance": F.ALLOWANCE, "scratch": {}, "dump_case": None}
    fails, warns = rec["fails"], rec["warns"]
    if hasattr(os, "geteuid") and os.geteuid() == 0:
        rec["harness"] = "runs as m, not root"
        fails.append("harness: runs as m, not root")
        write_json(out, rec)
        return 3
    ram = ram or os.path.join(ram_root(), FG_RAM_NAME)
    if os.path.exists(ram):
        rec["harness"] = f"{ram} is there: another host-check fault-guest is live, or a leftover (look, then remove it)"
        fails.append("harness: " + rec["harness"])
        write_json(out, rec)
        return 3
    old = {s: signal.getsignal(s) for s in (signal.SIGTERM, signal.SIGHUP)}
    for s in old:
        signal.signal(s, _on_signal)
    os.makedirs(ram)
    keep = os.path.join(ram, "keep")
    os.makedirs(keep)
    saved_root = os.environ.get("OG2_HOST_ROOT")
    os.environ["OG2_HOST_ROOT"] = os.path.join(ram, "hostroot")    # check_pin's file: in the RAM dir, gone after
    gdir = FG.guest_dir(guest)
    runner = None
    stats0 = None
    pin0 = None
    try:
        pin = FG.pin_of(gdir)
        if not os.path.isfile(pin["image"]):
            raise FG.Harness(f"no guest image {pin['image']} on this host")
        watched = [pin["image"]] + list(pin["disks"])
        stats0 = _stats(watched)
        pin0 = FG.check_pin(FG_RUN, gdir)
        rec["pin"] = {"object": pin0.get("object_name"), "in_store": pin0.get("in_store")}
        params = {"guest": guest, "scratch_n": F.SCRATCH_N, "scratch_bytes": F.SCRATCH_BYTES}
        if boot_s:
            params["boot_s"] = boot_s
        job = {"run": FG_RUN, "job": FG_JOB, "cls": "faultguest", "target": "host-check", "params": params}
        runner = FG.Runner(job, keep, ram, tree, layer=layer, clock=clock, sleep=sleep,
                           holt=None)
        runner.summary["pin"] = pin0
        dev = F.scratch_dev(F.SCRATCH_N - 1)       # the last disk: a dump case lays out disks 0 and 1 only

        def keep_out():
            return [*runner.scratch, os.path.join(ram, "artifacts"), keep, os.path.join(ram, "hostroot"),
                    runner.sock or ""]

        def measure(when):
            pid = runner.layer.qemu_pid(runner.sock)
            files = tmpfile_report(pid, ram, keep_out(), proc=proc)
            tb = sum(x["bytes"] or 0 for x in files)
            kinds = sorted({x["kind"] for x in files})
            rec["overlay"][when] = {"bytes": tb, "files": files, "ram_du": F.du_bytes(ram), "qemu_pid": pid}
            if when == "after_boot":
                rec["tmpfile"] = {"kinds": kinds, "files": files}
                rec["tmpfile_kind"] = "+".join(kinds) if kinds else "none seen"
            rec["overlay_bytes"] = max(rec["overlay_bytes"] or 0, tb)

        def boot(n):
            t0 = clock()
            runner.boot()
            rec["boots"].append({"n": n, "secs": round(clock() - t0, 1), "port": runner.layer.port})
            say(f"boot {n} up ({rec['boots'][-1]['secs']} s)")

        # boot 1: the probe, the pattern on a snapshot=off scratch disk, the overlay after a boot
        boot(1)
        rc, o, e = runner.ssh("bash -s", stdin=GUEST_PROBE, timeout=300)
        try:
            gsecs = parse_sections(o)
        except HarnessError as x:
            raise FG.Harness(f"guest probe: {x}: {(e or o)[-200:]}")
        fields, gf, gw = judge_guest(gsecs)
        rec.update(fields)
        fails += gf
        warns += gw
        want = sha256_hex(pattern(stamp))
        rc, o, e = runner.ssh(write_cmd(stamp, dev), timeout=300)
        wrote = (o.split() or [None])[0] if rc == 0 else None
        rec["scratch"] = {"dev": dev, "bytes": PAT_BYTES, "sha256": want, "written_sha256": wrote}
        if wrote != want:
            raise FG.Harness(f"writing the scratch pattern: exit {rc}, sha256 {wrote}: {(e or o)[-200:]}")
        measure("after_boot")
        # QMP quit; the scratch file must hold the pattern without the guest
        if runner.watch:
            runner.watch.stop()
        runner.layer.qmp_quit(runner.sock)
        try:
            runner.proc.wait(timeout=120)
        except subprocess.TimeoutExpired:
            raise FG.Harness("QEMU did not quit within 120 s of QMP quit")
        end = clock() + 30
        while runner.layer.qemu_pid(runner.sock) and clock() < end:
            sleep(1)
        if runner.layer.qemu_pid(runner.sock):
            raise FG.Harness("QEMU still there 30 s after QMP quit")
        if runner.release:
            runner.release()
            runner.release = None
        runner.up = False
        try:
            with open(runner.scratch[-1], "rb") as f:
                rec["scratch"]["host_sha256"] = sha256_hex(f.read(PAT_BYTES))
        except OSError as x:
            rec["scratch"]["host_sha256"] = None
            fails.append(f"scratch file after QMP quit: {x}")
        # boot 2: read it back
        boot(2)
        rc, o, e = runner.ssh(read_cmd(dev), timeout=300)
        back = (o.split() or [None])[0] if rc == 0 else None
        rec["scratch"]["readback_sha256"] = back
        rec["scratch"]["persisted"] = back == want and rec["scratch"].get("host_sha256") == want
        if not rec["scratch"]["persisted"]:
            fails.append(f"the snapshot=off scratch disk did not keep its pattern across QMP quit "
                         f"(host {rec['scratch'].get('host_sha256')}, boot 2 {back}, want {want})")
        # one cheap dump case, when a bko-holt is given
        if holt:
            from . import file_sha256
            if not os.path.isfile(holt):
                raise FG.Harness(f"--holt {holt}: not a file on this host")
            runner.holt = (os.path.abspath(holt), file_sha256(holt))
            runner.copy_in()
            kinds, fs = runner.probe_guest()
            case = F.gen_case("dump.failing-disk", 1, kinds_ok=kinds, fs_ok=fs)
            r = runner.run_case(case)
            rows = []
            try:
                with open(os.path.join(keep, runner.findings_name), encoding="utf-8") as f:
                    rows = [json.loads(x) for x in f if x.strip()]
            except (OSError, ValueError):
                pass
            rec["dump_case"] = {"case": case, "result": r, "findings": rows}
            measure("after_dump_case")
        else:
            rec["dump_case"] = "skipped: no --holt (the overlay is measured after the boot only)"
            measure("after_boot2")
    except (FG.Harness, Og2Error, HarnessError, Stopped, OSError, ValueError, RuntimeError, KeyError) as x:
        rec["harness"] = f"{type(x).__name__}: {x}" if not isinstance(x, FG.Harness) else str(x)
        fails.append(f"harness: {rec['harness']}")
    finally:
        try:
            if runner is not None:
                try:
                    runner.finish()
                except Exception as x:   # noqa: BLE001  (cleanup goes on; it is said)
                    fails.append(f"harness: cleanup: {type(x).__name__}: {x}")
                    rec["harness"] = rec["harness"] or f"cleanup: {x}"
                s = runner.summary
                rec["guest_left"] = s.get("left")
                rec["qemu_left"] = s.get("qemu_left")
                rec["scratch_left"] = s.get("scratch_left")
                rec["watch"] = s.get("watch")
                if s.get("left") or s.get("qemu_left") or s.get("scratch_left"):
                    fails.append(f"cleanup left guest {s.get('left')}, QEMU {s.get('qemu_left')}, "
                                 f"scratch {s.get('scratch_left')}")
                    rec["harness"] = rec["harness"] or "cleanup left something"
            if pin0 is not None:
                try:
                    FG.check_pin(FG_RUN, gdir)
                    rec["pin"]["unchanged"] = True
                except FG.Harness as x:
                    rec.setdefault("pin", {})["unchanged"] = False
                    fails.append(str(x))
            if stats0 is not None:
                stats1 = _stats(list(stats0))
                rec["image"] = {"before": stats0, "after": stats1, "unchanged": stats0 == stats1}
                if stats0 != stats1:
                    fails.append(f"the guest's cache image changed (size, mtime): {stats0} -> {stats1}")
            if rec["overlay_bytes"] is not None and rec["overlay_bytes"] > F.ALLOWANCE:
                warns.append(f"the overlay reached {rec['overlay_bytes'] / 2 ** 30:.2f} GiB, past the "
                             f"{F.ALLOWANCE / 2 ** 30:g} GiB allowance: raise it (§4.4)")
            if fails:
                rec["serial_tail"] = _tail(os.path.join(ram, "artifacts", "serial.log"))
                rec["boot_log_tail"] = _tail(os.path.join(ram, "artifacts", "boot.log"))
        finally:
            shutil.rmtree(ram, ignore_errors=True)
            rec["ram_left"] = os.path.exists(ram)
            if rec["ram_left"]:
                fails.append(f"{ram} not removed")
            if saved_root is None:
                os.environ.pop("OG2_HOST_ROOT", None)
            else:
                os.environ["OG2_HOST_ROOT"] = saved_root
            for s, h in old.items():
                signal.signal(s, h)
            rec["ok"] = not fails
            rec["end"] = utc_now(clock())
            write_json(out, rec)
    if rec["harness"]:
        return 3
    return 0 if rec["ok"] else 1
