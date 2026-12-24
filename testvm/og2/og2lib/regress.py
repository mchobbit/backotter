"""`og2 regress SIG` (ottergrind2.md §5.4, §5.6): a finding's failing regression test, written
before its fixer starts and checked to fail on the head.  This step (OG2-11a) does S1's kinds:
a crash or oracle finding of a fuzz target (its first target, holt.T or rescue.T).

What it writes, in TREE (the checkout by default; a plant copy for og2's proofs):
  fixture   CRATE/tests/fixtures/og2/TARGET/SIG.bin: the minimized input (findings/SIG/min/), else
            the raw one (findings/SIG/input/).  `og2 replay` runs it through og2-replay (§5.4's
            "any fuzz target" row); holt's go under holt/tests (gate:holt only), rescue's under
            rescue/tests (gate:rescue only, from the commit that has it).
  test      where regress-calls.tsv (or the `text` arms it derives) has a call for the target and
            the input's arm:
              pub      CRATE/tests/og2_regress.rs, one #[test] og2_SIG reading the fixture
              lib:FILE a #[cfg(test)] mod og2_regress at FILE's end (a pub(crate) or private
                       parser: the module's own tests, committed with the fix)
            none, or a crash only a fuzz build shows (fuzz.detected: ASan's memory errors, a leak, an
            OOM, a timeout): the fixture is the regression test, a cargo test could not fail.
Then the check: the fixture through og2-replay and the test by `cargo test --exact` (og2lib/
local.py: an overlaid copy for og2-replay, cargo's target dirs outside the tree), each must fail.
A SIG that only a fuzz build shows (fuzz_only) is checked in it (`og2-fuzz rerun`) where the nightly
is; elsewhere it is not checked, and `needs` says "fuzz".
findings/SIG/regress.json records it ({sig, target, crate, arm, fixture, test, results, fails}),
findings/SIG/regress.log the failing output's last lines.  A plant's SIG (§10) is written only
into a plant copy, never the checkout, and recorded in its prove store.
"""

import os
import re
import shutil
import subprocess

from . import OG2_DIR, Og2Error, findings, read_json, utc_now, write_json
from . import local as LC
from . import wt as WT

CALLS = os.path.join(OG2_DIR, "regress-calls.tsv")
TEXT_RS = os.path.join(OG2_DIR, "targets", "src", "holt", "text.rs")
FUZZ_API = os.path.join(OG2_DIR, "overlay", "holt", "fuzz_api.rs")
S1_KINDS = ("crash", "oracle")
LOG_LINES = 80

HEAD = """//! OtterGrind2's regression tests (docs/design/ottergrind2.md §5.4): one
//! `#[test]` per finding SIG, written by `og2 regress SIG`, reading its
//! input from tests/fixtures/og2/TARGET/SIG.bin.  Each failed on the head it
//! was written on; its fix makes it pass.  `og2 replay` runs them.

fn og2_fixture(target: &str, sig: &str) -> Vec<u8> {
    let p = format!("{}/tests/fixtures/og2/{target}/{sig}.bin", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}
"""

MOD_OPEN = """
// OtterGrind2's regression tests for this module's private parsers (docs/design/ottergrind2.md
// §5.4), written by `og2 regress SIG`; each reads tests/fixtures/og2/TARGET/SIG.bin.
#[cfg(test)]
mod og2_regress {
"""


# --- calls ---------------------------------------------------------------------------------------

def text_arms(path=None):
    """The `text` target's arm names in ARMS order (append only: the first byte % len picks)."""
    try:
        with open(path or TEXT_RS, encoding="utf-8") as f:
            src = f.read()
    except OSError:
        return []
    i = src.find("pub const ARMS")
    return re.findall(r'(?m)^    \("([^"]+)", \|', src[i:]) if i >= 0 else []


def _fuzz_api_calls(path=None):
    """{shim name: crate path} of fuzz_api.rs's one-call shims (`dbg(crate::X::y(text))`)."""
    try:
        with open(path or FUZZ_API, encoding="utf-8") as f:
            src = f.read()
    except OSError:
        return {}
    out = {}
    for m in re.finditer(r"pub fn (\w+)\((\w+): &str\) -> String \{\s*dbg\((crate::[\w:]+)\(\2\)\)\s*\}", src):
        out[m.group(1)] = m.group(3)
    return out


def _module_file(crate, path):
    """CRATE/src/a/b.rs of crate::a::b::f."""
    mods = [m for m in path.split("::")[1:-1] if not m[:1].isupper()]      # a type's fn: its module
    return f"{crate}/src/{'/'.join(mods) or 'lib'}.rs"


def derived_calls(text_rs=None, fuzz_api=None):
    """{("text", arm): (where, call)} for the `text` target's simple arms: a pub parser called on
    the text, or an overlay arm over one fuzz_api shim (its crate path, in its module's tests)."""
    try:
        with open(text_rs or TEXT_RS, encoding="utf-8") as f:
            src = f.read()
    except OSError:
        return {}
    out = {}
    for m in re.finditer(r'(?m)^    \("([^"]+)", \|t, _b\| d\((bko_holt::[\w:]+)\(t\)(?:\.compact\(\))?\)\),$', src):
        out[("text", m.group(1))] = ("pub", f"let _ = format!(\"{{:?}}\", {m.group(2)}(&t));")
    shims = _fuzz_api_calls(fuzz_api)
    for m in re.finditer(r'(?ms)^    \("([^"]+\*)", \|t, _b\| overlay\(t, \|t\| \{\s*#\[cfg\(feature = "overlay"\)\]\s*'
                         r'd\(bko_holt::fuzz_api::(\w+)\(t\)\);\s*let _ = t;\s*\}\)\),$', src):
        p = shims.get(m.group(2))
        if p:
            out[("text", m.group(1))] = (f"lib:{_module_file('holt', p)}", f"let _ = format!(\"{{:?}}\", {p}(&t));")
    return out


def load_calls(path=None):
    calls = derived_calls()
    try:
        with open(path or CALLS, encoding="utf-8") as f:
            for n, line in enumerate(f, 1):
                if not line.strip() or line.startswith("#"):
                    continue
                cols = line.rstrip("\n").split("\t")
                if len(cols) != 4 or not (cols[2] == "pub" or cols[2].startswith("lib:")):
                    raise Og2Error(f"regress-calls.tsv:{n}: target arm where call (where pub or lib:FILE)")
                calls[(cols[0], cols[1])] = (cols[2], cols[3])
    except OSError:
        pass
    return calls


def arm_key(target, data, calls, arms=None):
    """The calls key of DATA's arm for TARGET: (target, "-"), (target, NAME) for `text`, or the
    (target, "IDX/N") a row names; None when no row has it."""
    if (target, "-") in calls:
        return (target, "-")
    if not data:
        return None
    if target == "text":
        names = text_arms() if arms is None else arms
        if names:
            k = ("text", names[data[0] % len(names)])
            return k if k in calls else None
        return None
    for (t, a) in calls:
        if t == target and re.fullmatch(r"\d+/\d+", a):
            i, n = (int(x) for x in a.split("/"))
            if n and data[0] % n == i:
                return (t, a)
    return None


# --- the plan ------------------------------------------------------------------------------------

def test_fn(sig):
    return "og2_" + sig.replace(".", "_")


def lib_path(file, fn):
    """The test's path in its crate's lib tests: holt/src/a/b.rs -> a::b::og2_regress::FN."""
    parts = file.split("/")[2:]
    if parts and parts[-1] in ("lib.rs", "main.rs"):
        parts = parts[:-1]
    elif parts and parts[-1] == "mod.rs":
        parts = parts[:-1]
    elif parts:
        parts[-1] = parts[-1][:-3] if parts[-1].endswith(".rs") else parts[-1]
    return "::".join(parts + ["og2_regress", fn])


def input_of(sig, root=None):
    """The input a regress test starts from: findings/SIG/min/ (minimized), else input/."""
    d = findings.sig_dir(sig, root)
    for sub in ("min", "input"):
        p = os.path.join(d, sub)
        if os.path.isdir(p):
            fs = sorted(f for f in os.listdir(p) if os.path.isfile(os.path.join(p, f)))
            if fs:
                return os.path.join(p, fs[0])
    return None


def fuzz_only(rec, root=None):
    """True when the stable build can't show REC's crash, so its passing there proves nothing: the crash is a
    sanitizer's or libFuzzer's (fuzz.detected), or stable passed it when it was minimized (min.json `stable`)
    or when its regress test was checked on the head."""
    from . import fuzz as FZ
    if FZ.detected(rec.get("kind"), (rec.get("fields") or {}).get("class")):
        return True
    d = findings.sig_dir(rec["sig"], root)
    st = (read_json(os.path.join(d, "min.json")) or {}).get("stable")
    if st in ("pass", "fail"):
        return st == "pass"
    rg = record(rec["sig"], root) or {}
    return rg.get("needs") == "fuzz" or (rg.get("results") or {}).get("fixture") == "pass"


def target_of(rec):
    for t in rec.get("targets") or ():
        t = (t or "").replace("/", ".")
        c, _, name = t.partition(".")
        if c in ("holt", "rescue") and name:
            return c, name
    return None, None


def plan(sig, rec, root=None, calls=None, arms=None):
    """What regress writes for SIG: {sig, crate, target, arm, input, fixture, test} (test None: the
    fixture alone).  Og2Error when SIG is not an S1 kind with a fuzz target and an input."""
    if rec.get("kind") not in S1_KINDS or rec.get("fork"):
        raise Og2Error(f"{sig}: a {rec.get('kind')} finding{' of a fork' if rec.get('fork') else ''}: og2 regress "
                       "(OG2-11a) writes S1's kinds (a fuzz target's crash or oracle finding); the rest are OG2-11b's")
    crate, target = target_of(rec)
    if not crate:
        raise Og2Error(f"{sig}: no fuzz target (holt.T or rescue.T) on the finding (targets {rec.get('targets')})")
    inp = input_of(sig, root)
    if not inp:
        raise Og2Error(f"{sig}: no input in {findings.sig_dir(sig, root)}/min or input")
    with open(inp, "rb") as f:
        data = f.read()
    calls = load_calls() if calls is None else calls
    key = arm_key(target, data, calls, arms)
    fn = test_fn(sig)
    out = {"sig": sig, "crate": crate, "target": target, "arm": key[1] if key else None, "input": inp,
           "fixture": f"{crate}/tests/fixtures/og2/{target}/{sig}.bin", "test": None}
    from . import fuzz as FZ
    if key and not FZ.detected(rec.get("kind"), (rec.get("fields") or {}).get("class")):
        where, call = calls[key]
        if where == "pub":
            out["test"] = {"where": "test", "file": f"{crate}/tests/og2_regress.rs", "fn": fn, "name": fn,
                           "call": call}
        else:
            file = where[4:]
            if not file.startswith(f"{crate}/src/"):
                raise Og2Error(f"regress-calls.tsv: {target} {key[1]}: {file} is not in {crate}/src")
            out["test"] = {"where": "lib", "file": file, "fn": fn, "name": lib_path(file, fn), "call": call}
    return out


# --- writing -------------------------------------------------------------------------------------

def _body(p, rec, indent):
    i = indent
    summ = (rec.get("summary") or "").replace("\n", " ")[:150]
    lines = [f"/// og2 {p['sig']}: {summ} (target {p['target']}, arm {p['arm']})", "#[test]",
             f"fn {p['test']['fn']}() {{"]
    if p["test"]["where"] == "test":
        lines.append(f"    let data = og2_fixture(\"{p['target']}\", \"{p['sig']}\");")
    else:
        lines += [f"    let p = concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/tests/fixtures/og2/{p['target']}/{p['sig']}.bin\");",
                  "    let data = std::fs::read(p).unwrap_or_else(|e| panic!(\"{p}: {e}\"));"]
    lines += ["    let rest: &[u8] = data.get(1..).unwrap_or(&[]);",
              "    let t = String::from_utf8_lossy(rest).into_owned();",
              "    let s = String::from_utf8_lossy(&data).into_owned();",
              "    let _ = (&rest, &t, &s);",
              f"    {p['test']['call']}",
              "}"]
    return "".join(i + x + "\n" for x in lines)


def in_git(tree, rel):
    """True when TREE's git has REL (committed or staged)."""
    r = subprocess.run(["git", "-C", tree, "ls-files", "--error-unmatch", "--", rel], capture_output=True)
    return r.returncode == 0


def write(p, tree, rec):
    """The fixture and the test into TREE (idempotent: a test already there is left, and so is a fixture git has:
    a fixer's test was written for its bytes, and a later, smaller input breaks it).  True: the fixture was written."""
    fx = os.path.join(tree, p["fixture"])
    kept = os.path.isfile(fx) and in_git(tree, p["fixture"])
    if not kept:
        os.makedirs(os.path.dirname(fx), exist_ok=True)
        shutil.copyfile(p["input"], fx)
    _write_test(p, tree, rec)
    return not kept


def _write_test(p, tree, rec):
    t = p["test"]
    if not t:
        return
    path = os.path.join(tree, t["file"])
    if t["where"] == "test":
        text = ""
        if os.path.isfile(path):
            with open(path, encoding="utf-8") as f:
                text = f.read()
        if re.search(rf"\bfn {t['fn']}\(", text):
            return
        text = text or HEAD
        text = text.rstrip("\n") + "\n\n" + _body(p, rec, "")
        with open(path, "w", encoding="utf-8") as f:
            f.write(text)
        return
    if not os.path.isfile(path):
        raise Og2Error(f"{t['file']}: not in {tree}")
    with open(path, encoding="utf-8") as f:
        text = f.read()
    if re.search(rf"\bfn {t['fn']}\(", text):
        return
    i = text.find(MOD_OPEN.strip("\n").splitlines()[-1] + "\n")
    if i < 0:
        text = text.rstrip("\n") + "\n" + MOD_OPEN + _body(p, rec, "    ") + "}\n"
    else:
        end = text.rstrip().rfind("}")             # the module is the file's last item
        text = text[:end].rstrip("\n") + "\n\n" + _body(p, rec, "    ") + "}\n"
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)


# --- checking ------------------------------------------------------------------------------------

def in_fuzz_build(tree, target, path, runner):
    """fuzz.run_input in an overlaid copy of TREE, or ("skip", why) where no fuzz build can run."""
    from . import fuzz as FZ
    why = FZ.lacks(tree)
    if why:
        return "skip", f"only a fuzz build shows it: {why}; on a grind host the replay job runs it"
    return FZ.run_input(LC.copy_of(tree, runner), target, path, runner)


def check(p, tree, runner, binp=None, fuzz=False):
    """{fixture: result, test: result|None, output: the failing (or erring) output}: each must
    fail on the head.  FUZZ: the fixture in the fuzz build ("skip" where none can run)."""
    out = {"fixture": None, "test": None}
    logs = []
    if fuzz:
        r, o = in_fuzz_build(tree, p["target"], os.path.join(tree, p["fixture"]), runner)
        if r == "skip":
            out["why"] = o
    else:
        if binp is None:
            binp, _ = LC.replay_bin(tree, runner)
        r, o = LC.run_input(binp, p["target"], os.path.join(tree, p["fixture"]), runner)
    out["fixture"] = r
    logs.append(f"== {'og2-fuzz rerun' if fuzz else 'og2-replay run'} {p['target']} {p['fixture']}: {r}\n"
                f"{LC.tail(o, 40)}")
    if p["test"]:
        r, o = LC.cargo_test(tree, p["crate"], p["test"]["where"], p["test"]["name"], runner)
        out["test"] = r
        logs.append(f"== cargo test {p['crate']} {p['test']['name']}: {r}\n{LC.tail(o, 40)}")
    out["output"] = "\n".join(logs)
    return out


def regress(sig, tree=None, root=None, runner=None, do_check=True, binp=None, calls=None):
    """`og2 regress SIG`: the record (also findings/SIG/regress.json)."""
    tree = os.path.abspath(tree or WT.REPO)
    recs = findings.state(root)
    rec = recs.get(sig)
    if not rec:
        raise Og2Error(f"no finding {sig}")
    if rec.get("plant") and os.path.realpath(tree) == os.path.realpath(WT.REPO):
        raise Og2Error(f"{sig} is plant {rec['plant']}'s: its test goes into a plant copy (--tree), never the "
                       "checkout (§10)")
    if rec.get("status") in findings.QUIET:
        raise Og2Error(f"{sig} is {rec['status']}: no regression test (counted, not fixed)")
    from . import guestrt                        # OG2-6: an S3 [bb] fork SIG's case (before props: bb.*)
    res = guestrt.regress_one(sig, dict(rec, sig=sig), tree, root)
    from . import props                          # OG2-5/11b: a property host or [bb] SIG's case
    res = res if res is not None else props.regress_one(sig, dict(rec, sig=sig), tree, root)
    if res is None:
        from . import bbfault                    # OG2-8: an S4b fork SIG's case
        res = bbfault.regress_one(sig, dict(rec, sig=sig), tree, root)
    if res is None:
        from . import layouts                    # OG2-9: an S5 layout or crash SIG's case
        res = layouts.regress_one(sig, dict(rec, sig=sig), tree, root)
    if res is None:
        from . import faultcase                  # OG2-7: a fault-guest or rescuer SIG's case
        res = faultcase.regress_one(sig, dict(rec, sig=sig), tree, root, runner, do_check)
    if res is not None:
        res["t"] = utc_now()
        write_json(os.path.join(findings.sig_dir(sig, root), "regress.json"), res)
        return res
    p = plan(sig, rec, root, calls)
    t = p["test"]
    if t and t["where"] == "lib" and not os.path.isfile(os.path.join(tree, t["file"])):
        alt = t["file"][:-3] + "/mod.rs"
        if os.path.isfile(os.path.join(tree, alt)):
            t.update(file=alt, name=lib_path(alt, t["fn"]))
    wrote = write(p, tree, rec)
    res = {"sig": sig, "crate": p["crate"], "target": p["target"], "arm": p["arm"], "fixture": p["fixture"],
           "input": p["input"], "test": ({k: v for k, v in p["test"].items() if k != "call"} if p["test"] else None),
           "tree": tree, "t": utc_now(), "checked": False}
    if not wrote:
        res["fixture_kept"] = True
    fz = fuzz_only(dict(rec, sig=sig), root)
    if fz:
        res["needs"] = "fuzz"
    if do_check:
        c = check(p, tree, runner or LC.Runner(), binp, fz)
        res.update(checked=c["fixture"] != "skip", results={"fixture": c["fixture"], "test": c["test"]})
        if c.get("why"):
            res["why"] = c["why"]
        main = c["test"] if p["test"] and not fz else c["fixture"]
        res["fails"] = main == "fail"
        res["error"] = "error" in (c["fixture"], c["test"])
        with open(os.path.join(findings.sig_dir(sig, root), "regress.log"), "w", encoding="utf-8") as f:
            f.write("\n".join(c["output"].splitlines()[-LOG_LINES:]) + "\n")
    write_json(os.path.join(findings.sig_dir(sig, root), "regress.json"), res)
    return res


def record(sig, root=None):
    return read_json(os.path.join(findings.sig_dir(sig, root), "regress.json"))


def test_name(rec):
    """The regress test's name for the HANDOFF ("CRATE: NAME", or the fixture's replay)."""
    if not rec:
        return None
    if rec.get("case"):                          # OG2-5: a property or [bb] case, og2 replay reruns it
        return f"case {rec['fixture']} (og2 replay)"
    if rec.get("test"):
        return f"{rec['crate']} {'--test og2_regress' if rec['test']['where'] == 'test' else '--lib'} " \
               f"{rec['test']['name']}"
    return f"fixture {rec['fixture']} ({'og2-fuzz rerun' if rec.get('needs') == 'fuzz' else 'og2-replay'})"
