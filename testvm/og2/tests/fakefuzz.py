"""A fake `cargo` (cargo +TOOLCHAIN fuzz build|run|cmin) printing libFuzzer-style output and writing
crash-/timeout-/oom- artifacts, and a fake `og2-replay seeds`, for test_og2_fuzz.py: og2-fuzz runs
them as it would the real ones (no nightly, no libFuzzer, no host).

Scenarios by target name: parttable a clean run with two new units; json a panic (crash- artifact);
probe known-hits.tsv from the hook (2 rows), or under -fork two crashes of one panic and a known
panic (FAKE_PROBE: the same hook hits, then the job ends at a crash: "mem-file" the oracle's, "known" a
known panic the hook missed, "gpt" another panic, "gpt-mem-file" that panic until sites.tsv names it, then the
oracle's); script what FAKE_BUGS says (script()); time a timeout- artifact; lzma a build failure; layout an oom- artifact.  Every call is
logged (argv, cwd, a few env vars) as JSON lines to FAKE_CARGO_LOG.  A rerun (a file, not a dir,
as the corpus) prints the report an artifact holds after its REPORT: prefix and exits 1.
"""

import hashlib
import json
import os
import sys
import time

PANIC = """thread '<unnamed>' panicked at /w/og2-wt/holt/src/json.rs:541:9:
index out of bounds: the len is 3 but the index is 7
stack backtrace:
   0: rust_begin_unwind
   1: bko_holt::json::parse_value
             at /w/og2-wt/holt/src/json.rs:541:9
   2: bko_holt::json::parse
             at /w/og2-wt/holt/src/json.rs:483:5
==12== ERROR: libFuzzer: deadly signal
"""
PROBE_PANIC = PANIC.replace("json.rs", "probe/gpt.rs").replace("parse_value", "read_gpt").replace("json::", "probe::gpt::")
KNOWN_PANIC = """thread '<unnamed>' panicked at /w/og2-wt/holt/src/probe/ext.rs:3:5:
attempt to multiply with overflow
==13== ERROR: libFuzzer: deadly signal
"""
MEMFILE = """thread '<unnamed>' panicked at /w/og2-wt/testvm/og2/targets/src/lib.rs:83:9:
OG2-FINDING oracle=mem-file path=pbc class=differs module=probe: MemSource and FileSource differ
==16== ERROR: libFuzzer: deadly signal
"""
TIMEOUT = """==14== ERROR: libFuzzer: timeout after 30 seconds
SUMMARY: libFuzzer: timeout
"""
OOM = """==15== ERROR: libFuzzer: out-of-memory (malloc(4294967296))
SUMMARY: libFuzzer: out-of-memory
"""


def sha1(b):
    return hashlib.sha1(b).hexdigest()


def art(prefix, kind, report, salt=b""):
    body = b"REPORT:" + report.encode() + salt
    p = f"{prefix}{kind}-{sha1(body)}"
    with open(p, "wb") as f:
        f.write(body)
    print(f"artifact_prefix='{prefix}'; Test unit written to {p}")
    return p


def count(dirs):
    return sum(len([n for n in os.listdir(d) if os.path.isfile(os.path.join(d, n))]) for d in dirs if os.path.isdir(d))


def panic(fn, file="json.rs", line=541, msg="index out of bounds: the len is 3 but the index is 7"):
    """A panic report in FN at holt/src/FILE:LINE."""
    return (PANIC.replace("json.rs:541", f"{file}:{line}").replace("parse_value", fn)
            .replace("index out of bounds: the len is 3 but the index is 7", msg))


def bug(name, report, site=None, **kw):
    """One of FAKE_BUGS: NAME its KEY, SITE its SITE (its KEY by default)."""
    return dict({"key": name, "site": site or name, "place": f"holt/src/{name}.rs:1:1", "report": report}, **kw)


def recorded(job, b):
    """og2-targets' hook (sites.rs): sites.tsv names B, counted; else site.tsv says what is about to abort."""
    try:
        with open(os.path.join(job, "sites.tsv")) as f:
            rows = [ln.split("\t")[0] for ln in f]
    except OSError:
        rows = []
    hit = next((k for k in (b["key"], b["site"]) if k in rows), None)
    if hit:
        with open(os.path.join(job, "site-hits.tsv"), "a") as f:
            f.write(f"4\t{hit}\n")
        return True
    with open(os.path.join(job, "site.tsv"), "w") as f:
        f.write(f"{b['key']}\t{b['site']}\t{b['place']}\n")
    return False


def script(prefix, pos):
    """A run over FAKE_BUGS (bug()): a corpus or seed file that holds a REPORT crashes before INITED; then the
    bugs in turn: each ends the run unless the hook has it recorded (never with "abort": no hook survives those;
    "kind" names the artifact).  "endless": one whose place is new in every run.  "touch": a file made then.
    "sleep": the run goes on until a SIGINT, or that many seconds.  "exit": it ends so, no artifact."""
    job = os.environ["OG2_JOB_DIR"]
    for d in pos:
        for n in sorted(os.listdir(d)):
            with open(os.path.join(d, n), "rb") as f:
                b = f.read()
            if b.startswith(b"REPORT:"):
                with open(f"{prefix}crash-{sha1(b)}", "wb") as f:
                    f.write(b)
                sys.stdout.write(b[7:].decode())
                return 77
    print(f"#2\tINITED cov: 100 ft: 120 corp: {count(pos)}/128b exec/s: 0 rss: 30Mb", flush=True)
    for b in json.loads(os.environ.get("FAKE_BUGS") or "[]"):
        if b.get("touch"):
            open(b["touch"], "a").close()
            continue
        if b.get("sleep"):
            try:
                time.sleep(b["sleep"])
            except KeyboardInterrupt:
                print("==1== libFuzzer: run interrupted; exiting")
                return 72
            continue
        if b.get("exit"):
            print("error: something else")
            return b["exit"]
        if b.get("endless"):
            n = len(os.listdir(os.path.join(job, "tmp")))
            open(os.path.join(job, "tmp", f"n{n}"), "w").close()
            b = bug(f"e{n}", panic(f"fn_{chr(97 + n // 26)}{chr(97 + n % 26)}", line=n + 1))
        if not b.get("abort") and recorded(job, b):
            continue
        units = sorted(os.listdir(pos[0]))
        art(prefix, b.get("kind", "crash"), b["report"], os.urandom(4))
        sys.stdout.write(b["report"])
        print(f"MS: 1 ChangeBit-; base unit: {units[0] if units else '0' * 40}")
        return 77
    print("#5000\tDONE   cov: 150 ft: 300 corp: 5/2Kb lim: 4096 exec/s: 1000 rss: 40Mb")
    print("Done 5000 runs in 5 second(s)\nstat::number_of_executed_units: 5000")
    return 0


def run(target, pos, flags):
    if pos and os.path.isfile(pos[0]):                 # a rerun of one input
        with open(pos[0], "rb") as f:
            b = f.read()
        if b.startswith(b"REPORT:"):
            sys.stdout.write(b[7:].decode(errors="replace"))
            return 1
        print(f"Running: {pos[0]}\nExecuted {pos[0]} in 1 ms")
        return 0
    if "-merge=1" in flags:
        dst, srcs = pos[0], pos[1:]
        for s in srcs:
            for n in os.listdir(s):
                with open(os.path.join(s, n), "rb") as f, open(os.path.join(dst, n), "wb") as g:
                    g.write(f.read())
        return 0
    prefix = flags.get("-artifact_prefix", "./")
    fork = "-fork" in flags
    corpus = pos[0]
    print("INFO: Running with entropic power schedule (0xFF, 100).")
    print(f"INFO: seed corpus: files: {count(pos)} min: 1b max: 64b total: 128b rss: 30Mb")
    if fork:
        print(f"INFO: -fork={flags['-fork']}: fuzzing in separate process(s)")
    elif target == "script":
        return script(prefix, pos)
    else:
        print(f"#2\tINITED cov: 100 ft: 120 corp: {count(pos)}/128b exec/s: 0 rss: 30Mb")
    if target == "parttable":
        for i in range(2):
            b = f"new unit {i}".encode()
            with open(os.path.join(corpus, sha1(b)), "wb") as f:
                f.write(b)
            print(f"#{10 + i}\tNEW    cov: {120 + 15 * i} ft: {140 + i} corp: {3 + i}/140b lim: 4 exec/s: 0 rss: 31Mb L: 6/6 MS: 1 ChangeBit-")
        print("#5000\tDONE   cov: 150 ft: 300 corp: 5/2Kb lim: 4096 exec/s: 1000 rss: 40Mb")
        print("Done 5000 runs in 5 second(s)")
        print("stat::number_of_executed_units: 5000\nstat::average_exec_per_sec:     1000\n"
              "stat::new_units_added:          2\nstat::slowest_unit_time_sec:    0\nstat::peak_rss_mb:              40")
        return 0
    if target == "json":
        art(prefix, "crash", PANIC)
        sys.stdout.write(PANIC)
        print("SUMMARY: libFuzzer: deadly signal")
        return 77
    if target == "probe" and fork:
        art(prefix, "crash", KNOWN_PANIC)
        art(prefix, "crash", PROBE_PANIC, b"a")
        art(prefix, "crash", PROBE_PANIC, b"b")
        print("#100: cov: 200 ft: 210 corp: 3 exec/s 10 oom/timeout/crash: 0/0/3 time: 5s job: 2 dft_time: 0")
        print("#300: cov: 230 ft: 260 corp: 4 exec/s 10 oom/timeout/crash: 0/0/3 time: 9s job: 3 dft_time: 0")
        print("INFO: fuzzed for 9 seconds, wrapping up soon\nINFO: exiting: 0 time: 10s")
        print("Done 300 runs in 10 second(s)")
        return 0
    if target == "probe":
        job = os.environ["OG2_JOB_DIR"]
        os.makedirs(os.path.join(job, "known"), exist_ok=True)
        with open(os.path.join(job, "known", "probe-0-aa.bin"), "wb") as f:
            f.write(b"x")
        with open(os.path.join(job, "known-hits.tsv"), "w") as f:
            f.write("# count\tplace\tmessage\tfirst input (in the job dir)\n"
                    "7\tholt/src/probe/ext.rs: .set(...)\tattempt to multiply with overflow\tknown/probe-0-aa.bin\n"
                    "3\tholt/src/probe/xfs.rs: .set(...)\tattempt to multiply with overflow\tknown/probe-4-bb.bin\n")
        with open(os.path.join(job, "weak.tsv"), "w") as f:
            f.write("probe\tother\tan uncoded refusal\n")
        what = os.environ.get("FAKE_PROBE")
        if what in ("gpt", "gpt-mem-file"):
            what = "gpt" if not recorded(job, bug("gpt", "")) else what[4:]
        end = {"mem-file": MEMFILE, "known": KNOWN_PANIC, "gpt": PROBE_PANIC}.get(what)
        if end:
            art(prefix, "crash", end)
            sys.stdout.write(end)
            return 77
        print("#900\tDONE   cov: 300 ft: 310 corp: 9/1Kb lim: 4096 exec/s: 100 rss: 50Mb")
        print("Done 900 runs in 9 second(s)")
        return 0
    if target == "time":
        art(prefix, "timeout", TIMEOUT)
        sys.stdout.write(TIMEOUT)
        return 70
    if target == "layout":
        art(prefix, "oom", OOM)
        sys.stdout.write(OOM)
        return 77
    print("Done 1 runs in 1 second(s)")
    return 0


def main():
    a = sys.argv[1:]
    log = os.environ.get("FAKE_CARGO_LOG")
    if log:
        with open(log, "a") as f:
            f.write(json.dumps({"argv": a, "cwd": os.getcwd(), "env": {k: os.environ.get(k) for k in (
                "CARGO_NET_OFFLINE", "CARGO_TARGET_DIR", "OG2_JOB_DIR", "OG2_REPO", "RUST_BACKTRACE", "RUSTUP_TOOLCHAIN")}}) + "\n")
    if not a or not a[0].startswith("+") or a[1:2] != ["fuzz"]:
        print("fake cargo: only cargo +TOOLCHAIN fuzz ...", file=sys.stderr)
        return 2
    sub, rest = a[2], a[3:]
    if "--" in rest:
        i = rest.index("--")
        rest, lf = rest[:i], rest[i + 1:]
    else:
        lf = []
    pos = [x for x in rest if not x.startswith("-")]
    fd = rest[rest.index("--fuzz-dir") + 1] if "--fuzz-dir" in rest else None
    pos = [x for x in pos if x != fd]
    flags = {}
    for x in lf:
        k, _, v = x.partition("=")
        flags[k] = v
    if sub == "build":
        if pos and pos[0] == "lzma":
            print("error: could not compile `og2-fuzz-holt` (bin \"lzma\") due to 1 previous error")
            return 101
        print("    Finished `release` profile [optimized + debuginfo] target(s) in 0.10s")
        return 0
    if sub == "run":
        return run(pos[0], pos[1:], flags)
    if sub == "cmin":
        print(f"fake cmin of {pos[1:]}")
        return 0
    print(f"fake cargo: fuzz {sub}?", file=sys.stderr)
    return 2


REPLAY = """import os, sys
a = sys.argv[1:]
if a[:1] == ["seeds"]:
    os.makedirs(a[2], exist_ok=True)
    open(os.path.join(a[2], "seed-small"), "wb").write(b"seed")
    open(os.path.join(a[2], "seed-big"), "wb").write(b"x" * (2 << 20))
    print("2 seeds for %s in %s" % (a[1], a[2]))
    sys.exit(0)
sys.exit(2)
"""


def install(bindir):
    """bindir/cargo (this file) and bindir/og2-replay (REPLAY): (cargo, og2-replay)."""
    os.makedirs(bindir, exist_ok=True)
    cargo = os.path.join(bindir, "cargo")
    with open(__file__, encoding="utf-8") as f:
        body = f.read()
    with open(cargo, "w", encoding="utf-8") as f:
        f.write(f"#!{sys.executable}\n" + body)
    rp = os.path.join(bindir, "og2-replay")
    with open(rp, "w", encoding="utf-8") as f:
        f.write(f"#!{sys.executable}\n" + REPLAY)
    for p in (cargo, rp):
        os.chmod(p, 0o755)
    return cargo, rp


if __name__ == "__main__":
    sys.exit(main())
