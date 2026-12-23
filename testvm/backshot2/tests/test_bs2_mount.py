"""ht1-bs2.sh's bs2_mount: a transactional source with an update pending mounts
its booted slot as / for the case's own plant, backup and fsmeta record
(bs2all-20261128-101037 microos: the pending slot was backed up)."""

import os
import subprocess
import unittest

BS2 = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


class TestBs2Mount(unittest.TestCase):
    def test_bs2_mount_takes_the_booted_slot(self):
        # bs2_mount, both ways, with a stub vm-mount: a transactional source with an update
        # pending mounts its booted slot as / (VM_MOUNT_BTRFS_ROOT, as ht1.sh's phase_backup),
        # not the btrfs default (the pending slot): bs2all-20261128-101037 microos.
        import re, tempfile, json as J
        with open(os.path.join(BS2, "ht1-bs2.sh")) as f:
            fn = re.search(r"^bs2_mount\(\) \{.*?^\}\n", f.read(), re.M | re.S).group(0)
        with open(os.path.join(BS2, "..", "holttest1d", "ht1-tu.sh")) as f:
            fn += re.search(r"^tu_mount_root\(\) \{.*?^\}\n", f.read(), re.M | re.S).group(0)
        def run(how, pending):
            with tempfile.TemporaryDirectory() as R:
                os.makedirs(f"{R}/dumps"); os.makedirs(f"{R}/logs")
                t = {"pending_update": pending, "booted": {"path": "@/.snapshots/3/snapshot"},
                     "default": {"path": "@/.snapshots/7/snapshot"}}
                with open(f"{R}/dumps/src.json", "w") as f:
                    J.dump({"boot": {"transactional": t}}, f)
                with open(f"{R}/vm-mount", "w") as f:
                    f.write('#!/bin/bash\necho "args=$* root=${VM_MOUNT_BTRFS_ROOT-unset}"\n')
                os.chmod(f"{R}/vm-mount", 0o755)
                sh = (f"R={R} T={R} SRC_MP=/mnt/src gpass= extra_src=() src=(src-0.qcow2)\n{fn}"
                      f'bs2_mount {how}; echo "rc=$? mounted=$HT_MOUNTED after=${{VM_MOUNT_BTRFS_ROOT-unset}}"\n')
                out = subprocess.run(["bash", "-c", sh], capture_output=True, text=True).stdout.strip()
                with open(f"{R}/logs/backup-mount.log") as f:
                    return f.read().strip(), out
        log, out = run("ro", True)
        self.assertEqual(log, "args=--ro src-0.qcow2 /mnt/src root=@/.snapshots/3/snapshot")
        self.assertEqual(out, "rc=0 mounted=/mnt/src after=unset")  # local to the call
        log, _ = run("rw", True)
        self.assertEqual(log, "args=src-0.qcow2 /mnt/src root=@/.snapshots/3/snapshot")
        log, _ = run("ro", False)  # no update pending: the default is the booted slot
        self.assertEqual(log, "args=--ro src-0.qcow2 /mnt/src root=")


if __name__ == "__main__":
    unittest.main()
