# OS branches: adding a Linux OS to bko-holt's supported list

Each new OS is developed on its own short-lived branch `os/<name>` (lower
case, no version: `os/mocaccino`), in its own worktree, and merged when the
OS passes its gate. CLAUDE.md ("OS branches") holds the rules; this file
holds the procedure and the prompt that starts a session.

## The flow

1. **Cut.** From `origin/main`, or from the controller branch that already
   holds the OS's rehearsed work. The session doesn't decide which: the
   user's prompt names the base. The worktree is `~/git/backotter-os-<name>`.
   Nothing is ever committed to `main`, `og1/*` or `og2/*` from this branch.
2. **Keep it current.** At the start of each work day, merge `origin/main`
   into it. Clean merges only; on a conflict stop and report.
3. **Gate.** "Supported" means all of these hold, in this order:
   - the design doc (`docs/design/<name>.md`): sources, the installer's
     layout, the list of unverified assumptions;
   - the QEMU rehearsal of the bootstrap PASSes;
   - bko-holt's support: the `SUPPORTED` row in `holt/src/osrel.rs` and
     whatever its restore needs (initramfs remake, bootloader, package
     store, key slots), with unit tests and a scenario;
   - adversarial review of every `holt/src` change (High effort);
   - HoltTest of the OS's restore, and an fsmeta/judge comparison of
     restore output: the user approves the result;
   - a BackShot1 run on a real testbed (x13, g3 or a100: any one counts;
     user, 2026-12-14), only after the user says so, on the disk
     serial the user confirms;
   - the row in `docs/design/bs1-all.md`, and a memory note.
4. **Merge.** The session reports "ready to merge" with the gate's evidence.
   The main machine (`mac-main`) or Bigfoot (CLAUDE.md, "Merging on
   Bigfoot") merges the branch into `main` with `--no-ff`, and then the branch is deleted. A branch that stalls for more
   than a week is reported to the user, not left to drift.

What an OS branch never does: run `testvm/sync-hosts.sh` (it tests from a
`~/backotter-work/<name>-wt` copy on a host), take the farm claim, publish
images to the vm-store, add farm guests, or commit to the forks. Those go in
its report. Shared files (`holt/src/osrel.rs`, `holt/src/load/commands.rs`,
`holt/src/scenarios.rs`, `testvm/realworld/backshot1/bs1-*`) are touched in
small, self-contained hunks, so two OS branches merge cleanly. Tests must not
hard-code the full SUPPORTED list or a new name's neighbours in it: check
membership (`SUPPORTED.iter().any(..)`), in the OS's own scenario file.

## The prompt

Fill in the four fields and send it to a fresh session.

```
In the BackOtter repo (github.com/mchobbit/backotter), your task is adding
<OS NAME AND RELEASE> to bko-holt's supported Linux OSes, by the OS-branch
flow: read CLAUDE.md (all of it, "OS branches" in particular) and
docs/os-branches.md first, and follow them.

- Branch: os/<name>, cut from <BASE: origin/main, or a named branch/commit>,
  in its own worktree ~/git/backotter-os-<name>. Work only there. Never
  commit to main, og1/* or og2/*, never run sync-hosts.sh, never take the
  farm claim. Commit under the lock CLAUDE.md gives; push
  os/<name> by its push rule.
- Where it stands: <WHAT EXISTS: design doc, bootstrap scripts, rehearsal
  result, known gaps — or "nothing yet">.
- Install target: <the ISO and its sha256, the layout (ESP, LUKS or not,
  file system), Secure Boot on or off>.

Work through the gate in docs/os-branches.md in order. Before downloading
an ISO, check whether a newer release is out, and ask me. Rehearse on a
host from testvm/pick-host, under cmp-run.sh --reserve in /mnt/bko-ram,
from a copy in ~/backotter-work/<name>-wt, checking disk space first: other
sessions share the farm. Source changes are made by High-effort Opus
subagents (model "opus"); changes to holt/src get an adversarial review.
Any bko-holt change that alters restore output needs my approval with the
fsmeta/judge comparison. Ask me again before touching a testbed, which many
sessions want, and only erase the disk with the serial I confirm. At the
start of each work day merge origin/main into the branch (clean merges
only). When the gate passes, update the OS's row in docs/design/bs1-all.md,
write a memory note, and report "ready to merge" with the evidence; the
main machine or Bigfoot merges it.
```
