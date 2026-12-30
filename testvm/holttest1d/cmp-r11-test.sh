#!/usr/bin/env bash
# R11's harness additions checked with no VM (~/backotter-work/r10-r11-cmp/R11.md):
#   - prep/zfs-r11-{a,c,s}.sh are one body: line 1 the same, line 2 CASE=a|c|s by
#     the file's name, the rest byte for byte the same; their KEY is
#     prep/zfs-r11-vault.pass's bytes (no newline)
#   - bash -n (and sh -n) of the preps, probe/zfs-r11-probe.sh and this file
#   - the probe's records, from a stub zfs and zpool
#   - cmp-rig.py r11 on records made up here, shaped as the kept runs' are: each
#     case's and side's pass, and the failures it must see, each by the line it
#     must say (a cut value on FIX, a BASE difference not planned, a storage
#     field besides the space in use, a second warning, one on stderr alone, a
#     clone inside its root named, a key or another problem in the dry run
#     besides zfs-2's, a thick big zvol, a pool that runs out in another stage)
#   - its --judge: another judge.py's verdict on the dumps instead of the run's,
#     the run's records left as they are
#   - the space fields it leaves out are ones judge.py ignores
# Anywhere (the Mac or a host): testvm/holttest1d/cmp-r11-test.sh.  CMP_RIG=FILE
# judges with another cmp-rig.py.  Exit 0 when every check passes.
# shellcheck disable=SC2015,SC2016  # (pass never fails; the stubs' $1 is theirs)
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
RIG=${CMP_RIG:-$HERE/cmp-rig.py}
fails=0 n=0
pass() { n=$((n + 1)); echo "PASS $*"; }
fail() { n=$((n + 1)); fails=$((fails + 1)); echo "FAIL $*"; }
tmp=$(mktemp -d "${TMPDIR:-/tmp}/cmp-r11-test.XXXXXX")
trap 'rm -rf "$tmp"' EXIT

# --- the preps: one body ---------------------------------------------------------------
P=$HERE/prep
for c in a c s; do
    f=$P/zfs-r11-$c.sh
    [[ -f $f ]] || { fail "no prep/zfs-r11-$c.sh"; continue; }
    [[ $(sed -n 2p "$f") == "CASE=$c" ]] && pass "prep/zfs-r11-$c.sh: line 2 is CASE=$c" || fail "prep/zfs-r11-$c.sh: line 2 is '$(sed -n 2p "$f")', not CASE=$c"
    [[ $(sed -n 1p "$f") == "$(sed -n 1p "$P/zfs-r11-a.sh")" ]] || fail "prep/zfs-r11-$c.sh: line 1 isn't zfs-r11-a.sh's"
    if [[ $c != a ]]; then
        cmp -s <(tail -n +3 "$f") <(tail -n +3 "$P/zfs-r11-a.sh") && pass "prep/zfs-r11-$c.sh: the body after line 2 is zfs-r11-a.sh's" ||
            fail "prep/zfs-r11-$c.sh: its body after line 2 isn't zfs-r11-a.sh's"
    fi
done
key=$P/zfs-r11-vault.pass
if [[ -f $key ]]; then
    [[ $(od -An -tx1 "$key" | tr -d ' \n') == "$(printf %s bko-r11-vault-pass | od -An -tx1 | tr -d ' \n')" ]] &&
        pass "prep/zfs-r11-vault.pass is bko-r11-vault-pass with no newline" || fail "prep/zfs-r11-vault.pass isn't bko-r11-vault-pass with no newline"
    grep -qx "KEY=$(cat "$key")" "$P/zfs-r11-a.sh" && pass "the preps' KEY is the vault passphrase file's" || fail "the preps' KEY isn't prep/zfs-r11-vault.pass's"
else
    fail "no prep/zfs-r11-vault.pass"
fi

# --- syntax ----------------------------------------------------------------------------
for f in "$P"/zfs-r11-{a,c,s}.sh "$HERE/probe/zfs-r11-probe.sh"; do
    if sh -n "$f" 2>"$tmp/err" && bash -n "$f" 2>>"$tmp/err"; then pass "sh -n, bash -n ${f#"$HERE"/}"; else fail "${f#"$HERE"/}: $(head -1 "$tmp/err")"; fi
done
bash -n "$0" && pass "bash -n cmp-r11-test.sh" || fail "bash -n cmp-r11-test.sh"

# --- the probe, from a stub zfs and zpool ------------------------------------------------
mkdir -p "$tmp/bin"
cat > "$tmp/bin/zfs" <<'EOF'
#!/bin/sh
case "$*" in
  "list -H -o name rpool/r11") echo rpool/r11 ;;
  "get -r -H -p -t filesystem,volume -s local,received,inherited -o name,property,source all rpool/r11")
     printf 'rpool/r11/props\tbko:nl\tlocal\nrpool/r11/props/kid\tbko:nl\tinherited from rpool/r11/props\n' ;;
  "get -H -p -o value bko:nl rpool/r11/props"|"get -H -p -o value bko:nl rpool/r11/props/kid") printf 'first\nsecond\n' ;;
  get\ -j*) printf '{\n "datasets": {}\n}\n' ;;
  *volsize*) printf 'rpool/r11/sparse\trefreservation\t0\tdefault\n' ;;
  *encryption*) printf 'rpool/r11/vault\tkeystatus\tavailable\t-\n' ;;
  *) exit 1 ;;
esac
EOF
printf '#!/bin/sh\nprintf "rpool\\t13421772800\\n"\n' > "$tmp/bin/zpool"
printf '#!/bin/sh\necho "%064d  $1"\n' 0 > "$tmp/bin/sha256sum"
chmod +x "$tmp/bin/"*
if PATH=$tmp/bin:$PATH sh "$HERE/probe/zfs-r11-probe.sh" > "$tmp/probe.txt" 2>"$tmp/probe.err"; then
    T=$'\t'
    want=("PROP${T}rpool/r11/props${T}bko:nl${T}local${T}66697273740a7365636f6e640a"
          "PROP${T}rpool/r11/props/kid${T}bko:nl${T}inherited from rpool/r11/props${T}66697273740a7365636f6e640a"
          "JSON${T}{ \"datasets\": {}}" "ZVOL${T}rpool/r11/sparse${T}refreservation${T}0${T}default"
          "ENC${T}rpool/r11/vault${T}keystatus${T}available${T}-" "FILE${T}/r11/vault/data/blob${T}missing" "POOL${T}rpool${T}13421772800" "END PROBE")
    if [[ $(cat "$tmp/probe.txt") == "$(printf '%s\n' "${want[@]}")" ]]; then
        pass "probe: PROP (a newline value whole, in hex), JSON on one line, ZVOL, ENC, FILE, POOL, END PROBE"
    else
        fail "probe's records: $(diff <(printf '%s\n' "${want[@]}") "$tmp/probe.txt" | head -4 | tr '\n' ' ')"
    fi
else
    fail "probe exit $? on the stub: $(head -1 "$tmp/probe.err")"
fi
printf '#!/bin/sh\nexit 1\n' > "$tmp/bin/zfs"
PATH=$tmp/bin:$PATH sh "$HERE/probe/zfs-r11-probe.sh" > "$tmp/probe.txt" 2>&1 && rc=0 || rc=$?
[[ $rc == 3 && $(head -1 "$tmp/probe.txt") == "NONE${T}rpool/r11" ]] && pass "probe: no rpool/r11, NONE and exit 3" || fail "probe with no rpool/r11: exit $rc, $(head -1 "$tmp/probe.txt")"

# --- cmp-rig.py r11 on records made up here ----------------------------------------------
JUDGE=$HERE/judge.py python3 -I - "$tmp/runs" > "$tmp/cases" <<'PY'
import copy, hashlib, json, os, sys

OUT = sys.argv[1]
R = "rpool/r11"
P, K, S = f"{R}/props", f"{R}/props/kid", f"{R}/sparse"
INH = f"inherited from {P}"


def hx(s):
    return s.encode().hex() + "0a"


def w(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        f.write(text)


VALS = {"bko:tab": "a\tb c", "bko:nl": "first\nsecond", "bko:mix": "x\ty\nz\tlocal", "bko:trail": "v\n", "bko:plain": "plain"}
ZVOLS = {"sparse": ("2147483648", "8192", ("0", "default")), "sparse16k": ("1073741824", "16384", ("0", "default")),
         "thick": ("268435456", "8192", ("272629760", "local")), "thinafter": ("268435456", "8192", ("0", "local"))}
DATASETS = [R, f"{R}/out", P, K, S, f"{R}/sparse16k", f"{R}/thick", f"{R}/thinafter", f"{R}/vault", f"{R}/vault/data"]


def source_probe():
    prop = {}
    for k, v in VALS.items():
        prop[(P, k)] = ("local", hx(v))
        prop[(K, k)] = (INH, hx(v))
    prop[(K, "bko:own")] = ("local", hx("k\tid"))
    prop[(S, "bko:nl")] = ("local", hx("one\ntwo"))
    zvol = {}
    for z, (vs, vb, rr) in ZVOLS.items():
        prop[(f"{R}/{z}", "volsize")] = ("local", hx(vs))
        zvol[(f"{R}/{z}", "volsize")] = (vs, "local")
        zvol[(f"{R}/{z}", "volblocksize")] = (vb, "-" if z != "sparse16k" else "local")
        zvol[(f"{R}/{z}", "refreservation")] = rr
        zvol[(f"{R}/{z}", "reservation")] = ("0", "default")
        zvol[(f"{R}/{z}", "volmode")] = ("default", "default")
        if rr[1] == "local":
            prop[(f"{R}/{z}", "refreservation")] = ("local", hx(rr[0]))
    prop[(f"{R}/vault", "keylocation")] = ("local", hx("file:///etc/zfs/r11-vault.pass"))
    enc = {}
    for ds in (f"{R}/vault", f"{R}/vault/data"):
        enc.update({(ds, "encryption"): ("aes-256-gcm", "-"), (ds, "encryptionroot"): (f"{R}/vault", "-"),
                    (ds, "keystatus"): ("available", "-"), (ds, "mounted"): ("yes", "-"), (ds, "origin"): ("-", "-")})
    return {"prop": prop, "zvol": zvol, "enc": enc, "file": {"/r11/vault/data/blob": "ab" * 32}}


def base_dst(p):
    d = copy.deepcopy(p)
    for k in ((P, "bko:tab"), (K, "bko:tab")):
        d["prop"][k] = (d["prop"][k][0], hx("a"))
    for k in ((P, "bko:mix"), (K, "bko:mix")):
        d["prop"][k] = (d["prop"][k][0], hx("x"))
    d["prop"][(K, "bko:own")] = ("local", hx("k"))
    for k in ((P, "bko:nl"), (K, "bko:nl"), (S, "bko:nl"), (P, "bko:trail"), (K, "bko:trail")):
        del d["prop"][k]
    for z, v in (("sparse", "2214592512"), ("sparse16k", "1107296256")):
        d["prop"][(f"{R}/{z}", "refreservation")] = ("local", hx(v))
        d["zvol"][(f"{R}/{z}", "refreservation")] = (v, "local")
    return d


def probe_text(p, json_line="none"):
    out = [f"PROP\t{d}\t{k}\t{s}\t{h}" for (d, k), (s, h) in sorted(p["prop"].items())]
    out.append(f"JSON\t{json_line}")
    out += [f"ZVOL\t{d}\t{k}\t{v}\t{s}" for (d, k), (v, s) in sorted(p["zvol"].items())]
    out += [f"ENC\t{d}\t{k}\t{v}\t{s}" for (d, k), (v, s) in sorted(p["enc"].items())]
    out += [f"FILE\t{f}\t{h}" for f, h in p["file"].items()]
    out += ["POOL\trpool\t13421772800", "END PROBE"]
    return "\n".join(out) + "\n"


def dump(cut=False, grown=0):
    """A dump with the r11 datasets' properties, as FIX's parser (cut=False) or BASE's records
    them, and the space in use, GROWN bytes more of it (the other bko-holt, copied to /root)."""
    ds = []
    for n in DATASETS:
        props = {}
        if n == P:
            props = {k: {"value": v, "source": "local"} for k, v in VALS.items()}
            if cut:
                props = {"bko:tab": {"value": "a", "source": "b c\tlocal"}, "bko:mix": {"value": "x", "source": "y"},
                         "bko:plain": {"value": "plain", "source": "local"}}
        elif n == K:
            props = {"bko:own": {"value": "k", "source": "id\tlocal"} if cut else {"value": "k\tid", "source": "local"}}
        elif n == S:
            props = {"volsize": {"value": "2147483648", "source": "local"}}
            if not cut:
                props["bko:nl"] = {"value": "one\ntwo", "source": "local"}
        used = 98304 + (grown if n == R else 0)
        ds.append({"name": n, "used": used, "available": 11838713856 - grown, "referenced": used, "properties": props})
    used, free = 889860096 + grown, 12531912704 - grown
    leaf = {"name": "/dev/vda3", "alloc_space": used, "total_space": 13421772800}
    pool = {"name": "rpool", "size": 13421772800, "allocated": used, "free": free,
            "vdevs": {"vdevs": {"rpool": {"name": "rpool", "alloc_space": used, "total_space": 13421772800, "vdevs": {"/dev/vda3": leaf}}}}}
    mounts = [{"target": "/", "source": "rpool/ROOT/debian", "fstype": "zfs", "size_bytes": free, "used_bytes": used, "available_bytes": free - used},
              {"target": "/boot", "source": "/dev/vda2", "fstype": "ext4", "size_bytes": 1020702720, "used_bytes": 99999744, "available_bytes": 850247680}]
    return {"bko_holt": {"version": "cut" if cut else "whole"}, "warnings": [],
            "storage": {"mounts": mounts, "zfs": {"tools": {"imported_pools": [pool], "datasets": ds}}}}


def idx(n):
    return DATASETS.index(n)


HOLT = 11810376     # the other bko-holt's size, as ht1's ht_redump copies it to /root


def run_a(name, side, dst=None, judge=None, report=None, src=None, other=None, creates=None):
    d = f"{OUT}/{name}"
    sp = src or source_probe()
    dp = dst if dst is not None else (base_dst(sp) if side == "base" else copy.deepcopy(sp))
    w(f"{d}/logs/probe-src.txt", probe_text(sp))
    w(f"{d}/logs/probe-dst.txt", probe_text(dp))
    if report is None:
        report = "PASS the restored disk boots by itself\n" + ("RESULT: PASS\n" if side == "fix" else
                                                                "FAIL the dumps differ: 7 fields (logs/judge.txt)\nRESULT: FAIL (1)\n")
    w(f"{d}/report.txt", report)
    if judge is None:
        judge = "0 differences\n" if side == "fix" else "".join(
            f"DIFF storage.zfs.tools.datasets.{idx(n)}.properties.{k}: x -> y\n" for n, k in
            ((S, "refreservation.value"), (S, "refreservation.source"), (f"{R}/sparse16k", "refreservation.value"),
             (P, "bko:tab.source"), (P, "bko:mix.source"), (K, "bko:own.source"))) + "6 differences\n"
    w(f"{d}/logs/judge.txt", judge)
    w(f"{d}/logs/fsjudge.txt", "0 differences\n")
    mine, theirs = (dump(False), dump(True, HOLT)) if side == "fix" else (dump(True), dump(False, HOLT))
    w(f"{d}/dumps/src.json", json.dumps(mine))
    w(f"{d}/dumps/src-other.json", json.dumps(other if other is not None else theirs))
    w(f"{d}/dumps/dst.json", json.dumps(mine))
    if creates is None:
        creates = [f"zfs create -u -V 268435456 -o refreservation=272629760 {R}/thick", f"zfs create -u {R}/vault/data"]
        # As load's log writes them (shell_quote): a value's tab and newline raw inside its quotes.
        creates += ([f"zfs create -u -s -V 2147483648 -o bko:nl='one\ntwo' {S}", f"zfs create -u -s -V 1073741824 {R}/sparse16k",
                     f"zfs create -u -o bko:mix='x\ty\nz\tlocal' -o bko:nl='first\nsecond' -o bko:tab='a\tb c' -o bko:trail='v\n' {P}",
                     f"zfs create -u -o bko:own='k\tid' {K}"] if side == "fix" else
                    [f"zfs create -u -V 2147483648 {S}", f"zfs create -u -V 1073741824 {R}/sparse16k",
                     f"zfs create -u -o bko:tab=a {P}", f"zfs create -u -o bko:own=k {K}"])
    w(f"{d}/logs/rebuild-load.log", "==== stage format\n" + "\n".join(creates) + "\n")
    return d


def case(name, args, want, say="-"):
    """The verdict WANT of cmp-rig.py r11 ARGS, with a line that has SAY in it ("-": any)."""
    print(f"{want}\t{name}\t{say}\t{' '.join(args)}")


# R11-A
fix = run_a("a-fix", "fix")
base = run_a("a-base", "base")
# 19 fields: the pool's allocated and free, the two vdevs' alloc_space, the ten
# datasets' available, rpool/r11's used and referenced, and three of the mount /.
case("a: FIX passes, the space in use left out", [fix, "--side", "fix", "--case", "a", "--other", base], "PASS",
     "NOTE fix: dump identity: 19 fields of the space in use differ too, left out")
case("a: BASE shows exactly the planned losses", [base, "--side", "base", "--case", "a", "--other", fix], "PASS",
     "NOTE base: dump identity: 19 fields of the space in use differ too, left out")
d = base_dst(source_probe())
case("a: FIX with BASE's losses fails", [run_a("a-fix-cut", "fix", dst=d), "--side", "fix", "--case", "a"], "FAIL")
d = source_probe(); d["prop"][(K, "bko:own")] = ("local", hx("k"))
case("a: FIX with kid's bko:own cut fails", [run_a("a-fix-own", "fix", dst=d), "--side", "fix", "--case", "a"], "FAIL")
d = base_dst(source_probe()); d["prop"][(f"{R}/thick", "refreservation")] = ("local", hx("1"))
case("a: BASE with a difference not planned (thick's reservation) fails", [run_a("a-base-odd", "base", dst=d), "--side", "base", "--case", "a"], "FAIL")
d = base_dst(source_probe()); d["prop"][(P, "bko:nl")] = ("local", hx("first"))
case("a: BASE that kept a cut bko:nl isn't BASE's planned loss", [run_a("a-base-nl", "base", dst=d), "--side", "base", "--case", "a"], "FAIL")
d = source_probe(); d["zvol"][(S, "refreservation")] = ("2214592512", "local")
case("a: FIX whose sparse zvol came back thick fails", [run_a("a-fix-thick", "fix", dst=d), "--side", "fix", "--case", "a"], "FAIL")
d = source_probe(); d["enc"][(f"{R}/vault/data", "keystatus")] = ("unavailable", "-")
case("a: FIX whose vault isn't keyed fails", [run_a("a-fix-key", "fix", dst=d), "--side", "fix", "--case", "a"], "FAIL")
d = source_probe(); d["file"]["/r11/vault/data/blob"] = "cd" * 32
case("a: FIX whose blob differs fails", [run_a("a-fix-blob", "fix", dst=d), "--side", "fix", "--case", "a"], "FAIL")
case("a: FIX whose ht1 failed fails", [run_a("a-fix-ht1", "fix", report="FAIL fsmeta: DIFF x\nRESULT: FAIL (1)\n"), "--side", "fix", "--case", "a"], "FAIL")
case("a: BASE with a judge.py DIFF not planned fails", [run_a("a-base-judge", "base", judge=f"DIFF storage.zfs.tools.datasets.{idx(R + '/thick')}.properties.refreservation.value: 1 -> 2\n"),
                                                         "--side", "base", "--case", "a"], "FAIL")
o = dump(True); o["storage"]["zfs"]["tools"]["datasets"][idx(R + "/thick")]["properties"] = {"x": {"value": 1}}
case("a: a dump identity difference outside the cut datasets fails", [run_a("a-fix-redump", "fix", other=o), "--side", "fix", "--case", "a"], "FAIL",
     f"1 others in storage): storage.zfs.tools.datasets.{idx(R + '/thick')}.properties.x.value")
# Beside the space in use: the pool's size, a vdev's, a dataset's quota, and a
# mount's size where the filesystem isn't ZFS.
for what, name, change in (("pool's size", "imported_pools.0.size", lambda t, m: t["imported_pools"][0].update(size=1)),
                           ("root vdev's total_space", "imported_pools.0.vdevs.vdevs.rpool.total_space",
                            lambda t, m: t["imported_pools"][0]["vdevs"]["vdevs"]["rpool"].update(total_space=1)),
                           ("dataset's quota", "datasets.0.quota", lambda t, m: t["datasets"][0].update(quota=1)),
                           ("size of /boot (ext4)", "storage.mounts.1.size_bytes", lambda t, m: m[1].update(size_bytes=1))):
    o = dump(True, HOLT); change(o["storage"]["zfs"]["tools"], o["storage"]["mounts"])
    case(f"a: a dump identity difference in the {what} fails", [run_a("a-fix-redump-" + name.replace(".", "-"), "fix", other=o),
                                                            "--side", "fix", "--case", "a"], "FAIL", "1 others in storage): " + (name if name.startswith("storage") else "storage.zfs.tools." + name))
c = [f"zfs create -u -s -V 2147483648 {S}", f"zfs create -u -V 999 {R}/thick"]
case("a: a zfs create line differing for thick between the sides fails", [run_a("a-fix-sides", "fix", creates=c), "--side", "fix", "--case", "a", "--other", base], "FAIL")
# thick's lines alike up to a value's newline, different after it (-V): one command over two log lines.
c = [f"zfs create -u -s -V 2147483648 -o bko:nl='one\ntwo' {S}", f"zfs create -u -o bko:nl='a\nb' -V 999 {R}/thick"]
cb = [f"zfs create -u -V 2147483648 {S}", f"zfs create -u -o bko:nl='a\nb' -V 268435456 {R}/thick"]
case("a: a multi-line zfs create line differing for thick fails", [run_a("a-fix-sides-nl", "fix", creates=c), "--side", "fix", "--case", "a",
                                                                    "--other", run_a("a-base-sides-nl", "base", creates=cb)], "FAIL")
d = f"{OUT}/a-noprobe"; w(f"{d}/report.txt", "RESULT: PASS\n")
case("a: no source probe is the rig's", [d, "--side", "fix", "--case", "a"], "HARNESS")
d = f"{OUT}/a-running"; os.makedirs(d, exist_ok=True)
case("a: no RESULT yet is the rig's", [d, "--side", "fix", "--case", "a"], "HARNESS")

# R11-A, the dumps judged again (--judge): stand-ins for a judge.py, and the real one.
J = {"none": "print('0 differences, 9 ignored, of 99 fields')", "raises": "raise SystemExit('judge.py: no such field')",
     "silent": "", "liar": "print('1 differences, 9 ignored, of 99 fields')",
     "one": "print('DIFF storage.disks.1.size_bytes: 1 -> 2\\n1 differences, 9 ignored, of 99 fields'); sys.exit(1)",
     "planned": "".join(f"print('DIFF storage.zfs.tools.datasets.{idx(n)}.properties.{k}: x -> y'); " for n, k in
                        ((S, "refreservation.value"), (f"{R}/sparse16k", "refreservation.value"), (P, "bko:tab.source"), (P, "bko:mix.source"),
                         (K, "bko:own.source"))) + "print('5 differences, 9 ignored, of 99 fields'); sys.exit(1)"}
for k, body in J.items():
    w(f"{OUT}/judge-{k}.py", f"import sys\nassert len(sys.argv) == 3 and sys.argv[1].endswith('src.json') and sys.argv[2].endswith('dst.json')\n{body}\n")
OLD = "".join(f"DIFF storage.disks.{i}.size_bytes: 1 -> 2\n" for i in (1, 2)) + "2 differences, 9 ignored, of 99 fields\n"
OLDRES = "PASS the restored disk boots by itself\nFAIL the dumps differ: 2 fields (logs/judge.txt)\nRESULT: FAIL (1)\n"
fix = run_a("a-fix-old", "fix", judge=OLD, report=OLDRES)
a = ["--side", "fix", "--case", "a"]
case("a: FIX whose own judge.py found the zvols renumbered fails", [fix, *a], "FAIL", "FAIL fix: judge.py, 2 DIFF lines")
case("a: that FIX judged again by one that pairs them passes", [fix, *a, "--judge", f"{OUT}/judge-none.py"], "PASS",
     "judge-none.py: 0 differences, 9 ignored, of 99 fields")
case("a: that FIX judged again by this checkout's judge.py passes", [fix, *a, "--judge", os.environ["JUDGE"]], "PASS", "PASS fix: judge.py, 0 DIFF lines")
case("a: FIX judged again with a DIFF left fails", [fix, *a, "--judge", f"{OUT}/judge-one.py"], "FAIL", "FAIL fix: judge.py, 1 DIFF lines: storage.disks.1.size_bytes")
case("a: FIX that passed in its run, with a DIFF judged again, fails", [run_a("a-fix-new", "fix"), *a, "--judge", f"{OUT}/judge-one.py"], "FAIL",
     "FAIL fix: judge.py, 1 DIFF lines: storage.disks.1.size_bytes")
case("a: --judge excuses ht1's own FAIL of the dumps alone", [run_a("a-fix-old2", "fix", judge=OLD, report="FAIL fsmeta: DIFF x\n" + OLDRES), *a,
                                                              "--judge", f"{OUT}/judge-none.py"], "FAIL", "judged again here (RESULT: FAIL (1)): FAIL fsmeta: DIFF x")
for k, why in (("raises", "exit 1, judge.py: no such field"), ("silent", "exit 0, no last line of its count"), ("liar", "exit 0, no last line of its count")):
    case(f"a: a --judge without a verdict ({k}) is the rig's", [fix, *a, "--judge", f"{OUT}/judge-{k}.py"], "HARNESS", why)
case("a: a --judge that isn't there is the rig's", [fix, *a, "--judge", f"{OUT}/judge-gone.py"], "HARNESS", "judge-gone.py gave no verdict: no ")
case("a: BASE judged again shows the planned losses", [run_a("a-base-old", "base", judge=OLD, report=OLDRES), "--side", "base", "--case", "a", "--judge", f"{OUT}/judge-planned.py"],
     "PASS", "(5 DIFF lines, 0 others)")
case("a: BASE judged again with a DIFF not planned fails", [f"{OUT}/a-base-old", "--side", "base", "--case", "a", "--judge", f"{OUT}/judge-one.py"], "FAIL", "(1 DIFF lines, 1 others)")

# R11-C
# load's own text (each problem a "bko-holt load: TEXT" line, then the
# "nothing was written" one), as R11-C FIX's rebuild-dry-partition.err has it.
Z2 = (f"bko-holt load: ZFS dataset {R}/out (a clone of {R}/vault/data@r11) is encrypted with the key of {R}/vault, "
      "which is neither it nor one of its parents: load can't make it so, and made otherwise it would be unencrypted, "
      "its files restored in clear; on the source, copy its files into a dataset that isn't a clone, under an "
      "encryption root that is it or one of its parents, then dump and back up again")
NONE = "bko-holt load: nothing was written; `bko-holt load LAYOUT ...` without a stage shows the whole plan"
ZKEY = f"bko-holt load: ZFS encryption root {R}/vault: give its new key with --key-file {R}/vault=FILE"
LKEY = "bko-holt load: vda2_crypt: give its new passphrase with --key-file vda2_crypt=FILE"
# dump's own text, in the dump's warnings; its stderr is empty.
WARN = (f"ZFS: {R}/out is encrypted with the key of {R}/vault, which is neither it nor one of its parents (a clone keeps "
        "its origin's key): load refuses to restore it, as it can't make it so; copy its files into a dataset that isn't a "
        "clone, under an encryption root that is it or one of its parents, then dump and back up again")


def run_c(name, side, warn=(WARN,), err="", dry=(Z2, NONE), dry_rc=4, part_rc=4, load_log="==== stage partition\n", creates=None, edges=True):
    d = f"{OUT}/{name}"
    w(f"{d}/logs/source-dump.err", err)
    w(f"{d}/dumps/src.json", json.dumps(dict(dump(side == "base"), warnings=list(warn))))
    rep = []
    if edges:
        rep.append("PASS the refusals and the dry run left every target's and the decoy's first and last MiB as they were")
    if side == "fix":
        w(f"{d}/logs/rebuild-dry-partition.err", "".join(x + "\n" for x in dry))
        rep.append(f"FAIL load dry-partition: exit {dry_rc}, want 0: x" if dry_rc else "PASS load dry-partition (exit 0)")
        rep.append(f"FAIL load partition: exit {part_rc}, want 0: x" if part_rc else "PASS load partition (exit 0)")
        rep.append("RESULT: FAIL (2)")
        w(f"{d}/logs/rebuild-load.log", load_log)
    else:
        rep += [f"PASS load {s} (exit 0)" for s in ("dry-partition", "partition", "assemble", "format")] + ["RESULT: PASS"]
        w(f"{d}/logs/rebuild-load.log", "==== stage format\n" + "\n".join(creates or [
            f"zfs create -u -o encryption=aes-256-gcm -o keyformat=passphrase {R}/vault",
            f"zfs create -u {R}/vault/inroot", f"zfs create -u {R}/out"]) + "\n")
    w(f"{d}/report.txt", "\n".join(rep) + "\n")
    return d


UNLIKE = "FAIL fix: the source's dump warns once of 'key of rpool/r11/vault', naming rpool/r11/out, not vault/inroot "
INROOT = WARN.replace(f"{R}/out", f"{R}/vault/inroot")
case("c: FIX refuses once, out only", [run_c("c-fix", "fix"), "--side", "fix", "--case", "c"], "PASS", "not vault/inroot (1 of its 1 warnings: ZFS: rpool/r11/out")
case("c: BASE makes out in clear", [run_c("c-base", "base", warn=()), "--side", "base", "--case", "c"], "PASS", "(0 of its 0 warnings)")
case("c: FIX with another warning beside it", [run_c("c-fix-w", "fix", warn=("sdb: no partition table", WARN)), "--side", "fix", "--case", "c"], "PASS", "(1 of its 2 warnings: ZFS: rpool/r11/out")
case("c: FIX with two warnings fails", [run_c("c-fix-2w", "fix", warn=(WARN, INROOT)), "--side", "fix", "--case", "c"], "FAIL", UNLIKE + "(2 of its 2 warnings")
case("c: FIX warning of vault/inroot fails", [run_c("c-fix-in", "fix", warn=(INROOT,)), "--side", "fix", "--case", "c"], "FAIL", UNLIKE + "(1 of its 1 warnings")
case("c: FIX with no warning in the dump fails", [run_c("c-fix-0w", "fix", warn=()), "--side", "fix", "--case", "c"], "FAIL", UNLIKE + "(0 of its 0 warnings)")
case("c: FIX with the warning on stderr alone fails", [run_c("c-fix-err", "fix", warn=(), err=WARN + "\n"), "--side", "fix", "--case", "c"], "FAIL", UNLIKE + "(0 of its 0 warnings)")
d = run_c("c-fix-nodump", "fix"); os.remove(f"{d}/dumps/src.json")
case("c: no dump of the source is the rig's", [d, "--side", "fix", "--case", "c"], "HARNESS", "no dumps/src.json")
case("c: --judge is the rig's (no second dump)", [f"{OUT}/c-fix", "--side", "fix", "--case", "c", "--judge", f"{OUT}/judge-none.py"], "HARNESS", "--judge is case a's")
case("c: FIX naming vault/inroot in the dry run fails", [run_c("c-fix-inroot", "fix", dry=(Z2, f"note: {R}/vault/inroot", NONE)), "--side", "fix", "--case", "c"], "FAIL")
case("c: FIX whose dry run exits 0 fails", [run_c("c-fix-rc", "fix", dry_rc=0), "--side", "fix", "--case", "c"], "FAIL")
case("c: FIX asking for a key fails", [run_c("c-fix-key", "fix", dry=(Z2, ZKEY, NONE)), "--side", "fix", "--case", "c"], "FAIL")
case("c: FIX asking for a passphrase fails", [run_c("c-fix-pass", "fix", dry=(LKEY, Z2, NONE)), "--side", "fix", "--case", "c"], "FAIL")
case("c: FIX with another problem fails", [run_c("c-fix-other", "fix", dry=(Z2, "bko-holt load: /dev/vdb: too small", NONE)), "--side", "fix", "--case", "c"], "FAIL")
case("c: FIX whose partition stage ran a command fails", [run_c("c-fix-cmd", "fix", load_log="==== stage partition\nsgdisk -Z /dev/vdb\n"), "--side", "fix", "--case", "c"], "FAIL")
case("c: BASE with a warning fails", [run_c("c-base-w", "base"), "--side", "base", "--case", "c"], "FAIL", "FAIL base: the source's dump doesn't warn of 'key of rpool/r11/vault' (1 of its 1 warnings)")
case("c: BASE that encrypts out isn't the harm shown", [run_c("c-base-enc", "base", warn=(), creates=[f"zfs create -u {R}/vault/inroot", f"zfs create -u -o encryption=on {R}/out"]),
                                                        "--side", "base", "--case", "c"], "FAIL")


# R11-S: load makes the pool's datasets and zvols in its assemble stage.
def run_s(name, side, stages=(("assemble", 0), ("format", 0)), create="", err=""):
    """STAGES: the stages that ran after partition, each with its exit; load stops at the first that failed."""
    d = f"{OUT}/{name}"
    rep = ["PASS load dry-partition (exit 0)", "PASS load partition (exit 0)"]
    log = "==== stage partition\n==== stage partition done\n"
    for st, rc in stages:
        rep.append(f"FAIL load {st}: exit {rc}, want 0: x" if rc else f"PASS load {st} (exit 0)")
        made = create if st == "assemble" else "mkfs.ext4 /dev/vdb2"
        log += f"==== stage {st}\n{made}\n" + (f"FAILED: x\n{err}" if rc else f"==== stage {st} done\n")
        w(f"{d}/logs/rebuild-{st}.err", f"bko-holt load: {st}: x failed (exit status: 1):\n    {err}" if rc else "")
    rep.append("RESULT: FAIL (1)" if any(rc for _, rc in stages) else "RESULT: PASS")
    w(f"{d}/report.txt", "\n".join(rep) + "\n")
    w(f"{d}/logs/rebuild-load.log", log)
    return d


THIN, THICK = (f"zfs create {x}-V 68719476736 -o volblocksize=16384 {R}/big" for x in ("-s ", ""))
FULL = f"cannot create '{R}/big': out of space\n"
STOP = (("assemble", 1),)
sf, sb = ["--side", "fix", "--case", "s"], ["--side", "base", "--case", "s"]
case("s: FIX makes big sparse", [run_s("s-fix", "fix", create=THIN), *sf], "PASS", "PASS fix: the assemble stage exits 0, want 0")
case("s: BASE runs out of space in assemble", [run_s("s-base", "base", STOP, THICK, FULL), *sb], "PASS", "PASS base: the assemble stage fails (exit 1) with \"cannot create 'rpool/r11/big': out of space\" (said)")
case("s: FIX making big thick fails", [run_s("s-fix-thick", "fix", create=THICK), *sf], "FAIL", "FAIL fix: rpool/r11/big made sparse")
case("s: FIX out of space in assemble fails", [run_s("s-fix-full", "fix", STOP, THIN, FULL), *sf], "FAIL", "FAIL fix: the assemble stage exits 1, want 0")
case("s: FIX whose format fails fails", [run_s("s-fix-fmt", "fix", (("assemble", 0), ("format", 1)), THIN, "mkfs failed\n"), *sf], "FAIL", "FAIL fix: the format stage exits 1, want 0")
case("s: BASE failing for another reason fails", [run_s("s-base-why", "base", STOP, THICK, "mkfs failed\n"), *sb], "FAIL", "out of space\" (not said)")
case("s: BASE out of space for another zvol fails", [run_s("s-base-thick", "base", STOP, THICK, FULL.replace("/big", "/thick")), *sb], "FAIL", "out of space\" (not said)")
case("s: BASE that got through assemble fails", [run_s("s-base-late", "base", (("assemble", 0), ("format", 1)), THICK, FULL), *sb], "FAIL", "FAIL base: no format stage after it (it exited 1)")
case("s: BASE making big sparse isn't the harm shown", [run_s("s-base-thin", "base", STOP, THIN, FULL), *sb], "FAIL", "FAIL base: rpool/r11/big made thick")
case("bad --case is the rig's", [f"{OUT}/a-fix", "--side", "fix", "--case", "x"], "HARNESS")
PY
sums() { (cd "$tmp/runs" && find . -type f | LC_ALL=C sort | while IFS= read -r f; do printf '%s ' "$f"; cksum < "$f"; done); }
before=$(sums)
while IFS=$'\t' read -r want name say args; do
    read -ra a <<<"$args"
    out=$(python3 -I "$RIG" r11 "${a[@]}" 2>&1) && rc=0 || rc=$?
    res=$(tail -n 1 <<<"$out")
    case $want in
        PASS) ok=$([[ $res == "RESULT: PASS" && $rc == 0 ]] && echo 1 || echo 0) ;;
        FAIL) ok=$([[ $res == "RESULT: FAIL"* && $rc == 1 ]] && echo 1 || echo 0) ;;
        HARNESS) ok=$([[ $res == "RESULT: HARNESS"* && $rc == 1 ]] && echo 1 || echo 0) ;;
    esac
    if [[ $ok == 1 && $say != - ]] && ! grep -qF -- "$say" <<<"$out"; then
        fail "cmp-rig.py r11: $name: $res, but no line says '$say'; $(grep -E '^(FAIL|HARNESS)' <<<"$out" | head -2 | tr '\n' ' ')"
    elif [[ $ok == 1 ]]; then
        pass "cmp-rig.py r11: $name: $res"
    else
        fail "cmp-rig.py r11: $name: want $want, got exit $rc, $res; $(grep -E '^(FAIL|HARNESS)' <<<"$out" | head -2 | tr '\n' ' ')"
    fi
done < "$tmp/cases"
[[ $(sums) == "$before" ]] && pass "cmp-rig.py r11 wrote nothing in the runs' dirs (--judge's either)" || fail "cmp-rig.py r11 changed a run's records"
# What the rig leaves out as the space in use, judge.py leaves out too, and no more than that of its kind.
if why=$(python3 -I - "$RIG" "$HERE/judge.py" 2>&1 <<'PY'
import importlib.util, re, sys
sys.dont_write_bytecode = True

def load(name, path):
    s = importlib.util.spec_from_file_location(name, path)
    m = importlib.util.module_from_spec(s)
    s.loader.exec_module(m)
    return m

rig, judge = load("cmp_rig", sys.argv[1]), load("judge", sys.argv[2])
zfs = {"storage.mounts.0.fstype": "zfs", "storage.mounts.1.fstype": "ext4"}
t = "storage.zfs.tools"
out = ["storage.mounts.0.used_bytes", "storage.mounts.0.available_bytes", "storage.mounts.0.size_bytes", "storage.mounts.1.used_bytes",
       f"{t}.datasets.12.used", f"{t}.datasets.12.available", f"{t}.datasets.12.referenced", f"{t}.datasets.0.usedbysnapshots", f"{t}.imported_pools.0.allocated", f"{t}.imported_pools.0.free",
       f"{t}.imported_pools.0.vdevs.vdevs.rpool.alloc_space", f"{t}.imported_pools.0.vdevs.vdevs.rpool.vdevs./dev/vda3.alloc_space"]
kept = ["storage.mounts.1.size_bytes", "storage.mounts.0.source", "storage.disks.0.size_bytes", f"{t}.datasets.12.name", f"{t}.datasets.12.properties.used",
        f"{t}.datasets.12.properties.available.value", f"{t}.imported_pools.0.size", f"{t}.imported_pools.0.vdevs.vdevs.rpool.total_space", "boot.used"]
bad = [f"not left out: {k}" for k in out if not rig.r11_space(k, zfs, zfs)]
bad += [f"judge.py compares {k}" for k in out if not any(re.search(p, k) for p, _ in judge.IGNORED)]
bad += [f"left out: {k}" for k in kept if rig.r11_space(k, zfs, zfs)]
sys.exit("; ".join(bad) or 0)
PY
); then
    pass "cmp-rig.py r11's space fields are ones judge.py ignores, a mount's size ZFS's alone"
else
    fail "cmp-rig.py r11's space fields: $(tail -n 1 <<<"$why")"
fi
python3 -I "$RIG" r11 x --side fix > /dev/null 2>&1 && rc=0 || rc=$?
[[ $rc != 0 ]] && pass "cmp-rig.py r11 with no --case: usage, exit $rc" || fail "cmp-rig.py r11 with no --case exits 0"

echo "cmp-r11-test: $((n - fails)) of $n checks passed"
((fails == 0))
