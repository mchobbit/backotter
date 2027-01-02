# Spec: getting BackOtter to users (kotter.dev)

Status: D1-D8 approved by the user 2026-12-28, all as recommended. The user
agreed the direction on 2026-12-27: the website hosts packages, tarballs and
rescue images, and one script downloads, installs, upgrades and caches them.
DI1 is built, and its QEMU proof passed on debian13 and fedora44. DI2 (the
`.deb`, the `.rpm` and their removal) is built, and its proof passed on six
guests, two of them arm64. DI3 (the manifest, `verify-release` and the keys'
procedure) is built and tested, but no real key exists yet. DI4 (the script
backotter-get) is built, and its proof passed on our hosts and in 30 amd64
guests and two arm64 ones. DI5 (`bko-backup stick write`) is built, and its proof
passed in six amd64 guests, on virtual USB sticks only: no real stick was written
yet. DI6 (release.sh, and the repositories for the system's own updates) is built,
and its proof passed in nine amd64 guests, with throwaway keys and a test site. No
package is released or signed, and nothing here can upload anything: that is DI8.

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
  and since DI4 the script backotter-get, with SHA256SUMS. Since DI6 it also has the
  licences. The same set and script give the same bytes.
- **Its install.** `bko-backup setup`, as root, checks the bundle and copies it
  to `/usr/local/lib/backotter/`. `bko-backup install` (DI4) does only that. Every run checks it again and refuses a
  folder that anyone but root can write.
- **Fixed paths.** That folder was a constant in two places. Since DI1 the
  two known folders are in backup/src/run/place.rs (below, "Built (DI1)").
- **Images.** `stick/img-publish.sh SET` gets a proven set of images ready on a build
  host: the Linux one stays raw, the others are compressed. It doesn't upload anything. The Linux image was 1.28 GB raw and
  0.99 GB as `.xz` when measured (img-speed.md). The bundle isn't on the image.
- **Packages.** Since DI2 the same script also makes a `.deb` and an `.rpm`
  (below, "Built (DI2)"). None is released.
- **Releases.** Since DI6 `stick/release.sh` makes a release from all of these, with
  the APT and RPM repositories, in a folder (below, "Built (DI6)").
- **Signatures.** Since DI3 `bko-backup verify-release` checks a release's
  signed list of files (below, "Built (DI3)"). It has no keys yet.
- **Upgrade and removal.** Since DI4 the script `backotter-get` does both, for
  the packages and the tarball's copy (below, "Built (DI4)").
- **The stick.** Since DI5 `bko-backup stick write IMAGE` writes a rescue image to a
  USB stick (below, "Built (DI5)"). It takes signed images only, so it needs the keys too.
- **Missing.** No download site. `https://kotter.dev/` answered 404 on 2026-12-27.
- arm64: the scripts can make its bundle, but bko-backup.md (BB13) records none
  assembled or tested yet, and img-publish's set of images has no arm64 one.
  DI2 and DI4 tested arm64 packages, and DI4 the tarball.

## What the website holds

```
https://kotter.dev/sh                      the script
https://kotter.dev/release/latest.json     the manifest, and latest.json.minisig
https://kotter.dev/release/VERSION/        tarballs, .deb, .rpm, SHA256SUMS, and
                                           this version's own latest.json and
                                           latest.json.minisig, and its script, sh
https://kotter.dev/deb/                    the APT repository, and backotter.sources
https://kotter.dev/rpm/                    the DNF and Zypper repository, and backotter.repo
https://kotter.dev/key/                    the public keys
```

Every file of a release is at `release/VERSION/NAME`, where VERSION is the file's own version.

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

The site shows both, curl first (busybox's own wget may not check certificates),
and a third way: download, read, then run.

### Rules

- Everything is inside functions, and the last line calls `main`. A download
  that is cut short runs nothing.
- Questions are read from `/dev/tty`, since the pipe is the script's input.
  With no terminal it does only what its options say, or stops.
- It starts as the normal user and downloads as that user. It says why it
  needs root before it asks, then uses `sudo`, `doas` or `run0`, whichever is
  there. If none is, it prints the command that runs it again as root, and stops.
- It never installs other software without asking.
- Running it again is safe: it upgrades what is old and says "up to date"
  when nothing is.
- It sends nothing about the machine. The server sees only which files are
  downloaded.

### Menu

1. **Install or upgrade BackOtter.**
2. **Get the rescue image, and write it to a USB stick.** It asks before it writes.
3. **Try it without installing.**
4. **Remove BackOtter.**

As words, after `sh -s --` or `backotter-get`:

```
install [--yes] [--package | --tarball] [--version V]
image   [--yes] [--version V] [--to FOLDER] [--platform P] [--arch A]
try     [--yes]
remove  [--yes]
```

After an install it always offers the image; with `--yes` it only says how to get it. It says plainly that an image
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
  left out only `/var/cache/backotter/rustic` before DI4. [D4] *Built:* it leaves
  out the contents of `images/` as well. That is a small exception to "a
  restore gives back everything", for files that can be downloaded again.
- **Downloads** go to a `.part` file, resume where they stopped, and get their
  final name only after the SHA-256 matches. Free space is checked first.
- **Old images** are removed only after the new one is checked. [D5]
  *Recommend:* keep the previous one too, so a bad image leaves a way back.
- **Raw or `.xz`:** `.xz` saves about a quarter of the Linux image and needs `xz`
  on the machine. [D6] *Recommend:* the script downloads the raw Linux image.
  Since DI6 img-publish-host.sh makes only the raw one. The other images shrink far
  more and stay `.xz`.

## Writing the USB stick

This erases a disk, so it belongs in bko-backup (Rust, tested), not in the
script: `bko-backup stick write [--manifest FILE] [--device /dev/X] IMAGE`, as root.

- **Which stick.** It looks only at disks on USB. One stick that calls itself removable is
  taken; with several, or with a USB hard disk or SSD, the user names it with `--device`.
  It refuses a disk that the running system uses, or that /etc/fstab or /etc/crypttab
  names. Only a desktop's mount (below /media or /run/media) is closed, after the question.
- **The question** shows the stick's model, size and serial and what is on it. Only the word
  `ERASE`, typed at a terminal, starts the write. No option skips it.
- **The image** must be signed, and released for this kind of computer (Linux, and its architecture).
- **The backup drive** of this computer is never erased, even when it is a USB stick. While
  that drive isn't found, a stick with something locked on it (LUKS, LVM, RAID, bcache), or that
  can't be read, is refused: it may be the drive.
- **A stick with backups on it** is refused. A BackOtter stick's partition 4 holds whole
  backups (stick-backup.md), so any partition after the settings partition counts, and so
  does the label `BKOBACKUP` anywhere. Another computer's backup drive is refused when BackOtter
  can look into it: a FAT, or one that a desktop mounted. Else the question says that BackOtter
  can't look into it, and the user must be sure that it is no backup drive.
- **A BackOtter stick for Linux** keeps its own files. The settings partition's `backotter/`
  folder is saved on this computer's disk first and put back afterwards, and each file is compared.
  What else is on that partition is lost, and the question names it. A stick of another platform,
  or one whose settings can't be read, is refused, with the command that clears it. More than
  192 MB of own files is refused too.
- The image is written, its first MiB last, and all of the image is read back from the stick and
  compared before it says "compared". A stick that was pulled out before that starts nothing, and
  the same command run again makes it good.
- Then, if setup has been done, it does what `bko-backup stick` does, so the stick knows this computer.

## Trust

| Danger | Protection |
|---|---|
| Someone alters the download on the way | HTTPS |
| A mirror serves another file | SHA-256 in the manifest |
| kotter.dev is broken into, on an installed machine | the signature: the public key is inside the installed program |
| kotter.dev is broken into, on a first install | **none that is automatic**: the script itself could be replaced |
| The site offers an old version with a known bug | the release number may not go down; the manifest's date is shown |
| A normal user swaps a file before root uses it | root copies the file first, then checks its own copy |
| kotter.dev is broken into, and the system's updates read it | the package lists and each `.rpm` are signed with the GPG key. The package manager takes that key only from a file that the installed package owns, never from the site |
| The site offers the system's updates an older list, rightly signed | **nothing in `apt`, `dnf` or `zypper`.** An ordinary update changes nothing then. `zypper dup` and `dnf distro-sync` go back to the older version without a question |
| Someone has stolen the GPG key | `backotter-get install` takes the old key out of rpm once a new one is released; rpm never forgets a key by itself. The thief would also need the site |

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
- **An older package list.** Only `backotter-get` refuses an older release. The package managers have no such
  check, and a list with an end date would have to be signed again on a schedule.
- **Checking in Rust.** bko-holt and bko-backup have no outside dependencies on
  purpose. [D8] *Recommend:* allow one, `minisign-verify` (it has none of its
  own), copied into the repository so builds stay offline. Writing our own
  signature code would be riskier.
- The site also publishes the key's fingerprint, and the README in the public
  repository repeats it. A careful user can compare the two.

## Making a release

`stick/release.sh`, only on the user's say-so. It runs on any one host, from a clean
worktree at `origin/main`; the plan is Bigfoot. It starts nothing on the farm, so it needs no claim.

1. `release.sh prepare V --images DIR --no-image arm64` (or `--images-of V0`, for an earlier release's images)
   checks everything, runs bko-backup's unit tests on the released commit, and makes the packages. Then it stops.
2. The user signs each `.rpm`'s header with the GPG key, on a PC that is offline, started from a
   Debian live stick (docs/release-keys.md, "Sign a release").
3. `release.sh signed V` puts those signatures in, and makes the repositories and the manifest. It stops again.
   The user signs these four lists in the same session: the manifest with minisign, the others with GPG.
4. `release.sh signed V` checks all four signatures, writes the script with its SHA-256 values, and
   puts the whole site in a folder.
5. `release.sh stage V DEST` copies that folder to a staging site, and the test guests install from there.
   A fault found here means a new number, and a new version for each file that is built again.
6. On the user's yes: the upload, in the same order. The files come first, and the manifest and script last, so nobody
   is pointed at a file that isn't there yet. **Nothing does this yet** (DI8).
7. `release.sh uploaded V`, or `release.sh withdrawn V`. Without one of them no next release can be made.

A broken release is withdrawn by a new release with a higher number.

## Before the first public release: legal checks

These need an answer from someone qualified; this spec only names them.

- **Source code.** Publishing the images means passing on GPL programs (Linux,
  GRUB and many more), which brings a duty to offer their source.
  Since 2027-01-01 the four BSD images have GPL programs too: bash, nano and rsync (GPLv3), and
  bash-completion, and since 2027-01-02 ddrescue and smartctl (GPLv2 or later). Each such image
  lists them, with their libraries, versions and the
  addresses they came from, in `/usr/local/lib/backotter/tools.txt`. That is the record an offer
  of source starts from, not the offer. FreeBSD's and DragonFly's packages bring their licence
  texts (`/usr/local/share/licenses`); NetBSD's and OpenBSD's don't.
  The Linux image's tools of the same two days are Ubuntu packages like the rest of it. Its
  record is the image's own package list with versions,
  `casper/ubuntu-server-minimal.backotter.manifest`, and the licence texts are in
  `/usr/share/doc/PACKAGE/copyright`.
- **Libraries' licences.** The Rust libraries built into the three programs have
  licences of their own. Since DI6 the packages and the tarballs hold all their texts
  (below, "Built (DI6)"). Whether that is enough in law is still to be answered.
- **Ubuntu's name.** The Linux image is a changed Ubuntu. Canonical's rules on
  passing on changed versions, and on its trademarks, must be read.
- **ZFS and firmware** on the images: the terms for passing them on.

## Build steps

| Step | What | Proof |
|---|---|---|
| DI1 (built) | bko-backup runs from either folder; programs started from what was checked | unit tests; a QEMU run with the bundle swapped halfway |
| DI2 (built) | `.deb` and `.rpm` from the backup-bin set; removal | install, setup, run, upgrade, remove in debian13, ubuntu26, a Fedora guest with SELinux on, and leap16 |
| DI3 (built) | the manifest, `verify-release`, the keys' procedure | tests with a wrong key, an altered file and an older release |
| DI4 (built) | the script: install, upgrade, remove, try, cache | `dash`, `bash` and busybox `sh`; every guest family, and a cut-off at each step |
| DI5 (built) | `bko-backup stick write` | QEMU USB sticks in six guests: blank, with files, with settings, with backups, in use, pulled out and killed at each step, and the system's own disk |
| DI6 (built) | release.sh, repositories, staging site | a full release to staging, installed from there and upgraded by each package manager |
| DI7 | the bundle on the Linux image | an image round; install and run from the stick with no network |
| DI8 | the public site and the first release | the user's go, after the legal checks |

DI1 and DI3 don't depend on each other. DI2 needs DI1. DI4 needs DI1 to DI3.
DI5 needs DI3. DI7 can come later.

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
(DI5 uses its `checked` and `check_open`, and refuses any file but one of kind `image`,
platform `linux` and this computer's `arch`).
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

**What release.sh does for the manifest** (since DI6):
- It keeps every signed manifest, once `minisign -V` with a key of backup/release-keys has
  taken it, and gives each as `--previous`. Never the site's. Before each release it checks the last one again,
  and that of every version on the site. After a change of keys the user signs those again first.
- It runs bko-backup's unit tests on the released commit: they refuse the tests' own keys.
- It refuses a set whose COMMIT isn't on `origin/main`.
- On a staging site the manifest has the final URLs. A test setting of the script, `BACKOTTER_BASE`, gives another
  base address, and it fetches `BASE/VERSION/NAME`; the signed sizes and sums still hold.

**Defaults the user may change:** Ed25519 minisign keys; a GPG key of RSA 4096 with no
end date and no mail address; images in mchobbit/backotter's GitHub releases, tag
`vX.Y.Z` (fixed at the first release); `--older` exists; no number kept counts as the
first check; keys are used only on a PC from a Debian live stick, offline; sticks A and
A2 (main, GPG), B (spare, GPG) and two papers with the passwords.

**Not proved:** a real release, a real live stick (the key commands were tried on Debian
13 with throwaway keys), and minisign 2, whose keys need `-E` for Debian's minisign.

## Built (DI4)

Code: stick/backotter-get.sh (the script), `bko-backup install`
(backup/src/setup/place_only.rs, install.rs), stick/release_script.py (a release's list
in the script), backup-tarball.sh and backup-package.sh (the script in the bundle and
the packages). Tests: test_backotter_get.py, test_release_script.py, test_backup_bin.py,
test_backup_package.py, and backup/tests/setup_whole.rs, run_whole.rs and place_root.rs.

**The script is in three places.** The site's copy has the release's list in it: names,
sizes and SHA-256. The copy in the bundle and the packages has an empty list, as it can't
hold its own bundle's sums. It is `/usr/bin/backotter-get` from a package,
`/usr/local/bin/backotter-get` from the tarball.

| BackOtter here | How root checks a download |
|---|---|
| installed and whole | the installed `bko-backup verify-release`: the signature |
| not installed, or damaged | the sums in the site's script; the shipped copy stops and names the site's |

**`bko-backup install [--switch]`,** as root: puts the bundle it runs from in
`/usr/local/lib/backotter`, or over an older one, with both links. It asks nothing, and
leaves the settings, the timer and the cron file alone.
- The first install on a computer reads the disk layout, as setup does: a system that
  setup refuses gets no copy.
- The earlier bundle stays whole until the new one is checked. From the installed folder,
  or with the same bundle, it copies nothing, but makes the links again and clears what a
  killed install left.
- Files in that folder that aren't BackOtter's would be deleted with the old bundle: it
  names them and replaces nothing, and so does setup. The script does the same before a
  removal or a switch.
- Exit 1: it failed. 3: refused (such files, the package is there, or it is run from the
  package's folder). 4: a backup, a check or setup runs. `--switch` allows the package: only the
  script gives it, and then removes the package.
- `SBIN/bko-backup` that isn't a link is refused before anything is written, by setup too.
  A `/usr/local/bin/backotter-get` that isn't a link is the user's own: it stays, and that
  is said. Where other users can write in `/usr/local/bin`, that link isn't made, and that
  is said too.

**What a backup holds (D4).** `/var/cache/backotter/images` is in the backup as an empty
folder. This changes what a backup *holds*, not how a restore writes: no code that restores
has changed. A restored computer has no downloaded images. The user approved that
(2026-12-28).

**To test:** testvm/make-test-release.sh (Chopin) makes whole releases, with throwaway keys
in a clone, and stages each one (below, "Built (DI6)"); with `--arm64 m@bigfoot.local` for arm64 too, whose bko-backup Bigfoot builds. testvm/release-server.py serves them on 127.0.0.1. testvm/backotter-get-check.sh
runs the script on them: with `host`, the real programs, apt-get and rpm in a small root of
its own; with a guest's name, a whole life in that guest. Since DI6 it refuses arm64, as test releases
have no image for it. `BACKOTTER_BASE=URL` makes the
script fetch from another address; every check stays the same.

With `host` it passed on 2026-12-29 on Chopin (`.deb` and `.rpm`) and Cinqcent (`.deb`), both
named `di4j-host-f`, with real installs, upgrades and removals of the package and of the plain
programs, and with root's part killed in the middle of each. dnf and systemctl were stand-ins there.

testvm/backup-bundle-check.sh, which DI4 changed, passed that day with the same releases:
`di4j-bundle-debian13` and `di4j-bundle-fedora44-3` (Cinqcent) with the packages, `di4j-bundle-tar`
(Chopin, debian13) with the tarball. It wants two packages that share no program, so the newer
one's bko-holt and rustic-bko were these with a line added, as in DI2's proof.

In guests it passed on 2026-12-29, all 30 amd64 ones, with one script and one pair of test
releases. The runs are named `di4j-GUEST-f`, and `di4j-GUEST-g` for steamos3, kdelinux, vanilla3,
openmamba, mageia10 and solus49: the test script's last change touched only these six. Their logs
are in `~/backotter-work/get-check` on the host in the table.

| Guests | Host | Proved |
|---|---|---|
| ubuntu26-uefi | Cinqcent | the whole life, `.deb`, sudo, also with the password typed |
| debian13; devuan6 | Chopin; Copland | the whole life, `.deb`, sudo; devuan6 has no systemd |
| rocky10, leap16; fedora44 | Cinqcent; Copland | the whole life, `.rpm`, sudo, SELinux enforcing with no denial |
| microos | Cinqcent | the whole life, the plain programs on a read-only system, SELinux enforcing with no denial |
| arch, slackware15, void-musl, alpine325 | Cinqcent | the whole life, the plain programs; doas on alpine325, sudo on the others |
| kinoite44; nixos2605 | Chopin; Copland | `install` refuses by name and writes nothing; "try it" works |
| steamos3, kdelinux, gnomeos51 | Chopin | `install` refuses by name and writes nothing |
| vanilla3, truenas25, deepin25 | Cinqcent | the same |
| uc24, guix15; proxmox9 | Cage; Copland | the same. truenas25 and proxmox9 are refused by those names, not as the Debian in their os-release |
| openmamba; pclinuxos; tumbleweed, mageia10 | Cinqcent; Cage; Copland | `install` offers the `.rpm`; answered no, it changes nothing |
| gentoo; solus49, artix-dinit, chimera | Cage; Copland | `install` offers the plain programs; answered no, it changes nothing |

Two arm64 guests passed the whole life too, on Bigfoot on 2026-12-29 (the user allowed them
for this proof; CLAUDE.md doesn't, so ask again next time), with releases that were built
apart from the table's: debian13-arm64 (`.deb`, sudo; run di4arm-debian13-3) and fedora44-arm64
(`.rpm`, sudo, SELinux enforcing with no denial; run di4arm-fedora44-2). They needed 2.9 GiB of
disk and 2.2 GiB of memory. Their bko-holt and rustic-bko were those of Bigfoot's bundle. With `host`
it passed on Bigfoot as well (`.deb`; run di4arm-host-4).

The whole life is: try, install, setup and a backup, the image, an upgrade during a backup and
after it, an older version, both switches (where there is a package), a killed install, a
Ctrl-C, and the removal. Where systemd isn't (devuan6, slackware15, void-musl, alpine325), the cron
daemon itself also starts a backup, once the time in setup's line is set to two minutes ahead (and
Slackware's crond is restarted). It needs up to 5.1 GiB of disk and 2.1 GiB of memory
(`--reserve 6 3`), the other guests under 0.5 and 2.3 (`--reserve 2 3`, or `2 5` for a guest
with 4 GiB of memory).

What the proof does to its throwaway copies, and says in its report:
- It installs what a guest lacks: curl, tar (rocky10, tumbleweed), sudo or doas, and cronie on Alpine and Void.
- It names Debian's mirror to apt on debian13-arm64, which was installed from its DVD alone.
- It stops apt's daily jobs: a backup rightly waits for them.
- It types the disk passphrase of deepin25 and openmamba on their keyboard.
- It stops openmamba's desktop, which runs as the user `tester` and writes in his home.
- Ubuntu Core has neither curl nor wget, so there the script comes as a file: nobody can type
  `curl | sh` on it. Guix has only wget.
- In the lists of files before and after a refusal or a "no", it leaves out by name what programs of
  deepin25, steamos3 and openmamba themselves write, where the user `tester` can't write, and the
  test's own folder.

Void's other cron daemon, dcron, was tried apart from this (di4d-void-dcron2, Cinqcent): setup
accepts it, and it started a backup that passed.

**Known limits:**
- A shell that ran `backotter-get` before a switch may still look for it in the old folder:
  `hash -r`, or a new terminal, cures that.
- A package is also installed on a system with raw volumes, or one that bko-holt doesn't
  know: only setup reads the disks, and then refuses.
- A killed `try` leaves its folder, `/var/cache/backotter/images/.work`, until the script next
  works as root. No backup holds it.
- A download that was given up stays in the user's `~/.cache/backotter`, and in backups.
- busybox's wget may not check certificates. The signature and the sums still hold.
- An old script is known by `release-seen` only, which the first signed check writes. So
  after a first install with `--yes` and nothing more, an older site's script may replace a
  damaged tarball's copy by its own older one.
- After a kill, `apt-get` may ask for `sudo dpkg --configure -a` first. The script shows
  those words and stops: that command finishes other packages too, so the user runs it.
- A killed `rpm`, or `dnf` after a Ctrl-C, leaves the files that it was writing, such as
  `bko-holt;5f1c2d3e`, in /usr/libexec/backotter, /usr/bin, /usr/sbin and
  /usr/share/licenses/backotter, and never clears them. They do no harm. The script clears them
  when it next upgrades or removes the package; a plain `dnf remove` doesn't.
- Alpine comes with busybox's crond only, so setup refuses and says so. With cronie installed
  and started instead, setup and the daily backups work there. Its mdev also names a file system
  in /dev/disk only when the drive comes: after formatting one, plug it in again before setup.
- Void comes with no cron daemon: setup refuses until cronie or dcron runs.
- dcron, which is also Slackware's own crond, didn't notice a changed /etc/cron.d within five
  minutes on Void, but did after a restart. Without one after setup, the first daily backup may be
  missed: `/etc/rc.d/rc.crond restart` on Slackware, `sv restart dcron` on Void.
- The plain programs need `tar` to be unpacked, which a small Rocky Linux lacks: the script says
  so before it downloads anything.
- fapolicyd, as DI1 says.

**Defaults** (`DECISION(...)` in the code), not asked yet:

| | Choice | Built |
|---|---|---|
| Q1 | a command that upgrades the tarball's copy without setup's questions | yes, `bko-backup install` |
| Q2 | changes while a backup, check or setup runs | none, not even by a package |
| Q3 | a tarball's copy where a package would fit | asks, default yes since DI6 |
| Q4 | what `--yes` covers | only "Go on?": no setup, no switch, no image after an install, and no stick |
| Q5 | kept images when BackOtter is removed | stay; the script names them |
| Q6 | the image where BackOtter isn't installed, or for another system | a plain file in the current folder |
| Q7 | "try it" also offers a shell as root | yes, asked first |
| Q8 | no sudo, doas or run0 | root runs the script again, and then also downloads |
| Q9 | each version's script stays on the site, as `release/V/sh` | yes. Hard to change once published |
| Q10 | the name `backotter-get`, in /usr/bin and /usr/local/bin | yes. Hard to change once released |
| Q11 | the guests of the proof | the amd64 ones in backotter-get-check.sh; two arm64 ones on Bigfoot, only with the user's word (given for this proof, 2026-12-29) |
| Q12 | `/usr/local/bin` that other users can write in | the install goes on, without the link `backotter-get` there |

**The stick (DI5):** an image is kept as `/var/cache/backotter/images/I/`, with its
`latest.json` and `latest.json.minisig` beside it, by which `bko-backup stick write` checks it.
In the script, `write_stick` starts that command.

**What a release must do for the script** (release.sh does it since DI6):
- The list in the script comes from the signed `latest.json` (`stick/release_script.py`), and the script is published
  last, as `/sh` and as `release/V/sh`. So the script and the signed list can't differ. A first
  install of an older version needs that version's own script.
- A tarball's and a package's bytes depend on stick/backotter-get.sh too: a changed
  script needs a new version.

**For DI7:** the image's bundle needs backotter-get beside the three programs.

**Not proved:** on arm64, a guest where the plain programs come first, and any system but
Debian 13 and Fedora 44; a download from the real site; a real install on the guests that were only asked or
refused. run0 and Qubes are in no guest's steps (that guest has no network): only
test_backotter_get.py covers them, with stand-ins.

## Built (DI5)

Code: backup/src/stick/: image.rs (the command), raw.rs (writes and compares), kept.rs (a
BackOtter stick's own files), and find.rs, live.rs and cmd.rs, which `bko-backup stick` shares.
The script's part is `write_stick` in stick/backotter-get.sh. Tests: the unit tests,
backup/tests/stick_image.rs and run_whole.rs, as root stick_image_root.rs, and
test_backotter_get.py.

**Until the user makes the release keys,** `stick write` ends with `no_release_keys`
(exit 3) in every build but the proof's.

**Exit statuses:** with 2, 3 and 4 nothing was erased.
- 0: written and compared, and all else done. Without setup, or before the first checked backup,
  this computer's record isn't on the stick yet: it says so.
- 1: failed or stopped, or the image or its list isn't what was signed. After `ERASE` it says
  whether the stick was erased.
- 2: bad words, no terminal, the disk must be named, or damaged settings on this computer.
- 3: refused. 4: busy, or no stick.
- 5: the image on the stick is good, but this computer's record or the stick's earlier settings
  aren't on it, or it isn't seen as a BackOtter stick. It says what to do.
- 130: Ctrl-C at the question. Nothing was erased.

**When it is cut** (a stick pulled out, Ctrl-C, a power cut):

| Cut while | The stick then |
|---|---|
| its own files are saved | is unchanged |
| the image is written or compared | has empty first 4 KiB, so no computer starts from it |
| its own files go back | starts a computer, without its earlier settings. Ctrl-C doesn't stop this step |

Once erasing began, its own files are in `/var/lib/backotter/stick-saved`, for root only. The next
run puts them on the same stick, or on another that has no BackOtter settings of its own. It never
puts them over another stick's.

**Known limits:**
- It is no safe wipe. Only the image's bytes and the disk's last MiB are overwritten, so old
  files after them can still be dug out.
- Backups that an earlier raw write (`dd`) already hid behind an image aren't looked for. The
  question warns of them.
- Another computer's backup drive that isn't mounted, and isn't a FAT, is not refused: an ext4,
  btrfs or LUKS one, for example. The question only warns that BackOtter can't look into it.
- A program that has the disk open without claiming it (a virtual machine, `dd`) isn't seen.
- Another card put in the same reader during the write is noticed at the next step, after at most
  16 MiB. A kernel before 5.15 has no number for that (`diskseq`): there it isn't noticed, and the
  other card is written to.

**To test:** testvm/stick-write-check.sh RUN GUEST RELEASES [CASE...] plugs virtual sticks
into a guest, writes them, and reads them on the host. RELEASES comes from
`testvm/make-test-release.sh --image FILE OUT V1 V2`, where FILE is an image that
`make-img.sh --test` made: V2 gets it, and V1 random bytes. On debian13 the stick of case 5 is then
also started by UEFI and BIOS. The driver lists its cases and guests. It never touches a USB
device of the host.

**The proof** passed in the night of 2026-12-31, in six amd64 guests under QEMU, with virtual USB
sticks (`usb-storage`), a real Linux image and throwaway keys. The release was built from main at
24e8fea18 plus DI5. The faults that a first round found were mended before the second.

| Guest | Why this one | Proved |
|---|---|---|
| debian13 | systemd | cases 1 to 21: all below but the automounter |
| kubuntu2604 | udisks, as on a desktop | 1 to 4, each cut, and an automounter that mounted nothing during a write, also one of over 10 minutes |
| alpine325 | busybox and mdev, no udev | 1, 2, 4, 9, each cut, 17 |
| devuan6, slackware15 | no systemd; slackware15 has the oldest kernel, 5.15 | the same |
| rocky10 | SELinux | 1, 4, 5 |

- **Written:** a blank stick (1), one that a desktop mounted (2), a BackOtter stick, whose files all
  came back (4), one with this computer's record (5), and a USB disk named with `--device` (21).
- **Refused, and not a byte changed:** backups on the stick (6), the system's disk and the backup
  drive (7), a disk in use or unfit (8), two sticks until one is named (9), any answer but `ERASE`
  (10), a wrong image (11), a run beside a backup or another write (15), and another stick put in at
  the question (18). The system's own disk was refused, but not compared. A mount that a program
  uses stays (3).
- **Each cut** (12, 13): pulled out, Ctrl-C and `kill -9`, at 5%, at 50%, while comparing and while
  the files go back; Ctrl-C and `kill -9` also while they are saved. Then a power cut at 50% (14).
  The same command run again made each stick good. (Ctrl-C while the files go back stopped nothing:
  they were all back.) After a cut, another stick that had files of its own was refused (17).
- **The rest:** `backotter-get image` answered yes (16), the commands that a refusal says to type
  (19), and an image that is no BackOtter stick, which ends with 5 (20).
- **It starts:** the stick of case 5 on debian13 started a virtual computer by UEFI and by BIOS, and
  bko-holt there accepted it with this computer's record.
- 11, 20 and, on devuan6 and slackware15, all cuts but two (12-back, 13-int-back) passed in the first
  round only, so before the last changes to the program.
- As root in a debian13 guest, stick_image_root.rs passed. The runs are named `di5-r2-*` and
  `di5-k2-*`, those of the first round `di5-*`. Their logs are in `~/backotter-work/stick-check` on
  the host of each run.

**Not proved:**
- A real USB stick or card reader, and a real computer started from the stick.
- arm64: no guest was run. That an arm64 image is refused on amd64 has only a unit test: the
  test releases had no such image.
- Two sticks with the same serial number, or with none: QEMU gives each one its own. Only a unit
  test has two without one.
- A kernel without `diskseq` (before 5.15).
- The driver has no case for a card swapped in a reader during the write. That was tried once, apart
  from this, in a debian13 guest with a small test program: the other card stayed unchanged.
- DI4's guest runs weren't repeated with the changed script. Case 16 ran on debian13 only.

**Defaults** (`DECISION(...)` in the code), not asked yet, the most important first:

| Name | Choice | Alternative |
|---|---|---|
| `stick-write-no-skip` | only `ERASE` at a terminal starts it; no option | an option for scripts |
| `stick-write-signed-only` | only a signed, released image; none for one's own | an option, said loudly |
| `stick-write-usb-only` | only disks on USB, so no built-in card readers | `--allow-fixed-disk`, as `stick` has |
| `stick-write-hard-disk` | a USB hard disk or SSD must be named with `--device` | offer it like a stick |
| `stick-write-desktop-mount` | only mounts below /media and /run/media are closed, after `ERASE` | the user unmounts |
| `stick-write-locked-drive` | a locked or unreadable volume is refused while the backup drive isn't found | show it, and let the user decide |
| `stick-write-keeps` | from Linux sticks only: all of `backotter/` but `stick.json`, `bin/` and `stick-backup/`; the rest is lost, and named | keep all files; other platforms' too |
| `stick-write-same-id` | the stick keeps its `stick_id`, or gets one with its files | always a new one |
| `stick-write-saved` | one saved copy, root's, until it is back; it may go onto another stick | one for each stick |
| `stick-write-hidden-backups` | backups hidden by an earlier `dd` aren't looked for; the question warns | search the disk, as `bko-stick-backup` does |
| `stick-write-status-5` | 5 when the image is good but the record or the settings aren't on it | 0 with a warning |
| `stick-write-fstab` | a stick named in fstab or crypttab is refused | show it in the question |
| `get-stick-asks` | the script asks, default no; `--yes` only prints the command | `--yes` starts it |

## Built (DI6)

Code: stick/release.sh (the command), release_repo.py (both repositories' lists), release_gpg.py (an `.rpm`'s header out,
its signature in), backotter.sources and backotter.repo (the source files), licences.py with licences-rustic.txt and
licences-other.txt. Changed: backotter-get.sh, backup-package.sh and its removal script, backup-tarball.sh,
img-publish-host.sh. For tests: testvm/make-test-release.sh, release-server.py, release-check.sh.

**Until the user makes the keys,** no real release and no package can be made: `stick/backotter-packages.asc` and
`backup/release-keys` are empty places. How to make the keys and how to sign is in docs/release-keys.md.

### How a release is made

`release.sh prepare V`, `signed V` (twice), `stage V DEST`, then `uploaded V` or `withdrawn V`; `show` says where each
version stands and what comes next. "Making a release" above has the steps.

- **Two signings, one session.** The lists hold the sums of the signed `.rpm` files, so these must be signed first. The
  offline PC stays on; only stick T goes back and forth.
- **Its state** is in `BKO_RELEASES` (`~/backotter-work/releases`): every list that was ever signed, and each release's
  files. Don't lose it. `prepare` refuses when it is empty (unless `--first` is given), has a gap, or has an earlier version that is
  neither uploaded nor withdrawn, and says the cure.
- **A step that was stopped:** the same command again. It never asks for a second signature of the same file.
- **The images** are a published set's (`--images DIR`), or those of an earlier release under their old names
  (`--images-of V0`). Either way they must have the same bko-holt as the programs.
- **`--test`** is for test releases only. It works only in a checkout with no remote, and a real release only in one that has
  ours. So neither can pass for the other.
- **`stage`** first checks the whole site by its signed lists. It copies in the order of a later upload, and refuses to change
  a file that was published, or to put an older site over a newer one.
- **`withdrawn V`** refuses while a later release, whose lists already have V, is being signed. It says the cure.

### How the updates reach a computer

| | By | Why |
|---|---|---|
| the key, `/usr/share/backotter/backotter-packages.asc` | the package owns it | an upgrade brings a new key; the site can't swap it |
| the source file | the script, after the package is in, and only where none is there | installing a package starts nothing by itself. The user's own edit stays |
| the removal of both | the package's removal script | a source without its key makes `apt update` complain |

The source file is `/etc/apt/sources.list.d/backotter.sources`, `/etc/zypp/repos.d/backotter.repo` or
`/etc/yum.repos.d/backotter.repo`. On rpm systems the script also gives rpm our key whenever `install` runs, and takes our older ones out.

**A new GPG key** takes two releases (docs/release-keys.md, "A new GPG key"). This is what the computers do:

| | The first release (old signature, both keys) | The second (new key alone) |
|---|---|---|
| apt | comes by itself | comes by itself |
| dnf 5 | comes by itself | by `dnf upgrade`, which asks about the new key. `dnf5 automatic` asks too, and with nobody there it takes dnf's default answer. That is no on Fedora, so BackOtter stays as it is, with no error. It is yes on Ultramarine, so there it comes by itself |
| dnf 4 | comes by itself | by `dnf upgrade`. `dnf-automatic` stops with "GPG check FAILED", and updates nothing else either; in one trial it passed over our source instead |
| zypper | comes by itself | refused |

`backotter-get install`, run once, cures each of these, and takes the old key out of rpm.

### Known limits

- **An older list, rightly signed, is taken** by `zypper dup` and `dnf distro-sync` ("Trust").
- Going back to a version from before a change of GPG keys brings the old key file back. The system's updates then
  refuse our list until `backotter-get install` is run.
- When the site's list of packages is damaged, dnf 5 passes over our source and says so only in `/var/log/dnf5.log`. Nothing
  wrong is installed, but the user sees no word of it. (It does show a bad signature.)
- A removal by the package manager alone leaves our key in rpm, as rpm is busy then. `backotter-get remove` takes it out.
- A withdrawn version is still offered until the next release is on the site.
- Ubuntu's automatic updates take only Ubuntu's own packages, so a new version waits for the user's own update.
- release.sh compares only rustic-bko's compiler: a set doesn't record which one made bko-holt or bko-backup.

### To test

```
testvm/make-test-release.sh --new-key 0.9.3 OUT 0.9.1 0.9.2 0.9.3 0.9.4
testvm/release-check.sh RUN GUEST OUT [CASE...]
```

The first makes whole test releases with release.sh itself, with throwaway keys, in a clone without a remote:

```
OUT/V/          the whole site as it stood once V was staged
OUT/site        a link to the last one
OUT/thief/      with --new-key: a package 9.9.9, signed by the old key alone
OUT/stranger/   the last release's lists, signed by strangers' keys
```

release-check.sh starts a guest and serves OUT/V on the host's 127.0.0.1, one version after the other. Its cases are in the
script: a first install, updates by each package manager, by hand and unattended, going back, lying sites, both kinds
of removal, a change of keys, and a thief. Each case starts without BackOtter, so they can be spread over several guests.
It also looks in the server's log, as an update that never asked our site proves nothing.
backotter-get-check.sh and stick-write-check.sh take the same OUT.

**Where the driver differs from a real computer:**
- An unattended update runs with the system's own sources off, as it would upgrade the whole system. Only the case b3 has them on.
- dnf keeps a list for 6 hours. The driver tells it that they have passed.
- unattended-upgrades is told to take our source. By itself it doesn't.

**The proof** passed on 2027-01-01, on amd64 only. make-test-release.sh made 0.9.1 to 0.9.4; 0.9.3 and 0.9.4 were a change of
GPG keys. Every case of release-check.sh that the guest has passed in the end:

| Guest | Passed |
|---|---|
| debian13 | a b b2 b3 c d e (all five) e2 f g h i k (both) l m |
| debian12, ubuntu26-uefi | a b b2 c d e e2 h k |
| mint22 | a b h |
| fedora44 | all, b by `pkcon` too |
| ultramarine45 | all but b3, b by dnf 4 and `pkcon` too |
| rocky10, leap16 | all |
| tumbleweed | a a2 b b2 c d e e2 h k l m |

- backotter-get-check.sh passed on `host` and on debian13, fedora44, leap16, rocky10, arch, microos and kinoite44 (refused there, as
  it should be). stick-write-check.sh passed case 16 on debian13.
- release.sh made one release twice from the same programs, signatures and date: every file was the same.
- **What it found:** on Fedora, `dnf5 automatic` doesn't bring the second release of a key change, and dnf 5 doesn't say on
  the screen that it passes over a damaged list. Both are above. The other faults were in the test tools, and are mended.
- After the first round no program changed, only test tools and these docs. So only the cases that these touched ran again:
  all of leap16 and tumbleweed, and e-sums, k-unattended and m on fedora44 and ultramarine45.
- b3 upgraded 4 packages on debian13, 73 on fedora44, 89 on leap16 and 159 on rocky10.

**Not proved,** and not covered by it either:
- Making the packages on an arm64 host (Bigfoot), and a release with arm64: today's amd64 and arm64 programs are of two rounds.
- The script on arm64: test releases have no image for arm64, so backotter-get-check.sh refuses there.
- A real live stick, its password windows, and the two signings done by a person. The test releases run the same lines.
- A real web server with HTTPS and caching, and an upload.
- Real RHEL, a stock Fedora 45, GNOME Software and Discover, and an apt older than 2.6.
- PackageKit's own copies of a key after a change of keys.
- Whether `dnf5 automatic` on Fedora still installs the system's other updates while its question about our new key stands.
- A setup and a backup across an update from the repository: DI2 and DI4 proved that with files.
- A release from the real `origin/main` with a real set of images: only unit tests cover those checks.
- Whether the licence texts are enough in law.

### Defaults (`DECISION(...)` in the code), not asked yet, the most important first

| Name | Choice | Alternative |
|---|---|---|
| `rpm-signed-two-passes` | each `.rpm` is signed: two signings in one session | unsigned, one signing. It fails on Fedora 45's `rpm` and dnf 4, and on hardened systems |
| `release-host` | Bigfoot (the user approved it); release.sh runs on any host | Chopin |
| `repo-file-by-script` | the script adds the source file; the package owns the key | the package adds both |
| `release-image-version` | new images, or an earlier release's under their old names, only with the same bko-holt | also with an older bko-holt |
| `older-version-not-held` | an older version lasts until the next system update; the script says how to stop that | hold it |
| `get-keeps-the-kind` | the switch to the package is asked, default yes | default no |
| `repo-names` | `https://kotter.dev/deb/ stable main`; `/rpm/$basearch/` | hard to change once published |
| `gpg-key-change-in-two` | a new GPG key takes two releases, the first signed with the old key | at once: every computer is cut off until `backotter-get install` |
| `rpm-key-goes` | the script takes our old keys out of rpm, and all at a removal | they stay, and a stolen one is trusted for ever |
| `repo-keeps-all-versions` | every uploaded version stays in the lists | the newest few |
| `release-ended-first` | no new release while an earlier one is neither uploaded nor withdrawn | guess |
| `release-first-is-said` | number 1 only with `--first` | an empty folder means the first |
| `release-test-mode` | `--test`, never with a remote | separate test code |
| `release-one-word-signed` | one word for both signings | two words |
| `repo-own-metadata` | our own Python writes the lists | createrepo_c and apt-ftparchive |
| `licences-committed` | one committed text, made again when rustic-bko changes | made at each build |
| `publish-linux-raw-only` | no `.xz` of the Linux image | both |

## For users (for the site, later)

| | Type this |
|---|---|
| Install | `curl -fsSL https://kotter.dev/sh \| sh -s -- install` |
| Upgrade | `backotter-get install` |
| Get the rescue image | `backotter-get image` |
| Write the stick | `backotter-get image` |
| Try it without installing | `curl -fsSL https://kotter.dev/sh \| sh -s -- try` |
| Back to an older version | `backotter-get install --version V` |
| Remove | `backotter-get remove` |

- **If it stopped half-way,** run the same command again. If that isn't found, or says that
  it can't check a download, use the Install line above: it repairs what is there and keeps
  your settings. If `apt-get` asks for `dpkg --configure -a`, run that first, with `sudo`.
- **Removing** keeps your backups, settings and password. To delete the settings too, see
  the last point of the next part: you must do that by hand.

## For users of the packages (for the site, later)

The easiest way is the Install line above: it also adds BackOtter to your system's updates. To do the same by hand,
run these lines once. They also install BackOtter.

Debian, Ubuntu and their relatives:

```
sudo mkdir -p /usr/share/backotter
curl -fsSL https://kotter.dev/key/backotter-packages.asc | sudo tee /usr/share/backotter/backotter-packages.asc >/dev/null
curl -fsSL https://kotter.dev/deb/backotter.sources | sudo tee /etc/apt/sources.list.d/backotter.sources >/dev/null
sudo apt update && sudo apt install backotter
```

Fedora, RHEL and their relatives:

```
sudo mkdir -p /usr/share/backotter
curl -fsSL https://kotter.dev/key/backotter-packages.asc | sudo tee /usr/share/backotter/backotter-packages.asc >/dev/null
curl -fsSL https://kotter.dev/rpm/backotter.repo | sudo tee /etc/yum.repos.d/backotter.repo >/dev/null
sudo rpm --import /usr/share/backotter/backotter-packages.asc
sudo dnf install backotter
```

openSUSE:

```
sudo mkdir -p /usr/share/backotter
curl -fsSL https://kotter.dev/key/backotter-packages.asc | sudo tee /usr/share/backotter/backotter-packages.asc >/dev/null
curl -fsSL https://kotter.dev/rpm/backotter.repo | sudo tee /etc/zypp/repos.d/backotter.repo >/dev/null
sudo rpm --import /usr/share/backotter/backotter-packages.asc
sudo zypper refresh backotter && sudo zypper install backotter
```

Afterwards:

| | Debian, Ubuntu | Fedora, RHEL | openSUSE |
|---|---|---|---|
| Install | `sudo apt update && sudo apt install backotter` | `sudo dnf install backotter` | `sudo zypper install backotter` |
| Upgrade | `sudo apt update && sudo apt install --only-upgrade backotter` | `sudo dnf upgrade backotter` | `sudo zypper update backotter` |
| Remove | `sudo apt remove backotter` | `sudo dnf remove backotter` | `sudo zypper remove backotter` |

- **After installing,** run `sudo bko-backup setup`. Until then nothing is backed up.
- **New versions** come when you update your system. The rescue image doesn't: then run `backotter-get image`.
- **To stop the updates,** write `Enabled: no` in `/etc/apt/sources.list.d/backotter.sources`, or `enabled=0` in
  `/etc/yum.repos.d/backotter.repo` (openSUSE: `/etc/zypp/repos.d/backotter.repo`).
- **If you installed a downloaded `.deb` or `.rpm` by hand,** you get no updates until you run
  `backotter-get install` once. It offers them.
- **If your system says that BackOtter's list isn't signed right,** run `backotter-get install` once.
- **Upgrading** keeps your settings and your daily backups. Don't upgrade while a
  backup runs (`sudo bko-backup status` shows it). If you did, let the next backup
  replace that one.
- **After going back to an older version,** your system's next update brings the newest one again, unless you stop the
  updates as above. Also run `sudo bko-backup status`. If it
  stops with an error about `config.json`, that version can't read the newer
  settings, and no backups are made. Run setup again, with the same backup drive
  and password. It has forgotten what you left out and your hooks: give them again.
- **Removing** stops the daily backups. Your backups, settings and password stay.
  It is refused while a backup runs: wait until that ends, then try again. If you
  install BackOtter again, run setup to start the daily backups again.
- **To delete the settings, the password and the downloaded rescue images too,** after removing:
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
