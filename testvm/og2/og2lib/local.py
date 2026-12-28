"""Local builds for `og2 regress` and `og2 replay` (ottergrind2.md §5.4, §5.6): an overlaid copy of a
tree, og2-targets' `og2-replay` built in it on stable (STABLE, §7.2: stable_env()), holt's and
rescue's tests, offline.

One process at a time has a tree's copy: copy_of() takes OG2_LOCAL/copy-KEY.lock and keeps it until
the process ends, since a fresh copy replaces the one another may be building or testing in (two
fixers replaying the checkout at once, smoke 0); the second waits, and says so on stderr.

The base dir is OG2_LOCAL (default ~/backotter-work/og2-local, as plants/check-local.sh).  A tree
that holds the overlay already (og2-wt, a plant copy) is used as it is; any other tree (the
checkout) is copied first, by overlay/apply.sh --from TREE, to OG2_LOCAL/copy-KEY (KEY: the
tree's path hashed): the overlay never reaches the tree.  Cargo builds in OG2_LOCAL/target-KEY
(og2-replay) and OG2_LOCAL/test-KEY (the crates' tests), never in the tree: a run in the
checkout writes no target/ there.  Nothing here uses the network (--offline).

Runner: the one place commands run (tests give a fake).  cmd(argv, cwd, env, timeout) -> (rc,
output: stdout and stderr together).
"""

import fcntl
import glob
import os
import shutil
import subprocess
import sys

from . import OG2_DIR, Og2Error, expand, sha256_hex

STABLE = "1.95.0"                         # §7.2: every stable og2 build (og2-fuzz, plants/check-local.sh too)
# Rust issue 164297: Rust before 1.100.0 can silently make wrong code.  This flag stops it.
# Every build of ours gets it, whatever its Rust; when it may go: docs/rust-fault-164297.md.
UNROLL_FIX = "-C llvm-args=-unroll-runtime=false"
BUILD_TIMEOUT_S = 3600
RUN_TIMEOUT_S = 300


def local_dir():
    return expand(os.environ.get("OG2_LOCAL") or "~/backotter-work/og2-local")


def key_of(tree):
    return sha256_hex(os.path.realpath(tree))[:10]


def cargo_bin():
    """Where rustup's cargo is."""
    return os.path.expanduser(os.environ.get("OG2_CARGO_BIN") or "~/.cargo/bin")


def stable_env():
    """The environment that pins a cargo call to STABLE (§7.2): a build host's default is another version.  A
    controller without it builds on its own stable (§15); a host job (og2-host sets OG2_JOB) without it is refused.
    Looked for here, not left to rustup, which would fetch a missing toolchain.  PATH puts rustup's cargo first: a
    job's PATH (ssh's) finds Debian's in /usr/bin, which knows no RUSTUP_TOOLCHAIN (seen 2026-12-22: 1.96.0)."""
    home = os.environ.get("RUSTUP_HOME") or "~/.rustup"
    if glob.glob(os.path.join(glob.escape(expand(home)), "toolchains", STABLE + "-*")):
        env = {"RUSTUP_TOOLCHAIN": STABLE}
        if os.path.isfile(os.path.join(cargo_bin(), "cargo")):
            env["PATH"] = cargo_bin() + os.pathsep + os.environ.get("PATH", "/usr/bin:/bin")
        return env
    if os.environ.get("OG2_JOB"):
        raise Og2Error(f"no Rust {STABLE} toolchain on this host (§7.2; og2 host-check's `stable`)")
    return {}


class Runner:
    def __init__(self, timeout=None):
        self.timeout = timeout

    def cmd(self, argv, cwd=None, env=None, timeout=None):
        full = dict(os.environ, **(env or {}))
        if "RUSTFLAGS" in (env or {}):
            full.pop("CARGO_ENCODED_RUSTFLAGS", None)   # (cargo would take it instead of RUSTFLAGS)
        try:
            r = subprocess.run(argv, cwd=cwd, env=full, stdout=subprocess.PIPE,
                               stderr=subprocess.STDOUT, stdin=subprocess.DEVNULL,
                               timeout=timeout or self.timeout or RUN_TIMEOUT_S)
        except FileNotFoundError as e:
            return 127, f"{argv[0]}: {e}"
        except subprocess.TimeoutExpired as e:
            out = e.output.decode(errors="replace") if isinstance(e.output, bytes) else (e.output or "")
            return 124, out + f"\n(timed out after {e.timeout:g} s)"
        return r.returncode, r.stdout.decode(errors="replace")


def overlaid(tree):
    """True when TREE holds the overlay (og2-wt, a plant copy)."""
    for crate in ("holt", "rescue"):
        try:
            with open(os.path.join(tree, crate, "src", "lib.rs"), encoding="utf-8", errors="replace") as f:
                if "OG2-OVERLAY" in f.read():
                    return True
        except OSError:
            pass
    return False


_HELD = {}                                # copy dir -> its lock's fd, until this process ends


def hold(dest):
    """DEST (a copy-KEY dir) is this process's until it ends (its children do not inherit the lock)."""
    if dest in _HELD:
        return
    fd = os.open(dest + ".lock", os.O_RDWR | os.O_CREAT, 0o644)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError:
        print(f"og2: {dest}: another og2 is using this copy: waiting until it ends", file=sys.stderr, flush=True)
        fcntl.flock(fd, fcntl.LOCK_EX)
    _HELD[dest] = fd


def copy_of(tree, runner, base=None):
    """An overlaid copy of TREE: TREE itself when overlaid, else a fresh OG2_LOCAL/copy-KEY."""
    if overlaid(tree):
        return tree
    base = base or local_dir()
    dest = os.path.join(base, f"copy-{key_of(tree)}")
    os.makedirs(base, exist_ok=True)
    hold(dest)
    shutil.rmtree(dest, ignore_errors=True)
    rc, out = runner.cmd(["sh", os.path.join(OG2_DIR, "overlay", "apply.sh"), "--from", tree, dest],
                         timeout=BUILD_TIMEOUT_S)
    if rc:
        raise Og2Error(f"overlay/apply.sh --from {tree} {dest}: exit {rc}: {out.strip()[-300:]}")
    return dest


# og2-replay's build: checks and panics as a debug build has them, line numbers for its backtraces, no
# incremental state and no variables' debuginfo (written to a host's SSD for each copy, read by nothing).
LEAN = {"CARGO_INCREMENTAL": "0", "CARGO_PROFILE_DEV_DEBUG": "line-tables-only"}


def replay_bin(tree, runner, base=None):
    """og2-replay built (--features overlay, offline, on STABLE) in an overlaid copy of TREE: (bin, copy)."""
    base = base or local_dir()
    copy = copy_of(tree, runner, base)
    td = os.path.join(base, f"target-{key_of(copy)}")
    rc, out = runner.cmd(["cargo", "build", "--offline", "--quiet", "--features", "overlay", "--manifest-path",
                          os.path.join(copy, "testvm", "og2", "targets", "Cargo.toml"), "--bin", "og2-replay"],
                         env={"CARGO_TARGET_DIR": td, **LEAN, **stable_env()}, timeout=BUILD_TIMEOUT_S)
    if rc:
        raise Og2Error(f"og2-replay did not build in {copy}: {out.strip()[-600:]}")
    return os.path.join(td, "debug", "og2-replay"), copy


def run_input(binp, target, path, runner):
    """One input through TARGET's body (og2-replay run, a process of its own: a stack overflow
    ends only it), with a backtrace: ("pass" | "fail" | "error", output)."""
    rc, out = runner.cmd([binp, "run", target, path], env={"RUST_BACKTRACE": "1"})
    if rc == 0:
        return "pass", out
    if rc == 2 or rc == 127:
        return "error", out
    return "fail", out


def cargo_test(tree, crate, where, name, runner, base=None):
    """A crate's regression test: WHERE "test" (CRATE/tests/og2_regress.rs) or "lib" (a module's
    og2_regress tests; NAME its path in the crate), one test by --exact.  ("pass" | "fail" |
    "error", output)."""
    base = base or local_dir()
    td = os.path.join(base, f"test-{key_of(tree)}")
    man = os.path.join(tree, crate, "Cargo.toml")
    argv = ["cargo", "test", "--offline"]
    if os.path.isfile(os.path.join(tree, crate, "Cargo.lock")):
        argv.append("--locked")
    argv += ["--manifest-path", man] + (["--test", "og2_regress"] if where == "test" else ["--lib"])
    argv += ["--", "--exact", name]
    rc, out = runner.cmd(argv, env={"CARGO_TARGET_DIR": td, "RUST_BACKTRACE": "1", **stable_env()},
                         timeout=BUILD_TIMEOUT_S)
    ran = " 1 passed" in out or " 1 failed" in out
    if rc == 0 and ran:
        return "pass", out
    if rc != 0 and ran and "test result: FAILED" in out:
        return "fail", out
    if rc != 0 and ("error: test failed" in out or "process didn't exit successfully" in out) \
            and "could not compile" not in out:
        return "fail", out               # the test binary died (a stack overflow, an abort)
    return "error", out + ("\n(the test did not run: no such test?)" if rc == 0 else "")


def tail(text, n=20):
    return "\n".join((text or "").rstrip("\n").splitlines()[-n:])
