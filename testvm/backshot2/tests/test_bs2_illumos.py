"""BackShot2's tiers 1 and 2 for illumos (A5; docs/design/bs2-all.md, "illumos at tiers 1
and 2"): HoltTest2's four illumos guests are built sources whose cases run through
ht1-bsd.sh's case mode (testvm/backshot2/ht1-bsd-bs2-illumos.sh) with no preparation
(sources.no_prep(), as Haiku's), omnios58's two stay tier 0, oi2610 alone takes tier 2;
the PCI slots off the corpus dumps; judge.py's case flags on illumos dumps; and the
hooks inside ht1-bsd.sh's own four phases, run end to end in bash with every host tool
(ssh, scp, QEMU, vm-run) stood in, for a tier 1 mirror case with two snapshots, a tier 2
oi2610 case with three, a plain case and the refusals.  Nothing here reaches a host."""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.dirname(HERE))
from test_bs2_hosts import load_bs2, load_host  # noqa: E402
from bs2lib import illumos_t1 as ILL, slim as SL, sources as S, space as SP  # noqa: E402

BS2 = os.path.dirname(HERE)
TESTVM = os.path.dirname(BS2)
HOOK = os.path.join(BS2, "ht1-bsd-bs2-illumos.sh")
BSD = os.path.join(TESTVM, "holttest1d", "ht1-bsd.sh")
HOST = os.path.join(BS2, "bs2-host")
BUILT = ["oi2610", "oi2610-bios", "omnios60", "omnios60-mirror"]   # (HoltTest2's illumos guests)
B = load_bs2()
BASH = shutil.which("bash", path="/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin")


class Classes(unittest.TestCase):
    def test_built_through_the_case_mode(self):
        for g in BUILT:
            c = S.classify(g)
            self.assertEqual((c.status, c.piece), (S.BUILT, None), c)
            self.assertIn("illumos through ht1-bsd.sh's case mode", c.why)
            self.assertTrue(S.no_prep(g), g)
            self.assertEqual(S.platform(g), "illumos")
            self.assertEqual(SP.estimate(g), (0, 1 << 20, "measured"))
            self.assertFalse(SL.slimmed(g), g)   # (the slim step is Linux's)
        for g in ("omnios58", "omnios58-mirror"):   # (not HoltTest2's: tier 0 only)
            c = S.classify(g)
            self.assertEqual((c.status, c.piece), (S.TIER0, "A5"), c)
            self.assertIn("not a HoltTest2 source", c.why)
        self.assertEqual([g for g in BUILT if S.uefi(g)], ["oi2610"])

    def test_counts_tier_2_for_oi2610_only(self):
        srcs = list(B.SOURCES)
        for g in BUILT:
            self.assertIn(g, srcs)
            self.assertGreater(B.n_of(20, g), 0, g)
            self.assertEqual(B.tier2_of(g, srcs) > 0, g == "oi2610", g)
        self.assertEqual(B.n_of(20, "omnios58"), 0)


class Host(unittest.TestCase):
    def setUp(self):
        self.H = load_host()

    def test_holt_is_illumos_own(self):
        self.assertIsNone(self.H.holt_for("omnios60"))   # (ht1-bsd.sh picks holt-bin's illumos build)
        self.assertEqual(set(self.H.bins("oi2610")) - set(self.H.bins()), {"illumos/bko-holt", "illumos/rustic-bko"})


class Slots(unittest.TestCase):
    def test_from_the_dumps_phys_path(self):
        want = {"omnios60": "4", "omnios60-mirror": "4,5", "oi2610": "3", "oi2610-bios": "4",
                "omnios58": "4", "omnios58-mirror": "4,5"}
        for g, sl in want.items():
            self.assertEqual(",".join(map(str, ILL.slots(S.dump(g)))), sl, g)
        with self.assertRaises(ValueError):
            ILL.slots(S.dump("debian13"))
        out = subprocess.run([sys.executable, "-m", "bs2lib.illumos_t1", "slots", os.path.join(S.CORPUS, "oi2610", "src.json")],
                             cwd=BS2, capture_output=True, text=True)
        self.assertEqual((out.returncode, out.stdout.strip()), (0, "3"), out.stderr)

    def test_judge_takes_the_case_flags_on_illumos_dumps(self):
        for g in BUILT:
            dump = os.path.join(S.CORPUS, g, "src.json")
            flags = ["--expect", "--removable", "--nvram-kept", "--disk-ports", "--no-nvram"] if g == "oi2610" else ["--expect"]
            out = subprocess.run([sys.executable, os.path.join(TESTVM, "holttest1d", "judge.py"), *flags, dump, dump],
                                 capture_output=True, text=True)
            self.assertEqual(out.returncode, 0, (g, out.stdout[-400:], out.stderr[-400:]))
            self.assertIn("0 differences", out.stdout)


class Blocks(unittest.TestCase):
    def test_the_hooks_it_calls_are_defined(self):
        with open(BSD, "rb") as f:
            data = f.read()
        with open(HOOK) as f:
            hook = f.read()
        # (A hook ht1-bsd.sh calls only when `declare -F` finds it, bs2_targets, is optional.)
        optional = set(re.findall(rb"declare -F (bs2_[a-z_]+)", data))
        for fn in set(re.findall(rb"\b(bs2_[a-z_]+)\b", data)) - optional:
            self.assertRegex(hook, rf"(?m)^{fn.decode()}\(\) \{{", fn)

    def test_syntax(self):
        r = subprocess.run([BASH, "-n", HOOK], capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr)


class NetScript(unittest.TestCase):
    """bs2_net_script: what tier 2's rebuild rescuer gets in its BIOS boot first.  Under
    OVMF (q35) its NIC is a new vioif instance with no IP interface (bs2a-20261221-0705:
    vioif0's config failed, SSH never answered); the boot script gives such a NIC a DHCP
    address and leaves the ones that have an interface alone.  Run here with /etc/rc2.d
    and /usr/sbin's dladm and ipadm stood in."""

    def test_installs_a_boot_script_that_brings_up_the_new_nic(self):
        wd = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, wd)
        r = subprocess.run([BASH, "-c", 'eval "$(sed -n "/^bs2_net_script() {/,/^}\\$/p" "$HOOK")"; bs2_net_script'],
                           capture_output=True, text=True, env=dict(os.environ, HOOK=HOOK))
        self.assertEqual(r.returncode, 0, r.stderr)
        script = r.stdout.replace("/etc/rc2.d", f"{wd}/rc2.d")
        self.assertIn("/usr/sbin/dladm", script)
        r = subprocess.run(["sh", "-c", script], capture_output=True, text=True)
        self.assertEqual(r.stdout.strip(), "BS2-NET-OK", r.stderr)
        rc = f"{wd}/rc2.d/S99bkonet"
        self.assertEqual(os.stat(rc).st_mode & 0o777, 0o744)
        os.mkdir(f"{wd}/sbin")
        stubs = {"dladm": 'echo "dladm $*" >> "$LOG"; printf "vioif0\\nvioif1\\n"',
                 "ipadm": 'echo "ipadm $*" >> "$LOG"; case $1 in show-if) printf "lo0\\nvioif0\\n" ;; esac'}
        for name, body in stubs.items():
            with open(f"{wd}/sbin/{name}", "w") as f:
                f.write(f"#!/bin/sh\n{body}\n")
            os.chmod(f"{wd}/sbin/{name}", 0o755)
        with open(rc) as f:
            body = f.read().replace("/usr/sbin/", f"{wd}/sbin/")
        log = f"{wd}/log"
        for arg in ("stop", "start"):
            r = subprocess.run(["sh", "-c", body, "S99bkonet", arg], capture_output=True, text=True,
                               env=dict(os.environ, LOG=log))
            self.assertEqual(r.returncode, 0, r.stderr)
            if arg == "stop":
                self.assertFalse(os.path.exists(log))   # (rc2's start only)
        with open(log) as f:
            ran = f.read().splitlines()
        self.assertEqual(ran, ["ipadm show-if -p -o ifname", "dladm show-phys -p -o link",
                               "ipadm create-if -t vioif1", "ipadm create-addr -t -T dhcp vioif1/bkonet"])


class ListTree(unittest.TestCase):
    """bs2_list_tree, list_tree's illumos listing with a block or character device's size
    "-": that size is the one the rescuer's kernel gives the device its dev_t names, not
    the node's (bs2a-20261221-1036, omnios60-mirror grown by --grow: the whole-disk nodes
    under the source root's /devices "differed" by the target's size, nothing else).
    Every other line stays ht1-bsd.sh's, and ht1-illumos-be.sh's path_of reads the new one."""
    SNIPPET = r'''
set -euo pipefail
PLAT=illumos
eval "$(sed -n '/^list_tree() {/,/^}$/p' "$BSD")"
ht_die() { echo "die: $*" >&2; exit 2; }
eval "$(sed -n '/^BS2_LIST_ANY=/p; /^BS2_LIST_DEV=/p; /^bs2_list_tree() {/,/^}$/p' "$HOOK")"
eval "bs2_plain_list_tree() $(declare -f list_tree | tail -n +2)"
[[ $(bs2_list_tree "$DIR") == *"$BS2_LIST_DEV"* ]] || ht_die "not the one it knows"
case $WHICH in plain) bs2_plain_list_tree "$DIR" ;; *) bs2_list_tree "$DIR" ;; esac
'''

    def cmd(self, which, d):
        env = dict(os.environ, BSD=BSD, HOOK=HOOK, DIR=d, WHICH=which)
        r = subprocess.run([BASH, "-c", self.SNIPPET], capture_output=True, text=True, env=env)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r.stdout.strip()

    def gnu_find(self):
        r = subprocess.run(["find", ".", "-maxdepth", "0", "-printf", ""], capture_output=True)
        if r.returncode != 0:
            self.skipTest("no GNU find (-printf)")

    def test_the_hook_takes_list_tree_s_place(self):
        with open(HOOK) as f:
            hook = f.read()
        self.assertIn("list_tree() { bs2_list_tree \"$@\"; }", hook)
        self.assertIn('eval "bs2_plain_list_tree() $(declare -f list_tree | tail -n +2)"', hook)

    def test_other_types_list_as_before(self):
        self.gnu_find()
        with tempfile.TemporaryDirectory() as d:
            os.makedirs(f"{d}/a/b")
            with open(f"{d}/a/f", "w") as f:
                f.write("x" * 100)
            os.chmod(f"{d}/a/f", 0o644)   # not the umask's: the test names the mode
            os.symlink("f", f"{d}/a/l")
            os.mkfifo(f"{d}/a/b/p")
            outs = {w: subprocess.run(["sh", "-c", self.cmd(w, d)], capture_output=True, text=True) for w in ("plain", "bs2")}
            for w, r in outs.items():
                self.assertEqual(r.returncode, 0, (w, r.stderr))
            self.assertEqual(outs["bs2"].stdout, outs["plain"].stdout)
            self.assertRegex(outs["bs2"].stdout, r"(?m)^f 644 \d+ \d+ 100 [0-9.]+  \./a/f$")

    def test_a_device_s_size_left_out(self):
        self.gnu_find()
        c = self.cmd("bs2", "/dev")
        self.assertNotIn("find . ! -type d ! -type s -printf", c)
        dev = re.search(r"find \. (\\\( -type b -o -type c \\\)) -printf '([^']*)'", c)
        self.assertIsNotNone(dev, c)
        # (Only /dev's own entries: the listing's device clause, -maxdepth 1 put first.)
        r = subprocess.run(["sh", "-c", f"cd /dev && find . -maxdepth 1 {dev.group(1)} -printf '{dev.group(2)}'"],
                           capture_output=True, text=True)
        null = [ln for ln in r.stdout.splitlines() if ln.endswith(" ./null")]
        self.assertEqual(len(null), 1, r.stdout[-500:])
        self.assertRegex(null[0], r"^c 666 0 0 - [0-9.]+  \./null$")
        # ht1-illumos-be.sh's path_of (be_py tree: which boot environment a line is in) reads it.
        with open(os.path.join(TESTVM, "holttest1d", "ht1-illumos-be.sh")) as f:
            src = re.search(r"(?ms)^def path_of\(line\):.*?(?=^def )", f.read()).group(0)
        ns = {"re": re}
        exec(src, ns)
        self.assertEqual(ns["path_of"](null[0]), "./null")


# One case's phases: ht1-bsd.sh's own four (and the helpers they call that aren't stood
# in), cut out of it, wrapped by the hook file's bs2_wrap, with every host tool stood in:
# ssh's (sshk, shk, put), QEMU's (vm_up, resc_up, qemu-img, size_of) and the rescuer's
# helpers logged to R/calls.log; ssh, scp, rsync, QEMU and vm-run on PATH only log that
# they ran (WD/escaped).  bs2-host apply and change are the real ones.
DRIVER = r'''
set -uo pipefail
helpers=""
for f in phase_source phase_backup phase_rebuild phase_verify load_step backup_failed rdev rraw list_tree list_err source_state restored_state tree_compare; do
    one=$(grep -m 1 "^$f() {.*; }$" "$BSD")
    [[ -n $one ]] || one=$(sed -n "/^$f() {/,/^}$/p" "$BSD")
    [[ -n $one ]] || { echo "no $f in ht1-bsd.sh" >&2; exit 3; }
    helpers+=$one$'\n'
done
mkdir -p "$WD/bin"
for c in ssh scp sftp rsync qemu-system-x86_64 qemu-system-aarch64 qemu-nbd vm-run; do
    printf '#!/bin/sh\necho "%s $*" >> "%s/escaped"\nexit 1\n' "$c" "$WD" > "$WD/bin/$c"; chmod +x "$WD/bin/$c"
done
export PATH="$WD/bin:$PATH"
R=$WD/$NAME; mkdir -p "$R/logs" "$R/dumps" "$R/tmp"
printf '%s\n' "$CASE" > "$R/x.case"
G=$SOURCE PLAT=illumos HERE=$TV/holttest1d T=$TV RUN=t BS2_RUN=1 PHASES=(source backup rebuild verify)
RH=/root RHOLT=/root/bko-holt RARCH=/root/rustic-bko RREPO=/root IMG=0 IMG_ID="" JSON_RUN="" ESPFMT="" VARIANT="" RESCUE="" RESCUE_UI="" RESCUE_FAILED=""
BOOTUNREAD="" REDUMP_NAMES=() ASK_RC="" ASK_WHY=""
HT_QUICK=1 HT_STARTED=1 HT_BULK=() GPATH=/usr/bin GUSER=root PORT=2690 gpass="" BOOTSTATE="state" HEALTH="health"
EXTRA_BOOT_RE='^$' KNOWN_RE='^$' BOOT_STAGE_RE='var/log/bko-holt' ATTR_KINDS=() BACKUP_STATE="" LIST_WHY="" GELI_DIR=/tmp/g fails=0 hfails=0 HARNESS_WHY=""
HOLT=$WD/bko-holt RUSTIC=$WD/rustic-bko; echo holt > "$HOLT"; echo rustic > "$RUSTIC"
gkey=$WD/gkey rkey=$WD/rkey rimg=$WD/rescuer.qcow2
dump=$CORPUS/$SOURCE/src.json
n=$(python3 -c 'import json, sys; print(len(json.load(open(sys.argv[1]))["storage"]["disks"]))' "$dump")
fw=() rfw=()
[[ $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["firmware"]["mode"])' "$dump") == uefi ]] && fw=(--uefi)
imgs=() src=() dst=() src_more=() dst_more=() all_src=() all_dst=()
for ((i = 0; i < n; i++)); do
    imgs+=("$WD/vms/$SOURCE-$i.qcow2"); src+=("$R/src-$i.qcow2"); dst+=("$R/dst-$i.qcow2")
    all_src+=(--disk "$R/src-$i.qcow2"); all_dst+=(--disk "$R/dst-$i.qcow2")
    ((i > 0)) && src_more+=(--disk "$R/src-$i.qcow2") && dst_more+=(--disk "$R/dst-$i.qcow2")
done
gimg=${imgs[0]} SRC=${src[0]} DST=${dst[0]} RESC=$R/rescuer.qcow2
ids=() sl=(); for ((i = 0; i < n; i++)); do ids+=("bkodisk-$i"); sl+=($((4 + i))); done
s_guest=(--disk-serials "$(IFS=,; echo "${ids[*]}")")
s_resc=(--disk-serials "$(IFS=,; echo "bkoresc,${ids[*]}")")
v_snap=(--snapshot)
s_decoy=(--disk-serials "$(IFS=,; echo "bkoresc,${ids[*]},bkodecoy")" --disk-slots "$(IFS=,; echo "16,${sl[*]},$((4 + n))")")
export BS2_CASE=$R/x.case BS2_NAME=$NAME BS2_TIER=$TIER BS2_HOST=$HOST
. "$HOOK"
eval "$helpers"
calls() { printf '%s\n' "$*" >> "$R/calls.log"; }
say() { echo "$*" >> "$R/report.txt"; }
ok() { say "PASS $*"; }
bad() { say "FAIL $*"; fails=$((fails + 1)); }
harness() { bad "$*"; hfails=$((hfails + 1)); HARNESS_WHY=${HARNESS_WHY:-$*}; }
ht_die() { echo "die: $*" >&2; exit 2; }
ht_note() { say "note: $*"; }
ht_stage() { :; }; ht_qemus() { :; }; rescuer_fma() { :; }; kept_or_down() { :; }
vm_up() { calls "vm_up $*"; }; vm_wait() { return 0; }; vm_down() { :; }
resc_up() { calls "resc_up $*"; }
rescuer_ready() { RN=(c1t0d0 c2t0d0 c3t0d0 c4t0d0 c5t0d0 c6t0d0); }
put() { calls "put $2 $3"; }
shk() { local s; s=$(cat); [[ $s != *"echo BS2-NET-OK"* ]] || echo BS2-NET-OK; calls "shk"; }
size_of() { echo 17179869184; }
mount_script() { echo true; }; umount_script() { echo true; }
# (load's own log is new in every restored tree: tree_compare's proof that it compared.)
list_tree_watched() {
    echo "d 755 0 0 ." > "$3"; calls "list $2"
    [[ $2 != /mnt/dst ]] || echo "d 700 0 0 0 ./var/log/bko-holt" >> "$3"
}
# A whole answer each time: no service down, the health check's last line.
ask() {
    calls "ask ${3##*/}"; ASK_RC=0 ASK_WHY=""; : > "$3"
    [[ $2 != "$HEALTH" ]] || echo "load log kept" > "$3"
}
for f in be_pend be_boot_source be_holt_put be_varrun_check be_tree_judge be_boot_restored be_judge \
    geli_provs sr_vols geli_keys_take geli_key_rm geli_slot1_check onetime_swaps; do eval "$f() { :; }"; done
ht_load_try() { calls "load ${*:3}"; : > "$1"; : > "$2"; }
ht_status_read() { printf '%s  done\n' partition assemble format mount restore boot close > "$1"; echo "next: nothing" >> "$1"; }
qemu-img() {
    calls "qemu-img $*"
    [[ $1 == create ]] || return 0
    shift
    while (($#)); do case $1 in -q) shift ;; -f|-b|-F) shift 2 ;; *) touch "$1"; return 0 ;; esac; done
}
sshk() {
    local c="${*:2}"; calls "sshk $c"
    case $c in
    *"bko-holt dump"*)
        if [[ -f $R/dumps/drifted.json ]]; then
            # The restored disk: the drifted layout on the case's targets.
            python3 - "$R/dumps/drifted.json" "${BS2_TARGETS[@]}" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
for dk, s in zip(d["storage"]["disks"], sys.argv[2:]):
    dk["size_bytes"] = int(s)
print(json.dumps(d))
PY
        else cat "$CORPUS/$G/src.json"; fi ;;
    *"snapshots --json"*)
        python3 -c 'import json, sys; print(json.dumps([{"id": f"{i:064x}", "time": f"2026-12-20T10:0{i}:00Z", "paths": ["/mnt/src"]} for i in range(1, int(sys.argv[1]) + 1)]))' "$BS2_SNAPS" ;;
    *"du -sh"*) printf "1.0G\t/root/repo\n" ;;
    esac
    return 0
}
: > "$R/logs/manifest.txt"
bs2_wrap
echo "${HT_BULK[*]}" > "$R/bulk"
for p in "${PHASES[@]}"; do "phase_$p"; done
echo "fails=$fails"
declare -F size_of | grep -q . && size_of "${imgs[0]}" > "$R/size-after"
echo "${rfw[*]}" > "$R/rfw-after"
list_tree /mnt/dst > "$R/list-cmd"
'''


class Phases(unittest.TestCase):
    """ht1-bsd.sh's own phases with the case mode's hooks, every host tool stood in."""

    def setUp(self):
        self.wd = tempfile.mkdtemp()
        self.addCleanup(shutil.rmtree, self.wd)

    def run_case(self, name, source, tier, case):
        env = dict(os.environ, WD=self.wd, NAME=name, SOURCE=source, TIER=str(tier), CASE=json.dumps(case), TV=TESTVM,
                   BSD=BSD, HOOK=HOOK, HOST=HOST, CORPUS=S.CORPUS, PATH=f"{os.path.dirname(BASH)}:{os.environ.get('PATH', '')}")
        r = subprocess.run([BASH, "-c", DRIVER], capture_output=True, text=True, env=env, timeout=600)
        self.assertFalse(os.path.exists(f"{self.wd}/escaped"), "a host tool ran")
        R = f"{self.wd}/{name}"

        def read(f):
            try:
                with open(f"{R}/{f}") as fh:
                    return fh.read()
            except OSError:
                return ""
        return r, R, read

    def test_tier_1_a_mirror_with_two_snapshots(self):
        case = {"source": "omnios60-mirror", "seed": 14, "generator": "13",
                "edits": [{"op": "target_size", "disk": "c3t0d0", "by_bytes": 512}], "load_options": ["--snapshot", "@0"],
                "target": {"c3t0d0": {"size_bytes": 17179869696}, "c4t0d0": {"size_bytes": 17179869184}},
                "snapshots": {"count": 2, "restore": 0}}
        r, R, read = self.run_case("mir", "omnios60-mirror", 1, case)
        rep, calls = read("report.txt"), read("calls.log")
        self.assertIn("fails=0", r.stdout, rep + r.stderr[-1500:])
        self.assertIn("PASS the case's 1 edits applied to the fresh dump (targets 17179869696 17179869184", rep)
        # Targets of the case's sizes, each its own (a mirror's disks grow by different amounts).
        self.assertIn(f"qemu-img create -q -f qcow2 {R}/dst-0.qcow2 17179869696", calls)
        self.assertIn(f"qemu-img create -q -f qcow2 {R}/dst-1.qcow2 17179869184", calls)
        self.assertEqual(read("size-after").strip(), "17179869184")   # (ht1-bsd.sh's size_of again)
        reb = [ln for ln in calls.splitlines() if ln.startswith("resc_up") and "rescuer-try.qcow2" in ln]
        self.assertEqual(len(reb), 1, calls)
        self.assertIn("--memory 3072 --disk-serials bkoresc,bkodisk-0,bkodisk-1,bkodecoy --disk-slots 16,4,5,6 ", reb[0])
        self.assertNotIn("--uefi", calls)
        self.assertNotIn("--qemu-options", calls)   # (tier 2's restored boot only: bs2_noshell)
        # Two backups: ht1-bsd.sh's, then a rescuer of the rounds' own; round 1's change; the listing at 0.
        self.assertEqual(len([ln for ln in calls.splitlines() if ln.startswith("resc_up") and f"{R}/rescuer.qcow2 " in ln
                              and "--snapshot" not in ln]), 2, calls)
        self.assertIn("put " + f"{R}/tmp/bs2-rounds/srv/bs2/rounds/r1 /mnt/src/srv/bs2/rounds/r1", calls)
        self.assertIn("PASS rustic-bko backup 2 of 2, after change 1", rep)
        self.assertEqual(calls.count("list /mnt/src"), 1)   # (ht1-bsd.sh's own: snapshot 0 is restored)
        self.assertIn(f"put {R}/dumps/src.json /root/layout.json", calls)
        restore = [ln for ln in calls.splitlines() if ln.startswith("load ") and "--only restore" in ln]
        self.assertEqual(len(restore), 1, calls)
        self.assertIn(f"--snapshot {1:064x}:/mnt/src", restore[0])
        self.assertIn("PASS the dumps agree", rep)
        self.assertIn("the target disk is bigger by --grow", read("logs/judge.txt"))
        with open(f"{R}/dumps/src.json") as f, open(f"{R}/dumps/drifted.json") as g:
            self.assertEqual(json.load(f), json.load(g))
        m = read("logs/manifest.txt")
        self.assertIn("ht1-bsd-bs2-illumos.sh", m)
        self.assertIn("bs2lib/illumos_t1.py", m)
        self.assertIn("bs2-case ", m)
        # The listing is bs2_list_tree's: a device node's size left out (ListTree).
        self.assertIn("find . \\( -type b -o -type c \\) -printf '%y %m %U %G - %T@ %l %p\\n' || e=1;", read("list-cmd"))

    def test_tier_2_oi2610_three_snapshots(self):
        case = {"source": "oi2610", "seed": 14, "generator": "13",
                "edits": [{"op": "target_size", "disk": "c2t0d0", "by_bytes": 512}],
                "load_options": ["--snapshot", "@1", "--no-nvram", "--removable"],
                "target": {"c2t0d0": {"size_bytes": 17179869696}}, "snapshots": {"count": 3, "restore": 1}}
        r, R, read = self.run_case("t2", "oi2610", 2, case)
        rep, calls = read("report.txt"), read("calls.log")
        self.assertIn("fails=0", r.stdout, rep + r.stderr[-1500:])
        self.assertIn(f"vm_up {R}/src-0.qcow2 {R}/logs/source-serial.log --uefi --no-secure-boot --disk-serials bkodisk-0", calls)
        reb = [ln for ln in calls.splitlines() if ln.startswith("resc_up") and "rescuer-try.qcow2" in ln]
        self.assertEqual(len(reb), 2, calls)
        # First a BIOS boot of the rebuild's rescuer alone, for its network on q35's NIC
        # (bs2a-20261221-0705: under OVMF the rescuer's NIC is a new vioif instance, and
        # SSH never answered); its boot script goes in over shk, then the OVMF boot.
        self.assertEqual(reb[0], f"resc_up {self.wd}/rkey {R}/rescuer-try.qcow2 {R}/logs/bs2-net-serial.log "
                                 "--memory 3072 --disk-serials bkoresc")
        lines = calls.splitlines()
        self.assertEqual(lines[lines.index(reb[0]) + 1], "shk", calls)
        self.assertIn("note: rebuild (tier 2): the rescuer booted once under BIOS first", rep)
        self.assertIn(f"--uefi --no-secure-boot --uefi-vars {R}/vars.fd --memory 3072 --disk-serials bkoresc,bkodisk-0,bkodecoy "
                      "--disk-slots 16,3,4 ", reb[1])
        others = [ln for ln in calls.splitlines() if ln.startswith("resc_up") and "rescuer-try.qcow2" not in ln]
        self.assertEqual(len(others), 3, calls)   # (the backup's, the rounds', the verify's: BIOS)
        self.assertFalse([ln for ln in others if "--uefi" in ln], others)
        self.assertEqual(read("rfw-after").strip(), "")   # (ht1-bsd.sh's rfw again)
        # The restored boot: the rescuer's NVRAM, and OVMF's EFI Internal Shell off (bs2a-20261221-0946:
        # the target's new boot option came after the shell's, which never returns).
        self.assertIn(f"vm_up {R}/dst-0.qcow2 {R}/logs/restored-serial.log --snapshot --uefi --no-secure-boot --uefi-vars {R}/vars.fd "
                      f"--qemu-options {R}/bs2-noshell.qopts --disk-serials bkodisk-0", calls)
        self.assertEqual(read("bs2-noshell.qopts").split(), ["-fw_cfg", "name=opt/org.tianocore/EFIShellSupport,string=no"])
        self.assertNotIn("--qemu-options", "\n".join(ln for ln in calls.splitlines() if "restored-serial" not in ln))
        restore = [ln for ln in calls.splitlines() if ln.startswith("load ") and "--only restore" in ln]
        self.assertEqual(len(restore), 1, calls)
        self.assertIn("--no-nvram --removable", restore[0])
        self.assertIn(f"--snapshot {2:064x}:/mnt/src", restore[0])
        self.assertIn("PASS rustic-bko backup 3 of 3, after change 2", rep)
        self.assertEqual(calls.count("list /mnt/src"), 2)   # (ht1-bsd.sh's, then at snapshot 1)
        self.assertIn("PASS the source's files listed at snapshot 1, the one load restores", rep)
        self.assertIn("PASS the dumps agree", rep)
        self.assertIn("vars.fd", read("bulk"))

    def test_plain_case(self):
        case = {"source": "omnios60", "seed": 0, "generator": "13", "edits": [], "load_options": []}
        r, R, read = self.run_case("plain", "omnios60", 1, case)
        rep, calls = read("report.txt"), read("calls.log")
        self.assertIn("fails=0", r.stdout, rep + r.stderr[-1500:])
        self.assertIn("--snapshot latest:/mnt/src --only restore --commit", calls)
        self.assertNotIn("rustic-bko backup 2", rep)

    def test_refusals(self):
        case = {"source": "omnios60", "seed": 0, "generator": "13", "edits": [], "load_options": []}
        r, R, read = self.run_case("biost2", "omnios60", 2, case)
        self.assertEqual(r.returncode, 2, r.stdout)
        self.assertIn("BS2_TIER=2 is a UEFI source's", r.stderr)
        for env, why in (({"BS2_PREPARE": "1"}, "no preparation"), ({"HT_RESUME": "1"}, "plain run"),
                         ({"BS2_TIER": "3"}, "1 or 2"), ({"BS2_HOST": ""}, "needs BS2_CASE")):
            e = dict(os.environ, **dict(dict(BS2_CASE=HOOK, BS2_NAME="x", BS2_HOST=HOST), **env))
            r = subprocess.run([BASH, "-c", f'. "{HOOK}"; echo sourced'], capture_output=True, text=True, env=e)
            self.assertEqual(r.returncode, 2, (env, r.stdout))
            self.assertIn(why, r.stderr)


if __name__ == "__main__":
    unittest.main()
