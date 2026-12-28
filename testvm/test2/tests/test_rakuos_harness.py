"""RakuOS 45 in the harness (docs/design/rakuos-support.md, section 9 "What the harness needs"):
ht1.sh's rakuos blocks and vm-mount's.  The EFI partition is mounted by the command dump's own
message prints, both deployments' package layers are recorded and required equal, every start waits
for RakuOS's jobs, commands reach bash though root's shell is fish, and a private guest's folder
gives the passphrase that is typed.  The blocks run in bash with stand-ins for the guest: no VM, no
root, no host."""

import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

TESTS = Path(__file__).resolve().parent
TESTVM = TESTS.parent.parent
sys.path.insert(0, str(TESTS.parent))

from t2lib import keys  # noqa: E402
from test_ht1_cmp import HT1, STUBS, bash, blocks, function  # noqa: E402

VM_MOUNT = TESTVM / "vm-mount"
MAIN = blocks(HT1, "rakuos")[0]
ROWS = blocks(HT1, "rakuos")[-1]
M1 = re.search(r'"(RakuOS never mounts its EFI partition.*?)"', (TESTVM.parent / "holt/src/rakuos.rs").read_text()).group(1)
MOUNT = "mount -o ro,umask=0077 /dev/vda1 /boot/efi"
DUMP_SAYS = "bko-holt: " + M1.replace("{ESP_AT}", "/boot/efi").replace("{}", "/dev/vda1")
LAYERS = "/var/lib/rakuos/layers"
OVERLAY = "ro,relatime,lowerdir=/sysroot/x/.system.1/usr:/run/rakuos/gens/.user.3:/run/rakuos/base-usr,index=off"


class Guest(unittest.TestCase):
    """A folder of stand-in programs that log what runs, and the block in bash before them."""

    def setUp(self):
        t = tempfile.TemporaryDirectory(prefix="rakuos-harness-")
        self.addCleanup(t.cleanup)
        self.t = Path(t.name).resolve()
        for d in ("bin", "logs", "layers", "usr/bin", "efi/EFI/fedora"):
            (self.t / d).mkdir(parents=True)

    def exe(self, name, body):
        p = self.t / name
        p.write_text(f"#!/bin/bash\n{body}\n")
        p.chmod(0o755)

    def ht1(self, script, guest="rakuos45-luks", before=""):
        """SCRIPT after the main block for GUEST; sshk and the two waits log to T/log."""
        plain = ('sshk() { printf "sshk %s | %s\\n" "$1" "${*:2}" >>"$R/log"; }\n'
                 'vm_wait() { echo "vm_wait $*" >>"$R/log"; }\nvm_reboot() { echo "vm_reboot $*" >>"$R/log"; }\n'
                 'gput() { echo "gput $*" >>"$R/log"; }\n')
        (self.t / "log").write_text("")
        r = bash(f"{STUBS}G={guest} R={self.t} T=/testvm gkey=GKEY rkey=RKEY OSTREE_STATE='echo state'\n{plain}{before}{MAIN}{script}")
        return r, (self.t / "log").read_text().splitlines()


class Esp(Guest):
    def run_esp(self, says=DUMP_SAYS, rc=1, mounted=1, mount_rc=0, shim=True):
        self.exe("bin/mountpoint", f"exit {mounted}")
        self.exe("bin/findmnt", "echo /dev/sdz1")
        self.exe("bin/mount", f'echo "mount $*" >>{self.t}/log; exit {mount_rc}')
        self.exe("bin/bko-holt", f"echo note >&2; cat {self.t}/says >&2; exit {rc}")
        (self.t / "says").write_text(says + "\n")
        if shim:
            (self.t / "efi/EFI/fedora/shimx64.efi").touch()
        script = bash(MAIN + 'printf %s "$RAKUOS_ESP"', {"G": "x"}).stdout
        for a, b in (("/root/bko-holt", f"{self.t}/bin/bko-holt"), ("/run/bko-m1", f"{self.t}/m1"),
                     ("ls /boot/efi", f"ls {self.t}/efi")):
            self.assertIn(a, script)
            script = script.replace(a, b)
        (self.t / "log").write_text("")
        r = bash(script, {"PATH": f"{self.t}/bin:{os.environ['PATH']}"})
        return r, (self.t / "log").read_text().splitlines()

    def test_the_command_dump_prints_is_run_as_printed(self):
        r, log = self.run_esp()
        self.assertEqual((r.returncode, log), (0, [MOUNT]), r.stdout + r.stderr)
        self.assertEqual(r.stdout.splitlines()[0], MOUNT)
        self.assertIn("shimx64.efi", r.stdout)

    def test_anything_else_fails_and_mounts_nothing(self):
        for want, kw in (("mounted before the dump: /dev/sdz1", {"mounted": 0}), ("did not stop", {"rc": 0}),
                         ("no mount command in what dump said: bko-holt: no", {"says": "bko-holt: no"}),
                         ("no mount command", {"says": DUMP_SAYS.replace("/dev/vda1", "/dev/vda1; reboot;")})):
            r, log = self.run_esp(**kw)
            self.assertEqual((r.returncode, log), (1, []), want)
            self.assertIn(want, r.stdout)

    def test_a_failed_mount_or_no_shim_fails(self):
        self.assertNotEqual(self.run_esp(mount_rc=32)[0].returncode, 0)
        (self.t / "efi/EFI/fedora/shimx64.efi").unlink()
        self.assertNotEqual(self.run_esp(shim=False)[0].returncode, 0)

    def test_what_the_report_says(self):
        for rc, want in ((0, "PASS rakuos: the EFI partition for the source system's dump"), (1, "FAIL rakuos: the EFI partition at")):
            r, _ = self.ht1("rakuos_mount_esp source GKEY", before=f"sshk() {{ echo '{MOUNT}'; return {rc}; }}\n")
            self.assertIn(want, r.stdout)
            self.assertIn(MOUNT, r.stdout)
            self.assertEqual(r.returncode, rc, r.stderr)


class Layers(Guest):
    def record(self, options=OVERLAY, user=".user.3", rpms="b-1\\na-1", history=0, run=0, packages="hello hello\n",
               layered="pv-1:1.12-2\\nhello-2.12.3-2\\n"):
        """What the state command says of a guest with these layers."""
        for d in (".user.2", ".user.3", ".txn-12"):
            (self.t / "layers" / d).mkdir(exist_ok=True)
        (self.t / "layers/user").unlink(missing_ok=True)
        if user:
            (self.t / "layers/user").symlink_to(user)
        self.exe("bin/findmnt", f"echo '{options}'")
        self.exe("bin/rpm", f'printf "{rpms}"')
        self.exe("bin/rum", f"case $* in list) printf '{layered}' ;; layer-history) echo 'No earlier package layer sets'; exit {history} ;; esac")
        self.exe("bin/timeout", 'shift; exec "$@"')
        self.exe("usr/bin/hello", f"echo 'hello 2.12'; echo more; exit {run}")
        # (find -printf is GNU's: macOS has none.)
        self.exe("bin/find", 'for f in "$1"/.[a-z]* "$1"/*; do [[ -d $f || -L $f ]] || continue; n=${f##*/}\n'
                 '[[ $n == .txn-* ]] || echo "generation $n $(readlink "$f")"; done')
        (self.t / "packages").write_text(packages)
        script = self.ht1('printf %s "$OSTREE_STATE"')[0].stdout
        for a, b in ((LAYERS, f"{self.t}/layers"), ("/etc/bko-layer-packages", f"{self.t}/packages"), ("== /usr/*", f"== {self.t}/usr/*")):
            self.assertIn(a, script)
            script = script.replace(a, b)
        return bash(script, {"PATH": f"{self.t}/bin:{self.t}/usr/bin:{os.environ['PATH']}"}).stdout.splitlines()

    def test_the_record(self):
        self.assertEqual(self.record(), [
            "state", "== package layers", "usr " + OVERLAY.split(",")[2],
            "generation .user.2 ", "generation .user.3 ", "generation user .user.3", "No earlier package layer sets",
            "rpm a-1", "rpm b-1", "layer-rpm hello-2.12.3-2", "layer-rpm pv-1:1.12-2", f"layered hello: {self.t}/usr/bin/hello: hello 2.12", "layers whole"])

    def test_a_layer_that_is_not_there_is_never_whole(self):
        for want, kw in (("no layer among the lower", {"options": "ro,lowerdir=/run/rakuos/base-usr"}), ("no layer among", {"options": ""}),
                         ("no generation of the user layer", {"user": ""}), ("layer-history failed", {"history": 1}),
                         ("rpm -qa lists nothing", {"rpms": ""}), ("rum list has no hello", {"layered": "hello-doc-2.12\\n"}), ("the layered hello does not run", {"run": 1}),
                         ("the layered nosuch does not run", {"packages": "hello hello\nnosuch nosuch-program\n"}),
                         ("no layered program", {"packages": ""})):
            last = self.record(**kw)[-1]
            self.assertTrue(last.startswith("layers not whole, "), last)
            self.assertIn(want, last)

    def check(self, who, **files):
        for f in (self.t / "logs").glob("*"):
            f.unlink()
        for name, text in files.items():
            (self.t / "logs" / (name.replace("_", "-") + ".txt")).write_text(text)
        r, _ = self.ht1(f"rakuos_layers_check {who}")
        return r.returncode, r.stdout.splitlines()

    def test_both_deployments_are_held_to_the_source(self):
        a, b = ("cmdline %s\n== package layers\nrpm %s\nlayered hello: x\nlayers whole\n" % x for x in (("1", "a"), ("2", "b")))
        src = {"source_ostree": a, "source_ostree_rollback": b}
        rc, said = self.check("source", **src)
        self.assertEqual((rc, len(said), said[0].split(":")[0]), (0, 1, "PASS rakuos"))
        rc, said = self.check("restored", **src, restored_ostree=a.replace("cmdline 1", "cmdline 3"), restored_ostree_rollback=b)
        self.assertEqual(rc, 0, said)
        for bad in ({"restored_ostree": a, "restored_ostree_rollback": a}, {"restored_ostree": b, "restored_ostree_rollback": b},
                    {"restored_ostree": a}, {"restored_ostree": a, "restored_ostree_rollback": b.replace("whole", "not whole, rpm -qa lists nothing")}):
            rc, said = self.check("restored", **src, **bad)
            self.assertEqual((rc, len(said), said[0].split(":")[0]), (1, 1, "FAIL rakuos"), said)
        self.assertEqual(self.check("source", source_ostree=a)[0], 1)


class Starts(Guest):
    def test_each_start_of_the_guest_waits_for_its_jobs(self):
        r, log = self.ht1("vm_wait GKEY && vm_reboot GKEY && vm_wait RKEY LOG", before="declare -f sshk >/dev/null\n")
        self.assertEqual((r.returncode, r.stdout), (0, ""), r.stderr)
        self.assertEqual([x.split(" | ")[0] for x in log],
                         ["vm_wait GKEY", "gput GKEY /testvm/rakuos/guest.sh /run/bko-guest.sh", "sshk GKEY",
                          "vm_reboot GKEY", "gput GKEY /testvm/rakuos/guest.sh /run/bko-guest.sh", "sshk GKEY", "vm_wait RKEY LOG"])
        self.assertRegex((TESTVM / "rakuos/guest.sh").read_text(), r"(?m)^wait\)$")

    def test_jobs_that_do_not_end_are_a_fail(self):
        r, _ = self.ht1("vm_wait GKEY", before="sshk() { echo 'still waiting for: x'; return 1; }\n")
        self.assertIn("FAIL rakuos: its own jobs", r.stdout)
        self.assertIn("still waiting for: x", r.stdout)
        r, log = self.ht1("vm_wait GKEY || echo no ssh", before="vm_wait() { return 1; }\n")
        self.assertEqual((r.stdout, log), ("no ssh\n", []))

    def test_a_unit_that_timed_out_is_started_once_more(self):
        self.exe("bin/systemctl", f"""echo "$*" >>{self.t}/log
case $* in
--failed*) echo "slow.service loaded failed failed Slow"; echo "stuck.service loaded failed failed x"; echo "bad.service loaded failed failed y" ;;
"show -p Result --value bad.service") echo exit-code ;;
show*) echo timeout ;;
"start stuck.service") exit 1 ;;
esac""")
        script = self.ht1('printf %s "$RAKUOS_WAIT"')[0].stdout
        self.assertIn("/run/bko-guest.sh wait", script)
        for jobs, rc in (("exit 0", 0), ("exit 1", 1)):
            self.exe("guest.sh", jobs)
            (self.t / "log").write_text("")
            r = bash(script.replace("/run/bko-guest.sh", f"{self.t}/guest.sh"), {"PATH": f"{self.t}/bin:{os.environ['PATH']}"})
            started = [x for x in (self.t / "log").read_text().splitlines() if x.startswith("start ")]
            self.assertEqual((r.returncode, started), (rc, [] if rc else ["start slow.service", "start stuck.service"]), r.stderr)
            self.assertEqual(r.stdout.splitlines(), [] if rc else [
                "slow.service timed out as it started; started once more: runs",
                "stuck.service timed out as it started; started once more: failed again"])

    def test_bash_reads_each_command(self):
        cmd = """[[ -n x ]] && for i in 1 2; do echo "$i 'q' \\"d\\" \\\\ $(echo sub)"; done; cat"""
        r, _ = self.ht1(f"""C=$(cat <<'EOC'\n{cmd}\nEOC\n)\nprintf in | sshk GKEY "$C" tail\nsshk RKEY plain words""".replace("tail", "-"),
                        before="""sshk() { [[ $1 == GKEY ]] || { echo "to $*"; return; }; sh -c "$2"; }\n""")
        self.assertEqual(r.stdout.splitlines(), ["""1 'q' "d" \\ sub""", """2 'q' "d" \\ sub""", "into RKEY plain words"], r.stderr)
        # What the login shell (fish) reads has no word of its own to misread.
        _, log = self.ht1("sshk GKEY 'for i in 1; do :; done'")
        self.assertRegex(log[0], r'^sshk GKEY \| bash -c "\$\(echo [A-Za-z0-9+/=]+ \| base64 -d\)"$')

    def test_the_record_is_not_beside_the_first_start(self):
        self.assertEqual(self.ht1('echo "$HT_OVERLAP"')[0].stdout, "0\n")

    def test_another_guest_keeps_its_own(self):
        for g in ("kinoite45", "kinoite44", "openkylin", "solus49"):
            r, log = self.ht1('echo "$OSTREE_STATE ${HT_OVERLAP:-unset}"; vm_wait GKEY; vm_reboot GKEY; sshk GKEY a b', guest=g)
            self.assertEqual((r.stdout, log), ("echo state unset\n", ["vm_wait GKEY", "vm_reboot GKEY", "sshk GKEY | a b"]), g)


class Files(Guest):
    def test_no_cell_keys_a_word_of_it(self):
        for path in (HT1, VM_MOUNT):
            rest = keys.only_text(path.read_bytes(), None)
            self.assertNotIn(b"rakuos", rest.lower(), path.name)

    def test_where_the_phases_call_it(self):
        def order(name, *words):
            text = function(HT1, name)
            at = [text.index(w) for w in words]
            self.assertEqual(at, sorted(at), name)
        order("ostree_source", 'cmp -s "$L/source-grubenv-before.txt"', "rakuos_layers_check source || return 1")
        order("phase_source", "ostree) ostree_source", "/root/bko-holt\n", 'rakuos_mount_esp source "$gkey" ||', "/root/bko-holt dump")
        order("phase_verify", 'rakuos_mount_esp restored "$gkey"', "/root/bko-holt dump", "|| ostree_verify", "rakuos_layers_check restored")

    def test_what_every_run_must_say(self):
        r = bash(f"G=rakuos45\nht_always() {{ echo listed; }}\n{ROWS}ht_always")
        rows = [x.split(" ", 3) for x in r.stdout.splitlines()[1:]]
        self.assertEqual(len(rows), 6, r.stderr)
        text = HT1.read_text()
        for phase, n, guest, words in rows:
            self.assertIn(phase, ("source", "verify"))
            self.assertTrue(all(re.fullmatch(guest, g) for g in ("rakuos45", "rakuos45-luks")))
            words = re.sub(r"source$|(?<=the )(source|restored)(?= system's package)|(?<=for the )restored$", "$1", words)
            self.assertIn(f'ok "{words}', text)
        self.assertEqual(bash(f"G=kinoite44\nht_always() {{ echo listed; }}\n{ROWS}ht_always").stdout, "listed\n")
        self.assertEqual(bash(f"G=rakuos45\nht_always() {{ :; }}\n{ROWS}ht_always").stdout, "")

    def test_a_private_guest_and_its_typed_passphrase(self):
        d = self.t / "rakuos45-luks"
        d.mkdir()
        (d / "console-passphrase").write_text("secret")
        (d / "rakuos45-luks.qcow2").touch()
        (d / "vm-run-options").write_text("--uefi --no-secure-boot --guest-vars uefi-vars.fd --memory 4096\n")
        text = HT1.read_text()
        a = text[text.index("GD=$W/vms/$G\n"):text.index("# t2-only: uc24-fde\n# uc24-fde (docs/design/ubuntu-core.md, HoltTest1's cell c;")]
        b = text[text.index('gpass=""; for f in console-passphrase'):text.index("# t2-only: guest-key\n# HT_GUEST_KEY=FILE")]
        script = (f"set -u; W=/none G=rakuos45-luks RESCUER=r\n{a}{b}" + 'ckey=$gpass; [[ $gpass != */luks-keyfile ]] || ckey=""\n'
                  'echo "$ckey|$GVFROM|${fw[*]}|${imgs[*]}"')
        self.assertIn('ckey=$gpass; [[ $gpass != */luks-keyfile ]] || ckey=""\n', text)
        r = bash(script, {"HT_GUEST_DIR": str(d)})
        self.assertEqual(r.stdout, f"{d}/console-passphrase|{d}/uefi-vars.fd|--uefi --no-secure-boot --memory 4096|{d}/rakuos45-luks.qcow2\n", r.stderr)
        self.assertEqual(bash(script, {"HT_GUEST_DIR": str(self.t)}).returncode, 2)
        # The prompt of the LUKS guest's first start (facts.txt, A14), as console-boot.py looks for it.
        prompt = re.search(r'^PROMPT = re\.compile\(rb"(.*)"\)$', (TESTVM / "console-boot.py").read_text(), re.M).group(1)
        self.assertTrue(re.search(prompt.encode(), b"\nPlease enter passphrase for disk root::"))


class VmMount(Guest):
    ESP = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b"

    def mount(self, parts, os_id="rakuos", mounted=1, dep="dep"):
        """(exit, output, mounts) of vm-mount's block on PARTS, "NAME DISK TYPE" each, /boot on nbd0p2."""
        osr = self.t / "mp/dep/usr/lib/os-release"
        osr.parent.mkdir(parents=True, exist_ok=True)
        osr.write_text(f"NAME=x\nID={os_id}\n")
        table = "".join(f'[[ ${{*: -1}} != /dev/{n} ]] || case $2 in PKNAME) echo {d} ;; *) echo "{t}   {d}" ;; esac\n'
                        for n, d, t in (p.split() for p in parts))
        r = bash(f"""{STUBS}set -e
undo() {{ echo undone; }}; die() {{ echo "$*"; exit 1; }}
guest_file() {{ [[ -f $1$2 ]] && echo "$1$2"; }}
mountpoint() {{ return {mounted}; }}
findmnt() {{ echo /dev/nbd0p2; }}
lsblk() {{ {table}:; }}
mount_fs() {{ echo "mount $1 ${{2#"$mp"}} [$3]"; }}
trap 'echo ERR trap' ERR
mp={self.t}/mp ostree_dep={dep}
parts=({" ".join("/dev/" + p.split()[0] for p in parts)})
{blocks(VM_MOUNT, "rakuos")[0]}""")
        return r.returncode, r.stdout.splitlines()

    BOOT = "nbd0p2 nbd0 0fc63daf-8483-4772-8e79-3d69d8477de4"

    def test_the_one_on_boots_disk_is_mounted(self):
        for more in ([], [f"nbd1p1 nbd1 {self.ESP}"]):
            rc, said = self.mount([f"nbd0p1 nbd0 {self.ESP}", self.BOOT, *more])
            self.assertEqual((rc, said[0], len(said)), (0, "mount /dev/nbd0p1 /boot/efi []", 2), said)

    def test_none_or_two_is_no_mount_at_all(self):
        for parts in ([self.BOOT], [self.BOOT, f"nbd1p1 nbd1 {self.ESP}"], [f"nbd0p1 nbd0 {self.ESP}", self.BOOT, f"nbd0p4 nbd0 {self.ESP}"]):
            rc, said = self.mount(parts)
            self.assertEqual((rc, said[0]), (1, "undone"), said)
            self.assertIn("EFI partitions on /boot's disk", said[1])

    def test_another_system_or_a_mount_that_is_there_is_left_alone(self):
        parts = [f"nbd0p1 nbd0 {self.ESP}", self.BOOT]
        for kw in ({"os_id": "fedora"}, {"os_id": "solus"}, {"mounted": 0}, {"dep": "''"}):
            self.assertEqual(self.mount(parts, **kw), (0, []), kw)


if __name__ == "__main__":
    unittest.main()
