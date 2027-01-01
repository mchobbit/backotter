#!/usr/bin/env python3
"""The stopped-step tests of bko-holt's Gentoo boot stage, inside the rescuer VM.

  in-rescuer.py sweep                  the bootctl step stopped at each of its calls
  in-rescuer.py stop-token [--at N]    the same stop through bko-holt load
  in-rescuer.py stop-ugrd              load stopped while ugrd builds
  in-rescuer.py uki-no-size            the plan of a dump without the UKI's size
  in-rescuer.py finish [--no-boot]     the boot and close stages

gbt.sh copies it there as /run/gbt.py and runs it as root.  It refuses to run
anywhere but in a VM with ht1.sh's share and the restored tree mounted.  Each
finding is a line "RESULT<TAB>name<TAB>value..."; its logs are in /run/gbt.
Exit 0: the mode ran to its end, whatever it found.  GBT_FAKE_ROOT=DIR (DIR
holds a file gbt-fake-root) is gbt-test.sh's.
"""
import argparse
import hashlib
import json
import os
import signal
import stat
import subprocess
import sys
import time

FAKE = os.environ.get("GBT_FAKE_ROOT", "")
SHARE = FAKE + "/mnt/share"
T = FAKE + "/mnt/bko-target"
HOLT = SHARE + "/bko-holt"
LAYOUT = SHARE + "/layout.json"
LOAD_LOG = FAKE + "/run/bko-holt/log/load.log"
G = FAKE + "/run/gbt"
ETC, KERNEL = T + "/etc", T + "/etc/kernel"
TOKEN, KEPT = KERNEL + "/entry-token", KERNEL + "/.bko-entry-token"
KEY = T + "/etc/cryptsetup-keys.d/cryptroot.key"
MARK = "bko-entry-token"
PROGRAMS = "mktemp touch ln mv rm rmdir stat readlink chroot cp".split()
WITH_VALUE = {"--repo", "--password-file", "--archiver", "--snapshot", "--only", "--through", "--expect-plan"}
ALONE = {"--commit", "--json"}

# A stand-in for one program.  In a script whose command line has MARK it counts
# the calls and stops at number GBT_AT; else it only runs the real program.
WRAPPER = r"""#!/bin/sh
p=${0##*/}; PATH=${PATH#"$GBT_DIR/bin:"}; export PATH
s= h= i=$PPID
while [ "${i:-0}" -gt 1 ]; do
    tr '\0' ' ' <"/proc/$i/cmdline" | grep -q bko-entry-token && s="$s $i"
    read -r c <"/proc/$i/comm"; [ "$c" != bko-holt ] || h="$h $i"
    i=$(sed -n 's/^PPid:[[:space:]]*//p' "/proc/$i/status")
done
[ -n "$s" ] || exec "$p" "$@"
read -r n <"$GBT_DIR/count"; n=$((n + 1)); echo "$n" >"$GBT_DIR/count"; echo "$p" >>"$GBT_DIR/calls"
[ "$n" = "$GBT_AT" ] || exec "$p" "$@"
echo "$p" >"$GBT_DIR/fired"
stop() { if [ "$GBT_KILL" = group ]; then kill -9 0; else kill -9 $h $s $$; fi; }
case $GBT_HOW in
    kill-before) stop ;;
    kill-after) "$p" "$@"; stop ;;
    fail) exit 1 ;;
esac
"""


def die(text):
    sys.exit("in-rescuer: " + text)


def log(text):
    with open(G + "/log.txt", "a") as f:
        f.write(text.rstrip("\n") + "\n")


def result(*fields):
    line = "\t".join(["RESULT", *map(str, fields)])
    print(line, flush=True)
    log(line)


def check_place():
    if FAKE:
        if not os.path.isfile(FAKE + "/gbt-fake-root"):
            die(f"GBT_FAKE_ROOT={FAKE} has no file gbt-fake-root")
    else:
        if os.geteuid() != 0:
            die("run it as root in the rescuer VM")
        virt = subprocess.run(["/usr/bin/systemd-detect-virt", "--vm"], capture_output=True, text=True)
        if virt.returncode != 0 or virt.stdout.strip() in ("", "none"):
            die("this is no VM: refused")
        if not os.path.ismount(T):
            die(f"{T} is no mount point: refused")
    for path in (LAYOUT, HOLT, T):
        if not os.path.exists(path):
            die(f"no {path}: refused")
    os.makedirs(G + "/bin", exist_ok=True)


def read(path):
    with open(path, "rb") as f:
        return f.read()


# ---- bko-holt

def base_args():
    """What ht1.sh gave every load call, from the last one in load's log."""
    argv = None
    with open(LOAD_LOG, errors="replace") as f:
        for line in f:
            if line.startswith("==== bko-holt load "):
                argv = json.loads(line[line.index("["):])
    if argv is None:
        die(f"{LOAD_LOG} names no load call")
    rest, out = argv[argv.index("load") + 2:], []
    while rest:
        a = rest.pop(0)
        if a in WITH_VALUE:
            rest.pop(0)
        elif a not in ALONE:
            out.append(a)
    return out


def load_argv(*more, layout=LAYOUT):
    return [HOLT, "load", layout, *base_args(), *more]


def load(*more, env=None):
    """bko-holt load, to its end: its exit status and stderr."""
    argv = load_argv(*more)
    p = subprocess.run(argv, stdin=subprocess.DEVNULL, capture_output=True, text=True, errors="replace",
                       env=env, start_new_session=True)
    log(f"$ {' '.join(argv)}\n{p.stdout}{p.stderr}exit {p.returncode}")
    return p.returncode, p.stderr


def plan(layout=LAYOUT):
    """The whole plan, nothing run: the exit status and the document.  (With a
    writing stage named, --json gives events.  The status counts any stage's problem.)"""
    argv = load_argv("--json", layout=layout)
    p = subprocess.run(argv, stdin=subprocess.DEVNULL, capture_output=True, text=True, errors="replace")
    log(f"$ {' '.join(argv)}\n{p.stderr}exit {p.returncode}")
    try:
        return p.returncode, json.loads(p.stdout)
    except ValueError:
        die(f"load --json gave no document (exit {p.returncode}): {p.stderr[-300:]}")


def boot_commands(doc):
    return [c for s in doc.get("stages") or [] if s["name"] == "boot" for c in s["commands"] if c.get("argv")]


# ---- the token's state

def look(path):
    """A file as it is: content or link target, mode, owner, mtime; None: there is none."""
    try:
        st = os.lstat(path)
    except FileNotFoundError:
        return None
    what = os.readlink(path) if stat.S_ISLNK(st.st_mode) else read(path).hex()
    return [what, st.st_mode, st.st_uid, st.st_gid, st.st_mtime_ns]


def times(path):
    st = os.stat(path)
    return [st.st_atime_ns, st.st_mtime_ns]


def restored_state():
    """The token and its directories as the restore left them (kept at the first call)."""
    f = G + "/state.json"
    if not os.path.exists(f):
        token = look(TOKEN)
        if token is None or not stat.S_ISREG(token[1]):
            die(f"{TOKEN} is no file: the source is prepared by prep-token.sh")
        state = {"token": token, "atime": times(TOKEN)[0], "etc": times(ETC), "kernel": times(KERNEL),
                 "xattrs": {n: os.getxattr(TOKEN, n).hex() for n in os.listxattr(TOKEN)},
                 "names": [sorted(os.listdir(ETC)), sorted(os.listdir(KERNEL))]}
        with open(f, "w") as out:
            json.dump(state, out)
    with open(f) as g:
        return json.load(g)


def ours_left():
    return [d + "/" + n for d in (ETC, KERNEL) for n in os.listdir(d) if n.startswith(".bko-")]


def put(state, with_token):
    """The restored state put up again, with the token or without."""
    for path in [TOKEN, *ours_left()]:
        if os.path.lexists(path):
            os.unlink(path)
    if with_token:
        what, mode, uid, gid, mtime = state["token"]
        with open(TOKEN, "wb") as f:
            f.write(bytes.fromhex(what))
        os.chown(TOKEN, uid, gid)
        os.chmod(TOKEN, stat.S_IMODE(mode))
        for name, value in state["xattrs"].items():
            os.setxattr(TOKEN, name, bytes.fromhex(value))
        os.utime(TOKEN, ns=(state["atime"], mtime))
    os.utime(KERNEL, ns=tuple(state["kernel"]))
    os.utime(ETC, ns=tuple(state["etc"]))


def judge(state, with_token, status, said):
    """After the second run: ok, lost or said; what is left; whether an mtime changed."""
    want = state["token"] if with_token else None
    verdict = "ok" if look(TOKEN) == want else "lost"
    if verdict == "lost" and with_token and status != 0 and said.strip() and look(KEPT) == want:
        verdict = "said"
    left = [n for d, was in zip((ETC, KERNEL), state["names"]) for n in os.listdir(d)
            if n not in was and n != "entry-token"]
    mtime = times(KERNEL)[1] != state["kernel"][1] or times(ETC)[1] != state["etc"][1]
    return verdict, left, mtime


# ---- the stop

def stop_env(at, how, kill):
    for p in PROGRAMS:
        with open(f"{G}/bin/{p}", "w") as f:
            f.write(WRAPPER)
        os.chmod(f"{G}/bin/{p}", 0o755)
    for name, text in (("count", "0\n"), ("calls", ""), ("fired", "")):
        with open(f"{G}/{name}", "w") as f:
            f.write(text)
    return dict(os.environ, PATH=f"{G}/bin:" + os.environ["PATH"], GBT_DIR=G, GBT_AT=str(at), GBT_HOW=how, GBT_KILL=kill)


def fired():
    """The program at whose call the stop came, or none."""
    return read(G + "/fired").decode().strip()


def calls():
    return read(G + "/calls").decode().split()


def step(argv, extra, stop=None):
    """The bootctl step's command by itself, with STOP's stand-ins if any: its status and stderr."""
    env = {**(stop or os.environ), **extra}
    with open(G + "/step.err", "w+", errors="replace") as err:
        p = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=err, stderr=err, env=env, start_new_session=True)
        status = p.wait(timeout=600)
        gone(p.pid)
        err.seek(0)
        return status, err.read()


def gone(group):
    """Until no process of GROUP is left (10 s)."""
    for _ in range(200):
        try:
            os.killpg(group, 0)
        except ProcessLookupError:
            return
        time.sleep(0.05)
    die(f"processes of group {group} are still there")


def sweep():
    state = restored_state()
    cmds = boot_commands(plan()[1])
    found = [c for c in cmds if any(MARK in a for a in c["argv"])]
    if len(found) != 1:
        die(f"{len(found)} commands of the boot stage have {MARK}, not 1")
    argv, extra = found[0]["argv"], dict(found[0].get("env") or [])
    # The boot stage's own mounts in the chroot, around it all.
    mounts = [c["argv"] for c in cmds if c["argv"][:2] == ["mount", "--rbind"]]
    umounts = [c["argv"] for c in cmds if c["argv"][:2] == ["umount", "--recursive"]]
    first = None
    done = 0
    try:
        for m in mounts:
            subprocess.run(m, check=True)
            done += 1
        for name in ("token", "none"):
            with_token = name == "token"
            put(state, with_token)
            status, said = step(argv, extra, stop_env(0, "none", "group"))
            log(said)
            result("sweep-whole", name, f"exit={status}", judge(state, with_token, status, said)[0], f"calls={','.join(calls())}")
            if with_token:
                token_calls = calls()
            for how in ("kill-before", "kill-after", "fail"):
                c = dict.fromkeys(("points", "lost", "said", "left", "mtime", "second_run_failed"), 0)
                for at in range(1, 100):
                    put(state, with_token)
                    step(argv, extra, stop_env(at, how, "group"))
                    prog = fired()
                    if not prog:
                        break
                    status, said = step(argv, extra)
                    verdict, left, mtime = judge(state, with_token, status, said)
                    c["points"] += 1
                    c["lost"] += verdict == "lost"
                    c["said"] += verdict == "said"
                    c["left"] += bool(left)
                    c["mtime"] += mtime
                    c["second_run_failed"] += status != 0
                    if verdict != "ok":
                        now = look(TOKEN)
                        result("sweep-point", name, how, at, prog, verdict, "no token" if now is None else f"token mode {now[1] & 0o7777:o}")
                        if verdict == "lost" and with_token and how != "fail" and (first is None or at < first[0]):
                            first = [at, how]
                    log(f"{name} {how} {at} {prog}: {verdict}, left {left}, mtime changed {mtime}, second exit {status}: {said.strip()[-300:]}")
                result("sweep", name, how, *(f"{k}={v}" for k, v in c.items()))
        with open(G + "/sweep.json", "w") as f:
            json.dump({"first": first, "calls": token_calls}, f)
    finally:
        put(state, True)
        if done:
            for u in umounts:
                subprocess.run(u, check=False)


def stop_token(at):
    state = restored_state()
    how = "kill-after"
    if not at:
        try:
            with open(G + "/sweep.json") as f:
                s = json.load(f)
        except FileNotFoundError:
            die("no sweep yet: run it first, or give --at N")
        # No loss: right after the token is put back, the .ref still there.
        puts = [n for n, p in enumerate(s["calls"], 1) if p == "mv"]
        if not s["first"] and not puts:
            die("the sweep lost nothing and saw no mv: give --at N")
        at, how = s["first"] or [puts[-1], how]
    put(state, True)
    first, _ = load("--only", "boot", "--commit", env=stop_env(at, how, "holt"))
    prog = fired()
    second, said = load("--only", "boot", "--commit")
    verdict, left, mtime = judge(state, True, second, said)
    token = {"ok": "kept"}.get(verdict, verdict)
    result("stop-token", f"token={token if prog else 'not-stopped'}", f"at={at}", how, prog or "-", f"first_exit={first}",
           f"second_exit={second}", f"left={','.join(left) or 'none'}", f"mtime={'changed' if mtime else 'kept'}")


# ---- ugrd

def files():
    """The files in the places where ugrd or bko-holt may leave something: path, lstat."""
    for d in ("tmp", "var/tmp", "run", "boot"):
        for at, _, names in os.walk(f"{T}/{d}"):
            for n in names:
                try:
                    yield f"{at}/{n}", os.lstat(f"{at}/{n}")
                except OSError:
                    pass


def key_copies(key):
    out = []
    for path, st in files():
        if stat.S_ISREG(st.st_mode) and st.st_size == len(key):
            try:
                same = read(path) == key
            except OSError:
                same = False
            if same:
                out.append((path, stat.S_IMODE(st.st_mode)))
    return out


def leftovers(when, key):
    """Said: the key's copies and what else has bko-holt's name; the number of copies."""
    copies = key_copies(key)
    for path, mode in copies:
        result("left", when, "key copy", path.removeprefix(T), f"{mode:o}")
    for d in ("tmp", "var/tmp", "boot"):
        for n in os.listdir(f"{T}/{d}"):
            if n.startswith(".bko-"):
                mode = stat.S_IMODE(os.lstat(f"{T}/{d}/{n}").st_mode)
                result("left", when, "other", f"/{d}/{n}", f"{mode:o}")
    return len(copies)


def processes():
    """PID: (parent, session, command line)."""
    out = {}
    for p in filter(str.isdigit, os.listdir("/proc")):
        try:
            f = read(f"/proc/{p}/stat").rpartition(b")")[2].split()
            out[int(p)] = int(f[1]), int(f[3]), read(f"/proc/{p}/cmdline")
        except OSError:
            pass
    return out


def tree_of(root):
    ps, tree = processes(), {root}
    while True:
        more = {p for p, (parent, session, _) in ps.items() if p not in tree and (parent in tree or session == root)}
        if not more:
            return {p: ps[p][2] for p in tree if p in ps}
        tree |= more


def kill_tree(p):
    known = set(tree_of(p.pid))
    for _ in range(200):
        for pid in known:
            try:
                os.kill(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
        p.poll()
        known = {q for q in known | set(tree_of(p.pid)) if q != p.pid and os.path.exists(f"/proc/{q}")}
        if p.returncode is not None and not known:
            return
        time.sleep(0.05)
    die("bko-holt's processes are still there")


def images():
    d = T + "/boot"
    return {n: hashlib.sha256(read(f"{d}/{n}")).hexdigest() for n in os.listdir(d)
            if n.startswith("initramfs-") and n.endswith(".img")}


def stop_ugrd():
    key, before = read(KEY), images()
    if not key or not before:
        die("no key file or no initramfs in the restored tree")
    if key_copies(key):
        die("the key file has a copy already")
    argv = load_argv("--only", "boot", "--commit")
    with open(G + "/ugrd-load.txt", "w") as out:
        p = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=out, stderr=out, start_new_session=True)
        building = seen = False
        while p.poll() is None:   # (without a copy: until bko-holt has ended)
            if building:
                seen = bool(key_copies(key))
                if seen:
                    break
            elif any(b"ugrd" in c and b"--kver" in c for c in tree_of(p.pid).values()):
                building = True
            time.sleep(0.02)
        stopped = p.poll() is None
        kill_tree(p)
    after_stop = leftovers("after the stop", key)
    kept = images() == before
    second, _ = load("--only", "boot", "--commit")
    after_second = leftovers("after the second run", key)
    result("stop-ugrd", f"left_after_stop={after_stop}", f"left_after_second_run={after_second}", f"image_kept={'yes' if kept else 'no'}",
           f"stopped={'yes' if stopped else 'no'}", f"copy_seen={'yes' if seen else 'no'}", f"second_exit={second}")


# ---- the UKI without a size, and the end

def uki_no_size():
    with open(LAYOUT) as f:
        layout = json.load(f)
    paths = []
    for esp in layout["boot"]["esps"]:
        for f in (esp.get("contents") or {}).get("files") or []:
            if f["path"].lower().startswith("efi/linux/") and f["path"].lower().endswith(".efi"):
                f.pop("size", None)
                paths.append(f["path"])
    if not paths:
        die("the layout has no UKI in EFI/Linux")
    changed = G + "/layout-no-size.json"
    with open(changed, "w") as f:
        json.dump(layout, f)
    control = None
    for name, path in (("true", LAYOUT), ("no-size", changed)):
        status, doc = plan(path)
        if "stages" not in doc:
            die(f"load --json gave no plan (exit {status}): {str(doc)[:300]}")
        lines = [f"{kind}: {x['text']}" for kind in ("problems", "notes") for x in doc[kind]]
        lines = [x for x in lines if "Gentoo" in x or "UKI" in x]
        for x in lines:
            result("uki-line", name, x.replace("\t", " ").replace("\n", " "))
        check = any(any(p in a for p in paths for a in c["argv"]) and any("bytes" in a for a in c["argv"])
                    for c in boot_commands(doc))
        # By the text: the whole plan may have problems of other stages.
        if any(x.startswith("problems: ") and "the dump found no UKI" in x for x in lines):
            said = "refused"
        elif any(x.startswith("notes: ") and " size" in x and any(p in x for p in paths) for x in lines):
            said = "said"
        else:
            said = "silent"
        control = control or said
        if name == "no-size" and control != "silent":
            said = "said of the untouched dump too"
        result("uki-no-size" if name == "no-size" else "uki-true", said, f"exit={status}", f"size_check={'yes' if check else 'no'}")


def finish(no_boot):
    bad = 0
    for s in ("close",) if no_boot else ("boot", "close"):
        status, said = load("--only", s, "--commit")
        result("finish", s, f"exit={status}", "" if status == 0 else said.strip()[-300:].replace("\n", " "))
        bad |= status != 0
    return int(bad)


def main():
    a = argparse.ArgumentParser(description="the stopped-step tests, inside the rescuer VM")
    m = a.add_subparsers(dest="mode", required=True)
    m.add_parser("sweep")
    m.add_parser("stop-token").add_argument("--at", type=int, default=0)
    m.add_parser("stop-ugrd")
    m.add_parser("uki-no-size")
    m.add_parser("finish").add_argument("--no-boot", action="store_true")
    o = a.parse_args()
    check_place()
    log(f"== {o.mode}")
    if o.mode == "sweep":
        sweep()
    elif o.mode == "stop-token":
        stop_token(o.at)
    elif o.mode == "stop-ugrd":
        stop_ugrd()
    elif o.mode == "uki-no-size":
        uki_no_size()
    else:
        return finish(o.no_boot)
    return 0


if __name__ == "__main__":
    sys.exit(main())
