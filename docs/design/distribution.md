# Spec: getting BackOtter to users (kotter.dev)

Status: D1-D8 approved by the user 2026-12-28, all as recommended. The user
agreed the direction on 2026-12-27: the website hosts packages, tarballs and
rescue images, and one script downloads, installs, upgrades and caches them.
DI1 is built, and its QEMU proof passed on debian13 and fedora44. DI2 (the
`.deb`, the `.rpm` and their removal) is built, and its proof passed on six
guests, two of them arm64. DI3 (the manifest, `verify-release` and the keys'
procedure) is built and tested, but no real key exists yet. No package is
released or signed. Nothing else is built.

Labels: **[D…]** is a decision for the user, with a recommendation.
**[A…]** is an assumption that a test must check.

## Goal

A Linux user runs one command and gets:

1. BackOtter installed, in the way that suits their system, and easy to
   upgrade and remove.
2. The rescue image that belongs to that version, checked, and offered for
   writing to a USB stick.

Out of scope: installing on the BSDs, illumos and Haiku (their rescue images
are still offered for download); the systems `bko-backup setup` refuses in v1
(bko-backup.md, "Refused in v1").

## What exists today

- **The bundle.** `stick/backup-tarball.sh` makes
  `backotter-backup-VERSION-linux-ARCH.tar` for amd64 and arm64: three static
  programs (bko-backup, bko-holt, rustic-bko), about 48 MB an architecture,
  with SHA256SUMS. The same set gives the same bytes.
- **Its install.** `bko-backup setup`, as root, checks the bundle and copies it
  to `/usr/local/lib/backotter/`. Every run checks it again and refuses a
  folder that anyone but root can write.
- **Fixed paths.** That folder was a constant in two places. Since DI1 the
  two known folders are in backup/src/run/place.rs (below, "Built (DI1)").
- **Images.** `stick/img-publish.sh SET` compresses a proven set of images on a
  build host. It doesn't upload anything. The Linux image was 1.28 GB raw and
  0.99 GB as `.xz` when measured (img-speed.md). The bundle isn't on the image.
- **Packages.** Since DI2 the same script also makes a `.deb` and an `.rpm`
  (below, "Built (DI2)"). None is released.
- **Signatures.** Since DI3 `bko-backup verify-release` checks a release's
  signed list of files (below, "Built (DI3)"). It has no keys yet.
- **Missing.** No upgrade or uninstall command for the tarball's copy, no
  download site. `https://kotter.dev/` answered 404 on 2026-12-27.
- arm64: the scripts can make its bundle, but bko-backup.md (BB13) records none
  assembled or tested yet, and img-publish's set of images has no arm64 one.
  DI2 tested arm64 packages.

## What the website holds

```
https://kotter.dev/sh                      the script
https://kotter.dev/release/latest.json     the manifest, and latest.json.minisig
https://kotter.dev/release/VERSION/        tarballs, .deb, .rpm, SHA256SUMS, and
                                           this version's own latest.json and
                                           latest.json.minisig
https://kotter.dev/deb/                    the APT repository
https://kotter.dev/rpm/                    the DNF and Zypper repository
https://kotter.dev/key/                    the public keys
```

**The manifest** is the one list of what is current. For each file it gives
the kind, version, architecture, size, SHA-256 and URL. It also has a release
number that only goes up, and its date. It names which rescue image belongs
to which bundle version, and says so when an architecture has no image.

The URLs may point elsewhere. [D1] *Recommend:* kotter.dev serves everything
small, and the images are GitHub release files. GitHub sets no bandwidth
limit on those; each file must be under 2 GiB, so the Linux image fits. A
mirror can't change a file unnoticed, because the signed manifest has its
SHA-256.

A published file never changes, except the manifest and its signature: a corrected
list or a change of keys replaces them. A new build gets a new version. Old versions
stay available, because an old backup may be easiest to restore with the
image of its time.

## Which kind each system gets

| System | Gets | Upgraded by |
|---|---|---|
| Debian, Ubuntu and their relatives (`apt-get`) | `.deb` from the APT repository | the system's own updates |
| Fedora, RHEL and relatives (`dnf`), openSUSE (`zypper`) | `.rpm` from the RPM repository | the system's own updates |
| Any other Linux that setup accepts | the tarball | running the script again |
| A system in "Refused in v1" | no install; the image and "try it" are offered | |

The choice follows the package manager that is there, not a list of distro
names. An immutable system is recognised first and never gets a package.

The programs are static, so one `.deb` and one `.rpm` for each architecture
serve every version of every distro. [D2] *Recommend:* no Arch, Alpine, Void
or other packages at first; those systems use the tarball.

## The packages

- **Same bytes.** Each package holds the three programs from the same
  `backup-bin` set as the tarball, with its SHA256SUMS. The build must not
  strip or change them (that would break SHA256SUMS).
- **Place.** Packages may not own files in `/usr/local`. They use
  `/usr/libexec/backotter/`, and `/usr/sbin/bko-backup` is a link to it.
  [A1] SELinux on Fedora lets the timer run programs from there.
- **What this needs in bko-backup.** The two fixed paths become "the folder
  this program runs from", if it is one of the two known places. The service
  file and cron line already name a path, so setup writes the right one.
  Setup run from the package's folder copies nothing.
- **The package doesn't set up backups.** It installs files and prints "now run
  `sudo bko-backup setup`". Setup needs answers and a password.
- **Upgrade during a backup.** A package manager may replace the programs while
  a run is using them. The run must not mix versions: it copies bko-holt and
  rustic-bko into RAM when it checks them, and starts those copies afterwards
  (below, "Built (DI1)": why not from the open files, as first planned). [A2]
  This works inside the run's private mount namespace.
- **Removing.** Removing the package stops and removes the timer or cron file.
  It never touches backups, and it leaves `/var/lib/backotter/` (the settings
  and the repository password) and says so. An APT purge doesn't delete it
  either: that password may be the user's only copy. The logs and the cache
  stay too. While a backup, a check or setup runs, the removal is refused.
- **One kind at a time.** If the tarball's copy is there, the script asks to
  switch: it installs the package, points the timer at it, checks that, then
  removes the old copy. Setup refuses to continue while both are there.

## The script

One POSIX `sh` file. It is also shipped inside the bundle and the packages as
`backotter-get`, so an installed machine can fetch an image without piping
anything from the web.

```
curl -fsSL https://kotter.dev/sh | sh
wget -qO- https://kotter.dev/sh | sh
```

The site shows both, and a third way: download, read, then run.

### Rules

- Everything is inside functions, and the last line calls `main`. A download
  that is cut short runs nothing.
- Questions are read from `/dev/tty`, since the pipe is the script's input.
  With no terminal it does only what its options say, or stops.
- It starts as the normal user and downloads as that user. It says why it
  needs root before it asks, then uses `sudo`, `doas` or `run0`, whichever is
  there. If none is, it prints the commands for root to run.
- It never installs other software without asking.
- Running it again is safe: it upgrades what is old and says "up to date"
  when nothing is.
- It sends nothing about the machine. The server sees only which files are
  downloaded.

### Menu

1. **Install or upgrade BackOtter.**
2. **Get the rescue image**, and offer to write it to a USB stick.
3. **Try it without installing.**
4. **Remove BackOtter.**

As options: `sh -s -- install | image | try | remove`, with `--yes`,
`--tarball` (no package) and `--version V`.

After an install it always offers the image. It says plainly that an image
kept only on this computer is no help when this computer's disk fails.

### Try it without installing

bko-holt and rustic-bko run without being installed, so "try it" can show the
machine's layout (`bko-holt dump`) and make a manual backup. `bko-backup run`
can't do this today: it needs the settings that setup writes, and it runs only
the installed bundle.

[D3] *Recommend:* "try it" uses the tarball (about 48 MB), unpacked in a
temporary folder that belongs to root and is removed afterwards. Running
straight from the image means downloading over 1 GB and mounting it as root
for the same three programs. The files should still go on the image
(bko-backup.md, open question 2), so that a stick can install or run BackOtter
on a machine with no network.

## The cache

- **Place.** `/var/cache/backotter/images/`, owned by root. The user's own
  `~/.cache/backotter/` holds a download only until it has been checked and
  moved.
- **Not `~/.backotter`:** root would be trusting files that a normal user can
  change, and every whole-machine backup would hold the image. bko-backup
  leaves out only `/var/cache/backotter/rustic` today. [D4] *Recommend:* leave
  out the contents of `images/` as well. That is a small exception to "a
  restore gives back everything", for files that can be downloaded again.
- **Downloads** go to a `.part` file, resume where they stopped, and get their
  final name only after the SHA-256 matches. Free space is checked first.
- **Old images** are removed only after the new one is checked. [D5]
  *Recommend:* keep the previous one too, so a bad image leaves a way back.
- **Raw or `.xz`:** `.xz` saves about a quarter of the Linux image and needs `xz`
  on the machine. [D6] *Recommend:* the script downloads the raw Linux image.
  img-publish-host.sh deletes the raw copy today, so it must learn to keep it.
  The other images shrink far more and stay `.xz`.

## Writing the USB stick

This erases a disk, so it belongs in bko-backup (Rust, tested), not in the
script: `bko-backup stick write IMAGE`.

- It lists only removable or USB disks, with model, size and serial. It
  refuses any disk that the running system uses. It asks the user to type the
  word `ERASE`.
- **A stick that is already BackOtter's** may hold things a raw write destroys:
  other machines' settings on the config partition, and whole backups on
  partition 4 (stick-backup.md). It refuses a stick with a partition 4. It
  copies the config partition's `backotter/` folder off first and puts it back
  afterwards, checking it.
- It reads the stick back and compares it with the image before saying "done".
- Then, if setup has been done, it runs the existing `bko-backup stick`, so the
  stick knows this machine.

## Trust

| Danger | Protection |
|---|---|
| Someone alters the download on the way | HTTPS |
| A mirror serves another file | SHA-256 in the manifest |
| kotter.dev is broken into, on an installed machine | the signature: the public key is inside the installed program |
| kotter.dev is broken into, on a first install | **none that is automatic**: the script itself could be replaced |
| The site offers an old version with a known bug | the release number may not go down; the manifest's date is shown |
| A normal user swaps a file before root uses it | root copies the file first, then checks its own copy |

- **First install.** The script holds the version and the SHA-256 of the
  tarballs and packages, written in when a release is made. So `sh`'s first
  check needs only `sha256sum`. Few systems have a signature checker that a
  shell script could count on.
- **After that,** a new `bko-backup verify-release` checks the manifest's
  signature. The script calls the *installed* program, never the one it has
  just downloaded.
- **Keys.** [D7] *Recommend:* a minisign key for the manifest, and a separate
  GPG key for the APT and RPM repositories (both need GPG). Both are kept
  offline by the user, with a backup copy. Claude never handles them. The
  program holds a second, unused public key, so a lost first key can be
  replaced.
- **Checking in Rust.** bko-holt and bko-backup have no outside dependencies on
  purpose. [D8] *Recommend:* allow one, `minisign-verify` (it has none of its
  own), copied into the repository so builds stay offline. Writing our own
  signature code would be riskier.
- The site also publishes the key's fingerprint, and the README in the public
  repository repeats it. A careful user can compare the two.

## Making a release

`stick/release.sh VERSION`, on Bigfoot under its farm claim, only on the
user's say-so:

1. Refuses unless the bundle is a whole `backup-bin` set and the images passed
   img-publish's checks.
2. Makes the tarballs, packages, repositories, manifest and the script with
   its SHA-256 values.
3. Stops. The user signs `latest.json` on a PC that is offline, started from a
   Debian live stick (docs/release-keys.md). It checks the signature.
4. Uploads to a staging address, and installs from there in the test guests
   below. A fault found here means a new number, and a new version for each
   file that is built again.
5. On the user's yes: uploads the files first, and the manifest and script
   last, so nobody is pointed at a file that isn't there yet.

A broken release is withdrawn by a new release with a higher number.

## Before the first public release: legal checks

These need an answer from someone qualified; this spec only names them.

- **Source code.** Publishing the images means passing on GPL programs (Linux,
  GRUB and many more), which brings a duty to offer their source.
- **Libraries' licences.** The Rust libraries built into the three programs have
  licences of their own. The packages hold the text of one (minisign-verify),
  and say that the others' are missing. The tarballs hold no licence text at
  all, which both the MIT licence and the GPL ask for: do that in DI6.
- **Ubuntu's name.** The Linux image is a changed Ubuntu. Canonical's rules on
  passing on changed versions, and on its trademarks, must be read.
- **ZFS and firmware** on the images: the terms for passing them on.

## Build steps

| Step | What | Proof |
|---|---|---|
| DI1 (built) | bko-backup runs from either folder; programs started from what was checked | unit tests; a QEMU run with the bundle swapped halfway |
| DI2 (built) | `.deb` and `.rpm` from the backup-bin set; removal | install, setup, run, upgrade, remove in debian13, ubuntu26, a Fedora guest with SELinux on, and leap16 |
| DI3 (built) | the manifest, `verify-release`, the keys' procedure | tests with a wrong key, an altered file and an older release |
| DI4 | the script: install, upgrade, remove, try, cache | `dash`, `bash` and busybox `sh`; every guest family, and a cut-off at each step |
| DI5 | `bko-backup stick write` | QEMU USB disks: a blank one, one with settings, one with partition 4, the system's own disk |
| DI6 | release.sh, repositories, staging site | a full release to staging, installed from there |
| DI7 | the bundle on the Linux image | an image round; install and run from the stick with no network |
| DI8 | the public site and the first release | the user's go, after the legal checks |

DI1, DI3 and DI5 don't depend on each other. DI2 needs DI1. DI4 needs DI1 to
DI3. DI7 can come later.

## Built (DI1)

Code: backup/src/run/place.rs (which folder), program.rs (a program's checked
copy), run/bundle.rs (`open`), setup/install.rs (`in_place`). Tests:
their unit tests, tests/prune_whole.rs, run_whole.rs and setup_whole.rs, and as
root tests/place_root.rs.

QEMU runs (`di1`, testvm/bko-backup-proof), 2026-12-28:

- At 1fb5336ab, debian13 passed. On fedora44, SELinux refused the timer's run
  from the tarball's folder (below, "SELinux").
- With the cure, debian13 (run di1b) and fedora44 with SELinux enforcing (di1g)
  passed: the bundle swapped halfway in both folders, the timer's runs from
  both, and a half-replaced package. No denial named BackOtter. The backup made
  during the swap in the package's folder was restored, compared and booted;
  the tarball's was checked, not restored.
- No real `.deb` or `.rpm` was installed: `di1` puts the files where a package
  would, and replaces them as dpkg and rpm do. DI2 tested real ones.

**Which bundle.**

- A command uses the bundle in the folder its own program is in, links
  resolved, when that is `/usr/local/lib/backotter` or
  `/usr/libexec/backotter`. That holds even while both folders have one.
- A bko-backup that runs from anywhere else (an unpacked tarball, a test build)
  uses the one installed bundle, and says so when that is another version
  (`status` doesn't say it). With two installed it is refused (exit 3,
  `two_bundles`). With none it says to install one.
- bko-backup reads its own path once, before it enters its private mount
  namespace. When it was the only process in the earlier one (a unit with
  `PrivateTmp=yes`) and `/usr` or `/usr/local` is a mount of its own, the
  kernel afterwards tells the path from that mount's root.
- "Installed" means that any of the three programs or SHA256SUMS is there. An
  empty folder doesn't count.

**Setup.**

- From `/usr/libexec/backotter` it copies nothing and makes no link. It checks
  the bundle as a run does, and that the running program is the one in
  SHA256SUMS. The timer or cron line names
  `/usr/libexec/backotter/bko-backup`.
- It refuses before it writes anything (exit 3) when both folders have a bundle
  (`two_bundles`), and when a tarball's setup would add a second one
  (`package_installed`). The message says how to keep either.
- It looks again just before it installs the bundle, as a package may have come
  since. By then it may have made a new repository. If it refuses then, it says
  that, and that setup again takes that repository as this machine's.
- When the package is upgraded whole while setup runs, setup stops (exit 4,
  `upgraded`) if that came before it checked the programs it starts. If it came
  later, setup ends with the ones it checked, and says that the package was
  upgraded.
- Once the old folder is removed, setup from the package keeps the settings and
  rewrites the timer or cron line.
- `/usr/local/sbin` comes before `/usr/sbin` on PATH. So setup from the package
  says when a `bko-backup` there is a dead link or another program. It doesn't
  remove it: switching is DI4's work.
- SELinux: files in `/usr/local/lib` have the label for libraries (`lib_t`). A
  program that systemd starts from there stays in systemd's own domain
  (`init_t`), which may not use the disks or the backup drive. So the service
  starts bko-backup through `/usr/bin/env`, from both folders. It then runs in
  `unconfined_service_t`: `di1` shows it on fedora44 from both folders. By hand,
  it was also tried from the tarball's folder on rocky10 and leap16, all
  enforcing. Setup sets no label and no policy rule. A machine
  set up before this gets the new service file when setup runs again.

**No mixed versions.**

- bko-holt and rustic-bko are read once. The bytes whose sums were checked are
  written to the command's private folder in RAM (`/run/bko-backup`, root's
  alone), and every start uses those copies until the command ends. That
  includes the rustic-bko that bko-holt starts (`--archiver`).
- The plan was to start both from their open files. rustic-bko can't: as it
  starts, its framework (abscissa) looks up the path of the file it runs from,
  and it aborts when that file has been replaced. Changing that needs a change
  in the fork.
- The copies use about 45 MB of RAM during a command. The folder is no longer
  mounted `noexec`, since the copies run from it.
- A bundle replaced in part fails its check. A run then asks whether a package
  manager is at work. If so, it is put off (exit 4). If not, it checks once
  more, since the upgrade may have just ended; a second failure is exit 1.
- `check`, `prune`, `stick` and `setup` aren't put off. They stop, and say to
  try again after the upgrade. `status` doesn't stop: it prints what it knows
  without the repository, says that BackOtter's own programs can't be used now
  and why, and exits 0.
- When the whole bundle was replaced between the start of an installed
  bko-backup and its check, the command stops with exit 4 (`upgraded`): that
  bko-backup is older than the programs it would start. (`status` says it and
  exits 0, as above.)
- [A2] holds in the root test, on Debian. [A1] holds on fedora44
  (`di1`).

**Before the next backup-bin release.** The condition was that a run started by
the timer, with SELinux enforcing, may start the copies in `/run`. It is met:
`di1` on fedora44, 2026-12-28. The 0.1.0 tarballs of 2026-12-27 have the old
service file, and a published file never changes, so the cure needs a new
version number.

**Known limit: fapolicyd.** This service, on some RHEL and Fedora systems, lets
only trusted programs start, and it trusts a file by its path. So the copies in
`/run/bko-backup` aren't trusted, even where the installed files were. With
fapolicyd enforcing, expect backups to fail until its rules allow that folder.
We haven't tested it.

## Built (DI2)

Code: stick/backup-tarball.sh (`--kinds`) and stick/backup-package*. Tests:
testvm/test2/tests/test_backup_package*.py and backup/tests/setup_whole.rs.

- **To build:** `stick/backup-tarball.sh --kinds tar,deb,rpm`, on a host with
  Debian's `rpm`. Each package is read back and compared with the set.
- **Contents:** the programs, SHA256SUMS, the link and the licence text. The
  `.deb` also has a file that keeps needrestart (Ubuntu's, after each apt call)
  from restarting a running backup. Neither holds a timer or anything in `/var`.
- **Version:** backup/Cargo.toml's, `X.Y.Z`, digits only. The first is 0.2.0, as
  0.1.0 doesn't know the packages' folder. New packaging alone needs a new one.
- **Settings rule:** an upgrade doesn't run setup. So from 0.2.0 on, each
  version's backups go on with every earlier package's settings. A release that
  can't do that needs the user's yes, and says at the upgrade that backups are
  stopped until setup runs again. A test tries a sample (backup/tests/data) up
  to the opening of the repository.

| Case | What happens |
|---|---|
| First install | one line: run setup |
| Any install or upgrade; settings there, no timer or cron file | says that daily backups are off, and how to start them |
| Upgrade, downgrade, reinstall | silent; the timer goes on |
| Upgrade during a backup | the backup ends with the programs it began with |
| Remove or purge | the timer or cron file goes; it says what stays |
| Remove during a backup, check or setup | refused; the package and the timer stay |
| Remove, the timer starts the tarball's copy | copy and timer stay; it says so |
| Remove, the service or cron file starts something else | it stays; it says to check that it still works |

**The proof,** 2026-12-28, by testvm/backup-bundle-check.sh with 0.2.0 and 0.2.1
and each guest's own package manager. One `.deb` pair passed on debian13 and
ubuntu26-uefi, one `.rpm` pair on fedora44 and leap16 (Cinqcent, Chopin), and
the arm64 pairs on debian13-arm64 and fedora44-arm64 (Bigfoot). ubuntu26-uefi
passed at its second run, after a fix in the test script.

- Only host tests cover the cron file, and a removal during a check or setup.
- SELinux was enforcing on the three `.rpm` guests; no denial named BackOtter.
  On all six, two folders restored from a backup had 0 differences.
- **A release must be built and proved again.** These packages were built from
  main at 08f144b32 plus DI2, before the 28 commits of 2026-12-28 that end in
  0bc55b438. Some of those change bko-backup and bko-holt.
- Built with Rust 1.95.0 (rustic-bko 0.12.0+backotter.13: 1.94.1), dpkg 1.22.22
  and rpm 4.20.1. Packing the same set twice gave the same bytes.
- **Not proved:** RHEL, openSUSE and needrestart on arm64, a root read live on an
  `.rpm` system, a root on LVM or ZFS, a real system without systemd, Fedora 45's
  signature rule, fapolicyd, a whole computer's restore, a real tarball beside the
  package (its folder was made from the package's programs), and an upgrade to new
  code (0.2.1 had only a new version number and new sums).
- The user allowed installing `rpm` on Chopin, and running the two arm64 guests on
  Bigfoot for this proof (2026-12-28). CLAUDE.md doesn't allow those guests with
  this script: ask again next time.

**Known limits.** Package work during a backup, even a refused removal, makes it
end `inconsistent` where the root is read live (ext4 or XFS without LVM
snapshots); the next one is good. A killed backup's snapshots go at the next
backup: run one before removing. After a refused removal, dpkg may list the
package as marked for removal (`ri`) until it is removed or installed again.
Unattended upgrades and some graphical installers don't show a package's words;
`bko-backup status` also says when there is no timer. A release that changes the
service file must say "run setup again".

**Defaults** (`DECISION(...)` in the code). The user was told of these and hasn't
changed them: no removal during a backup; logs and cache stay; 0.2.0; the
needrestart file; the settings rule; and "BackOtter" as maintainer, until the real
name before DI8. Told on 2026-12-29: a package's removal leaves the tarball's copy,
and the licence text names "BackOtter" as copyright holder.

## Built (DI3)

Code: stick/release_manifest.py writes the manifest, backup/src/release/ checks it
(DI5 needs only its `Here::this_machine`, `checked` and `check_file`. The last gives the
file's entry: DI5 must refuse any but kind `image`, platform `linux` and the right `arch`).
Tests: test_release_manifest.py, the unit tests and backup/tests/release_whole.rs,
with keys made for tests only. The user's part: docs/release-keys.md.

**The manifest,** `latest.json`, and its signature `latest.json.minisig`:
- `number` goes up by one at every signing, published or not.
- `keys` names the two public keys, for the user to compare at a signing. No program
  reads it. It shows a key that was changed in the repository, but is no help if the
  computer that builds releases is itself broken into.
- A key given twice is an error, and one that a program doesn't know is ignored, so
  a later release can add some. A change of meaning needs `schema` 2.
- The tool refuses a release that isn't whole, a file whose name is in one of the
  `--previous` manifests with other bytes, and packages that don't hold the tarball's
  programs.

**The public keys** come from backup/release-keys when bko-backup is built. No option,
setting or environment variable adds or skips one. **Now there are none,** so
`verify-release` refuses every release. Later the user's two lines go there, `main KEY`
and `spare KEY`. Without them no release can be made: the tool writes no manifest
unless both are there, each in a form that bko-backup can read, and each bko-backup
holds this very file. A test release (DI4, DI6) is made in a clone, from a commit that
is never pushed and has two throwaway keys.

**`bko-backup verify-release [--older] [--list] MANIFEST [FILE...]`,** as root. The
first check that fails ends it:

| Check | Exit, code |
|---|---|
| it has keys; Linux; root; no other one at work | 3 `no_release_keys`, `not_linux`, `not_root`; 4 `busy` |
| the number kept can be read | 2 `bad_state` |
| only root can change the files and folders, and no folder is reached by a link | 3 `not_closed` |
| the signature, before anything is read as JSON; then the form | 1 `bad_signature`, `bad_manifest`; 3 `newer_manifest` |
| no lower number than the highest seen, and no lower version than its own (`--older` skips this) | 3 `older_release` |
| each FILE: its name is listed, its size, its SHA-256 | 1 `bad_file` |
| the answer could be written, whole | 1 `stdout` |

The highest number seen is in `/var/lib/backotter/release-seen`. **Known limit:** a
site that hides a new release looks like one with nothing new; the date is shown.

**For DI4, the script:**
- *BackOtter is installed:* download as the user. As root, make a new folder, `cd -P`
  into it and `cp` the manifest and signature there, never `mv`. Run the *installed*
  `bko-backup verify-release --list latest.json`: a line for each file, `file KIND
  PLATFORM ARCH VERSION SIZE SHA256 NAME URL` (skip lines with another first word).
  `cp` the files beside it, check them by name, and use only these copies.
- *`--version V`:* `release/V/latest.json` with `--older`; compare the version printed.
- *Not installed* (first install, "try it", the image alone): only the sums written in
  the script, so release.sh writes the images' sums there too.
- *A kept image* keeps its manifest and signature, checked with `--older`. If the
  signature is bad, fetch that version's again once: a change of keys renews it.

**For DI6, release.sh:**
- It keeps every signed manifest, once `minisign -V` with a key of backup/release-keys has
  taken it, and gives each as `--previous`. Never the site's. It checks the last one again
  before each release. After a change of keys the user signs that one again first.
- It runs bko-backup's unit tests on the released commit: they refuse the tests' own keys.
- It refuses a set whose COMMIT isn't on `origin/main`.
- Staging: the manifest has the final URLs. A test setting of the script gives another
  base address, and it fetches `BASE/NAME`; the signed sizes and sums still hold.
- To choose: GPG-sign each `.rpm` before the manifest (two trips to the offline PC; a
  new line in SHA256SUMS), or only the repository's data (one trip). Recommended: one,
  if Fedora (45 too), RHEL and openSUSE take it in a test.
- Images need X.Y.Z in their names, and img-publish must keep the raw Linux one (D6).

**Defaults the user may change:** Ed25519 minisign keys; a GPG key of RSA 4096 with no
end date and no mail address; images in mchobbit/backotter's GitHub releases, tag
`vX.Y.Z` (fixed at the first release); `--older` exists; no number kept counts as the
first check; keys are used only on a PC from a Debian live stick, offline; sticks A and
A2 (main, GPG), B (spare, GPG) and two papers with the passwords.

**Not proved:** a real release, a real live stick (the key commands were tried on Debian
13 with throwaway keys), and minisign 2, whose keys need `-E` for Debian's minisign.

## For users of the packages (for the site, later)

The commands need DI6's signed repositories and weren't tried in this form: DI2's
proof installed from files.

| | Debian, Ubuntu | Fedora, RHEL | openSUSE |
|---|---|---|---|
| Install | `sudo apt update && sudo apt install backotter` | `sudo dnf install backotter` | `sudo zypper install backotter` |
| Upgrade | `sudo apt update && sudo apt install --only-upgrade backotter` | `sudo dnf upgrade backotter` | `sudo zypper update backotter` |
| Remove | `sudo apt remove backotter` | `sudo dnf remove backotter` | `sudo zypper remove backotter` |

- **After installing,** run `sudo bko-backup setup`. Until then nothing is backed up.
- **Upgrading** keeps your settings and your daily backups. Don't upgrade while a
  backup runs (`sudo bko-backup status` shows it). If you did, let the next backup
  replace that one.
- **After going back to an older version,** run `sudo bko-backup status`. If it
  stops with an error about `config.json`, that version can't read the newer
  settings, and no backups are made. Run setup again, with the same backup drive
  and password. It has forgotten what you left out and your hooks: give them again.
- **Removing** stops the daily backups. Your backups, settings and password stay.
  It is refused while a backup runs: wait until that ends, then try again. If you
  install BackOtter again, run setup to start the daily backups again.
- **To delete the settings and the password too,** after removing:
  `sudo rm -r /var/lib/backotter /var/log/backotter /var/cache/backotter`.
  Don't do this if you may still need a backup and have neither the password nor
  the recovery words elsewhere: without one of them nobody can read the backups.
  Don't do it either if you want to go on with the same backups later, or if the
  removal said that another copy of BackOtter is still there: that copy uses the
  same files.

## Decisions (all approved as recommended, 2026-12-28)

| | Question | Recommended |
|---|---|---|
| D1 | Where do the large images live? | GitHub releases; everything else on kotter.dev |
| D2 | Which packages first? | `.deb` and `.rpm` only; tarball for the rest |
| D3 | What does "try it" run from? | The small tarball; the image when there is no network |
| D4 | Leave cached images out of backups? | Yes |
| D5 | How many old images to keep? | One |
| D6 | Raw or `.xz` Linux image? | Raw |
| D7 | Which keys, and who holds them? | minisign and GPG, offline, only the user |
| D8 | Allow one outside Rust library? | Yes, `minisign-verify` |
