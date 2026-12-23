# Setting up a controller machine for OtterGrind1

A controller is the machine whose `testvm/test2/t2` drives the farm: it runs
t2's drivers (long-lived processes, for days), holds t2's locks and run dirs,
and runs the Claude session with the OtterGrind1 workflow. Builds and tests
run on the farm hosts, not here. This page sets up a second controller (macOS
or Linux) next to the main Mac. The procedure itself is
[ottergrind1.md](ottergrind1.md); the house rules are in CLAUDE.md.

Before you start, agree with the user on the "Two controllers" rules in
CLAUDE.md: one farm-wide run at a time (the farm claim), the second machine
on a branch `og1/<YYYYMMDD>` pushed to origin, no fork commits there.

Prerequisite on the main Mac: this procedure itself (CLAUDE.md,
docs/ottergrind1*.md, testvm/ottergrind/, the farm-claim check in
testvm/sync-hosts.sh) must be committed on main and pushed to origin before
the new machine clones; a branch cut from origin/main without them has no
procedure. preflight's `git:og-files` check FAILs otherwise.

## 1. Packages

Needed: git, python3 3.10 or newer (t2 is stdlib only), bash, openssh
client, rsync, tar, sha256sum or shasum. Useful: jq (agents' one-liners),
flock and GNU timeout (a few unit tests skip without them), xz (one test),
shellcheck (fixers lint shell). No Go, Rust or QEMU: those run on the hosts.
To drive BackShot1's testbeds (testvm/realworld/backshot1/README.md), a Linux
controller also needs bsdtar (`libarchive-tools`), ping (`iputils-ping`) and
net-tools (`arp`) or iproute2 (`ip neigh`).

- Debian/Ubuntu:
  `sudo apt-get install -y git python3 openssh-client rsync tar coreutils util-linux jq xz-utils shellcheck avahi-daemon libnss-mdns`
  and, for OtterGrind2's workflow tests (test_ottergrind2.py, skipped
  without it), `sudo apt-get install -y --no-install-recommends nodejs`
- Fedora: `sudo dnf install -y git python3 openssh-clients rsync tar coreutils util-linux jq xz ShellCheck avahi nss-mdns`
- Arch: `sudo pacman -S --needed git python openssh rsync tar coreutils util-linux jq xz shellcheck avahi nss-mdns`
- macOS: the system git, ssh, rsync (openrsync works), tar, bash 3.2 and
  shasum do. Install python3 3.10+ (python.org, MacPorts or Homebrew) and jq;
  `coreutils` gives `timeout`/`gtimeout`, `flock` is a separate package.

mDNS: the farm hosts are named `HOST.local`. On Linux enable avahi
(`sudo systemctl enable --now avahi-daemon`) and make sure `/etc/nsswitch.conf`
has `mdns4_minimal [NOTFOUND=return]` before `dns` on the `hosts:` line. The
machine must be on the farm's LAN (or a VPN that carries mDNS); otherwise use
`HostName` lines in ~/.ssh/config (step 3).

Keep the machine awake for the whole run (t2 drivers live on it, and an
update round holds vm-update's fleet lock over one ssh): macOS
`caffeinate -dimsu` in a terminal; Linux `systemd-inhibit
--what=sleep:idle:handle-lid-switch --why=OtterGrind1 sleep infinity` (or
disable suspend). Do not log out: the session, its agents and the ssh agent
must live for days (on Linux run it in a terminal that stays, or under
tmux/screen).

Claude Code: the run is a Workflow script, so the account's Claude Code must
offer the Workflow tool (ask the session whether it has it; without it the
run cannot be launched). It runs unattended for days, so:
- the account's plan must carry several days of agents (the in-script usage
  guard needs a `get_usage` tool, which a plain CLI install may not have;
  then nothing slows the run down);
- the user sets up the permissions before the run, in
  `~/.claude/settings.json` or the clone's `.claude/settings.local.json`
  (never committed). Claude must not change its own permission settings.
  The run's agents need at least, as allow rules:

  ```json
  ["Bash(ssh m@*)", "Bash(ssh -o *)", "Bash(rsync *)",
   "Bash(testvm/*)", "Bash(./testvm/*)", "Bash(~/git/backotter/testvm/*)",
   "Bash(FARM_CLAIM_OWNER=* testvm/sync-hosts.sh *)",
   "Bash(python3 *)", "Bash(nohup *)", "Bash(cd *)", "Bash(sleep *)", "Bash(date *)",
   "Bash(git status*)", "Bash(git log *)", "Bash(git diff*)", "Bash(git show *)",
   "Bash(git -C *)", "Bash(git add *)", "Bash(git commit *)", "Bash(git fetch *)",
   "Bash(git merge *)", "Bash(git push origin og1/*)", "Bash(git push origin og2/*)", "Bash(git worktree *)",
   "Bash(mkdir *)", "Bash(rmdir /tmp/bko-commit.lock)", "Bash(until *)",
   "Bash(grep *)", "Bash(tail *)", "Bash(head *)", "Bash(wc *)", "Bash(jq *)",
   "Bash(kill -TERM *)", "Bash(kill -0 *)"]
  ```

  Compound lines (`cd X && ...`, loops) may still ask. Before leaving it
  alone, watch the first cycle's Start agent and add what it asked for.

## 2. Clones

GitHub first: cloning over ssh and pushing the run's branch need a GitHub
credential with write access to mchobbit/backotter and read access to the
three forks. Either the user adds this machine's public key to their GitHub
account, or adds it as a deploy key with write on backotter and read-only
deploy keys on the forks (the user's choice). Check with
`git ls-remote git@github.com:mchobbit/backotter.git HEAD` and, after cutting
the branch below, `git push --dry-run origin og1/DATE`.

```sh
mkdir -p ~/git && cd ~/git
git clone git@github.com:mchobbit/backotter.git
```

The default paths are `~/git/backotter` (the workflow's `repo`) and `~/git`
for the forks (`BKO_GIT`); other paths work if you set the arg and the
variable.

The forks, for GateTest2's fork layers (gate:fork:*). Clone them even though
the second controller makes no fork commits:

```sh
for r in restic rustic rustic_core; do
  git clone -b backotter git@github.com:mchobbit/$r.git ~/git/$r
done
git -C ~/git/restic remote add upstream https://github.com/restic/restic.git
git -C ~/git/rustic remote add upstream https://github.com/rustic-rs/rustic.git
git -C ~/git/rustic_core remote add upstream https://github.com/rustic-rs/rustic_core.git
```

The main Mac's forks may carry unpushed `backotter` commits (preflight on
the Mac WARNs about them). A clone then tests older forks, and fork-keyed
gate rows differ between the controllers. Ask the user to push them first,
or accept that difference.

For the branch flow, cut the run's branch from origin/main:
`git -C ~/git/backotter switch -c og1/20261210 origin/main`.

Git identity: `git config user.name` / `user.email` as the user wants for
this machine. Commits end with the Co-Authored-By line (the workflow's
`coauthor` arg).

## 3. ssh to the farm

The controller logs in as `m` to every host OtterGrind1 uses (chopin,
cinqcent, cage, czerny, copland, clementi), non-interactively
(t2 uses `BatchMode=yes`). It needs no access to Bigfoot.

1. Make a key for this machine: `ssh-keygen -t ed25519 -f ~/.ssh/id_ed25519_bko -C "<machine label>"`.
2. The user adds the public key to `~m/.ssh/authorized_keys` on each of the
   six hosts (their decision, host by host; never Bigfoot).
3. Load the key into an agent (BatchMode cannot ask for a passphrase):
   `ssh-add ~/.ssh/id_ed25519_bko` (macOS: `ssh-add --apple-use-keychain`).
   On Linux, `SSH_AUTH_SOCK` must be set in the shell that starts Claude
   Code (check `ssh-add -l` there); a systemd user ssh-agent or the desktop's
   agent keeps it across terminals. A key without a passphrase works too, if
   the user accepts that.
4. `~/.ssh/config`:

   ```
   Host chopin.local cinqcent.local cage.local czerny.local copland.local clementi.local
       User m
       IdentityFile ~/.ssh/id_ed25519_bko
       IdentitiesOnly yes
       ServerAliveInterval 15

   # Only if chopin.local does not resolve here: its LAN address is the "ip"
   # of its row in testvm/hosts.json; HostKeyAlias keeps known_hosts under
   # its name.  The same shape works for any host whose "ip" you learn: only
   # chopin has one in hosts.json; ask the user for the others, or resolve
   # them from chopin (ssh m@chopin.local getent hosts cinqcent.local).
   # Host chopin.local
   #     HostName <chopin's ip from testvm/hosts.json>
   #     HostKeyAlias chopin.local
   ```

5. Record the host keys: `ssh m@chopin.local true` once per host, checking each
   fingerprint with the user.

## 4. Controller state copied from the main Mac

t2 keeps some state only on its controller (`T2_MAC_ROOT`, default
`~/backotter-work/test2`). Copy these from the main Mac; do not copy the
rest.

| Path under ~/backotter-work | Size (2026-12) | Why |
|---|---|---|
| `test2/guest-baselines/` | ~3 MB | Required. The accepted guest log lines (written only by `t2 guest-lines --accept`); without them every guest's known churn FAILs lines-only. |
| `test2/ledger/mac.jsonl` | ~6 MB | Required. The rows only a controller writes (gate:selftest, accepted classes); without it those cells look never run. |
| `test2/holt-ref/` | ~70 MB | Recommended. The weekly VM reference for holt cross builds. |
| `og3b/NOTES.md`, `loop12h/NOTES.md`, `og4/NOTES.md` | small | Earlier rounds' notes for the auto-accept search; pass them as `prior_notes`. |

Not copied: `test2/ledger/HOST.jsonl` and `wear-*` (`t2 pull` rebuilds them),
`test2/runs/` (a run resumes only where it started), `test2/facts`, `batches`
(regenerated), `holt-warm/` (each controller keeps its own; the first warm
build is cold).

On the main Mac (it pushes, so the new machine needs no access to the Mac;
NEW is the new machine's ssh destination, so NEW runs an ssh server that
takes the Mac's key: Linux sshd, macOS Remote Login; the user decides):

```sh
ssh NEW 'mkdir -p backotter-work/test2/ledger backotter-work/og-history'
rsync -a ~/backotter-work/test2/guest-baselines ~/backotter-work/test2/holt-ref NEW:backotter-work/test2/
rsync -a ~/backotter-work/test2/ledger/mac.jsonl NEW:backotter-work/test2/ledger/
for d in og3b loop12h og4; do rsync -a ~/backotter-work/$d/NOTES.md NEW:backotter-work/og-history/$d-NOTES.md; done
```

Then on the new machine: `cd ~/git/backotter && testvm/test2/t2 pull`.

Copy the baselines and mac.jsonl right before a run, not weeks ahead: both
change on every controller as it runs. A second time (the new machine
already has state): never copy over it; copy into a scratch dir and merge, as
in the hand-back below, the other way round.

### Hand-back after a run

The second controller's accepted lines and controller rows must reach the
main Mac, or its next run FAILs the same lines again. Never `rsync` them over
the Mac's own (a guest accepted on both sides would lose one side's lines).
With the user's OK and no t2 run live on the Mac, on the Mac:

```sh
mkdir -p ~/backotter-work/from-NEW/test2/ledger
rsync -a NEW:backotter-work/test2/guest-baselines ~/backotter-work/from-NEW/test2/
rsync -a NEW:backotter-work/test2/ledger/mac.jsonl ~/backotter-work/from-NEW/test2/ledger/
cd ~/git/backotter
testvm/ottergrind/merge-controller-state ~/backotter-work/from-NEW/test2 --dry-run
testvm/ottergrind/merge-controller-state ~/backotter-work/from-NEW/test2
```

It unions each guest's accepted lines and appends through t2's ledger writer
the rows the Mac lacks; it refuses while a t2 run is live there. Then
`rm -r ~/backotter-work/from-NEW`.

## 5. Environment

| Variable | Default | Set it when |
|---|---|---|
| `T2_MAC_ROOT` | `~/backotter-work/test2` | the controller state lives elsewhere; pass the same path as the workflow's `mac_root` |
| `BKO_GIT` | `~/git` | the forks are cloned elsewhere |
| `BKO_WORK` | `~/backotter-work` | (preflight only) the work dir is elsewhere; pass `work` to the workflow too |
| `FARM_CLAIM_OWNER` | none | always: this controller's claim label, e.g. `linux-og`, never the main Mac's `mac-main` (sync-hosts.sh reads it too) |
| `FARM_CLAIM_SSH` | chopin's ssh from hosts.json | chopin is reached by another name |
| `T2_NOTIFY=0` | notifications on | there is no `pushover.sh` here (otherwise t2 prints one stderr line per run) |

Do not set `T2_HOST_ROOT`, `T2_COPY_ROOT` or `T2_WORK`: the hosts' defaults
are right. Export the variables in the shell that starts Claude Code, so the
workflow's agents inherit them.

## 6. Verify

The bin round: the promoted one is named in
`ssh m@chopin.local cat backotter-work/bko-bin/BUILD-INFO` (e.g. `rel16`);
`images`: ask the user, or leave it out (the current published images).

```sh
cd ~/git/backotter
testvm/ottergrind/preflight --owner linux-og --branch og1/20261210 --round rel16
```

It prints PASS, WARN or FAIL per check and exits 1 on any FAIL: git (not a
worktree, clean, at origin's tip of the branch, or at origin/main for a new
branch; the OtterGrind1 files committed), tools, the controller state above,
the fork clones (fetched; behind FAILs, ahead WARNs), ssh BatchMode to each
host, the bins on each host (`~/backotter-work/bko-bin`, `holt-bin`,
`roundROUND/bin`), no t2 batch beacon on any host, each host's free space on
`/bkoscratch` against t2's own floor (under it t2 refuses every run that names
the host: free some or leave the host out), each host's sync stamp
against this checkout (WARN: the claim holder syncs), and the farm claim
(free or yours). A host that is down or not on the farm yet: leave it out
with `--hosts` here and in the workflow's `hosts` arg, with the user's OK.

Then, still without touching the farm:

```sh
testvm/test2/t2 self-test
testvm/test2/t2 plan GateTest2 rel16 --hosts chopin,cinqcent,cage,czerny,copland,clementi
testvm/ottergrind/farm-claim show
```

When all pass, start OtterGrind1 as [ottergrind1.md](ottergrind1.md) says.
