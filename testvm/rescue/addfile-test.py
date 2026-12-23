#!/usr/bin/env python3
"""Proves addfile-backup.sh, the backup tool's backup off Linux (holt-json.md's
open question 23), and both archivers' --add-file, on a Linux test host.

    addfile-test.py RUSTIC_BKO RESTIC_BKO STOCK_RUSTIC STOCK_RESTIC... [--out FILE]

Root, with TMPDIR the reserved RAM directory (cmp-run.sh --reserve).  It
re-runs itself in a private mount namespace (unshare -m), so every mount it
makes goes with it, and removes its directory on a pass.  Python's stdlib
only.

A small system, R, a tmpfs: its root file system's own files (/etc, /var,
a stale /.bko-holt an older backup might have left, a symlink), /home a file
system of its own (given, --fs /home), /scratch another (not given), and,
as a real system has them, /usr (the host's, read-only, so the script finds
sh and awk), /proc, /dev, /run (the dump's headers and system.json, in RAM)
and /work (the archivers, repositories and password file), all mounts not
given.  The script runs chrooted in R with BKO_ADDFILE_ON_LINUX=1, as off
Linux: nothing staged, the archiver walks /.  For each archiver:

  - a backup with --headers (two test headers, 0600) and --system-json
    (0644, a set mtime), --exclude /var/cache/*;
  - restored whole by rustic-bko, restic-bko, and each STOCK one: every
    restore the same tree: the root's own files, /home's, the mount points
    not given empty, /var/cache empty, the stale /.bko-holt's files gone,
    and /.bko-holt/system.json and both headers byte for byte, each with
    its FILE's mode, owner and mtime; /.bko-holt and its luks-headers
    0700, owned as the first file below them, that file's mtime;
  - a second backup finds the first as its parent;
then each tool's `check --read-data` of both repositories; rustic-bko
with --as-path /sub (the files under /sub); a backup with the password on
stdin, through the script (the archiver gets its stdin); the archivers'
own --add-file refusals, each exit 1 and no snapshot saved: a PATH in the
backup, a non-directory on its way, a FILE that is a directory, with
stdin; and the script's refusals: restic-bko --as-path, -x, no --fs /,
--bind, a --system-json on a file system backed up, on Linux without
BKO_ADDFILE_ON_LINUX (exit 2 each), and a mount on a file (exit 1).
"""

import hashlib
import json
import os
import shutil
import stat
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPT = os.path.join(HERE, "addfile-backup.sh")
PASSWORD = b"correct horse"
MTIME = 1796637600  # 2026-12-07 10:00 UTC
said = []


def say(line):
    said.append(line)
    print(line, flush=True)


def run(*cmd, ok=(0,), env=None, input=None):
    p = subprocess.run([str(c) for c in cmd], capture_output=True, env=env, input=input)
    if p.returncode not in ok:
        sys.exit("addfile-test: %s: exit %d: %s%s" % (" ".join(map(str, cmd)), p.returncode,
                                                      p.stdout.decode(errors="replace")[-600:],
                                                      p.stderr.decode(errors="replace")[-1500:]))
    return p


def write(path, data, mode=0o644, uid=0, gid=0, mtime=None):
    with open(path, "wb") as f:
        f.write(data)
    os.chown(path, uid, gid)
    os.chmod(path, mode)
    if mtime is not None:
        os.utime(path, (mtime, mtime))


def tree(top):
    """Every path under TOP: type, and a file's contents' digest."""
    out = {}
    for d, dirs, files in os.walk(top):
        for n in dirs + files:
            p = os.path.join(d, n)
            st = os.lstat(p)
            t = stat.filemode(st.st_mode)[0]
            r = t
            if stat.S_ISREG(st.st_mode):
                with open(p, "rb") as f:
                    r += " " + hashlib.sha256(f.read()).hexdigest()[:16]
            elif stat.S_ISLNK(st.st_mode):
                r += " -> " + os.readlink(p)
            out[os.path.relpath(p, top)] = r
    return out


def meta(p):
    st = os.lstat(p)
    return {"mode": oct(stat.S_IMODE(st.st_mode)), "uid": st.st_uid, "gid": st.st_gid,
            "mtime": int(st.st_mtime)}


def build(base):
    R = os.path.join(base, "root")
    os.mkdir(R)
    run("mount", "-t", "tmpfs", "-o", "size=64m,mode=0755", "oq23-root", R)
    for d in ("etc", "var", "var/cache", "var/lib", "home", "scratch", "usr", "dev", "proc", "run", "work",
              ".bko-holt"):
        os.mkdir(os.path.join(R, d), 0o755)
    write(os.path.join(R, "etc/hostname"), b"lovelace\n")
    write(os.path.join(R, "etc/passwd"), b"root:x:0:0:root:/root:/bin/sh\nm:x:1000:1000::/home/m:/bin/sh\n")
    write(os.path.join(R, "etc/group"), b"root:x:0:\nadm:x:4:\nm:x:1000:\n")
    write(os.path.join(R, "var/lib/state"), b"state\n", 0o600)
    write(os.path.join(R, "var/cache/junk"), b"junk\n")
    write(os.path.join(R, ".bko-holt/system.json"), b"an older backup's\n")
    write(os.path.join(R, ".bko-holt/stray"), b"stray\n")
    # Debian's awk is /usr/bin/awk -> /etc/alternatives/awk -> mawk.
    if os.path.isdir("/etc/alternatives"):
        shutil.copytree("/etc/alternatives", os.path.join(R, "etc/alternatives"), symlinks=True)
    for n in ("bin", "sbin", "lib", "lib64"):
        if os.path.exists("/usr/" + n):
            os.symlink("usr/" + n, os.path.join(R, n))
    run("mount", "-t", "tmpfs", "-o", "size=8m,mode=0755", "oq23-home", os.path.join(R, "home"))
    os.mkdir(os.path.join(R, "home/m"), 0o700)
    os.chown(os.path.join(R, "home/m"), 1000, 1000)
    write(os.path.join(R, "home/m/notes.txt"), b"notes\n", 0o640, 1000, 1000)
    run("mount", "-t", "tmpfs", "-o", "size=8m", "oq23-scratch", os.path.join(R, "scratch"))
    write(os.path.join(R, "scratch/big"), b"not backed up\n")
    run("mount", "--bind", "/usr", os.path.join(R, "usr"))
    run("mount", "-o", "remount,bind,ro", os.path.join(R, "usr"))
    run("mount", "--rbind", "/dev", os.path.join(R, "dev"))
    run("mount", "-t", "proc", "proc", os.path.join(R, "proc"))
    run("mount", "-t", "tmpfs", "-o", "size=8m,mode=0755", "oq23-run", os.path.join(R, "run"))
    os.makedirs(os.path.join(R, "run/bko/h"))
    os.chmod(os.path.join(R, "run/bko"), 0o700)
    os.chmod(os.path.join(R, "run/bko/h"), 0o700)
    write(os.path.join(R, "run/bko/system.json"), b'{"kind":"backotter-system"}\n', 0o644, 0, 4, MTIME)
    write(os.path.join(R, "run/bko/h/luks2-header-a.img"), os.urandom(4096), 0o600, 0, 0, MTIME + 60)
    write(os.path.join(R, "run/bko/h/luks2-header-b.img"), os.urandom(4096), 0o600, 0, 0, MTIME + 120)
    run("mount", "-t", "tmpfs", "-o", "size=512m,mode=0700", "oq23-work", os.path.join(R, "work"))
    return R


def main_inner(rustic, restic, stocks, out):
    base = tempfile.mkdtemp(prefix="oq23-addfile-", dir=os.environ.get("TMPDIR"))
    run("mount", "--make-rprivate", "/")
    R = build(base)
    W = os.path.join(R, "work")
    for src, name in ((rustic, "rustic-bko"), (restic, "restic-bko"), (SCRIPT, "addfile-backup.sh")):
        shutil.copy(src, os.path.join(W, name))
    with open(os.path.join(W, "pw"), "wb") as f:
        f.write(PASSWORD)
    pw = os.path.join(W, "pw")
    os.mkdir(os.path.join(W, "tmp"))
    # Each restorer: its argv before the command, and whether it is a rustic.
    tools = {
        "rustic-bko": ([os.path.join(W, "rustic-bko"), "--no-progress", "--no-cache", "--password-file", pw], True),
        "restic-bko": ([os.path.join(W, "restic-bko"), "--no-cache", "--password-file", pw], False),
    }
    for s in stocks:
        v = run(s, "--version", ok=(0, 1, 2)).stdout.decode()
        if v.startswith("rustic"):
            tools["stock rustic " + v.split()[1]] = ([s, "--no-progress", "--no-cache", "--password-file", pw], True)
        else:
            v = run(s, "version").stdout.decode()
            tools["stock restic " + v.split()[1]] = ([s, "--no-cache", "--password-file", pw], False)
    say("tools: " + ", ".join(sorted(tools)))

    def tool(name, repo, *args):
        t = tools[name][0]
        return run(t[0], "-r", repo, *t[1:], *args)

    def restore(name, repo, dest, snap="latest"):
        if tools[name][1]:
            return tool(name, repo, "restore", "--numeric-id", snap, dest)
        return tool(name, repo, "restore", snap, "--target", dest)

    env = {"PATH": "/usr/sbin:/usr/bin:/sbin:/bin", "BKO_ADDFILE_ON_LINUX": "1", "HOME": "/work",
           "TMPDIR": "/work/tmp"}

    def chroot_backup(kind, repo, *extra, ok=(0,), pw=("--password-file", "/work/pw"), input=None):
        inner = {"rustic": ["/work/rustic-bko", "--no-progress", "--no-cache"],
                 "restic": ["/work/restic-bko", "--no-cache"]}[kind]
        cmd = ["chroot", R, "/bin/sh", "/work/addfile-backup.sh", *extra, "--",
               *inner, "-r", "/work/" + repo, *pw, "backup"]
        return run(*cmd, ok=ok, env=env, input=input)

    def snapshots(kind, repo):
        snaps = json.loads(tool(kind + "-bko", os.path.join(W, repo), "snapshots", "--json").stdout)
        if kind == "rustic":
            snaps = [s for g in snaps for s in g["snapshots"]] if snaps and "snapshots" in snaps[0] else snaps
        return sorted(snaps, key=lambda s: s["time"])

    full = ["--fs", "/", "--fs", "/home", "--headers", "/run/bko/h", "--system-json", "/run/bko/system.json",
            "--exclude", "/var/cache/*"]
    want = None
    for kind in ("rustic", "restic"):
        repo = "repo-" + kind
        tool(kind + "-bko", os.path.join(W, repo), "init")
        p = chroot_backup(kind, repo, *full)
        notes = [l for l in p.stderr.decode().splitlines() if l.startswith("addfile-backup:")]
        say("%s-bko backup: %s" % (kind, "; ".join(n[len("addfile-backup: "):] for n in notes)))
        for name in tools:
            dest = os.path.join(base, "out-%s-%s" % (kind, name.replace(" ", "-")))
            restore(name, os.path.join(W, repo), dest)
            got = tree(dest)
            if want is None:
                want = got
                # tree()'s types are ls -l's: "-" a regular file, "d" a directory.
                for must, what in ((".bko-holt/system.json", "-"), (".bko-holt/luks-headers/luks2-header-a.img", "-"),
                                   (".bko-holt/luks-headers/luks2-header-b.img", "-"), ("home/m/notes.txt", "-"),
                                   ("etc/hostname", "-"), ("var/cache", "d"), ("scratch", "d"), ("usr", "d"),
                                   ("work", "d"), ("run", "d"), ("proc", "d"), ("dev", "d")):
                    if not got.get(must, "").startswith(what):
                        ls = tool(name, os.path.join(W, repo), "ls", "latest").stdout.decode()
                        sys.exit("addfile-test: %s restored by %s: no %s %s (the snapshot has: %s)" % (
                            kind, name, what, must, " ".join(l for l in ls.splitlines() if "bko" in l)))
                for gone in (".bko-holt/stray", "var/cache/junk", "scratch/big", "run/bko", "work/pw", "usr/bin"):
                    if gone in got:
                        sys.exit("addfile-test: %s restored by %s: %s is there" % (kind, name, gone))
                with open(os.path.join(dest, ".bko-holt/system.json"), "rb") as f:
                    if f.read() != b'{"kind":"backotter-system"}\n':
                        sys.exit("addfile-test: /.bko-holt/system.json isn't ours")
            elif got != want:
                d = sorted(k for k in set(got) | set(want) if got.get(k) != want.get(k))
                sys.exit("addfile-test: %s restored by %s differs: %s" % (kind, name, d[:20]))
            m = {p: meta(os.path.join(dest, p)) for p in (".bko-holt", ".bko-holt/luks-headers",
                                                           ".bko-holt/system.json",
                                                           ".bko-holt/luks-headers/luks2-header-a.img",
                                                           ".bko-holt/luks-headers/luks2-header-b.img")}
            wantm = {".bko-holt": {"mode": "0o700", "uid": 0, "gid": 0, "mtime": MTIME + 60},
                     ".bko-holt/luks-headers": {"mode": "0o700", "uid": 0, "gid": 0, "mtime": MTIME + 60},
                     ".bko-holt/system.json": {"mode": "0o644", "uid": 0, "gid": 4, "mtime": MTIME},
                     ".bko-holt/luks-headers/luks2-header-a.img": {"mode": "0o600", "uid": 0, "gid": 0,
                                                                    "mtime": MTIME + 60},
                     ".bko-holt/luks-headers/luks2-header-b.img": {"mode": "0o600", "uid": 0, "gid": 0,
                                                                    "mtime": MTIME + 120}}
            if m != wantm:
                sys.exit("addfile-test: %s restored by %s: metadata %s, want %s" % (kind, name, m, wantm))
            if meta(os.path.join(dest, "home/m/notes.txt")) != {"mode": "0o640", "uid": 1000, "gid": 1000,
                                                               "mtime": meta(os.path.join(R, "home/m/notes.txt"))["mtime"]}:
                sys.exit("addfile-test: %s restored by %s: home/m/notes.txt's metadata" % (kind, name))
            say("  restored by %s: %d paths, the added files byte for byte with their metadata" % (name, len(got)))
            shutil.rmtree(dest)
        # A second backup finds the first as its parent.
        chroot_backup(kind, repo, *full)
        snaps = snapshots(kind, repo)
        if len(snaps) != 2 or snaps[1].get("parent") != snaps[0]["id"] or snaps[1]["paths"] != ["/"]:
            sys.exit("addfile-test: %s's second backup: parent %s, paths %s" % (
                kind, snaps[-1].get("parent"), snaps[-1].get("paths")))
        say("%s-bko: a second backup's parent is the first (paths [\"/\"])" % kind)

    # Each tool reads both repositories whole: stock ones too.
    for name in sorted(tools):
        for repo in ("repo-rustic", "repo-restic"):
            tool(name, os.path.join(W, repo), "check", "--read-data")
    say("check --read-data of both repositories: PASS by " + ", ".join(sorted(tools)))

    # rustic-bko --as-path /sub: the added files under /sub.
    chroot_backup("rustic", "repo-rustic", *full, "--as-path", "/sub")
    dest = os.path.join(base, "out-sub")
    restore("rustic-bko", os.path.join(W, "repo-rustic"), dest)
    top = sorted(os.listdir(dest))
    if top != ["sub"] or tree(os.path.join(dest, "sub")) != want:
        sys.exit("addfile-test: --as-path /sub: top %s" % top)
    say("rustic-bko --as-path /sub: the tree under /sub, its /.bko-holt too")

    # The archiver gets the script's stdin: restic-bko reads its password
    # there (no --password-file); sh would give it /dev/null otherwise.
    n = len(snapshots("restic", "repo-restic"))
    chroot_backup("restic", "repo-restic", *full, pw=(), input=PASSWORD + b"\n")
    if len(snapshots("restic", "repo-restic")) != n + 1:
        sys.exit("addfile-test: the backup with the password on stdin saved no snapshot")
    say("restic-bko, its password on the script's stdin: a snapshot saved")

    # The archivers' own refusals, run as the backup tool runs them: exit
    # 1, and no snapshot saved.  A backup of /etc, so nothing else is read.
    for kind in ("rustic", "restic"):
        repo = os.path.join("/work", "repo-" + kind)
        before = len(snapshots(kind, "repo-" + kind))
        base_cmd = {"rustic": ["/work/rustic-bko", "--no-progress", "--no-cache"],
                    "restic": ["/work/restic-bko", "--no-cache"]}[kind] + [
            "-r", repo, "--password-file", "/work/pw", "backup"]
        cases = [("a PATH in the backup", ["--add-file", "/etc/hostname=/run/bko/system.json", "/etc"],
                  "in the backup already"),
                 ("a non-directory on its way", ["--add-file", "/etc/hostname/x=/run/bko/system.json", "/etc"],
                  "isn't a directory" if kind == "rustic" else "not added"),
                 ("a FILE that is a directory", ["--add-file", "/etc/new=/run/bko/h", "/etc"],
                  "isn't a regular file")]
        if kind == "rustic":
            # Named /in, so PATH is below the snapshot's path and the
            # refusal is stdin's own.
            cases.append(("stdin", ["--stdin-filename", "/in", "--add-file", "/in/new=/run/bko/system.json", "-"],
                          "not stdin"))
        else:
            cases.append(("stdin", ["--stdin", "--add-file", "/new=/run/bko/system.json"], "--stdin"))
        for what, args, want in cases:
            p = run("chroot", R, *base_cmd, *args, ok=(1,), env=env, input=b"data")
            err = p.stderr.decode(errors="replace")
            if want not in err:
                sys.exit("addfile-test: %s-bko, %s: exit 1 but not %r: %s" % (kind, what, want, err[-800:]))
            say("%s-bko refused (exit 1): %s" % (kind, what))
        if len(snapshots(kind, "repo-" + kind)) != before:
            sys.exit("addfile-test: %s-bko saved a snapshot it refused" % kind)
        say("%s-bko: no snapshot saved by a refusal" % kind)

    # Refusals.
    for what, extra in (("restic-bko --as-path", ("restic", "--as-path", "/sub")),
                        ("--system-json on a file system backed up",
                         ("rustic", "--system-json", "/etc/hostname")),
                        ("-x", ("rustic", "--", "-x")),
                        ("no --fs /", ("rustic", "--fs", "/home")),
                        ("--bind", ("rustic", "--bind", "/x", "/"))):
        kind, rest = extra[0], list(extra[1:])
        if rest[:1] == ["--"]:
            p = run("chroot", R, "/bin/sh", "/work/addfile-backup.sh", "--fs", "/", "--",
                    "/work/rustic-bko", "-r", "/work/repo-rustic", "--password-file", "/work/pw", "backup", "-x",
                    ok=(2,), env={"PATH": "/usr/sbin:/usr/bin:/sbin:/bin", "BKO_ADDFILE_ON_LINUX": "1"})
        elif rest[0] == "--fs":
            p = chroot_backup(kind, "repo-" + kind, *rest, ok=(2,))
        else:
            p = chroot_backup(kind, "repo-" + kind, "--fs", "/", *rest, ok=(2,))
        say("refused (exit 2): %s: %s" % (what, p.stderr.decode().strip().splitlines()[-1]))
    p = run("chroot", R, "/bin/sh", "/work/addfile-backup.sh", "--fs", "/", "--", "/work/rustic-bko", "backup",
            ok=(2,), env={"PATH": "/usr/sbin:/usr/bin:/sbin:/bin"})
    say("refused (exit 2): on Linux without BKO_ADDFILE_ON_LINUX: " + p.stderr.decode().strip().splitlines()[-1])
    # A mount on a file, not given (as illumos' lofs can mount one): the
    # file under it can't be read off Linux.
    bound = os.path.join(R, "etc/bound")
    write(bound, b"under the mount\n")
    run("mount", "--bind", os.path.join(R, "etc/hostname"), bound)
    p = chroot_backup("rustic", "repo-rustic", "--fs", "/", ok=(1,))
    run("umount", bound)
    os.unlink(bound)
    if "on a file" not in p.stderr.decode():
        sys.exit("addfile-test: a mount on a file: " + p.stderr.decode())
    say("refused (exit 1): a mount on a file: " + p.stderr.decode().strip().splitlines()[-1])

    # The mounts are this namespace's own and go with it; a busy one (no
    # process holds it, by fuser) is detached lazily.
    if subprocess.run(["umount", "-R", R], capture_output=True).returncode != 0:
        run("umount", "-R", "-l", R)
    shutil.rmtree(base)
    say("PASS")
    if out:
        with open(out, "w") as f:
            f.write("\n".join(said) + "\n")


def main():
    args = sys.argv[1:]
    out = None
    if "--out" in args:
        i = args.index("--out")
        out = args[i + 1]
        del args[i:i + 2]
    if len(args) < 2:
        sys.exit(__doc__)
    if os.geteuid() != 0:
        sys.exit("addfile-test: needs root")
    if os.environ.get("OQ23_INNER") != "1":
        env = dict(os.environ, OQ23_INNER="1")
        rc = subprocess.call(["unshare", "-m", "--propagation", "private", sys.executable,
                              os.path.abspath(__file__), *sys.argv[1:]], env=env)
        sys.exit(rc)
    args = [os.path.abspath(a) for a in args]
    main_inner(args[0], args[1], args[2:], out)


if __name__ == "__main__":
    main()
