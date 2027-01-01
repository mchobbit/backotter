# Code review of the bko-* programs, 2026-12-31

What was read: all code outside the tests of bko-holt, bko-backup, bko-mondo and bko-rescue, at commit 63c44de7a (after the ParthianShot merge), about 336,000 lines. Not read: the tests, the build scripts, the vendored code, and the forks of rustic and restic. Nothing was changed.

How it was checked: a second reviewer tried to disprove every finding. One finding fell and is left out. Findings that several reviewers made are joined. That leaves 151: 11 high, 41 medium, 99 low, none critical.

How sure it is: nine of the high findings also have a test that runs the real code and fails. The tests are in `~/backotter-work/review-1231/proof-*.diff` on the Mac. All other findings were checked by reading only. "Age" compares with commit c756c90c0, the last one before the rewrite.

- **high**: data loss, or a restore that is silently wrong or can't start, in a rare setup; or a common operation that fails
- **medium**: a wrong result or message with limited harm
- **low**: the rest

A fix that changes what a restore writes needs the user's approval and a comparison run (CLAUDE.md, "Restore fidelity comes first").

## Batches

The user's order (2026-12-31): 11 issues at a time, the most serious first, on the branch `fix/code-review-20261231`. Each batch ends with a commit and a push. At first each batch waited for the user to say "Proceed"; since 2027-01-01 they run one after another without waiting (user).

| Batch | Issues | Severity | State |
|---|---|---|---|
| 1 | 1-11 | high | done 2026-12-31 |
| 2 | 12-22 | medium | done 2027-01-01 |
| 3 | 23-33 | medium | done 2027-01-01 |
| 4 | 34-44 | medium | done 2027-01-01 |
| 5 | 45-55 | medium and low | done 2027-01-01; 51 is fixed on the branch feat/snapshots, commit 6e68a203c, not on this branch, and comes with that branch's merge |
| 6 | 56-66 | low | waiting |
| 7 | 67-77 | low | waiting |
| 8 | 78-88 | low | waiting |
| 9 | 89-99 | low | waiting |
| 10 | 100-110 | low | waiting |
| 11 | 111-121 | low | waiting |
| 12 | 122-132 | low | waiting |
| 13 | 133-143 | low | waiting |
| 14 | 144-151 | low | waiting |

## Overview

| No. | Severity | Program | Kind | Problem |
|---|---|---|---|---|
| 1 | high | bko-holt | edge-case | On BIOS, GRUB code on any other disk hides the LILO that boots the system, and lilo isn't run |
| 2 | high | bko-holt | correctness | RAID4/5/6 arrays are made --assume-clean on members that aren't blank, so parity stays wrong |
| 3 | high | bko-holt | correctness | An fstab XFS line with an external log is mounted with the source's logdev= name, not the target's |
| 4 | high | bko-holt | correctness | A renamed pool whose root dataset has a received mountpoint loses that mountpoint |
| 5 | high | bko-holt | correctness | Saved item 2: off Linux the mount row says done though the target's own /boot is hidden or missing |
| 6 | high | bko-holt | correctness | Saved item 1: another disk's tree mounted at --target still counts as the target's own |
| 7 | high | bko-holt | correctness | The dump misses GELI key files set in loader.conf.local, loader.conf.d or rc.conf.d |
| 8 | high | bko-holt | correctness | A pool's bootfs with a mount point other than / stays mounted after the look, and its files are left out unsaid |
| 9 | high | bko-holt | edge-case | A TrueNAS bootfs mounted by hand passes the check that should refuse the dump |
| 10 | high | bko-backup | correctness | check --repair tags good backups as damaged when only data packs are missing from the index |
| 11 | high | bko-mondo | correctness | Only the first subvolume after a large ID gap is checked for being named by ID in fstab |
| 12 | medium | bko-holt | correctness | A stick backup of openSUSE with systemd-boot is recorded as GRUB, so load runs GRUB's tools |
| 13 | medium | bko-holt | edge-case | systemd-boot entries on an XBOOTLDR /boot are never read when the ESP has a loader.conf |
| 14 | medium | bko-holt | edge-case | An EasyOS partition with a directory name that isn't UTF-8 can never be dumped |
| 15 | medium | bko-holt | edge-case | A GRUB_CMDLINE_LINUX line that extends itself hides cryptdevice= or rd.luks.uuid= from the dump |
| 16 | medium | bko-holt | edge-case | btrfs qgroup limits are set before the files are restored, so the restore can stop with 'Disk quota exceeded' |
| 17 | medium | bko-holt | edge-case | Two ZFS encryption roots whose names differ only in / and _ share one temporary key file, and one is left locked |
| 18 | medium | bko-holt | edge-case | GRUB_ENABLE_CRYPTODISK=yes isn't recognised, so GRUB's passphrase can be left without a keyslot |
| 19 | medium | bko-holt | edge-case | An fstab line with ro,norecovery (XFS) or ro,rescue=... (btrfs) loses only the ro, so its mount fails |
| 20 | medium | bko-holt | edge-case | The restore-by-hand notes don't say to leave out UFS journals, though that can silently spoil files |
| 21 | medium | bko-holt | edge-case | An XFS whose external log is under 64 MiB is refused by mkfs.xfs after the disk is wiped |
| 22 | medium | bko-holt | correctness | In text mode a restore whose start mark can't be written goes on silently, and a later --through takes a stopped copy as done |
| 23 | medium | bko-holt | correctness | Shrinking the largest logical volume doesn't refuse a btrfs that spans several devices |
| 24 | medium | bko-holt | correctness | GNOME OS plan says --removable makes no UEFI entry, but the boot stage still makes them |
| 25 | medium | bko-holt | edge-case | --pools silently drops the external log of an XFS it still restores, so the restored mount fails |
| 26 | medium | bko-holt | correctness | `load --only plan` exits 0 where a plain plan, or the run it plans, is refused |
| 27 | medium | bko-holt | correctness | --reformat refuses for a hibernation swap file that is on another filesystem |
| 28 | medium | bko-holt | edge-case | The --reformat check fails a system that boots only from unified kernel images |
| 29 | medium | bko-holt | edge-case | A disk of a mounted multi-device btrfs or bcachefs isn't seen as in use, so it is offered as a target |
| 30 | medium | bko-holt | correctness | Saved item 3: off Linux a kept log or cache device is taken for the pool's only copy |
| 31 | medium | bko-holt | correctness | dump advises --leave-out-disk for a disk with an unmakeable table even where load is sure to refuse that |
| 32 | medium | bko-holt | edge-case | After an unreadable target= line, dmcrypt's next settings overwrite the entry before it |
| 33 | medium | bko-holt | edge-case | A key file written as -kFILE in geli flags is lost, and a p in its path is read as -p |
| 34 | medium | bko-holt | edge-case | NetBSD: a disk listing that fails is taken as "no wedge name clash", so newfs could go to a disk that isn't a target |
| 35 | medium | bko-holt | security | A mount password with a space in a quoted -o argument is only half hidden, so its rest gets into bug reports and logs |
| 36 | medium | bko-holt | edge-case | `source close` can never finish once a guarded disk has gone, and `source open` is then refused |
| 37 | medium | bko-holt | edge-case | source open keeps btrfs's device= from fstab, so the mount fails when disk names differ on the stick |
| 38 | medium | bko-holt | edge-case | On Linux a BE that is mounted by hand gets no backup source of its own, and the dump says nothing |
| 39 | medium | bko-backup | security | A hook's full command line, passwords included, is written to run.log and copied unencrypted to the backup drive |
| 40 | medium | bko-backup | edge-case | Two database servers without a service unit share one name, so one hook silently counts for both |
| 41 | medium | bko-backup | edge-case | status can't read the repository while a backup runs, and can make a starting backup fail |
| 42 | medium | bko-backup | edge-case | A snapshot list that fails right after the save skips step 10's checks and can report "nothing saved" |
| 43 | medium | bko-backup | security | The check that keeps recovery words off the backup drive misses btrfs subvolumes |
| 44 | medium | bko-backup | security | Reading a stick's image marker follows links and opens FIFOs and devices, so a hostile stick can hang every backup |
| 45 | medium | bko-backup | edge-case | A staged directory with another mount point in it makes every backup run fail |
| 46 | medium | bko-backup | security | Mount paths chosen by ordinary users reach root's terminal and log with control characters |
| 47 | medium | bko-mondo | correctness | After the disks are erased, `unpack` refuses a layout with a fstab btrfs line whose place wasn't mounted |
| 48 | medium | bko-mondo | edge-case | An F2FS with only nocompress_extension= in fstab gets a feature list that mkfs.f2fs refuses |
| 49 | medium | bko-rescue | correctness | A filesystem chosen in Advanced makes Disks refuse every smaller disk, and stops it offering to grow |
| 50 | medium | bko-rescue | edge-case | Backups made under another host name are hidden from the Snapshot screen without a word |
| 51 | medium | bko-rescue | edge-case | If the plan made after the secrets are wiped keeps failing, the Restore screen loops and never ends |
| 52 | medium | bko-rescue | correctness | Done never says that the next start asks for the passphrase the user chose |
| 53 | low | bko-holt | correctness | A failed write in a D9 sweep worker makes the test hang for ever instead of failing |
| 54 | low | bko-holt | edge-case | A directory deleted while a live EasyOS dump runs makes the whole dump refused |
| 55 | low | bko-holt | performance | A refused plan reads every container head again for each target disk |
| 56 | low | bko-holt | readability | About 6,100 lines `// autorewritten` or `// autoreviewed: original kept` stand in the code, explained nowhere |
| 57 | low | bko-holt | comment | Two comments send the reader to functions that the rewrite removed |
| 58 | low | bko-holt | edge-case | Close misses the target's mounts in other namespaces when --target has a space, a double slash or a symbolic link |
| 59 | low | bko-holt | readability | ds_props takes a flag for the pool's root dataset that it never uses |
| 60 | low | bko-holt | comment | The comment on EFI_UBUNTU_IDS begins 'Of those', but the list it means is now in another file |
| 61 | low | bko-holt | correctness | Messages for an OpenRC dmcrypt container name crypttab, which that system may not have |
| 62 | low | bko-holt | edge-case | An ext line with errors=panic in fstab still panics the rescue system on a disk error |
| 63 | low | bko-holt | edge-case | A SIGTERM or SIGHUP during a snapshot's clean-up step is swallowed, and the text-mode restore runs on |
| 64 | low | bko-holt | comment | Comments still say that text mode takes no lock, but it has taken one since 2026-12-28 |
| 65 | low | bko-holt | performance | The size verdict tries up to 99 percentages, though each refusal already names the one needed |
| 66 | low | bko-holt | comment | Comments still send the reader to load/commands.rs and to names the split of that file removed |
| 67 | low | bko-holt | edge-case | A crypttab line with tmp=ext4 on an md partition makes load refuse the whole layout |
| 68 | low | bko-holt | comment | The help offers `--new-uuids` as working, but every plan with it is refused |
| 69 | low | bko-holt | edge-case | `--target //`, `/.` and `/mnt/..` get past the check that refuses `/` |
| 70 | low | bko-holt | comment | Two doc comments stand on the wrong function: main's on cap_from_env, run_core's on wipe_run_keys |
| 71 | low | bko-holt | security | A repository password with a `/` in it isn't seen by the check that refuses passwords |
| 72 | low | bko-holt | performance | One check reads all disks again up to four times for the same status rows |
| 73 | low | bko-holt | edge-case | A mount unit for a folded btrfs subvolume keeps Type=btrfs, and nothing warns |
| 74 | low | bko-holt | correctness | Any disk with a label that only begins with BACKOTTER is refused as the disk the system booted from |
| 75 | low | bko-holt | correctness | The note on a noauto /boot or ESP line says the backup has none of its files, though they come back elsewhere |
| 76 | low | bko-holt | edge-case | The plan doesn't check a kept ESP image, so a bad one stops the restore only after the disk is erased |
| 77 | low | bko-holt | correctness | A bad last usable LBA is reported as 'the device is smaller than the source disk' for equal sizes |
| 78 | low | bko-holt | comment | The openKylin comment says 3.1 isn't accepted yet, but the row accepts it |
| 79 | low | bko-holt | readability | The GELI backup script is one-letter shell on very long lines, which nobody can safely change |
| 80 | low | bko-holt | performance | The FreeBSD dump runs sysctl again for every mount of every partition |
| 81 | low | bko-holt | edge-case | Ctrl-C at the GELI passphrase question leaves the terminal without echo |
| 82 | low | bko-holt | correctness | FreeBSD: a UFS that no fstab line mounts keeps the .snap that newfs made, though the source had none |
| 83 | low | bko-holt | comment | illumos_boot's comment says `installboot -m` writes the MBR, but the code leaves -m out on purpose |
| 84 | low | bko-holt | readability | other_close and Haiku's boot step hold leftover code whose results are thrown away |
| 85 | low | bko-holt | comment | A comment says entries already warned of as "left" are skipped, but they are checked and counted again |
| 86 | low | bko-holt | correctness | An NTFS with clusters over 64 KiB is reported with a cluster size many times too small |
| 87 | low | bko-holt | edge-case | LVM metadata text is accepted without checking its CRC, and the first readable area wins |
| 88 | low | bko-holt | correctness | A Puppy partition named by a label with a hyphen gets a false "they find nothing there" warning |
| 89 | low | bko-holt | correctness | default_grub_var keeps only the last assignment, so a self-referencing GRUB_CMDLINE_LINUX loses its earlier words |
| 90 | low | bko-holt | comment | The doc comment of `mounted_esps` stands on `without_tree_esps`, a function that does the opposite |
| 91 | low | bko-holt | correctness | Saved item 4: test what_load_cant_make_keeps_the_table can still fail by chance |
| 92 | low | bko-holt | edge-case | An Ubuntu Core change with status Abort isn't counted as in progress |
| 93 | low | bko-holt | comment | Opener::extra's comment says its mounts are in the tree, but most kinds are outside it |
| 94 | low | bko-holt | security | stick --copy prints text from the untrusted stick to the terminal with its control characters |
| 95 | low | bko-holt | comment | Comments say that the backup tool isn't built, but bko-backup calls this code |
| 96 | low | bko-holt | correctness | The check 'no BIOS GRUB in the Nix store' can never fire |
| 97 | low | bko-holt | edge-case | Sys::list gives one layer, or a replaced folder's old files, when an /etc overlay path goes through a link |
| 98 | low | bko-holt | edge-case | A BSD UFS filled past its reserve loses its size figures, because a negative Available isn't parsed |
| 99 | low | bko-backup | comment | The hook runner's header says a REST login's password is filtered from hook output, but it isn't |
| 100 | low | bko-backup | comment | The doc of `Host::start` says it does the sweep and mounts Solus's ESP, but `Host::sweep` does |
| 101 | low | bko-backup | correctness | A signal during the read-back is recorded as `readback_failed`, not `interrupted` |
| 102 | low | bko-backup | security | File names from rustic-bko's warnings reach root's terminal with their escape sequences intact |
| 103 | low | bko-backup | readability | The last line of a damaged run says "repository damaged: repository damaged:" and gives the advice twice |
| 104 | low | bko-backup | security | Some wipes of secrets use a plain fill(0) that the compiler may remove |
| 105 | low | bko-backup | performance | `unindexed_packs` starts one rustic-bko, which opens the repository anew, for every index file |
| 106 | low | bko-backup | performance | Pack findings are gathered in quadratic time, so a check of a badly damaged large repository crawls |
| 107 | low | bko-backup | security | A password typed in the REST URL stays on screen when the line wraps |
| 108 | low | bko-backup | edge-case | Ctrl-C at a setup prompt leaves the new bundle's folder in /usr/local/lib |
| 109 | low | bko-backup | edge-case | Setup offers locked LUKS partitions and swap as backup targets |
| 110 | low | bko-backup | correctness | An error at the hooks question doesn't say that a new repository was made |
| 111 | low | bko-backup | correctness | The reason given for a btrfs read live names swap files that aren't there |
| 112 | low | bko-backup | edge-case | The LVM watch ignores a thin pool whose fill level lvs leaves blank |
| 113 | low | bko-backup | correctness | Removing a run's ZFS snapshot takes any error with "busy" in it, a dataset's name too, for a busy snapshot |
| 114 | low | bko-backup | security | Text read from a plugged-in stick is printed to the terminal with its control characters |
| 115 | low | bko-backup | edge-case | A stick whose marker can't be looked at counts as no stick, not as unreadable |
| 116 | low | bko-backup | comment | The tree module's text says that everything is read live, but entries may come from snapshots |
| 117 | low | bko-backup | performance | The layout that a backup keeps is worked out twice for each plan, with a full load plan each time |
| 118 | low | bko-mondo | edge-case | check says nothing of a path in an attribute list that unpack will report as bad_name |
| 119 | low | bko-mondo | correctness | A subvolume mounted by hand above its own place comes back as plain files, though `load` can now mount it |
| 120 | low | bko-mondo | comment | Comments send the reader to bko-holt functions that are gone or have moved |
| 121 | low | bko-mondo | edge-case | `is_part_of` takes sda10 for a partition on sda1, so sda1 is left out of the unknown devices |
| 122 | low | bko-mondo | edge-case | An extended partition on NVMe or eMMC is reported as an unknown device that the btrfs could have been on |
| 123 | low | bko-mondo | correctness | After --set vda.id=..., the page names fdisk as the source of an id that came from BOOTLOADER.MBR |
| 124 | low | bko-mondo | edge-case | Without fdisk's list, partitions laid out again can overrun the known disk size, and the refusal blames fdisk |
| 125 | low | bko-mondo | readability | Two messages name a volume as dm-1, a name that the page shows nowhere else |
| 126 | low | bko-mondo | correctness | The page marks the volumes of every LVM group as guesses when one is, and none for lvm_unchecked |
| 127 | low | bko-mondo | correctness | The test machine "/ on md0" never gets its RAID partition type: the text to replace isn't in the fixture |
| 128 | low | bko-mondo | comment | verify.rs says it uses only two tables of the maker's code, but it relies on much more of it |
| 129 | low | bko-mondo | readability | Two constants in volumes.rs hold the same LVM default for the first extent |
| 130 | low | bko-mondo | correctness | An overruled volume size is said to come from "the log" when it came from i-want-my-lvm |
| 131 | low | bko-mondo | correctness | unpack's percentage counts partition images that it never reads, so it stays far too low |
| 132 | low | bko-rescue | correctness | Pressing OK turns a disk found by its serial into "chosen by you" and drops its warning |
| 133 | low | bko-rescue | edge-case | Two old disks put on each other's targets can't be exchanged on the Disks screen |
| 134 | low | bko-rescue | comment | The comment on `headers` starts with "Their", which now refers to nothing |
| 135 | low | bko-rescue | comment | A comment points to report.rs's stale_dev, which the rewrite removed |
| 136 | low | bko-rescue | correctness | After Back from Which machine?, the first machine chosen is used again without asking |
| 137 | low | bko-rescue | edge-case | Wrong recovery words wipe the password that is still said to be kept |
| 138 | low | bko-rescue | correctness | After the recovery key was accepted, Try again or a new login asks for all the words again |
| 139 | low | bko-rescue | correctness | The marker `c002` matches inside hex IDs, so another repository error can be shown as a wrong password |
| 140 | low | bko-rescue | edge-case | A copy to the stick that fails part-way leaves a cut-off file under the real name |
| 141 | low | bko-rescue | correctness | A followed restore's Done says how long it was watched, not how long the restore took |
| 142 | low | bko-rescue | edge-case | The screen's look at a running restore's unit has no time limit, though systemd is known not to answer at times |
| 143 | low | bko-rescue | edge-case | systemd expands `$$` and `${NAME}` in a detached load's arguments, so it gets other text than was reviewed |
| 144 | low | bko-rescue | edge-case | Stopping a dry run waits for its bko-holt with no time limit, so a stuck disk hangs the console |
| 145 | low | bko-rescue | correctness | A port with only an IPv6 address is shown as "cable in, but no address yet" |
| 146 | low | bko-rescue | edge-case | In plain mode a typed backup address over 256 characters is dropped without a word |
| 147 | low | bko-rescue | edge-case | While the Network screen waits for a server, plain mode ignores Ctrl-C and SIGTERM, and full screen reads no keys |
| 148 | low | Test scripts | correctness | Saved item 7: E2 is still not run in full on four systems, though every listed test name now exists |
| 149 | low | Test scripts | edge-case | Saved item 6: three small gaps in the E2 scripts remain, with or without ref.diff |
| 150 | low | Test scripts | correctness | Saved item 5: the E2 comparison can still say PASS when not every test ran |
| 151 | low | Test scripts | correctness | Saved item 8: the og2 inventory test still fails, now for three functions of the split commands.rs |

## High

### bko-holt

#### 1. On BIOS, GRUB code on any other disk hides the LILO that boots the system, and lilo isn't run

`holt/src/boot.rs:1760` · edge-case · older than the rewrite · review id 06-2

**State:** fixed in batch 1, commit 01d186bf3.

**Problem:** The BIOS half of detect_loader_on looks at the MBR of every disk in the dump. "grub2" sets the name whatever was found before, while lilo, syslinux and grub-legacy only fill an empty one. Nothing asks which disk holds / or /boot, or which disk lilo.conf's boot= names.

**Why it matters:** State: Slackware boots by LILO from sda, and sdb is a data disk or another system's disk whose MBR still has GRUB 2's boot.img. mbr_codes is [(sda, lilo), (sdb, grub2)], so loader.name is "grub". On load, loader_steps takes ("grub", false): bios_grub plans grub-install for sdb's target only, and lilo_cmds never runs. The partition stage doesn't write back an MBR's code, and the restored /boot/map has the old sector numbers, so the restored Slackware disk can't boot. The plan has no note about the LILO disk: grub_mbr_left_out looks only at GRUB disks and needs debconf.

**Fix:** Give Evidence the disks under / and /boot (or those that lilo.conf's boot= names) and take the loader from their MBRs first. Use the other disks' only when these say nothing. As a smaller step, let "lilo" win over "grub2" when /etc/lilo.conf is there and its boot= disk has the LILO code. Also make load report a problem when a mapped disk has kind "lilo" but the loader isn't lilo.

**What the second check found:** Traced. mbr_codes has every disk in the dump, and 'grub2' overwrites the name whatever came before, while 'lilo' only fills an empty one. With LILO on sda and stale GRUB 2 code on sdb, the loader is 'grub'. bios_grub installs to sdb's target only (grub_bios_devices goes by the MBR kind), and lilo_cmds never runs. The partition stage doesn't write MBR boot code back (biosboot.rs), and /boot/map is stale, so sda can't boot. grub_mbr_left_out looks only at grub2 disks and only with debconf, so nothing says it. Slackware's full install has GRUB's tools, so the stage can even succeed. If sdb isn't mapped, load refuses instead. No design decision covers it; the test only has GRUB in the same disk's MBR. Rare setup, silent and unbootable: high. Older. Not run.

**Correction to the fix (this one counts):** Mostly ok. Prefer the MBRs of the disks under / and /boot. When those hold no known loader (generic code, or /boot on an array or pool), fall back to all the disks as now. The smaller step (lilo.conf's boot= disk has LILO code) is safe only if no disk under / or /boot has GRUB 2 code, else a leftover lilo.conf would win over a real GRUB. The same overwrite hits syslinux and GRUB Legacy, so the order should be fixed for them too. Keep the test that GRUB in the only disk's MBR beats an installed lilo package.

**Test:** proved. Two unit tests run the real code, and both fail for the reason given.
(1) boot::tests::rev1231_06_2_grub_on_a_data_disk_does_not_hide_lilo: detect_loader with only sda=lilo gives "lilo" (control passes). With sdb=grub2 added it gives "grub".
(2) load::commands::tests::lilo::rev1231_06_2_lilo_runs_with_grub_on_a_second_disk: the slackware15 corpus dump plus a second disk, vdb, whose MBR kind is grub2, mapped vda to vdc and vdb to vdd. Control: with the dump's own loader (lilo), the plan runs lilo and has no problems. With the loader that detect_loader makes of the two MBRs, the plan has no problem. The boot stage runs `chroot ... grub-install --target=i386-pc /dev/vdd` and grub-mkconfig, and never lilo. No note says that LILO's disk gets no boot code.
The first version of test 2 passed by mistake: its check for a warning matched Slackware's general note on device names in lilo.conf. I tightened the check and read the whole list of notes to confirm.
Not tested: a real boot. That the disk then can't start follows from the missing lilo run; it needs a guest.


#### 2. RAID4/5/6 arrays are made --assume-clean on members that aren't blank, so parity stays wrong

`holt/src/load/commands/md.rs:77` · correctness · older than the rewrite · review id 11-2

**State:** fixed in batch 1, commit bf90c714a.

**Problem:** `md_create` always gives `--assume-clean`. docs/design/layload.md gives the reason: "the members are blank, so there's nothing to resync". They are not blank: the partition stage zeroes only the first 4 MiB and last 1 MiB of each disk and partition (zero.rs `ZERO_HEAD`, `ZERO_TAIL`). stick-stacks.md lists this as deferred, but says only that "parity of never-written stripes stays wrong". The effect is wider than that.

**Why it matters:** Restore a three-disk RAID5 onto disks that held other data. The old bytes don't satisfy the parity rule, and md is told that they do. When the restore or the running system later writes part of a stripe, md can update parity from the old parity and old data (read-modify-write), so the parity of stripes that hold real files is wrong too. Nothing shows until a disk fails: md then rebuilds the missing blocks from wrong parity, and files come back silently corrupted. RAID1 and RAID10 don't lose data this way.

**Fix:** For levels raid4, raid5 and raid6 with parity to check, leave out `--assume-clean` when the members weren't wiped whole, so that md syncs in the background (add `--force` for RAID5 so mdadm doesn't build it with a spare). If the restore's speed matters, keep the flag and start `echo repair > /sys/block/mdX/md/sync_action` at the end, or at least add a plan note that says to run it. Correct the reason in layload.md and the effect in stick-stacks.md. This needs the owner's decision, since the item was deferred on a milder description.

**What the second check found:** The fault is real, but the example is wrong. md_create always gives --assume-clean, and only the first 4 MiB and last 1 MiB are zeroed, so layload.md's reason ('the members are blank') is false for used disks. In the kernel's handle_stripe_dirtying (v6.12) a clean array uses read-modify-write only when it needs fewer reads than reconstruct-write. A one-block write to a three-disk RAID5 needs 1 read against 2, and to a four-disk one 2 against 2, so both rebuild the parity in full and it comes out right. Wrong parity under real files needs RAID4/5 of five or more disks, or RAID6 of about seven or more. It also needs disks with old data that isn't parity-consistent; the same array's own old disks mostly are. A later disk failure then gives silent corruption. stick-stacks.md defers the item, but says only that never-written stripes are affected, which understates it.

**Correction to the fix (this one counts):** Correct the example to five or more disks. Leaving out --assume-clean has costs that the finding misses. load/again makes an array again over its own data and relies on --assume-clean, and it refuses an array with a resync due, so a repeated `--only assemble` would change. RAID5 also needs --force, or mdadm builds it degraded with a spare. The least risky fix is to keep the flag and start a `repair` (sync_action) after the restore, or to add a plan note that tells the user to run it on the restored system. Correct layload.md and stick-stacks.md. The owner should decide.

**Test:** proved. Proved for the plan only; the damage to files is not tested. load::commands::tests::md::rev1231_11_2_parity_of_disks_not_wiped_is_made_or_said: the ubuntu26-raid corpus dump with its array changed to a RAID5 of five disks (then a RAID6 of seven). The plan has no problems. It creates the RAID5 with --run --assume-clean. Before that, the plan clears only the start (4 MiB) and end (1 MiB) of the disk and of each partition, besides wipefs and the new table. No command wipes a member whole, no later command starts a repair or resync, and no problem or note mentions parity. So the reason in layload.md ("the members are blank") doesn't hold for used disks.
The test stops at its first failure, RAID5 of five, so the RAID6 case did not run; the level isn't looked at where --assume-clean is added (md.rs line 77).
Not tested: that md's read-modify-write then leaves wrong parity under real files, and that a later disk failure corrupts them. That needs a real md array as root on block devices with old data, so a guest or real disks. It rests on reading the kernel's rules (five or more disks for RAID5).


#### 3. An fstab XFS line with an external log is mounted with the source's logdev= name, not the target's

`holt/src/load/commands/mount.rs:700` · correctness · older than the rewrite · review id 11-1

**State:** fixed in batch 1, commit bf90c714a.

**Problem:** `mount_line` passes fstab's options through `mount_options`, which leaves `logdev=` as the source wrote it. The device being mounted is translated to its node here (`line.dev`), but the log device inside the options is not. The other two places do translate it: `format_xfs` makes the filesystem with `-l logdev=` on the target's node, and `unlisted_options` (load/unlisted.rs) writes `logdev=` from `unlisted_xfs_log`. Only the fstab path was missed.

**Why it matters:** Source fstab: `/dev/vda3 /srv xfs logdev=/dev/vda2 0 0`; the target disk is /dev/vdb in the rescue system. The plan makes the XFS on /dev/vdb3 with its log on /dev/vdb2, then runs `mount -t xfs -o logdev=/dev/vda2 /dev/vdb3 ...`. If /dev/vda2 doesn't exist or holds something else, the mount stage fails after the disks were wiped and formatted. If the source's own disk is still attached as /dev/vda, that is its real log, with the same filesystem UUID (load keeps UUIDs), so the kernel can accept it and write the new filesystem's log onto a disk that is not the target. An XFS with an external log must have `logdev=` in fstab, so every such line is affected unless the disks have the same names or the option uses a link by partition UUID.

**Fix:** In `line_mount`, for an XFS, drop any `logdev=` from the options and, where the dump's `storage.xfs_external_logs` has a log for this filesystem's UUID, add `logdev=` with `self.names.dev(log_device)`. Share the lookup with `unlisted_xfs_log` and `format_xfs`. If the option is there but the log has no node here, push a problem so that the plan is refused before the wipe. Add a test with a target whose name differs from the source's.

**What the second check found:** Traced. line_mount passes mount_options(options) on unchanged but for a few dropped words, and logdev= is not among them. line_problems doesn't look at it either. format_xfs and unlisted_options both translate the log's device to its node here, so the fstab path is the one missed. With other disk names the mount fails after the wipe. With the source's disk still attached under its old name, the mount names the source's real log, which has the same filesystem UUID, so the kernel's check of the log's owner passes and the log is written on a disk that isn't the target. That case is rare but breaks the rule never to write elsewhere, so high. The kernel's acceptance is from knowledge of XFS, not tried.

**Correction to the fix (this one counts):** ok. Drop logdev= from the options also where the dump has no external log for that filesystem, since mkfs.xfs then makes an internal one. Push a problem where the option is there and the log can't be placed. The restored fstab stays the source's.

**Test:** proved. load::commands::tests::mount::rev1231_11_1_fstabs_xfs_log_is_the_targets: the bios_mbr sample with /boot as an XFS on vda1, its external log on vda2 (storage.xfs_external_logs), and fstab options `defaults,logdev=/dev/vda2`, mapped vda to vdb. The plan has no problems. Control passes: the format stage has logdev=/dev/vdb2, the target's node. The mount stage has `mount -t xfs -o logdev=/dev/vda2 /dev/vdb1 /mnt/bko-target/boot`, which is the source's name for the log.
Not tested: what the kernel does with it (the mount fails, or it accepts the source's own log if that disk is still attached). That needs real devices.


#### 4. A renamed pool whose root dataset has a received mountpoint loses that mountpoint

`holt/src/load/commands/pool.rs:520` · correctness · older than the rewrite · review id 12-1

**State:** fixed in batch 1, commit 01d186bf3.

**Problem:** pool_mountpoint decides whether the pool's own dataset has a mountpoint of its own by testing properties.mountpoint.source == "local" only. The dump records properties whose source is "local" or "received" (report/zfs.rs zfs_get_names and own_properties), and listed_props passes both to zpool create as -O. So a received mountpoint is set at the create, then overwritten by `zfs set mountpoint=/NAME HERE`, and at close `zfs inherit mountpoint HERE` removes it.

**Why it matters:** State: the source's rpool was made by `zfs send -R | zfs recv`, so its root dataset has mountpoint=/ (or none, or /srv/x) with source received; the system load runs on has another pool named rpool imported, so target.rs renames this one to rpool_bko. zpool create gets -O mountpoint=/, then assemble sets mountpoint=/rpool, and close inherits it. The restored rpool has the default mountpoint /rpool, and each child that inherits (rpool/var/log at /var/log) mounts below /rpool instead of its real place. The plan says nothing of it. It needs both a renamed pool and a received mountpoint, so it is rare.

**Fix:** In pool_mountpoint, treat both sources as the pool's own: `matches!(d.str_at(&["properties", "mountpoint", "source"]), Some("local" | "received"))`, or simply test that properties.mountpoint is present, since the dump lists only own properties. Add a test beside a_renamed_pools_rescan_is_by_its_name_here with source received.

**What the second check found:** Traced. The dump records own properties with source local or received (zfs_get_names), and listed_props passes both to zpool create as -O. pool_mountpoint takes only "local" as the pool's own, so for a renamed pool it sets mountpoint=/NAME over the received value, and close inherits it away. Nothing puts the value back or says so. Children that inherit then mount in the wrong place on the restored system. It needs a root dataset received by zfs recv and a pool of that name already imported here. That is a silent wrong result in a rare setup, so high by the scale, at its lower end.

**Correction to the fix (this one counts):** Use the first form, matches!(source, Some("local" | "received")). The second form (the property is merely present) would break the existing tests in tests/pool.rs, which set the source to "default" and expect the set and the inherit. open.rs follows the returned value, so it needs no change.

**Test:** proved. load::commands::tests::pool::rev1231_12_1_a_renamed_pool_keeps_a_received_mountpoint: the ubuntu26-zfsmirror corpus dump with rpool made as rpool_bko, and the root dataset's mountpoint "/" given first with source "local", then "received". With "local" every check passes (control). With "received", `zpool create` still gets mountpoint=/, but the assemble stage then runs `zfs set mountpoint=/rpool rpool_bko`, where the test fails.
The test stops there, so its check of close's `zfs inherit mountpoint rpool_bko` did not run for "received". The same function, pool_mountpoint, adds both commands together, and the existing test close_exports_a_renamed_pool_with_its_own_mountpoint expects that inherit where the set is made.
Not tested: the effect on a real pool, which needs ZFS and a guest.


#### 5. Saved item 2: off Linux the mount row says done though the target's own /boot is hidden or missing

`holt/src/load/status.rs:1261` · correctness · older than the rewrite · review id saved-2

**State:** fixed in batch 1, commit 6f9e5509e.

**Problem:** Judged: this is a real fault off Linux, and accept.diff does not cure it. The mount row leaves out a covered mount only through `mounts::hidden`. That function always says "reachable" for a list without mount IDs, which is what the BSDs, illumos and Haiku have. The old /boot under the new root is still in the list, so its mount point counts as mounted. accept.diff adds `hidden_in` for such lists, but uses it only in `foreign_tree`; its new loop in status.rs still calls `mounts::hidden`.

**Why it matters:** State: da2's / and /boot are mounted at the target, then only da1's own / is mounted over them. The row says Done; out1.txt shows this with accept.diff applied ("other whole, own root over it: Done"). `--through restore` then skips the mount stage, and the restore stage's own check passes too. /boot's files go into the /boot directory of da1's root file system, not into da2. da1's own /boot partition stays empty, load reports success, and the restored system may not start. Linux is right: the old /boot is hidden there, the row says Partly, and the mount stage runs.

**Fix:** Add this to accept.diff: make `target::hidden_in` pub(crate), and in status.rs's mount loop use `target::hidden_in(&opts.target, &system.mounts, m)` in place of `crate::mounts::hidden(&system.mounts, m)`. Use it in anew.rs:1288 (`a_file`) too, which has the same gap. Add a test on a FreeBSD `mount -p` list: other root and /boot with own root over them must be Partly and name /boot; own root and /boot over the other's must be Done. On a BSD, mounting an already mounted root again may fail, so the message should say to run `--only close` first.

**What the second check found:** Traced. mounts::covered_by stops at once for a mount with id 0, and other/load.rs builds its mounts with default IDs. So off Linux an old /boot under a newly mounted root is still counted as mounted. With accept.diff, foreign_tree rightly says that the place isn't foreign, but status.rs still calls mounts::hidden, so the row is Done. out1.txt shows exactly that ('other whole, own root over it: Done'). --through then skips the mount stage, and the restore stage's own guard uses the same row. The files of the hidden file system go into the root file system, and the target's own partition stays empty. The setup is rare: an old tree left mounted, and the target's mount stage cut short.

**Correction to the fix (this one counts):** ok. In status.rs use target::hidden_in(&opts.target, &system.mounts, m) and make it pub(crate). It works when the target's own mounts lie over the others, since those are the last in the list. The change in anew.rs a_file is a sensible extra, not needed for this fault. Add the two tests proposed. Nothing was compiled in this check.


#### 6. Saved item 1: another disk's tree mounted at --target still counts as the target's own

`holt/src/load/target.rs:2368` · correctness · older than the rewrite · review id saved-1

**State:** fixed in batch 1, commit 6f9e5509e.

**Problem:** `foreign_disk` and `foreign_pool` return None on every system but Linux. So the mount row and the `--only restore`/`--only boot` check cannot see that the tree at --target is on another disk. On Linux the mount row (status.rs:1264) asks only `foreign_disk`, not `foreign_pool`, so another disk's ZFS pool mounted there also counts as done.

**Why it matters:** FreeBSD: da2's old tree is mounted at /mnt/bko-target and the target is da1. `--through restore` finds the mount stage done, copies into da2, says success, and da1 stays empty. `--only restore` or `--only boot` writes into da2 without a refusal. Linux: with vdc's rpool datasets mounted at the target's places, `--through` skips the mount stage in the same way. The saved README says the FreeBSD case was proven on a guest; the Linux case is from the code.

**Fix:** Apply accept.diff. `git apply --check` passes (offsets only), and the functions, types and tests it relies on still exist under the same names. It makes the mount row use `foreign_tree`, lets `foreign_disk` work off Linux from the scan's (device, mount point) pairs, and adds `hidden_in` for lists without mount IDs. Change it for saved item 2 before you commit it. Then run holt's test suite, because the patched tree was not compiled in this check.

**What the second check found:** Traced. foreign_disk and foreign_pool return None whenever Family::current() is Some. So off Linux the mount row counts another disk's mounts as done, and the --only restore/boot check in plan.rs finds nothing. On Linux status.rs asks foreign_disk only, so another disk's ZFS datasets count as mounted. The saved README records the FreeBSD case as proven on a guest. Reduced from critical because the setup is rare. It needs another disk's tree left mounted at --target, and --only or --through. With --through, a run whose partition stage ran with --erase sets `wiped` and doesn't skip the mount stage; bko-rescue passes --erase for each target it means to erase.

**Correction to the fix (this one counts):** ok as a base. accept.diff passes `git apply --check` here (offsets only), no name it adds exists yet, and foreign_disk has no other caller. It was not compiled on this checkout, so run holt's suite after applying it. Add saved-2's change in the same commit.


#### 7. The dump misses GELI key files set in loader.conf.local, loader.conf.d or rc.conf.d

`holt/src/other/geli.rs:246` · correctness · older than the rewrite · review id 22-1

**State:** fixed in batch 1, commit f116eb042.

**Problem:** Source::read takes the GELI key-file settings from /boot/loader.conf, /etc/rc.conf and /etc/rc.conf.local only. FreeBSD's loader also reads /boot/loader.conf.local and /boot/loader.conf.d/*.conf, and rc.d/geli also reads /etc/rc.conf.d/geli. The same dump already reads the first two of these elsewhere (other/geom.rs disk_settings, lines 1173-1177), so the two readers disagree.

**Why it matters:** Source: a boot provider unlocked by a passphrase and a key file, with geli_ada0p3_keyfile0_load/_type/_name in /boot/loader.conf.local. keyfiles() returns nothing and the metadata's iterations aren't -1, so keyed_by is "passphrase". load then makes the provider with the passphrase alone (geli init -J). The restored loader still loads the key file, so the kernel mixes it into the key and the right passphrase is refused: the root can't be unlocked. Nothing warns, in the dump or in load. (A provider with key files only is safe: iterations is -1 and load asks for --key-file.)

**Fix:** In Source::read, build `loader` from /boot/loader.conf, then /boot/loader.conf.d/*.conf and /boot/loader.conf.local, in the loader's order, the last setting of a name winning, as the rc loop does. Add /etc/rc.conf.d/geli to the rc list. Share the list of paths with geom::disk_settings so that they can't differ again. Add a test with the key file in loader.conf.local.

**What the second check found:** Source::read reads only /boot/loader.conf, /etc/rc.conf and /etc/rc.conf.local, while geom::disk_settings in the same dump also reads loader.conf.local and loader.conf.d. With a passphrase and a key file named only in loader.conf.local, iterations is >= 0 and files is empty, so keyed_by is Passphrase. geli_assemble then inits with -J alone, geli_refusals says nothing and geli_boot runs no setkey, so nobody is warned. That the restored kernel mixes in the loaded key file and refuses the passphrase is from knowledge of FreeBSD, not run. The setup is rare (the Handbook uses loader.conf), but the restored root can't be unlocked, so high in the 'rare setup' sense. geli.md names loader.conf and rc.conf only and records no decision to leave the others out.

**Correction to the fix (this one counts):** Right, with one correction: disk_settings lists loader.conf, loader.conf.local, then loader.conf.d, which isn't the loader's order (loader.conf, loader.conf.d/*.conf, loader.conf.local last), and a geom.rs test fixes that order. A shared helper must return the loader's order and that test must be updated. Merge by 'last setting wins' (retain, then push), because keyfiles() takes the first match. /etc/rc.conf.d/geli goes after rc.conf.local.

**Test:** proved. Test other::geli::tests::proof_22_1_key_files_of_every_conf_file ran the real FreeBSD dump on the existing fake machine with a GELI root, then the real load plan with --key-file for the passphrase. It put the same key-file setting in five files, one at a time. Controls /boot/loader.conf and /etc/rc.conf: keyed_by "both", keyfiles ["/boot/keys/root.key"], and a geli setkey step in the boot stage. /boot/loader.conf.local, /boot/loader.conf.d/keys.conf and /etc/rc.conf.d/geli: keyed_by "passphrase", keyfiles [], geli init with -J alone and no setkey step. No warning in the dump and no problem in the plan named a key. The plan's only problem was about the fixture's empty EFI partition, and the controls had it too. Not tested: that FreeBSD's loader and rc.d/geli read these files, and that a real FreeBSD then refuses the passphrase. That needs a guest.


#### 8. A pool's bootfs with a mount point other than / stays mounted after the look, and its files are left out unsaid

`holt/src/source/open.rs:3500` · correctness · older than the rewrite · review id 27-1

**State:** fixed in batch 1, commit 827bf7c44.

**Problem:** find_root looks into each pool's bootfs with `zfs mount DS`, which mounts at the dataset's own mountpoint under the altroot. It then checks and undoes only the altroot itself (`self.probe(&a, &alt, ...)`). When the dataset's mountpoint isn't `/` or `legacy`, is_root(alt) is false. The undo then finds nothing mounted at the altroot and returns Ok, and the step is dropped while the dataset stays mounted. The only check on the mountpoint before this is for `..`. Later mount_root mounts the real root over the altroot, and dataset_plan passes over the dataset at `if mounted == "yes" { continue; }` (line 4895) with no mount, note or `unmounted` entry.

**Why it matters:** Input: the root is ext4, and a data pool `tank` (once a root pool) still has bootfs=tank/ROOT/old with mountpoint=/data and canmount=on. `zfs mount tank/ROOT/old` mounts it at /mnt/bko-src/data on the stick's own directory. The ext4 root is then mounted over /mnt/bko-src and hides it. dataset_plan sees mounted=yes and skips it. coverage() skips zfs_member devices as containers. The open says ok, the backup has nothing of /data, and only a note says the dataset is `not the installed system`. A system whose own bootfs has another mountpoint (the initramfs mounts it at / all the same) is refused with the false reason that it has no /etc/fstab and os-release.

**Fix:** In find_root, compute `at = crate::mounts::mount_point(mp)` and use the `zfs mount` form only when it is `/` or the altroot. For any other mountpoint, mount with `mount -t zfs -o ro,zfsutil DS ALTROOT`, as look_into_unmounted does, so that the probe looks at and undoes the right place. Record the choice in RootAt::Zfs so that mount_root mounts it the same way. In dataset_plan, don't trust mounted=yes: skip a dataset only when is_mounted() finds it and self.mounts lists it, else plan it or list it in `unmounted`. Add a test with a data pool whose bootfs has mountpoint /data.

**What the second check found:** Traced. `zfs_root_candidates` takes every pool's bootfs with no check of its mount point. `zfs mount DS` mounts it at ALTROOT/data, but `probe` checks and undoes only ALTROOT. `undo(Mount)` finds nothing mounted there and returns Ok, so the step is dropped. `mount_root` then mounts the real root over it, and `dataset_plan` skips the dataset at `mounted == "yes"` with no note and no `unmounted` entry. `coverage` skips zfs_member devices. The only note says the dataset is `not the installed system`. The setup is rare: a pool that isn't the root's, with bootfs set, another mount point and canmount=on. It isn't silent to the end: the dump's chroot shouldn't see the hidden mount, so load's zfslost.rs should name the dataset, and refuse (`only_copy`) if a target holds the pool. But that comes at restore time, when the original disk may be lost, so high stands as data loss in a rare setup. A bootfs root with another mount point is refused with a wrong reason, which is safe.

**Correction to the fix (this one counts):** Right in the main: mount at ALTROOT with `mount -t zfs -o ro,zfsutil DS ALTROOT` unless the mount point is the altroot (`zfs get` gives it with the altroot in front) or legacy, and have `mount_root` do the same. This also lets a bootfs with mountpoint=none be looked into. In `dataset_plan`, for mounted=yes and not in `self.mounts`, add an `unmounted` entry or refuse. Don't just plan it: `mount_dataset` has its own `is_mounted` test, which only writes a note and returns. Before a root whose mount point isn't / is accepted, check that dump and load can restore one; else keep refusing it, with the true reason.

**Test:** proved. Test source::tests::proof_27_1_a_data_pools_bootfs_is_reached_or_named ran the real `source open` on the module's fake host: ext4 root on vda2, and a pool whose dataset rpool/ROOT/old has mountpoint /data and canmount=on. The fake's `mounted` column in dataset_plan's listing follows zfs mount and umount. Control, bootfs not set: open succeeds and /mnt/bko-src/data is mounted after the root, so a backup reaches it. With bootfs=rpool/ROOT/old: open also succeeds, but the mount order is /mnt/bko-src/data, /mnt/bko-src, /mnt/bko-src/boot/efi. The dataset was never unmounted, the root hides it, and `unmounted` is empty. The only trace is the note 'has no /etc/fstab and os-release: not the installed system'. A second test, proof_27_1b_a_bootfs_root_with_another_mountpoint_isnt_refused_falsely, proved the other claim: a root dataset that does have both files, with mountpoint /sysroot, is refused with code no_root and that same false note. The pool in that test was exported cleanly. Not tested: real ZFS. The test assumes that `zfs mount` mounts at the dataset's own mountpoint under the altroot.


#### 9. A TrueNAS bootfs mounted by hand passes the check that should refuse the dump

`holt/src/zfs_be.rs:512` · edge-case · older than the rewrite · review id 30-1

**State:** fixed in batch 1, commit f116eb042.

**Problem:** bootfs_not_booted takes BootEnv.mounted to mean booted. On Linux that field is only the `mounted` column of `zfs list` (build(), line 388). It says yes for a boot environment (BE) that is mounted anywhere, for example at /mnt. mounted_root's own comment (lines 214-218) says so, and list_beadm corrects it for illumos from the mount table. The TrueNAS check was never corrected.

**Why it matters:** State: TrueNAS has been updated, so bootfs is boot-pool/ROOT/B. The machine still runs A, and an administrator has run `mount -t zfs boot-pool/ROOT/B /mnt`. Both BEs then say mounted=yes, so the filter `b.bootfs && !b.mounted` finds nothing. The dump gives no refusal, and bootfs_unbacked skips boot-pool on purpose, so it gives no warning either. In load, be_problems finds nothing. A's root has mountpoint=legacy, so booted_zfs_root is None and zfs_mounts mounts the bootfs B at the target's /. A's root files are written into B's root dataset, and A's root dataset stays empty. That is the damage this check exists to stop, and nothing is said.

**Fix:** Decide `mounted` for Linux BEs as list_beadm does: give list() the dump's `storage`, or its mounts, and set be.mounted = (be.dataset == mounted_root(storage)) when the table has a ZFS root at /. Keep the column only as the fallback for a dump without one. Call it that way from dump_sources and from load's be_problems. Add a test with ROOT/a at / and ROOT/b (the bootfs) at /mnt, both with mounted=yes, that expects the refusal.

**What the second check found:** I traced it. On Linux BootEnv.mounted is only the zfs list column (build()), so a bootfs B that is mounted at /mnt counts as booted. bootfs_not_booted then finds nothing, in the dump and in load's be_problems, and bootfs_unbacked skips boot-pool. In load, A's root is legacy, so booted_zfs_root is None. zfs_mounts finds no '/' in the tree (TrueNAS's fstab has none) and mounts the bootfs B at '/'. legacy_mounts skips '/' and mounts B at /mnt as well. A's root files so go into B's root, A's root stays empty, and B stays the bootfs. That is what the refusal exists to stop, and docs/design/zfsbootmenu.md relies on that refusal. One claim is too strong: 'nothing is said'. If only B's root was mounted, load/zfslost.rs names B's unmounted children in a note, and refuses (only_copy) a restore onto the source's own disks. Neither tells of the wrong root, and a restore onto other disks goes on. The setup is rare, so high and not critical.

**Correction to the fix (this one counts):** The idea is right, but don't change what `mounted` means in list(). zfsbootmenu::json uses it to read the /boot of a BE that is mounted elsewhere through its existing mount, and its test boot_environments expects mounted=true there; a second, read-only mount of a dataset mounted read-write should fail on Linux (EBUSY; from knowledge, not run). boot.rs, zfsbootmenu.rs and source/extra.rs also call list() with no mount table. Instead add a field such as `booted`, set in list_for and dump_sources from mounted_root(storage), or from `mounted` where the table has no ZFS root. Use it in bootfs_not_booted, inactive() and truenas.rs's `active`. dump_sources must be given the mounts, and be_problems must call list_for with storage. Add the test the finding proposes, and a load test that expects the problem.

**Test:** proved. Test scenarios::truenas::proof_30_1_a_bootfs_mounted_by_hand_is_still_refused ran the real dump and the real load plan on the TrueNAS 25.10 scenario, with 25.10.8 booted and bootfs set to 25.10.7. Control, nothing mounted by hand: the dump warns and lists the refusal in restore_refused, and load reports the problem. With 25.10.7 also mounted at /mnt/look (mounted=yes in zfs list, and a line in mountinfo): no warnings, no restore_refused and no load problems. The mount stage then runs `mount -t zfs boot-pool/ROOT/25.10.7 /mnt/bko-target`, so the booted system's root files would go into the other boot environment's root dataset. It also mounts the same dataset at /mnt/bko-target/mnt/look, and never mounts 25.10.8's own root dataset. The first run of this test stopped on a mistake in my test helper (a missing restore_refused list). I fixed that, and the result above is from the second run. Not tested: a restore on a real TrueNAS.


### bko-backup

#### 10. check --repair tags good backups as damaged when only data packs are missing from the index

`backup/src/run/check.rs:259` · correctness · older than the rewrite · review id flow-backup-1

**State:** fixed in batch 1, commit ccceb7058.

**Problem:** read_whole runs `repair index` first only when the check misses TREES (`c.findings.missing_trees > 0`). When a lost index file named only data packs, the check reports `file ... blob ... is missing in index` (missing_blobs > 0, missing_trees == 0). The function then returns at once, mark_found accepts it through only_missing, and no pack is damaged, so drop_packs (the only other place that runs `repair index`) is skipped. tag_lost then tags every snapshot that uses those blobs bko-unchecked and bko-damaged, although their packs are whole in repo/data. The message even says that they were lost 'with the damaged pack(s)'.

**Why it matters:** State: one file in repo/index is lost (a file system repair, a bad sector) and it named only data packs. That is likely for a long first backup, as rustic_core writes an index file every 50,000 blobs or 5 minutes, often before the first tree pack is full. `check --full` fails with 'missing in index', so the user runs `check --repair`. It says 'repaired: 0 pack(s) taken out', and older snapshots are tagged. The next due prune after a checked run (forget.rs check_damaged) still finds the blobs missing and forgets those snapshots. rustic's prune then marks the unindexed packs for deletion and later deletes them. Backups that one `repair index` would have made whole are gone for good. The same loss can follow when `repair index` ran but left packs unindexed: all_indexed, whose own comment warns of exactly this, is asked only when every backup is tagged.

**Fix:** In read_whole, use `(c.findings.missing_trees > 0 || c.findings.missing_blobs > 0) && c.findings.damaged().is_empty()` as the condition for looking at unindexed() and running repair_index, then read again. Call all_indexed(o) before tag_lost whenever trees or blobs are still missing, not only when every backup is tagged. Add a test in which the lost index file names only a data pack. As a second guard, forget.rs check_damaged should keep a damaged snapshot while unindexed_packs() isn't empty.

**What the second check found:** Traced to the end. read_whole looks at unindexed() and runs repair_index only when missing_trees > 0. With only missing blobs it returns at once. The verdict is Failed, only_missing accepts it, no pack is damaged, so drop_packs (the other caller of repair_index) is skipped. tag_lost then tags every snapshot with missing_blobs > 0. rustic_core's hint about the unindexed packs is only a warning (PackNotReferenced), so nothing stops the repair. Later forget.rs check_damaged finds Lost::Data and forgets those snapshots before a due prune, and rustic_core's prune marks unindexed packs for deletion. The design document and commit 4cbe136a1 treat the lost index file only for missing trees, so this is a gap and not a decision. Two things limit it: an index file that names only data packs must be lost, and the next backup uploads again the blobs of files that still exist. History that one `repair index` would have saved can still be lost for good, so high (rare setup, data loss) is right.

**Correction to the fix (this one counts):** The first part is right and enough for the main case: run the unindexed() / repair_index step when trees OR blobs are missing and no pack is damaged, then read again. Its message must say blobs as well as trees. Be careful with the second part: all_indexed before every tag_lost would make a repair of a truly damaged pack stop for good when a cut-short backup left one unreadable, unreferenced pack. Limit it to the case where no pack was damaged, and make its text say 'trees or blobs'. The guard in forget.rs check_damaged (keep the snapshot while unindexed_packs() isn't empty) is a good second net; it should say why the snapshot is kept. Correct tag_lost's 'with the damaged pack(s)' for the case without one.

**Test:** proved. Tested on Cinqcent in two ways.

1. Unit test in backup/src/run/check.rs with the stand-in rustic-bko, changed so that a check reports a missing blob for as long as the index lacks pack d. `check --repair` never calls `repair index`. It tags both snapshots bko-unchecked and bko-damaged, says that they lost blobs "with the damaged pack(s)", and ends "repaired: 0 pack(s) taken out of the index". The existing test for a missing tree, a_repair_that_mends_the_index_first, passes in the same build.

2. Tests in backup/tests/check_whole.rs with the real rustic-bko (0.12.0+backotter.19) and bko-holt. The old backup, dated yesterday and checked, has 60,000 small files; a newer backup lacks them. rustic-bko by itself wrote one index file that named data packs alone. With that file removed, 50,000 blobs and 0 trees are missing, 5 packs are not in the index, and `check --full` fails with "is missing in index". No pack is damaged.
- Control (passes): `repair index` alone makes everything whole. `check --full` passes, and the old backup survives the next due prune.
- rev_flow_backup_1_no_backup_is_tagged_for_a_lost_index_file (FAILS): after `check --repair` the old backup is tagged bko-damaged and bko-unchecked, and the 5 whole packs are still not in the index.
- rev_flow_backup_1_the_old_backup_outlives_the_next_prune (FAILS): the next good run with a prune due says "forgot 1 bko-damaged snapshot(s) still missing blobs" and "pruned". The old backup is gone.

Not tested: the later prune that deletes the packs' files themselves, and the two parts of the proposed fix.


### bko-mondo

#### 11. Only the first subvolume after a large ID gap is checked for being named by ID in fstab

`mondo/src/layout/btrfs.rs:934` · correctness · older than the rewrite · review id 31-2

**State:** fixed in batch 1, commit 6fc7711a6.

**Problem:** `ids` must refuse a layout when fstab or a loader's file names a subvolume by an ID that `load` can't give again. For a gap of over 4096 it checks only the one subvolume that `other_id` returns. Every subvolume after that one gets another ID too. `lost` (lines 2070-2074) knows this and lists all of them as having new IDs.

**Why it matters:** Input: @rootfs has ID 256, @a has 9000 (fstab: `subvol=@a`), and @b has 9001 (fstab: `subvolid=9001,subvol=/@b`). `other_id` returns @a, which nothing names by its ID, so there is no refusal. `too_many` finds nothing either, since the wide gap isn't counted as burnt. `load` passes over no IDs for a gap above 4096 (`burn_ids_to`), so @a really gets 257 and @b 258. The restored system's own /etc/fstab still says 9001, so that mount fails, and without `nofail` the start stops in emergency mode. docs/design/mondo-layout.md ("If fstab or a loader's file goes by that ID ... it is refused") promises a refusal here.

**Fix:** In `ids`, find the position of the first subvolume that `other_id` reports, and call `by_id` for every subvolume from there on that has an ID. Return the first refusal. Add a test with two subvolumes beyond the gap, where only the second is named by `subvolid=`.

**What the second check found:** `ids` calls by_id only for the one subvolume that other_id returns. For 256, 9000, 9001, that is 9000. After it `next` is 9001, so 9001 isn't reported, and too_many doesn't count the wide gap. bko-holt's burn_ids_to makes no placeholder for a gap over 4096 and only moves its own counter, so every later subvolume gets a shifted ID. `lost` lists them all as new, so the two functions disagree. mondo-layout.md promises a refusal where fstab goes by such an ID. The restored fstab keeps subvolid=9001. The kernel refuses an ID that doesn't exist, and also a subvol/subvolid pair that doesn't match. The setup is rare: a gap over 4096, the first subvolume behind it not named by ID, and a later one that is. The open point btrfs_lost does name the new IDs, but not that fstab goes by one.

**Correction to the fix (this one counts):** ok. Every subvolume from the reported one on is shifted, also behind later small gaps, so checking all of them is right. The default subvolume needs no check there: the layout keeps its old ID, and `load` finds it by that.

**Test:** proved. Added two unit tests to the copy's mondo/src/layout/btrfs.rs and ran them on Cinqcent (bko-mondo doesn't build on this Mac). Set-up: @rootfs has ID 256, @a 9000, @b 9001.

Control (passes): when fstab names @a by its ID, 9000, the layout is refused with "names the subvolume @a ... by its ID, 9000". When nothing goes by an ID, the layout is made, and btrfs_lost says "with new IDs for @a, @b". So the set-up is valid, and the program itself knows that @b gets a new ID.

Test of the right behaviour, rev_31_2_a_later_one_behind_a_wide_gap_is_refused (FAILS): fstab has subvol=@a and names @b by ID, once as `subvolid=9001` and once as `subvolid=9001,subvol=/@b`. Both layouts are made instead of refused. They list @b with ID 9001, and the same text says that it gets a new ID.

Load side: bko-holt's own test btrfs_ids_after_a_long_gap_are_kept_or_said_not_to_be, run with holt-warm, shows what `load` does. Source IDs 5000, 5001 and 5003 are made as 257, 258 and 260. That test is marked `ignore` in the source as the known point cmds-7, so `load`'s part is known already; the missing refusal in bko-mondo is the finding.

Not tested: the failed mount at the restored system's start, which needs a guest.


## Medium

### bko-holt

#### 12. A stick backup of openSUSE with systemd-boot is recorded as GRUB, so load runs GRUB's tools

`holt/src/boot.rs:1617` · correctness · older than the rewrite · review id 06-1

**State:** fixed in batch 2, commit 5809ee415.

**Problem:** detect_loader_on takes any boot file whose path has SHIM for GRUB, unless it is in \REFIND\ or \LIMINE\. openSUSE's sdbootutil puts shim at \EFI\systemd\shim.efi, and that shim loads systemd-boot. The test for \EFI\SYSTEMD\ stands after the SHIM branch, so it is never reached. On the running system LoaderInfo corrects the name. In a source that the rescue stick opened (offline), loader_info is dropped on purpose and nothing corrects it.

**Why it matters:** Input: Tumbleweed installed with systemd-boot (NVRAM entry \EFI\systemd\shim.efi), backed up from the stick (`source open`, then dump). offline_boot_file returns that path, and loader.name becomes "grub" with via_shim true. On load, loader_steps takes ("grub", true) and uefi_grub plans grub-install or grub-mkconfig in a system that boots with systemd-boot. Where GRUB isn't installed, the boot stage fails after the whole restore and the boot entries after it aren't made. The right arm, systemd_boot with via_shim, would only keep the restored ESP's files. MicroOS and Aeon have their own boot stage and aren't hit by the wrong arm, but their dump names the wrong loader too.

**Fix:** In the SHIM branch, before the "grub" default, add: if u.contains("\\EFI\\SYSTEMD\\") then "systemd-boot", as for refind and limine. Add a test of detect_loader with offline: true, loader_info: None and current_file \EFI\systemd\shim.efi that expects systemd-boot and via_shim.

**What the second check found:** Traced. For \EFI\systemd\shim.efi the SHIM branch gives 'grub' before the \EFI\SYSTEMD\ test is reached. Offline, loader_info is None, so nothing corrects it. loader_steps then takes ('grub', true) and uefi_grub, never the systemd_boot arm written for openSUSE's sdbootutil. With no /boot/grub2, grub_dir is /boot/grub, so grub_on_esp plans `grub-install` and `grub-mkconfig`, which openSUSE doesn't have under those names, and the boot stage fails. With /boot/grub2 there, only grub.cfg is remade: harmless if grub2-mkconfig is installed. Only stick backups of a non-transactional openSUSE with systemd-boot are hit. The failure is loud, the data is back, and the restored ESP keeps shim, systemd-boot and the fallback path, so the disk can probably boot. Hence medium, not high. Older. Not run.

**Correction to the fix (this one counts):** ok. The new test for \EFI\SYSTEMD\ goes in the SHIM branch beside refind and limine; the evidence line for 'own directory' then follows by itself. aeon-synthetic.json and other golden files whose evidence comes from an online \EFI\systemd\shim.efi will gain that evidence line and need refreshing.


#### 13. systemd-boot entries on an XBOOTLDR /boot are never read when the ESP has a loader.conf

`holt/src/boot.rs:2078` · edge-case · older than the rewrite · review id 06-3

**State:** fixed in batch 2, commit 5809ee415.

**Problem:** The entries in /boot/loader/entries are read only if sd_boot is None. systemd_boot_json returns Some as soon as the ESP has loader/loader.conf, even with no entry. `bootctl install` writes that file on the ESP, so in the usual XBOOTLDR layout (ESP at /efi, XBOOTLDR at /boot) the fallback made for that layout isn't used.

**Why it matters:** Input: Gentoo with installkernel layout=bls, the ESP at /efi with loader/loader.conf, and an XBOOTLDR /boot with loader/entries/*.conf and TOKEN/KVER/linux. boot.systemd_boot.entries is empty and sd_boot_at is /efi, so gentoo_bls::bls_json returns None and the dump has no boot.gentoo.bls. load then refuses the plan and says to "dump the source again with this bko-holt", which gives the same dump. On other systems the dump just says that systemd-boot has no entries.

**Fix:** Use the /boot fallback also when sd_boot's `entries` list is empty and /boot isn't one of the ESPs already read: take the entries from /boot, keep the ESP's loader_conf, and set sd_boot_at to /boot. Keep the ostree exception. Add a test with loader.conf on /efi and the entries on /boot.

**What the second check found:** Traced. systemd_boot_json returns Some when loader.conf exists even with no entries, so sd_boot is set from the ESP, and the /boot fallback, whose comment names the XBOOTLDR layout, runs only when sd_boot is None. `bootctl install` writes loader.conf on the ESP, so in the normal XBOOTLDR layout the entries are never read. On Gentoo with layout=bls, sd_boot_at is /efi and the entries are empty, so bls_json gives None and load refuses, with advice (dump again) that can't help. Only Gentoo is refused: other non-transactional systems lose only information in the dump, as load reads these entries only for transactional systems. aeon.md puts XBOOTLDR off for the transactional systems alone. Older. Not run.

**Correction to the fix (this one counts):** ok, with one check: bls_json would then have esp = /boot, so load's Gentoo bls arm (bls_images and its messages, which say 'on the ESP') must be checked with the kernels on a /boot that isn't the ESP. Leave the transactional systems out of the change or test them, since load/transactional.rs reads boot.systemd_boot.entries and assumes the ESP.


#### 14. An EasyOS partition with a directory name that isn't UTF-8 can never be dumped

`holt/src/easyos.rs:755` · edge-case · older than the rewrite · review id 07-2

**State:** fixed in batch 2, commit ef009b9ae.

**Problem:** subdirs turns each directory name into text with to_string_lossy, and fscrypt_dirs builds the next path from that text. For a name with bytes that aren't UTF-8 the path has U+FFFD in it and names nothing. dir_flags then answers Ok(None) (NotFound), read_dir fails with NotFound, and the directory is reported as unread, which refuses the dump.

**Why it matters:** State: a folder such as `caf\xe9` (Latin-1, from an old archive or a USB stick) anywhere on the working partition, for example under easyos/files. Every dump, live and offline, is refused with "has an fscrypt policy couldn't be read (... No such file or directory)". The message shows a replacement character and doesn't say that the name is the cause, so the user can't tell what to do. The archiver itself would keep such names.

**Fix:** Walk with real paths: keep `todo` as PathBuf (or OsString) relative to the base, let subdirs return OsString, and call dir_flags and read_dir on that path. Convert to text with to_string_lossy only for the `shown` name in the messages. `flags_of` then takes a &Path.

**What the second check found:** Traced. subdirs returns to_string_lossy names, and the next path is built from that text. A name such as caf\xe9 becomes a path with U+FFFD that doesn't exist, so dir_flags gives Ok(None), read_dir gives NotFound, the name lands in `unread`, and the dump is refused. This happens every time, live and offline, until the user renames the directory, and the message doesn't name the cause. The old version had the same conversion. I found no design note that states this limit. It needs an unusual name on one supported system, and it refuses rather than writing anything wrong, so medium is right.

**Correction to the fix (this one counts):** ok, with one care: Sys::p takes a &str and adds the root. Resolve sys.p(base) once, join the relative PathBuf to it, and let flags_of take that real &Path, so that dir_flags opens it directly and doesn't call sys.p again. The closures in the unit test fscrypt_folders must change with it. Keep the sort by name (OsString sorts by bytes) and use to_string_lossy only for `shown`.


#### 15. A GRUB_CMDLINE_LINUX line that extends itself hides cryptdevice= or rd.luks.uuid= from the dump

`holt/src/keyboard.rs:210` · edge-case · older than the rewrite · review id 08-1

**State:** fixed in batch 2, commit a3865c87d.

**Problem:** boot_cmdlines takes the last assignment of GRUB_CMDLINE_LINUX and of GRUB_CMDLINE_LINUX_DEFAULT as literal text (last_assign, which uses boot::parse_shell_assignments). /etc/default/grub and its drop-ins are shell files, and a common way to add a word is GRUB_CMDLINE_LINUX_DEFAULT="$GRUB_CMDLINE_LINUX_DEFAULT word". The parser drops the earlier assignment and keeps the unexpanded text "$GRUB_CMDLINE_LINUX_DEFAULT word". A `+=` line is skipped too, so what it adds is lost.

**Why it matters:** Example: a pearOS system (mkinitcpio, GRUB) whose /etc/default/grub has GRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=UUID=<U>:luks-<U> ...' and, on a later line, GRUB_CMDLINE_LINUX_DEFAULT="$GRUB_CMDLINE_LINUX_DEFAULT nowatchdog". encrypt_hook_key then finds no cryptdevice= and returns None, so the dump has no boot.initramfs.encrypt_key. Load's Layout::encrypt_hook_key gives None, and the keyslot of /crypto_keyfile.bin is not made again. The restored system asks for the passphrase a second time in the initramfs, which the source did not. Only the general count of lost keyslots hints at it. The same loss on MocaccinoOS and openmamba makes dracut_key_parts return None when rd.luks.uuid= is in the hidden line. A vconsole.keymap= there is missed as well.

**Fix:** In boot_cmdlines, build each variable's value over all its assignments in order instead of calling last_assign. Start with an empty value. For KEY=v, replace $KEY and ${KEY} in v by the value so far. For KEY+=v, append v. Also replace $GRUB_CMDLINE_LINUX inside the _DEFAULT value. parse_shell_assignments keeps only the last assignment of a key and skips `+=`, so this needs a small function of its own that walks the lines of grub_defaults. Add cases to encrypt_hook_key_from_the_command_line for a self-reference in one file, one in a grub.d drop-in, and `+=`.

**What the second check found:** Traced. parse_shell_assignments keeps only the last assignment of a key, leaves $VAR as text, and skips a `KEY+=` line (the `+` fails the name check). So with GRUB_CMDLINE_LINUX_DEFAULT="$GRUB_CMDLINE_LINUX_DEFAULT word" on a later line, boot_cmdlines loses the earlier cryptdevice= or rd.luks.uuid=. encrypt_hook_key and dracut_key_parts then give None, the dump has no encrypt_key or dracut_key, and load doesn't add the key file's keyslot. The self-reference is a real pattern: the repository's own fixtures have it in grub.d drop-ins (kdump-tools.cfg, 62_live-installer-resume.cfg). The harm is limited: the system still opens with the passphrase, asked for once more, and lost_keyslots gives a note. It needs a hand edit or a drop-in on a system whose crypttab doesn't name the key file. A vconsole.keymap= in the hidden text is lost too. The old code did the same.

**Correction to the fix (this one counts):** Right in outline. Points to add: replace a variable only where its whole name matches, so that $GRUB_CMDLINE_LINUX doesn't match inside $GRUB_CMDLINE_LINUX_DEFAULT; leave single-quoted text alone; and use the value that GRUB_CMDLINE_LINUX has at that line. Keep the new function in keyboard.rs, and don't change parse_shell_assignments, which many other callers use and whose literal text goes into the dump.


#### 16. btrfs qgroup limits are set before the files are restored, so the restore can stop with 'Disk quota exceeded'

`holt/src/load/commands/btrfs.rs:545` · edge-case · older than the rewrite · review id 10-1

**State:** fixed in batch 2, commit f4be5c365.

**Problem:** For a btrfs with no shared snapshots (or with --btrfs-snapshots copy, or with simple quotas), btrfs_inside calls btrfs_quota in the format stage. That turns quotas on and also runs `btrfs qgroup limit N 0/ID` (qgroup_steps) while the subvolumes are still empty. The archiver then writes all files under the source's limits. For ZFS the same case is handled on purpose: datasets.rs `set_later` puts off quota and refquota to the end of the boot stage, because 'what it counts can be more here than on the source ... and the restore would stop at it'. btrfs has no such step.

**Why it matters:** Example: @home has `btrfs qgroup limit 50G`, and its files refer to 45G because some are reflinked (`cp` does that by default on btrfs) or deduplicated. docs/design/backup-all-snapshots.md says the archiver writes every such file out in full. The restored @home then needs more than 50G, writes fail with EDQUOT, and the restore stage fails after the disk was wiped. With --btrfs-snapshots copy, every snapshot is written in full, so a limit on a parent group such as 1/0 is reached even sooner. Full qgroups that are on during the restore also slow it down, which is the reason the code itself gives for putting them off when there are shared snapshots.

**Fix:** Split the limits from the rest of btrfs_quota. Keep creating and assigning the groups in the format stage where simple quotas need that, but collect the `btrfs qgroup limit` steps and run them once the files are there: in the restore stage after the archiver, or in `rules_later` as the ZFS quotas are. btrfs accepts a limit that is already exceeded, so add a warning when the group is over it. Better still for full qgroups: run the whole of btrfs_quota after the restore in every case, not only when plan.shared isn't empty.

**What the second check found:** Traced. btrfs_inside calls btrfs_quota in the format stage when no snapshot is shared, or when simple quotas are on. qgroup_steps then sets the source's limits on empty subvolumes. Only filesystems with shared snapshots get full quotas after the restore (sharing.rs). The archiver writes reflinked files out in full (backup-all-snapshots.md), so the restored data can count for more than it did on the source. The kernel enforces qgroup limits on root too, unless quota_override is set. The ZFS code puts quotas off for this very reason. No document or ledger row covers limits. It needs qgroup limits plus shared data near the limit, and it fails loudly, so medium. Not tried on a real btrfs.

**Correction to the fix (this one counts):** Right in aim, but place it with care. Without --repo the restore stage has only notes, so limits set there would be lost for a restore by hand. Put the limit steps in the boot stage, as rules_later does, and mount the top level (subvolid=5) again for them. For full qgroups, moving all of btrfs_quota there is best. For simple quotas, keep the group creation and assignment in the format stage and delay only the limits. Shared snapshots' steps keep their marks and their IDs.


#### 17. Two ZFS encryption roots whose names differ only in / and _ share one temporary key file, and one is left locked

`holt/src/load/commands/datasets.rs:127` · edge-case · older than the rewrite · review id flow-holt-3

**State:** fixed in batch 2, commit 51bd83a01.

**Problem:** The file of a new random key is the dataset's name with each / made _ (temp_key_name; the same text is built again in encryption_props, pool_keys and status.rs temporary_key). Nothing checks that two encryption roots get different files. new_key() overwrites the file without looking.

**Why it matters:** A pool has the raw-key encryption roots `rpool/data/a` and `rpool/data_a`, their key files in a keystore under /run that this layout formats. Format makes the first with key 1 in keys/rpool_data_a, then writes key 2 over it and makes the second. keystores() then installs that one file as both roots' key file. Every step ends well, but at the next boot `rpool/data/a` can't be unlocked, and once /run is gone nobody has key 1: the restored data there is lost (the backup still has it). `--only open` fails for it too. The setup is very rare, since other layouts are told to give --key-file.

**Fix:** Make the name one-to-one: in temp_key_name write `_` as `__` (or `%5F`) before `/` becomes `_`, and call temp_key_name from encryption_props, pool_keys and status.rs instead of repeating the replace. Or refuse the plan where two key asks give the same path.

**What the second check found:** Traced. new_key writes RUN_DIR/keys/<name with / as _>. encryption_props, keystore_of, pool_keys and status.rs temporary_key build the same text, and no check for equal names exists. Datasets are made in name order, so rpool/data/a is created with key 1, then the file is overwritten for rpool/data_a. keystores() runs afterwards and installs key 2 for both roots. The first can't be unlocked at the next boot, and nothing says so. It needs two raw or hex encryption roots whose names collide and whose key files are both in a keystore under /run that the layout formats (else --key-file is asked for). That is close to hypothetical, and the backup still holds the data, so medium and no higher.

**Correction to the fix (this one counts):** The first variant is wrong: `_` as `__` and `/` as `_` is not one-to-one ('a/_b' and 'a_/b' both give 'a___b'). Use a character ZFS doesn't allow in a dataset name: `/` as `%`, or `_` as `%5F` before `/` becomes `_`. Use one helper in new_key, encryption_props, keystore_of, pool_keys and status.rs. temp_key_name also names LUKS containers' keys in the same folder, so either keep LUKS names as they are and give ZFS keys a prefix of their own (which also separates a mapper and a pool of the same name), or refuse the plan when two asks give the same path. The refusal is the smallest safe fix.


#### 18. GRUB_ENABLE_CRYPTODISK=yes isn't recognised, so GRUB's passphrase can be left without a keyslot

`holt/src/load/commands/keyslots.rs:712` · edge-case · older than the rewrite · review id 11-4

**State:** fixed in batch 2, commit a3865c87d.

**Problem:** `cryptodisk_boot_device` accepts only the exact value `y`. grub-install looks only at the first letter of the value, so `yes` turns the feature on as well. The dump's own code disagrees with this function too: keyboard.rs `linux_prompts` takes `y` or `true`.

**Why it matters:** A source with `GRUB_ENABLE_CRYPTODISK=yes`, /boot inside LUKS, and crypttab naming a key file inside it. `ct.grub` is false, so `keys.cryptodisk` is false and no new passphrase is asked for. The boot stage then removes the temporary key and leaves the key file's keyslot as the only one. GRUB asks for a passphrase that no keyslot takes, and the machine doesn't boot. The plan has only the general note that other ways in don't come back. Without a key file, a benchmarked or argon2id keyslot could also be made where GRUB needs PBKDF2.

**Fix:** Make one shared function, such as `grub_cryptodisk_on(value)`, true when the value starts with `y`, and use it in `cryptodisk_boot_device` and in keyboard.rs. Decide there about `true` once, with a comment that names GRUB's rule. Add `yes` to the tests.

**What the second check found:** cryptodisk_boot_device compares with exactly "y". GRUB's util/config.c, read from the rhboot fork, tests only the first letter after an optional quote, so `yes` turns it on in grub-install. With crypttab naming a key file, keys.cryptodisk is then false and no passphrase is asked for. The boot stage swaps the temporary key for the key file's, so GRUB's prompt can't be answered. It isn't silent: where the source had two or more keyslots, lost_passphrase_note says that a typed passphrase doesn't come back and how to keep one with --key-file. `yes` is unusual, as GRUB's manual and the installers write y.

**Correction to the fix (this one counts):** ok. By GRUB's rule `true` is off for grub-install, so the shared function should be 'starts with y'. keyboard.rs's `true` then goes, or keeps a comment that says why. The value may still have a quote before it if the dump keeps quotes: strip that first.


#### 19. An fstab line with ro,norecovery (XFS) or ro,rescue=... (btrfs) loses only the ro, so its mount fails

`holt/src/load/commands/mount.rs:26` · edge-case · older than the rewrite · review id 11-3

**State:** fixed in batch 2, commit cb50ee2f5.

**Problem:** `mount_options` removes `ro`, since the restore writes into every mount, but keeps the options the kernel accepts only together with `ro`: XFS `norecovery`, btrfs `nologreplay` and `rescue=...`.

**Why it matters:** Source fstab: `UUID=... /archive xfs ro,norecovery 0 0`. The mount stage runs `mount -t xfs -o norecovery ...`, and the kernel refuses it ("no-recovery mounts must be read-only"). This happens after the partition and format stages have erased the disks, and before any file is restored. The plan says nothing of it. The user must edit the layout to go on.

**Fix:** Drop these too: the exact words `norecovery`, `nologreplay` and `noload`, and anything starting with `rescue=`. They say how to read an old log, which a newly made filesystem doesn't have. Add them to the tests of `mount_options`, with a line that has `ro,norecovery`.

**What the second check found:** mount_options drops ro but keeps norecovery, nologreplay and rescue=. Checked in Linux v6.12: xfs_super.c refuses norecovery on a mount that isn't read-only ('no-recovery mounts must be read-only.'), and btrfs's check_ro_option refuses nologreplay, ignorebadroots, ignoredatacsums and the like. Nothing refuses or warns before the wipe. Such an fstab line is rare and the failure is loud, but the disks are already erased by then.

**Correction to the fix (this one counts):** ok. rescue=usebackuproot alone needs no ro, but dropping it is harmless on a new filesystem. ext4's noload doesn't fail on a clean new filesystem; dropping it is right all the same, as the restore then has a journal.


#### 20. The restore-by-hand notes don't say to leave out UFS journals, though that can silently spoil files

`holt/src/load/commands/restore.rs:406` · edge-case · older than the rewrite · review id 12-2

**State:** fixed in batch 2, commit 66a4d0a6d.

**Problem:** Without --repo, by_hand_notes lists what the user must leave out of a restore by hand: /.bko-holt, boot environments, raw images, the Puppy, ZimaOS and EasyOS scratch directories, doubly mounted and moved places. It omits other things that main_restore always leaves out: FreeBSD's .sujournal files (Globs::journals) and the .zfs of datasets with snapdir=visible (Globs::snapdirs). Only holt/README.md mentions .sujournal.

**Why it matters:** State: a FreeBSD source on UFS with soft-updates journaling (the installer's default), load run without --repo, and the user restores with the exclusions the plan names. The backup's /.sujournal is written over the new file system's live journal. The comment on journal_paths (other/freebsd.rs) records the measured result where the backup's copy is smaller: 343 of 120,000 files had wrong contents, the restore ended well and fsck found nothing. With snapdir=visible, the restore by hand tries to write into .zfs, where nothing can be written.

**Fix:** In by_hand_notes, add a note for each path of crate::other::freebsd::journal_paths(&self.layout.v) ("leave out PATH too: the new file system has its own journal, which the kernel writes to") and for self.snapdir_globs(). Best is to build the notes from the same Globs value as main_restore, so that a new kind of exclusion can't be missed here.

**What the second check found:** by_hand_notes lists several exclusions but neither journal_paths nor snapdir_globs, both of which main_restore's Globs has. The plan's text reads as a full list of what to leave out. The commit that added the exclusion (ec8ee811d) put the advice for a restore by hand only in holt/README.md, which does say it plainly. The measured corruption needs a backup journal smaller than the new one, so the default case with equal sizes had no fault. That and the README keep it at medium.

**Correction to the fix (this one counts):** ok. Print the plain path in the note, not the glob-escaped form. For snapdirs, note the .zfs directory of each dataset. Golden plans made without --repo for the FreeBSD guests will change.


#### 21. An XFS whose external log is under 64 MiB is refused by mkfs.xfs after the disk is wiped

`holt/src/load/commands/xfs.rs:33` · edge-case · older than the rewrite · review id 12-3

**State:** fixed in batch 2, commit cb50ee2f5.

**Problem:** xfs_test_env sets fstests' variables for a small log only when the log is internal (`logdev.is_none() && ...`). The upstream change that added the refusal tests `sb_logblocks < XFS_MIN_REALISTIC_LOG_BLOCKS` with no test for an internal log, so a small external log is refused too. No code refuses or warns of such an XFS before the wipe.

**Why it matters:** Input: an XFS of 20 GiB in four groups with its log on a 32 MiB partition, made by an xfsprogs older than 5.19. mkfs_xfs gives `mkfs.xfs ... -l lazy-count=1,logdev=/dev/sdb1` with no variables. mkfs.xfs takes the log's size from the device, prints "Log size must be at least 64MB." and exits. The format stage fails with the target already partitioned and wiped, and no option gets past it.

**Fix:** Set the variables for an external log under XFS_LOG_MIN as well: drop `logdev.is_none()`, or better, test the size of the log's device where there is one, since mkfs.xfs is given no size= then. Change the same assumption in fit.rs (about line 2700, `internal && ...`) and in the tests that hold it (tests/xfs.rs "a log elsewhere", report.rs near 6887). Confirm with one `mkfs.xfs -N -l logdev=` run on a 32 MiB device first.

**What the second check found:** Checked in upstream's xfs_mkfs.c. validate_supported runs after finish_superblock_setup has set sb_logblocks from cfg->logblocks. It refuses anything under 64 MiB with no test for an internal log, and only fstests' variables get past it. An external log of 32 MiB passes the earlier check of the least size, then fails there. xfs_test_env sets the variables only when logdev is none, and two tests hold that wrong assumption. An old XFS with a small external log is rare, and the failure is loud, but it comes after the wipe with no option past it.

**Correction to the fix (this one counts):** ok. Dropping `logdev.is_none()` is enough: the source's log_blocks can't be more than its log device, and setting the variables for a larger one does no harm. Change the doc comment of xfs_test_env, fit.rs's `internal &&` test, and the tests 'a log elsewhere' and report.rs 6887. Check that xfs_one_group_left still judges a one-group XFS with an external log as meant, since it asks whether the variables are set.


#### 22. In text mode a restore whose start mark can't be written goes on silently, and a later --through takes a stopped copy as done

`holt/src/load/exec.rs:2388` · correctness · older than the rewrite · review id flow-holt-2

**State:** fixed in batch 2, commit 184f38ef5.

**Problem:** As the restore stage begins, write_records() writes restore.started and each disk's `copied` mark. If that fails, only a --json run logs it and stops; in text mode the error is dropped with no log line and no message. The old marks were removed a few lines above (forget_copy). In text mode those marks are the only thing that tells a stopped copy from a finished one: status.rs falls back to 'the tree has etc/fstab and etc/os-release' without them.

**Why it matters:** RUN_DIR (a tmpfs) is full as the text-mode restore begins. The copy starts, then fails or is killed after /etc has been copied. The user runs `load ... --through close` again: copy_stopped() and copy_marked() are both false, so the restore row reads done, the copy is skipped as 'done already', and boot and close run on a tree with files missing. The run ends with 0. For the partition, assemble and format stages the user decided against just this (`DECISION(unfinished-mark)`, a few lines below: without the mark the stage doesn't begin, in text mode either).

**Fix:** Drop the `if opts.json` around the failure at the start of the copy, so both modes log it, say it and stop before anything is copied (as the `write_mark(unfinished_marker)` block does). At the stage's end (line 3238) at least log the error in text mode; there the row reads partly, which is safe.

**What the second check found:** Traced: at the start of the restore stage a failed write_records is ignored unless opts.json, with no log line. The marks were removed just before (forget_copy). Without restore.started and the per-disk mark, copy_stopped and copy_marked are false, and the text-mode row falls back to 'etc/fstab and etc/os-release are there', so it reads Done. DECISION(unfinished-mark), a few lines below, settled the same question the other way for the partition, assemble and format stages. It is less likely than the finding says: the restore stage writes files of its own into RUN_DIR (the archiver profile, restore.globs), and where it has globs a full tmpfs would usually stop it there before the copy. The first mark's write must fail, those writes must succeed, and the copy must then be interrupted. The result would be bad (a boot stage run on an incomplete tree, exit 0), so medium is fair.

**Correction to the fix (this one counts):** ok. Only the block at the start needs to stop in both modes. At the stage's end, log the error in text mode and go on: restore.started without restore.done already reads as partly. Update the comment of restore_started_marker in status.rs ('without restore.started the tree decides, as before') to match.


#### 23. Shrinking the largest logical volume doesn't refuse a btrfs that spans several devices

`holt/src/load/fit.rs:3378` · correctness · older than the rewrite · review id 14-1

**State:** fixed in batch 3, commit c3e73591b.

**Problem:** `largest_lv`, which chooses the LV that --fit / --fit-largest shrinks, accepts any filesystem type in FS_SIZED or FS_FILLS. It never asks `btrfs_devices(c) > 1`. The two other ways into `resize_fs` do ask and refuse with `multi_device`: `resize_content` (line 2461, a partition or LUKS) and `grow_lv` (line 3800, fill-lv). docs/design/layload.md gives the rule as 'btrfs on one device'.

**Why it matters:** State: sda2 holds a VG whose largest LV (100 GB) is one device of a btrfs raid1; the other device is sdb1 (500 GB); 95 GB is in use; the VG has no free extents. The target for sda is 30 GB smaller. `data_fits` takes the mount's figures for the whole filesystem (about 300 GB in size, 205 GB free), so 'free >= need' passes and the LV is cut to 70 GB. A raid1 on 70 + 500 GB holds only 70 GB. load/space.rs adds up both devices and halves the sum (285 GB), so it doesn't catch it. The disks are erased, and the restore then runs out of space. The other way round, a size verdict (Strict::Yes) compares this one device's new size with the live data of the whole filesystem, so it can call a disk too small when the data would fit. `resize_fs` also writes this device's size into `total_bytes`, which is the whole filesystem's.

**Fix:** In `largest_lv`, just after the FS_SIZED/FS_FILLS check (line 3378), add the refusal that `grow_lv` has: `if kind == "btrfs" && self.btrfs_devices(&c) > 1 { return Err(why("multi_device", format!("--fit-largest: {vg}/{} holds one of {} devices of a btrfs filesystem", big.name, self.btrfs_devices(&c)))); }`. Add a test beside the partition's 'btrfs over two devices' one.

**What the second check found:** Traced. largest_lv accepts any type in FS_SIZED or FS_FILLS and never calls btrfs_devices, while resize_content and grow_lv both refuse with multi_device. rewrite_lvs, resize_lv_dev and resize_fs then shrink that one device. usage() takes the mount's size_bytes less used_bytes, which are the whole filesystem's, so data_fits passes in the raid1 example. space.rs sums the raw bytes of all devices and divides by the copies (285 GB in the example), so it doesn't see that a raid1 on 70 + 500 GB holds only 70 GB. layload.md states the rule as "btrfs on one device" and says the LV must hold a filesystem the fit resizes. The setup is rare: a multi-device btrfs with one device on the largest LV of a one-PV group, no free extents to cover the loss, and --fit or --fit-largest given. The restore then stops loudly with a full disk and the backup is intact, so medium is right.

**Correction to the fix (this one counts):** ok. The check belongs after the FS_SIZED/FS_FILLS test in largest_lv. It is reached only when an LV must really shrink, so a group whose free extents cover the loss is still accepted. The reason code multi_device exists already.


#### 24. GNOME OS plan says --removable makes no UEFI entry, but the boot stage still makes them

`holt/src/load/gnomeos.rs:377` · correctness · older than the rewrite · review id 14-2

**State:** fixed in batch 3, commit 5a6eedb81.

**Problem:** `gnomeos_notes` pushes 'with --no-nvram or --removable no UEFI entry is made' when either flag is given. `gnomeos_boot` skips `efi_entries()` only for `no_nvram` (`if self.layout.uefi() && !self.opts.no_nvram`). Neither `efi_entries` nor `entries_to_make` looks at `opts.removable`, and the option parser doesn't turn --removable into --no-nvram.

**Why it matters:** Input: a GNOME OS dump loaded with `--removable` and without `--no-nvram`. The plan's note promises that no UEFI entry is made, yet the same plan has the steps that delete old copies and create entries, and --commit changes the machine's NVRAM. Someone who relies on the note, for example when preparing a disk for another machine, gets entries in this machine's firmware.

**Fix:** Make the two agree. Either skip the entries: `if self.layout.uefi() && !self.opts.no_nvram && !self.opts.removable` in `gnomeos_boot`. Or, as the help text says --removable installs the fallback loader 'also', give the note only for `no_nvram` and say separately that --removable changes nothing here, because EFI/BOOT/BOOTX64.EFI is GNOME's shim already. Test the plan with `--removable` alone.

**What the second check found:** Traced. gnomeos_notes says "with --no-nvram or --removable no UEFI entry is made" when either flag is given. gnomeos_boot skips efi_entries() only for no_nvram, and neither efi_entries nor entries_to_make looks at opts.removable. With --removable alone, the plan promises no entry while its commands delete old copies and create entries. The old version had the same condition and note. No test covers --removable on GNOME OS. The harm is a wrong statement and unexpected NVRAM entries; the restored system still boots.

**Correction to the fix (this one counts):** Either way makes the two agree, but the choice is the user's. ZimaOS skips its entry for --removable too (zimaos.rs line 478), which supports adding `&& !self.opts.removable`. The help text ("boot also installs the loader to EFI/BOOT/BOOTX64.EFI") and the other systems keep the entries, which supports changing only the note. Changing only the note is safer, as it changes no boot step. docs/design/gnome-os.md line 678 says only that both flags get a note. Add a plan test with --removable alone.


#### 25. --pools silently drops the external log of an XFS it still restores, so the restored mount fails

`holt/src/load/layout.rs:1667` · edge-case · older than the rewrite · review id 15-1

**State:** fixed in batch 3, commit 3c3a73255. Where fstab names the log, the fix of issue 3 already refused it; this refuses it where fstab doesn't, too.

**Problem:** `drop_disks` checks md arrays, volume groups, dm devices and btrfs for spanning kept and left-out disks, and adds a problem if they do. For `storage.xfs_external_logs` it only deletes the record when `log_device` is on a left-out disk. It never looks at `filesystem_device`, so an XFS on a kept disk loses its log record with no problem and no note. The comment in `only_pools` (lines 1982-1985) says that XFS structures spanning both sides are refused.

**Why it matters:** Example: sda has an XFS /srv. nvme0n1 has a partition that is a log device (SLOG) of the ZFS pool `tank`, and another that holds the external log of /srv. The user runs load with `--pools rpool`. nvme0n1 is left out as a disk of `tank`, and the record of /srv's log is deleted. `format_xfs` then finds no log and passes None, so mkfs.xfs makes an internal log. fstab still says `logdev=/dev/nvme0n1p2`, and `mount_options` passes that option on. The kernel refuses logdev= on an XFS with an internal log, so the mount stage fails after the disks were overwritten. If fstab's line isn't mounted by load, the restored system fails on it at boot. `--leave-out-disk` isn't affected in the same way: unmakeable.rs line 334 refuses a disk that holds such a log.

**Fix:** In `drop_disks`, before the record is removed, call `check_split("XFS filesystem", filesystem_device, &[filesystem_device, log_device])`, so that a span is a problem as for btrfs. Drop the record only when that returns true. Extend the `drop_disks` test, whose records have no `filesystem_device` today, with a spanning one. Consider adding the pair to the list in `tied` too, so that `tied_disks` agrees.

**What the second check found:** Traced. For --pools, drop_disks removes an xfs_external_logs record whose log_device is on a left-out disk, with no problem and no note, though the XFS stays. format_xfs then finds no record and passes logdev None, so log_options makes an internal log. mount_options doesn't filter logdev=, and line_problems doesn't look at it, so the mount stage uses the source's logdev=. The kernel refuses logdev= on an XFS with an internal log (known kernel behaviour, not run here). The comment in only_pools says that XFS structures spanning both sides are refused, so this is an oversight. I found no other check in target.rs prepare. Severity is medium, not high: it needs --pools and an external XFS log on a disk that also holds a vdev of a left-out pool. The restore stops with an error, the backup is intact, and it can be run again another way.

**Correction to the fix (this one counts):** The refusal is right, but make it one-way. A plain check_split on both devices would also refuse the opposite case (the XFS on a left-out disk, its log on a kept one), which works today and which --leave-out-disk allows through the same drop_disks. So: if log_device is on out_disks and filesystem_device is on kept_disks, push the "spans kept and left-out disks" problem; drop the record when either device is on a left-out disk. Don't add the pair to `tied`, which works both ways and would tie a data disk to its log's disk. Extend the drop_disks test with filesystem_device in both directions.


#### 26. `load --only plan` exits 0 where a plain plan, or the run it plans, is refused

`holt/src/load/plan.rs:1373` · correctness · older than the rewrite · review id 16-1

**State:** fixed in batch 3, commit 29b1305fd.

**Problem:** check_listed makes `planned` (the options with `--only plan` taken off) so that `--only plan` reports what the planned run is refused for. It passes `planned` only to only_copy_problems, zfslost::problems and the `writes` closure. `wipes` (line 1373) and stale_pool_problems (line 1442) still get `opts`. target::partition_runs returns false for any `--only` other than partition, so both act as if nothing were erased.

**Why it matters:** `load L.json --repo R --password-file P --only plan` onto a blank disk, with a wrong password or a snapshot that doesn't exist. `wipes` is false, so inbackup::check, text_key_problems, unused_key_files, failing_tools and the script-tool half of missing_tools never run. The plan says nothing is wrong and exits 0; `load L.json --repo R --password-file P` exits 4. The same happens with an exported same-named ZFS pool on a target named with --erase: `zfs_stale_pool` isn't reported. The committing run checks again before it writes, so no data is lost, but the plan is wrong. docs/design/rescue-tui.md (about line 2024) records only the `will_erase` and `writes` half of this as found and not fixed; commit d0d7a3f11 fixed only_copy alone.

**Fix:** Make `planned` before line 1373. Use it for `wipes` (`target::partition_runs(layout, planned, ...)`), for `scripts`, and in the stale_pool_problems call. Add a test that `--only plan` and no stage option give the same problem codes for a missing snapshot, an empty key file and a stale pool.

**What the second check found:** Traced. target::partition_runs returns `s == Stage::Partition` for any `--only`, so with `--only plan` `wipes` is false (plan.rs:1373). inbackup::check, text_key_problems, unused_key_files, failing_tools and the scripts half of missing_tools are then skipped, although the same options without a stage run them on a blank disk. stale_pool_problems (unbacked.rs) also asks partition_runs with `opts`, so it returns nothing. A wrong password isn't caught elsewhere: snapid only turns it into 'not known', and rawlist::check lists only when the layout needs raw images. The commit run checks again before it writes, so the harm is a wrong plan. One correction: under --json, inbackup::check and text_key_problems never run, with or without `--only plan`, so the wrong-password example is text mode only. rescue-tui.md records only the will_erase/writes half; commit d0d7a3f11 fixed only_copy (and left_out through `writes`), not this.

**Correction to the fix (this one counts):** Right for the three places named: make `planned` before line 1373, and use it for `wipes`, `scripts` and stale_pool_problems. It is not complete: the later would_run calls (lines 1547, 1624, 1644, 1655) also get `opts`, so in text mode the erase gate can miss a target that only the partition stage would wipe. Either use `planned` there too (this also settles the known will_erase gap in rescue-tui.md, and changes text output, so update that note), or say that it stays. The snapshot half of the new test must be a text-mode test.


#### 27. --reformat refuses for a hibernation swap file that is on another filesystem

`holt/src/load/reformat.rs:1120` · correctness · older than the rewrite · review id 17-2

**State:** fixed in batch 3, commit 9d2573492.

**Problem:** check_swap_files picks swap files with `under(file, mount)`, a plain path-prefix test. It ignores that another filesystem may be mounted between MOUNT and the file. For `/` every swap file on the machine matches. The same file already has the right test, `holds`, which takes the longest fstab mount above the path, and swap_files uses it.

**Why it matters:** Example: / is XFS on sda3, /data is ext4 on sda4 with /data/swap, and the system hibernates into it (resume_offset= is set). `--reformat /=ext4` is refused with "the system hibernates into the swap file /data/swap on it, and resume_offset= would no longer match", though /data is not reformatted. docs/design/reformat.md says "A swap file elsewhere ... is fine". Without hibernation the plan gives a false note that the swap file "is on it".

**Fix:** Pass the named filesystem's source device to check_swap_files. Keep a swap file only when the longest fstab mount point above it has resolves_to equal to that device (the rule in `holds`, moved to a helper that takes the device). Extend the test swap_files_and_hibernation with `/` reformatted while /data holds the swap file.

**What the second check found:** Traced. check_swap_files filters with under(file, mount), and under() is true for every path when the mount is `/`. With /data a separate filesystem in fstab that holds /data/swap, and resume_offset set, `--reformat /=ext4` is refused with a false reason, against reformat.md's 'A swap file elsewhere ... is fine'. Without hibernation the note 'is on it' is false. swap_files in the same file already uses the right rule (holds), so the plan and the rewrite disagree. The old swap_refused had the same test. The setup is rare and the refusal comes before any write.

**Correction to the fix (this one counts):** ok. checked_change has n.src to pass. Comparing resolves_to by device also keeps a swap file in another mounted subvolume of the same btrfs refused, as it must be. With no fstab mount for the swap file's own filesystem, the longest one is `/`, so it is still refused, as today. Leave out fstab entries of type swap when looking for the longest mount.


#### 28. The --reformat check fails a system that boots only from unified kernel images

`holt/src/load/rewrite.rs:1611` · edge-case · older than the rewrite · review id 17-1

**State:** fixed in batch 3, commit 9d2573492.

**Problem:** For a mkinitcpio, dracut or initramfs-tools source, check_initramfs treats an empty image list as an error: "no initramfs image found under /boot or the ESP to check". initramfs_images only collects files named initramfs-*, initrd.img-* and initrd-*, plus initrd*/initramfs files two directories below a boot directory. It never looks at EFI/Linux/*.efi, where mkinitcpio's default_uki and fallback_uki presets put the only images. work_out doesn't refuse or mention such a source.

**Why it matters:** Example: an Arch source with only default_uki/fallback_uki presets and systemd-boot (the Arch laptop described in docs/design/bs1-luks-unattended.md, "family S on unified kernel images", used such presets), restored with --reformat /=ext4. The plan accepts it and the disks are written. `mkinitcpio -P` then builds correct unified images. At the end of the boot stage `bko-holt rewrite --check` finds no image and exits 1. The command has no .warns(), so the restore stops before close, although the system would boot.

**Fix:** In initramfs_images also collect *.efi files under each boot directory's EFI/Linux. For those, extract the .initrd section (objcopy, or ukify inspect) and list it, or log them as "a unified kernel image; not checked", as is done for mkinitfs and booster. Push the "no initramfs image found" error only when there are no unified images either. Add a test with only EFI/Linux/arch-linux.efi.

**What the second check found:** Traced. For mkinitcpio, dracut and initramfs-tools, check_initramfs pushes an error when initramfs_images is empty. That function takes only initramfs-*, initrd.img-* and initrd-* files in a boot directory, and initrd*/initramfs files two directories down, so `EFI/Linux/arch-linux.efi` never counts. Nothing in reformat.rs refuses or mentions such a source (root_boot_refusal covers only LILO, ELILO and Slackware). The --check command has no .warns(), so the boot stage stops there after the disks are written, before the log copy, the atimes and close. Such a source is real: the Thinkpad's Arch had presets default_uki/fallback_uki. It needs --reformat of / or /usr (or an x-initrd.mount one) and no plain image left over in /boot. It fails loudly and the disks would boot, so medium holds.

**Correction to the fix (this one counts):** The simple form is right and enough: also look for *.efi under each boot directory's EFI/Linux, log each as a unified kernel image that isn't checked, and push the error only when neither kind is there. Don't make a failure to extract .initrd an error: objcopy or ukify may be missing in the restored system, and EFI/Linux may hold another system's images. State in docs/design/reformat.md, 'Read-back', that these aren't checked.


#### 29. A disk of a mounted multi-device btrfs or bcachefs isn't seen as in use, so it is offered as a target

`holt/src/load/target.rs:520` · edge-case · older than the rewrite · review id 19-1, flow-holt-1

**State:** fixed in batch 3, commit c3e73591b.

**Problem:** `scan` matches each mount to a disk by the mount's device number or by `resolve_name(m.source)`. A btrfs on several devices shows one source and an anonymous device number, so its other disks match nothing. A bcachefs source reads `/dev/sda2:/dev/sdb2`, which `resolve_name` turns into no device's name, so none of its disks match. These filesystems leave no `holders` in sysfs either. `hard_use`, `in_use`, `holds_root` and `boot_medium` therefore stay empty for those disks. `holds_on`, `mounted_where` and `other_uses` in the same file have the same gap. The dump side already handles this: `report.rs` `devices_of`/`multi_device` reads `/sys/fs/btrfs/*/devices` and splits the bcachefs source.

**Why it matters:** Example: the backup is on a btrfs RAID1 over sda and sdb, mounted at /mnt/backup, with `--repo /mnt/backup/repo`. The plan refuses sda (`backup_drive`), but gives sdb `refused: null` and `erase_needed: true`, so bko-rescue offers half of the user's backup as a disk to erase. With bcachefs both disks are offered. With `--erase /dev/sdb` the plan passes. The only thing that stops it is `wipefs`'s exclusive open failing with 'Device or resource busy' in the partition stage. By then any target earlier in the order has been wiped, and the message doesn't say why. The same happens to the second disk of a running system whose / is on such a filesystem.

**Fix:** In `scan`, work out each mount's devices once, before the loop over the disks, with `crate::report::devices_of(sys, &all, m)`. Compare those names (and `dm_name`) with the disk, its partitions and its stack, for `hard_use`, `holds_root` and `boot_medium`. Use the same list in `holds_on`, `mounted_where` and `other_uses`. Add tests with a two-device btrfs (`/sys/fs/btrfs/U/devices/{sda1,sdb1}`) and a bcachefs source with a colon.

**What the second check found:** scan() matches a mount only by its device number or by resolve_name(m.source). A btrfs mount has an anonymous device number and names one device. A bcachefs source with a colon resolves to no device. Neither leaves sysfs holders. holds_on, mounted_where and other_uses use the same test, and target.rs and release.rs never look at /sys/fs/btrfs or /sys/fs/bcachefs. So refusal_on finds no BackupDrive, InUse or RunningRoot reason for the other members, and bko-rescue offers every candidate whose `refused` is null. wholedisk.rs `uses` and qubes.rs handle this case, so it is an oversight, and I found no note that accepts it. No data on that disk is lost: partition_disk runs wipefs first, whose exclusive open fails on a mounted member. What remains is a wrong offer and a stop with 'busy', perhaps after an earlier target was wiped.

**Correction to the fix (this one counts):** Mostly ok. Use report::devices_of once per mount, after the loop-device substitution, in scan, holds_on, mounted_where and other_uses, and only on Linux (fam None). devices_of returns kernel names from sysfs, but under mdev resolve_name can give a dm_name. fs_members then matches nothing, so turn a dm_name into its dm-N name before asking it. Keep the present device-number and name test as well, so that nothing refused now becomes free.


#### 30. Saved item 3: off Linux a kept log or cache device is taken for the pool's only copy

`holt/src/load/unbacked.rs:2015` · correctness · older than the rewrite · review id saved-3

**State:** fixed in batch 3, commit 3c3a73255.

**Problem:** In `pool_now`, when the search finds nothing off Linux, the scan's word (`scanned`) is taken for every wiped target. That includes a disk that held a log or cache of the same pool itself on the source. The search just before it leaves such disks out (`twin`).

**Why it matters:** FreeBSD: a pool's data disk is new and blank, and the old log disk is reused as its own target. The log's label carries the pool's GUID, so load says the pool's only copy is there and refuses the restore until --accept-empty. Nothing is lost, but the refusal is false and the text misleads.

**Fix:** Apply accept.diff's unbacked.rs hunk (`had_there`). It applies without offsets, and `same_start`, `scanned`, `had`, `dumped_content` and `target::other_disk` all still exist with the same signatures. Its test changes in zfs_sets.rs apply with an offset of 2 lines and rely on helpers that still exist. It also removes the `pool-log` group from holt-e2-accepted.md, which must happen in the same commit.

**What the second check found:** Traced. In pool_now, look_everywhere leaves out the disks that `twin` names, but when nothing is found off Linux, `there` runs scanned() over every wiped target. A reused log or cache disk carries the pool's GUID in its label, so load refuses until --accept-empty. The sibling code for stale pools filters `!twin(o)`. The list of accepted failures itself calls it a suspected defect. It is a false refusal with a misleading text, and nothing is lost.

**Correction to the fix (this one counts):** ok. accept.diff's had_there hunk applies with no offset, and the helpers it uses are there with the same signatures. A plain `!twin(o)` filter would be simpler, but it would miss the old data disk standing where the log's disk was; the diff covers that case on purpose.


#### 31. dump advises --leave-out-disk for a disk with an unmakeable table even where load is sure to refuse that

`holt/src/load/unmakeable.rs:789` · correctness · older than the rewrite · review id 20-1

**State:** fixed in batch 3, commit 29b1305fd.

**Problem:** In never_warning, the (None, None) arm (any system whose backup isn't its own tree) always says that load refuses the layout "unless it is run by hand and told to leave that disk out (--leave-out-disk N)". The same arm calls needed(l, n), but only to decide whether to add start_without's sentence. When needed() gives a reason, load rejects --leave-out-disk for that disk, so the advice can't work.

**Why it matters:** Example: a Linux source with / on a filesystem made on the whole disk sda, and a boot sector there that ends in 55AA with no partition entry (or a volume group whose PV is such a whole disk). never() returns the 'MBR with no partition' reason, and clear_mbr() is None because the content isn't an md 1.2 member. The dump then warns: 'refuses this layout unless it is run by hand and told to leave that disk out (--leave-out-disk sda)'. At restore time Layout::leave_out_disks calls unmakeable::leave_out, which returns Err("the system's / is on it"), and load stops. The user may keep this backup in the belief that it can be restored with that option, and learn otherwise only after the source is gone. The plan's own text (way_out, line 945) and the extended-partition warning (line 747, 'unless the system needs nothing on that disk') both handle this case.

**Fix:** In the (None, None) arm, look at needed(l, n) first. If it is Some(need), return the text that way_out gives: "{refuses}; {need}, so it can't be left out: {MOVE}, then dump and back up again". Keep the present text for None, and for a dump that Layout::from_json doesn't take. Add a case to dumps_warning_of_a_table with "/" or a volume group on sdb.

**What the second check found:** Traced. For an ordinary system way_without is None, and clear_mbr is None unless the disk is an md 1.2 member. The (None, None) arm then always advises --leave-out-disk N, and uses needed() only to add start_without's sentence. Layout::leave_out_disks calls unmakeable::leave_out, which returns Err(need) when /, a volume group, an array and so on is on that disk, and load refuses. wholedisk::content keeps an MBR with no entries, and code_sector gives nothing when the disk has content, so never() does fire for a / made on the whole disk. The plan's way_out handles this case; the dump's warning doesn't. The warning does say that load refuses the layout and also suggests moving the data, so the user isn't left without notice. But the way out it names can't work, and that comes to light only at restore time.

**Correction to the fix (this one counts):** ok. In that arm, where the layout parses and needed(l, n) is Some(need), say "{refuses}; {need}, so it can't be left out: {MOVE}, then dump and back up again". Keep the present text otherwise, and add the test case.


#### 32. After an unreadable target= line, dmcrypt's next settings overwrite the entry before it

`holt/src/mounts.rs:697` · edge-case · older than the rewrite · review id 22-3

**State:** fixed in batch 3, commit 1584f85dc.

**Problem:** parse_dmcrypt puts a line that take_setting can't read into `other` and goes on. When that line is a target= or swap= (it has a `$`, a backquote or a backslash), no entry is started, so the source=, key= and options= lines after it are stored in the entry before (entries.last_mut()).

**Why it matters:** /etc/conf.d/dmcrypt: target=data, source=UUID=A, key=/etc/k1, then target="$NAME", source=UUID=B, key=/etc/k2. The dump records one entry, `data` with source B and key /etc/k2. Container A then has no key entry, so load gives it no key slot for /etc/k1 and the restored system stops at a passphrase prompt; B is recorded under the wrong name. load's note says only that the target line is "restored as it is, not checked", not that the entry before it is wrong.

**Fix:** In take_setting, handle target and swap before the value is known: if shell_value fails for one, push an entry with an empty name (load already reports such an entry as a problem) or set a flag that sends the settings up to the next readable target=/swap= to `other`. Add this case to the tests.

**What the second check found:** take_setting returns None for target="$NAME" before it pushes an entry, and the next source=, key= and options= go to entries.last_mut(), the entry before. crypttab_line then matches container A by the name `data` and gives it B's key /etc/k2, so A has no slot for /etc/k1. The only note is that the target line is 'restored as it is, not checked'. Very rare (a shell variable in target=), and the note gives a hint, so no higher than medium.

**Correction to the fix (this one counts):** Use the flag, not the entry with an empty name: dmcrypt_entry_device makes an unnamed entry a problem, so load would refuse a restore of a configuration that works on the source. After an unreadable target= or swap=, send the per-entry settings to other_lines until the next readable target= or swap=. The word can be unreadable for other reasons too (unclosed quote, two words): treat those alike.


#### 33. A key file written as -kFILE in geli flags is lost, and a p in its path is read as -p

`holt/src/other/geli.rs:220` · edge-case · older than the rewrite · review id 22-2

**State:** fixed in batch 3, commit 1584f85dc.

**Problem:** keyfiles() handles joined flags by looking at letters anywhere in the word: `no_pass |= a.contains('p')`, and a key file is taken only when the word ends in 'k', from the next word. geli takes its options with getopt, so `-k/etc/geli/da1.key` is valid: the file is the rest of the word. Also, the joined branch adds the file without the check for duplicates that the plain `-k` branch has.

**Why it matters:** geli_da1_flags="-k/etc/geli/da1.key" (passphrase and key file) gives no key files and no_pass false: the provider is recorded and remade as passphrase only, and the restored rc.conf then can't attach it. An fstab file system on it fails at boot. With `-k/root/backup.key` the 'p' in the path sets no_pass, so load says a key file alone unlocks it. With `-pk FILE` and the same FILE in loader.conf the list is [FILE, FILE], and load runs setkey with -K twice, which makes another key than FILE once.

**Fix:** Read each word that starts with a single '-' letter by letter, as getopt does: 'p' sets no_pass; 'k' (and 'j', 'n', which take a value too) takes the rest of the word if there is any, else the next word, and ends that word. Add files through one helper that skips those already in the list. Test `-k/etc/geli/x.key`, `-pk/k` and a duplicate.

**What the second check found:** The code is as described: a joined word is searched for 'p' anywhere, and a file is taken only from the next word when the word ends in 'k'. So -k/etc/geli/da1.key gives no key file and no warning, -k/root/backup.key sets no_pass, and the joined branch has no duplicate check. The old version does the same. geli uses getopt, so the joined form is valid (from knowledge, not run). It affects only providers that rc.d/geli attaches, not the root, and in an unusual spelling. The data can still be attached by hand with the passphrase, so medium.


#### 34. NetBSD: a disk listing that fails is taken as "no wedge name clash", so newfs could go to a disk that isn't a target

`holt/src/other/load.rs:162` · edge-case · older than the rewrite · review id 23-1

**State:** fixed in batch 4, commit 4f4eb7bf3.

**Problem:** wedge_clashes is the only guard against a non-target disk that already has a wedge with the name a target partition is to get. It reads hw.disknames and each disk's `dkctl DISK listwedges` with sys.run(..).unwrap_or_default(). A command that fails or runs out of time gives an empty list, and that counts as "no clash". It isn't asked again, and no problem or note says the check wasn't made. scan(), in the same file, uses sys.ask and use_unknown for its listings, because no answer isn't "none".

**Why it matters:** State: NetBSD rescue system, GPT layout, the source disk still attached but not a target (the case the function's doc comment names), with a wedge called "root". `dkctl wd0 listwedges` fails or times out once, for example on a slow or failing old disk. The plan then has no WedgeClash problem. The kernel gives the name "root" to the old disk's wedge and names the target's new wedge by its GUID. `newfs NAME=root` and the mount then write to the source's disk. scan's own no-answer check doesn't cover this: it only acts when something in use is found on no disk, and the old disk isn't mounted.

**Fix:** Use sys.ask for `sysctl -n hw.disknames` and for each dkctl call. When sysctl gives no answer, or dkctl gives none for a name that labelled::disk_names (or is_unit for cgd and raid) counts as a disk, push a WedgeClash problem saying that this disk's wedge names couldn't be read, so newfs of NAME=... could write to it: disconnect it or try again. Keep ignoring failures of cd, fd and md units, where dkctl normally fails.

**What the second check found:** wedge_clashes uses run(..).unwrap_or_default() for hw.disknames and each dkctl call, so a failed or timed-out listing means 'no clash', without a word. Nothing later catches it: the partition stage only runs makewedges, stale_wedges isn't used after a fresh table, and scan's no_listing acts only when something in use is on no known disk. newfs NAME=x would then go to the old disk. It needs NetBSD, a source disk still attached, an equal wedge name and a dkctl or sysctl failure at that moment, so the data loss is real but doubly rare: medium.

**Correction to the fix (this one counts):** Right in outline. Note that labelled::disk_names leaves out cgd, ccd, raid and vnd disks, which this check covers on purpose, so test cgd and raid (and ccd) by driver name too. Use ask only for the names where no answer counts, or each cd0 or fd0 adds the retry's delay. Raise the problem only where sys.installed says the tool is there, and give the unit tests' fake runners an answer for each disk they name.


#### 35. A mount password with a space in a quoted -o argument is only half hidden, so its rest gets into bug reports and logs

`holt/src/redact/scrub.rs:932` · security · older than the rewrite · review id 25-1

**State:** fixed in batch 4, commit ac780126d.

**Problem:** `Word::all` splits a line at white space without looking at shell or JSON quotes, and `take_arguments` takes only the next such word as the options field of `-o`. When the quoted argument has a space in it, only the part before the space becomes `<mount-options>` (or `<password>`). The rest of the password stays. The key that said it was a password is gone by then, so `scrub_keys`, which runs after, can't hide the rest. The guard in `MountCommand::options` leaves a field with a `"` in it to the key rules, but `argument()` has already trimmed the outer quotes, and a `'` isn't guarded at all. A comma-joined list inside a JSON string has the same fault: `assigned_value` ends the value at white space, because a `,` and not a `"` is before the key.

**Why it matters:** I ran the module on these lines. `mount -t cifs //nas/s /mnt -o "username=bob,password=my secretword"` gives `... -o "<mount-options> secretword"`. `-o username=bob,password='my secretword'` gives `<mount-options> secretword'`. The compact argv `["mount","-t","cifs","//nas/s","/mnt","-o","username=bob,password=my secretword"]` gives `password=<password> secretword"]`. Such a line can be in a script's log given to `report-bug --attach` or `--stderr`, and the report goes on a public GitHub issue. The module promises that these values are never in a report. It takes a mount password with a space, and a mount command in the text. The module's tests have no case with a space inside the quotes.

**Fix:** In `take_arguments`, make the options field reach to its closing quote. When the raw word after `-o`/`--options` (or after `-o`/`--options=` in the same word) opens a `'` or `"` that it doesn't close, extend the `Word` over the following words of the line up to the one with the matching quote, or to the line's end if there is none, and continue after it. Do the same for a quote opened inside the word (`password='my ...`). In `assigned_value`, when the key follows a `,` and the item is inside an open JSON string, end the value at the next `,` or the string's closing quote, not at white space. Add the three lines above to the tests in redact/tests/scrub.rs.

**What the second check found:** I compiled scrub.rs alone and ran the quoted lines: each leaves ` secretword` in the output (double quotes, single quotes, compact and spaced argv). With the password first, `secretword,username=bob` stays too. Not every quoted form fails: `-o password="my secretword"` is hidden whole by the key rules. The spec (docs/design/holt-json.md, the mount options text) says a value ends at white space, but it also says a network mount's options field is hidden whole, so this breaks the promise. Medium, not high: only the rest of a password that has a space leaks, and only if the user attaches a log or script with such a command. bko-holt runs no such command itself, and report-bug tells the user to read the file first.

**Correction to the fix (this one counts):** Mostly right, with three points. (1) Extend the options word only when the quote opens at the word's start, or when a `'` opens inside it. Leave a `"` opened inside the word (`password="my secret"`) to the key rules, which hide it whole today; `options()` drops any field with a `"` in it. Handle the shell's `'\''` as well. (2) For the compact argv, don't guess in `assigned_value` whether a JSON string is open, since that function sees only the key's place. Rather split a line that is a JSON array into its strings in `Word::all`/`command_options`, so the `-o` string becomes one field. (3) Test the password first in the list (`password=my secretword,username=bob`) and a spaced argv too, and correct the sentence in holt-json.md.


#### 36. `source close` can never finish once a guarded disk has gone, and `source open` is then refused

`holt/src/source/close.rs:55` · edge-case · older than the rewrite · review id 27-2

**State:** fixed in batch 4, commit b167c100f. A failed disk whose node stays must still be unplugged before the close can end.

**Problem:** undo() for Step::SetRo runs `blockdev --setrw DEV` without checking that DEV is still there. The module comment (lines 5-7) says each step checks first whether its thing is still there. Every other step that needs such a check has one.

**Why it matters:** State: `source open` set /dev/sdb read-only, then the disk dropped off the bus or its USB cable was pulled. This is plausible, as people open failing disks on a rescue stick. On close, `blockdev --setrw /dev/sdb` fails with no such file. The step stays in /run/bko-holt/source.json, and close exits 1 on every later try, even when all else was undone. The next `source open` is refused with already_open (`a source is open already (bko-holt source close)`), so the advice loops. Only a restart or deleting the state file by hand helps.

**Fix:** In undo(), make the SetRo arm `if !h.lexists(dev) { return Ok(()) }` before the blockdev call: a disk that is gone has no guard to lift, and one that comes back gets a new kernel device. Add a test where the device node vanishes between the open and the close.

**What the second check found:** The SetRo arm runs `blockdev --setrw DEV` with no check, against the module comment. With the device node gone it fails, so `close_steps` keeps the step and the state file. Every later close fails the same way, and `source open` is refused as already_open with advice to run that same close. Nothing is lost: a restart clears /run, and so does deleting the state file. The refusal and its advice are still wrong for a disk that fails or is pulled, which is a likely case on a rescue stick. The lower end of medium.

**Correction to the fix (this one counts):** Right, but the test host needs a change too: `Fake.lexists` in source/tests.rs looks only in `files`, `nodes`, `links` and mounted trees. Fakes that don't list /dev/vda there would skip `--setrw`, and the tests that expect that call would fail. Add the disks' nodes to the fakes, or skip the step only when `blockdev` failed and the node is gone.


#### 37. source open keeps btrfs's device= from fstab, so the mount fails when disk names differ on the stick

`holt/src/source/parse.rs:686` · edge-case · older than the rewrite · review id 28-1

**State:** fixed in batch 4, commit b167c100f.

**Problem:** btrfs_options drops the fstab options that write, repair or matter only read-write, but not `device=PATH`. That option names the members of a multi-device btrfs by the installed system's kernel names. The kernel scans each named device while it reads the options, and fails the mount when the path is missing or holds no btrfs.

**Why it matters:** Input: an installed system with `UUID=... / btrfs subvol=@,device=/dev/sda2,device=/dev/sdb2 0 0`, started from a USB stick that takes the name sda. `mount -t btrfs -o subvol=@,device=/dev/sda2,...` then scans the stick's partition, or a path that isn't there, and fails. mount_with_fstab has no fallback for btrfs (`fstype != "btrfs"`), and the root mount has none either. So `source open` refuses the machine with mount_failed, and it can't be backed up from the stick. The option isn't needed: the opener has already scanned the internal members (Step::BtrfsScan).

**Fix:** Add `"device"` to the names that btrfs_options leaves out, and `device` to the `gone` list in the test btrfs_mount_options. In the doc comment, say that the members are scanned beforehand and that fstab's kernel names don't hold on the stick.

**What the second check found:** btrfs_options (parse.rs 686-729) has no 'device' in its list, so device=/dev/sda2 reaches mount(8). The root mount in open.rs (4280-4292) has no fallback, and mount_with_fstab falls back only when fstype != btrfs. The opener has already scanned every internal member by its present name (open.rs 3143-3151), so the option isn't needed. From knowledge of the kernel, not run here: btrfs scans the named path while it reads the options, and returns that scan's error as the mount's. No decision about this is in docs/ or the comments. The result is a clear refusal (mount_failed), not a wrong backup. It needs device= in fstab and names that moved, so medium is the ceiling.

**Correction to the fix (this one counts):** ok. The root's second try by subvolid builds on the same option string, so it is covered too. Also add a device= case to the test btrfs_mount_options, as the finding says.


#### 38. On Linux a BE that is mounted by hand gets no backup source of its own, and the dump says nothing

`holt/src/zfs_be.rs:707` · edge-case · older than the rewrite · review id 30-2

**State:** fixed in batch 4, commit be809bdaa.

**Problem:** backup_sources walks only the BEs for which inactive() is true, and on Linux inactive() is false for any BE that is mounted anywhere. A BE that isn't booted but is mounted at /mnt therefore gets no source under /run/bko-be. It gets no warning either: the `busy` warning at line 715 is only ever set for illumos (list_beadm).

**Why it matters:** ZFSBootMenu example: the booted BE is zroot/ROOT/void, and `mount -t zfs -o zfsutil zroot/ROOT/void-6.18 /mnt` was run before the dump. The dump lists that BE's files only as an ordinary source at /mnt. Load leaves the dataset unmounted (not_booted in mount.rs), so its files go into /mnt of the booted root, and void-6.18 comes back empty and can't boot. Only load's plan has a note, when the source may be gone. TrueNAS example: an older BE's root is mounted at /mnt without its children. The root's files come back, but its usr, etc and var datasets (canmount=noauto, not mounted) come back empty with no note at all, and GRUB still lists that BE.

**Fix:** With `mounted` taken from the mount table (see the finding on line 512), also set `busy` for a Linux BE that has a dataset mounted outside BE_DIR, as list_beadm does. Then backup_sources warns. Its message names ILLUMOS_BE_DIR and `beadm unmount`, so choose the directory and the command by be.rule (`umount AT` on Linux). Also say in the comments of BootEnv.mounted and inactive() what they mean on Linux.

**What the second check found:** The main case is right. A ZFSBootMenu BE that isn't booted but is mounted at /mnt isn't inactive(), so it gets no source under /run/bko-be, and `busy` is only set for illumos, so the dump gives no warning. bootfs_warning covers it only if it is the bootfs. Load leaves the dataset unmounted (mount.rs, not_booted) and its files go into /mnt of the booted root. Load's plan does say 'it comes back empty', and the backup has the files, so nothing is lost for good. As the dataset counts as mounted, zfslost.rs doesn't refuse it. The TrueNAS part is wrong where it says 'no note at all': zfslost.rs (missing, unmounted_note, problems) names the unmounted usr, etc and var datasets that have no source, and refuses a restore onto the source's own disks until --accept-empty. The dump itself is still silent there.

**Correction to the fix (this one counts):** Partly. Set `busy` on Linux for a BE that isn't booted and has a dataset mounted outside BE_DIR, and choose the warning's directory and command by be.rule (`umount AT` on Linux). Take 'booted' from the mount table in a field of its own, not by changing `mounted` (see 30-1: zfsbootmenu.rs needs the old meaning). Where the bootfs is such a BE, make sure that `busy` and bootfs_warning don't both warn of it. Offline sources (source/extra.rs) have no such mount table and must keep the column.


### bko-backup

#### 39. A hook's full command line, passwords included, is written to run.log and copied unencrypted to the backup drive

`backup/src/hook/exec.rs:914` · security · older than the rewrite · review id 01-1

**State:** fixed in batch 4, commit e8ca83a37.

**Problem:** `run` logs `$ ARGV` for every hook call, filtered only by the run's Redactor. That filter knows the repository password, URL logins and words such as `--password=`. It does not know the usual database forms: `mysqldump -pSECRET`, `PGPASSWORD=SECRET pg_dump ...` and `MYSQL_PWD=SECRET` (scrub.rs `KEYS` and `key_may_start` need the key to be a word of its own). At the end of the run, `store_logs.copy_run` copies run.log to the drive's `machines/ID/logs/`, outside the encrypted repository.

**Why it matters:** Take config.json (0600) with a hook `["sh","-c","PGPASSWORD=s3cret pg_dump ... > /var/backups/x"]` or `["mysqldump","-ps3cret",...]`. After each run the database password is in clear text in `/var/log/backotter/STAMP/run.log`, and in `logs/STAMP/run.log` on the external drive. Anyone who holds the drive can read it, although the store's README.txt says that without the repository password nobody can read the backups. The log folder keeps 30 runs. The file mode 0600 does not protect a drive that is plugged into another machine.

**Fix:** In `exec::run`, don't log the arguments. Write only the program and how many arguments it has, for example `$ mysqldump (3 arguments, see config.json's hook NAME)`. config.json already records the whole command, inside the encrypted backup. Change the test near line 1916 to match. In the design document's "Hooks", say that a hook's own output still goes to the log.

**What the second check found:** Traced. exec::run writes the joined argv through Redactor::line only. scrub.rs next_key needs a key to start a word: in PGPASSWORD= the 'password' follows an alphanumeric 'G' and 'PGPA' is no stem, and MYSQL_PWD and -pSECRET match no key, so all three pass. finish() then copies the log folder to the store's logs/, outside the encrypted repository, and STORE_README says nobody can read the backups without the password. The Hooks design section promises only output lines in run.log, not the command. It is not high, because the leak needs a person to put the password on the command line, where ps already shows it to local users; setup's own examples hold none.

**Correction to the fix (this one counts):** ok, but more tests than the one near line 1916 expect the '$ ARGV' line: exec.rs 1382, 1857 and 1993 as well. Name the hook and the program only.


#### 40. Two database servers without a service unit share one name, so one hook silently counts for both

`backup/src/hook/mod.rs:870` · edge-case · older than the rewrite · review id 01-2

**State:** fixed in batch 4, commit e8ca83a37. Two containers without a unit whose data folder has the same path inside are still one entry.

**Problem:** A server with no unit is named by its program (`postgres`, `mysqld`, `mariadbd`), so two such servers have the same `unit`. `offers` skips the second one without a word (`out.iter().any(|o| o.db.unit == d.unit)`). It also calls each of them `alone`, because it only counts servers with a different unit (line 875). The example hook gets `covers: ["postgres"]`, which then covers both servers in `warnings`.

**Why it matters:** Devuan or MX with sysvinit (cgroup `0::/`, so no unit) and PostgreSQL clusters 15 and 17 both running: setup offers one example, which dumps only the first cluster by its own port. Once the user accepts it, `covered(["postgres"], "postgres")` is true for the second cluster too. That cluster's files are copied live, it is dumped nowhere, and neither setup nor any run warns. With two unit-less `mysqld` servers, `alone` is true, so the example dumps only the default server and claims both. The design says that no example is offered then, and that this is said. A container's unit-less `postgres` is hidden by the same hook.

**Fix:** In `offers`, treat another server of DBS in the same family as a second server when its unit or its `path` differs. When two entries share a unit but not a path, offer no example for either, and add a note that names both data folders. So that a run can still warn, give a unit-less server a name of its own in `db::server_key` or `found` when several share the program's name (for example the program plus its data folder), so that `covers: ["postgres"]` doesn't match them all. Change the assertion "One server with two data folders is alone" in `two_servers_of_a_kind` to match.

**What the second check found:** Traced. db::found keys servers by (kind, name, data folder), so two servers without a unit give two Dbs both named 'postgres'. offers skips the second by unit equality, and 'alone' ignores servers of the same unit. The hook's covers ['postgres'] then silences warnings() for both. No code before it tells them apart. This is plausible with two clusters on a sysvinit Debian derivative (Devuan, MX). The old kin.dedup() gave the same result. The test 'One server with two data folders is alone' assumes the pair is one server, which found() can't know.

**Correction to the fix (this one counts):** The direction is right, with limits on the new name. covers entries go through config::unit_ok, so it can't hold '/'. It must not have the form 'postgres@X' either, because db::covers treats 'postgres' as the template of every 'postgres@...'. Use for example 'postgres:var-lib-postgresql-15-main', only when several servers without a unit share the program's name. The name is also the dump's file name. Two PostgreSQL servers with known ports can then each keep an example (their own port); offer none only when the port is unknown, or for MySQL and MariaDB.


#### 41. status can't read the repository while a backup runs, and can make a starting backup fail

`backup/src/run/live.rs:278` · edge-case · older than the rewrite · review id flow-backup-2

**State:** fixed in batch 4, commit 4a1c8827b.

**Problem:** When the drive isn't mounted in the caller's own mount table, mount_at_target_dir mounts it with `ro` for status, stick and dry runs, and read-write for a run. Each command has a private mount namespace, so neither sees the other's mount, but both use the same superblock. Linux refuses a second mount of a block device whose read-only state would differ (EBUSY, 'would change RO state') for ext4, XFS, FAT and exFAT. There is no fallback, so the command ends with target_mount_failed.

**Why it matters:** Usual setup: a USB drive that the system doesn't mount. While `bko-backup run` works, `bko-backup status` always says 'the repository can't be read now (target_mount_failed)'. It then shows no newest backup and doesn't say whether a stick is behind, though status.rs promises that 'a run going on is no reason not to tell'. The other way round is worse: when the timer's run starts while a `status` still holds the read-only mount, the run's read-write mount gets EBUSY. That run fails with exit 1 (not 4), so there is no backup that day.

**Fix:** For a dry open whose `ro` mount fails with EBUSY: mount again without `ro`, then make that mount read-only at once with MS_REMOUNT|MS_BIND|MS_RDONLY, as ns::bind does for its flags. The superblock is read-write already, so nothing is written. For a run whose read-write mount is refused as busy: try again for some seconds (status is short), then stop with Exit::Deferred instead of Exit::Failed.

**What the second check found:** Traced: status opens the repository with Opening::Look, so dry is true, takes no lock and enters a namespace of its own. mount_at_target_dir then mounts with `ro`, while a run mounts read-write at the same place in its own namespace. Neither sees the other's mount, so neither is reused, and there is no fallback or retry. The kernel's block-device mount path refuses a second mount whose read-only state differs from the live superblock (EBUSY); I know this from the kernel's code and did not run it. So status can't read the repository during a run on a drive the system doesn't mount, against what status.rs promises. A timer run that starts during a status gets target_mount_failed with exit 1. The timer is daily, so that day's backup is missed. The second case needs a short overlap, so medium is right.

**Correction to the fix (this one counts):** Right in direction. The read-write fallback of a dry open must be only for EBUSY, and there is a short window before the bind remount to read-only. Better: open the mount with nosuid,nodev,noexec, remount it with MS_REMOUNT|MS_BIND|MS_RDONLY plus those same flags, and check it before anything is opened on it. If the run ends between the two tries, this mount would make the superblock read-write by itself, so try `ro` again first. mount(8)'s EBUSY comes as exit 32 with text, so test the text or use mount(2). `stick` and dry runs take the lock, so only status can overlap a run. The run's own retry for some seconds, then Exit::Deferred, is right.


#### 42. A snapshot list that fails right after the save skips step 10's checks and can report "nothing saved"

`backup/src/run/mod.rs:2260` · edge-case · older than the rewrite · review id 02-1, flow-backup-3

**State:** fixed in batch 4, commit 4a1c8827b.

**Problem:** `backup_step` lists the snapshots again as its last act, after `rep.first_id` and `rep.id` are set and the snapshot is in the repository. If that `snapshots` call fails or a signal stops it, `backup_step` returns Err("snapshots"), though the backup was saved. `steps` then returns at `saved?` (line 1260), before `after_step` runs. `lvm_faults` gets the same Err and treats it as a backup that failed.

**Why it matters:** State: a machine whose /boot is read live, and a SIGTERM (or a REST server hiccup) that arrives while the list is read just after the save. `after_step` never compares the listings, so a snapshot whose boot files changed gets no `inconsistent:boot` tag. It stays plain `bko-unchecked`, which the forget policy never drops, so it holds its room for good. The design (Run step 10) says a signal stops the run only after what was found is tagged. The message names only the failed list, not the saved snapshot, and the result code is `snapshots` instead of `interrupted`. If a thin pool reached its ceiling or a classic LVM snapshot overflowed in the same run, `lvm_faults` says "the backup was stopped ... nothing saved", which is false.

**Fix:** Remove the list from `backup_step`. Make it the first thing `readback` does, after `o.r.fresh()` and before `owed::pay`, which is the only user of `o.snaps` there. A failure is then reported through `unchecked(...)`, which names the saved snapshot, and it comes after `after_step` has run and tagged.

**What the second check found:** Traced. backup_step's last act is o.r.snapshots()? after rep.first_id and rep.id are set. An Err returns through lvm_faults and 'saved?' before after_step, so no inconsistent:* tag is made, though step 10 promises that a signal ends the run only once the tags are written. lvm_faults then says 'nothing saved' whenever a ceiling or overflow was found, which is false here. The code is 'snapshots' and the text doesn't name the saved snapshot. The window is one list call, and the snapshot stays unchecked, so the harm is limited.

**Correction to the fix (this one counts):** ok. after_step doesn't use opened.snaps, and owed::pay is the only user before readback lists again. Use the 'interrupted' code for a signal there too (02-3's helper).


#### 43. The check that keeps recovery words off the backup drive misses btrfs subvolumes

`backup/src/setup/mod.rs:969` · security · older than the rewrite · review id 03-3

**State:** fixed in batch 4, commit 37e1d88bf.

**Problem:** is_on_target compares st_dev of the words file's folder with st_dev of the target's mount point. On btrfs every subvolume has an anonymous device number of its own, so two folders on the same drive can have different numbers. run/live.rs on_drive documents exactly this ("A btrfs's folders have anonymous numbers of their own").

**Why it matters:** The answers file names a btrfs target, and the drive is also mounted at /mnt/backup with subvol=@data, or /mnt/backup/private is a subvolume. With recovery_words_file /mnt/backup/private/words the numbers differ and the check passes. The 12 words are then written in the clear on the drive that holds the repository they open, which this check exists to refuse (exit 2).

**Fix:** When the target is btrfs or bcachefs, compare file systems and not st_dev: compare the file system UUID of both folders (ns::sys::fs_uuid, already used in snap/btrfs_live.rs), or find the mount that holds `real` in mountinfo and compare its source device with the target's. Keep st_dev for the other types.

**What the second check found:** is_on_target compares st_dev when TOP is a mount's root. mounted_at takes only a mount with root '/', else mounts the drive at TARGET_DIR, so a drive mounted elsewhere with subvol=@data, or a nested subvolume, has another anonymous st_dev and the check passes. live.rs on_drive documents this property. The words then lie in the clear beside the repository, which the check exists to refuse. It needs a btrfs target and an answers file that names a path on that drive.

**Correction to the fix (this one counts):** ok for btrfs: ns::sys::fs_uuid (ns.rs 509) takes a file descriptor and works on any folder of the file system. It fails on other types, so call it only when both sides are btrfs. bcachefs isn't in TARGET_TYPES, so leave it out.


#### 44. Reading a stick's image marker follows links and opens FIFOs and devices, so a hostile stick can hang every backup

`backup/src/stick/live.rs:114` · security · older than the rewrite · review id 04-1

**State:** fixed in batch 4, commit 37e1d88bf.

**Problem:** read_marker looks at /run/bko-backup/stick-iso/.disk/backotter.json with std::fs::metadata, which follows links, checks only that the length is at most 64 KiB, then calls std::fs::read_to_string. It never checks that the file is a plain file, and the read has no limit. A FIFO and a character device both have length 0, so they pass the size check. The mount options nodev and nosuid don't help: a FIFO isn't a device, and an absolute symbolic link on the ISO leads to the machine's own /dev.

**Why it matters:** An ISO 9660 with Rock Ridge names can hold .disk/backotter.json as a FIFO or as a link to /dev/zero. Every run (step 8, `copies`), dry run and `bko-backup stick` reads the marker of each plugged-in disk whose partition 1 is an ISO 9660, as root. With the FIFO, the open never returns: the run keeps the lock and its snapshots, and later timer runs exit 4 (busy), so backups stop. With the link to /dev/zero, memory grows until the kernel kills the run. store.rs already guards the backup drive against exactly this (`open_path`, `open_file`); the stick has no such guard. It needs someone to plug in such a stick.

**Fix:** In read_marker, use symlink_metadata on `.disk` and on the file, and refuse anything that isn't a directory and a plain file. Open the file with O_NOFOLLOW | O_NONBLOCK, check the open file's own metadata again, and read through `.take(SMALL_MAX + 1)`. Making store.rs's `open_file` and `Dir::read` pub(crate) and using them here would do all of it.

**What the second check found:** read_marker (stick/live.rs 105-117) calls metadata(), which follows links, checks only the length, then calls an unbounded read_to_string. A FIFO or a link to /dev/zero has length 0 and passes. The mount options ro,nosuid,nodev,noexec stop neither: Rock Ridge allows FIFOs, and an absolute link leads to the machine's own /dev. find() runs as root for every plugged-in disk whose partition 1 is ISO 9660, in run step 8 (after the snapshots are made), in dry runs and in `stick`. I found no time limit in the path. store.rs guards against exactly this (open_path, open_file, Dir::read). It needs a hostile stick in the machine and only denies service, so medium at most. The old version had the same calls.

**Correction to the fix (this one counts):** ok. Using store.rs's open_file (made pub(crate)) plus take(SMALL_MAX + 1) is the simplest. It holds only the last component unfollowed, so `.disk` must also be checked as a real directory. Combine it with 04-3: only 'not there' gives None.


#### 45. A staged directory with another mount point in it makes every backup run fail

`backup/src/tree/build.rs:654` · edge-case · older than the rewrite · review id 05-1

**State:** fixed in batch 5, commit 4d47e04db.

**Problem:** When a mount point is missing in the tree, `new_stage` puts a tmpfs over its parent directory and makes that directory's own subdirectories again in it. Neither the copying nor `finish_stages` allows for one of those subdirectories being the mount point of another entry. (1) An entry that sorts after the missing one is bound onto the copied directory. `finish_stages` then calls `put_meta` on `/proc/self/fd/N/<dir>`. That path crosses into the read-only bind, so the unconditional chmod in `rootmeta::apply` gets EROFS and the build fails. (2) An entry that sorts before the missing one is bound already when `skeleton` reads the parent. `hold(<fd>/<name>)` crosses into that mount, so its files are taken for files of the parent, and the run is refused with `tree_stage`.

**Why it matters:** Example: Proxmox VE with rpool mounted at /rpool, holding only the directories ROOT and data, and rpool/data mounted. The user runs `zfs receive -u rpool/backup`, so it has canmount=on, isn't mounted, and has no /rpool/backup directory. `coverage::zfs` adds it as an `Unmounted` entry. The entries sort as /rpool, /rpool/ROOT, /rpool/backup, /rpool/data. /rpool is staged for `backup`, `data` is copied, and rpool/data is bound on the copy. The run then ends with `Failed tree: /rpool/data: its own metadata can't be put on its stage in the tree: mode 0755: Read-only file system`. Setup never builds the tree, so it passes, and every later run fails. If the mounted sibling sorts first and holds a file, the refusal wrongly says that /rpool holds more than empty directories `on its own file system`.

**Fix:** In `new_stage`, keep a held O_PATH descriptor of each directory made in the tmpfs (in `Staged::dirs`), taken before anything is bound on it. In `finish_stages`, apply its metadata through `/proc/self/fd/N/.` of that descriptor, which stays under a later mount, as is already done for the directory under the tmpfs. For case 2, decide on stages right after the parent entry is bound: look through the later plan entries for missing directories below it, and stage then, before any sibling is bound. Add a boxed test with a missing mount point between two that exist in the same directory.

**What the second check found:** Traced. new_stage mounts a tmpfs over the parent and makes its subdirectories again. A later entry is bound read-only on one of them. finish_stages then calls put_meta on /proc/self/fd/N/<dir>, a path walk that crosses into that bind. rootmeta::apply always calls chmod, which gives EROFS on a read-only mount, so report.failed isn't empty and the build fails. coverage::zfs really adds a canmount=on dataset that isn't mounted as an Unmounted entry, and its mount-point directory is missing after `zfs receive -u`. Case 2 is right as well: skeleton's hold() crosses into a sibling that is already bound, and a file there gives a false tree_stage refusal. No test binds onto a copied directory, and the design text doesn't mention the case. It fails loudly, needs an unusual ZFS state, and mounting the dataset gets round it. Older. Not run.

**Correction to the fix (this one counts):** ok. Holding an O_PATH descriptor of each copied directory, taken before anything is bound on it, and applying the metadata through `/proc/self/fd/N/.` stays under the later mount, as is done for the staged directory now. Drop these descriptors in release() with the stages, or they keep the tmpfs alive. For case 2, staging before any sibling is bound is right, since a stage made later also hides the siblings' binds.


#### 46. Mount paths chosen by ordinary users reach root's terminal and log with control characters

`backup/src/tree/sources.rs:373` · security · older than the rewrite · review id 05-2

**State:** fixed in batch 5, commit 4d47e04db.

**Problem:** `select` puts a source's path and source name in its lines as they are, and `others.rs` line 305 does the same with `m.target` and `m.source`. `path_ok` refuses only NUL. The mount table's `\012` escapes were undone before, and the kernel doesn't escape ESC at all. The lines go through `Report::note` and `say`, which split at newlines and write the rest unfiltered to standard error and the log.

**Why it matters:** A local user without privileges can mount a FUSE file system (sshfs, for example) on a directory whose name holds ESC sequences or a newline. FUSE types other than the few in `PSEUDO` count as layout mounts, so the dump lists it as a source without a device. Each run then prints `PATH (fuse.sshfs ...) isn't on the recorded disks: not in the backup`. The escape sequence acts on root's terminal, and also when the log is shown later. A newline makes a forged line that starts with `bko-backup: ` and has its own time stamp in the log, such as a false success message.

**Fix:** Escape control characters in one place, before the text is split into lines. The simplest is a helper `shown_path(&str)` that applies `char::escape_default` to control characters, used for every path, source and label that `tree/` formats (sources.rs `select`, others.rs `check` and `disk_shown`, mod.rs `drop_left_out`, coverage.rs, build.rs). As a second guard, let `Report::say` replace the control characters other than newline in each line. bko-rescue (`no_controls`) and drive.rs already treat such text as unsafe.

**What the second check found:** Traced. FUSE types other than the few in PSEUDO are layout mounts, and report/sources.rs backup_sources lists every layout mount, with device None for FUSE. on_recorded is then false, and select says the path and source as they are. mountinfo escapes only space, tab, newline and backslash, and unescape undoes those, so ESC and newlines get through. Report::say splits at newlines and gives each piece the `bko-backup: ` prefix and a time stamp, so an unprivileged user with a FUSE mount can forge log lines or send escape codes to root's terminal. Nothing filters it on the way. One detail is wrong: others.rs isn't a path for FUSE mounts, as judge() returns when there are no devices. That part only concerns block-device mounts. Harm is limited to misleading text. Older.

**Correction to the fix (this one counts):** ok. The escaping must be done where the path is put into the line, before Report::say splits it: filtering in say alone wouldn't stop a forged line made with a newline. The lines are also kept for the result, so escaping at the source covers that too.


### bko-mondo

#### 47. After the disks are erased, `unpack` refuses a layout with a fstab btrfs line whose place wasn't mounted

`mondo/src/layout/btrfs.rs:2407` · correctness · older than the rewrite · review id 31-1

**State:** fixed in batch 5, commit 460e17735. A place that a later mount hid during the backup still stops `unpack`: see the last list.

**Problem:** `passed_over` (and `idle`, line 1201) treat only `noauto` lines as ones that `load` leaves unmounted. bko-holt's rule changed in 0ecb62246: `unmounted_kind` in holt/src/load/unlisted.rs now also leaves out a line WITHOUT `noauto` when neither `storage.mounts` nor `backup_sources` has its place. The function that the comments name, `noauto_unmounted_kind`, no longer exists. mondo still writes such layouts: `by_hand` puts the place in `unheld`, so `not_shown` (line 2353) adds no mounts row and `sources` leaves it out.

**Why it matters:** Input: fstab has `/` and `/data btrfs subvol=@x` (no `noauto`). During the backup /data was not mounted, and @x was mounted by hand at /mnt/x. This is the module's own test machine `not-mounted` (line 3493). The layout then has `backup_sources` for / and /mnt/x, and nothing for /data. `load` erases the disks and mounts only / and /mnt/x. `bko-mondo unpack --layout` calls `is_mounted`. `left_out` is false for /data because the line lacks `noauto`, so it stops with "isn't mounted" (exit 3). The disks are already erased and nothing is restored until somebody mounts /data by hand. `not_mounted` and `Plan::way` also count /data as mounted, so a subvolume mounted by hand below it can be called `Through(/data)` although `load` never mounts /data. The one test that compares with bko-holt's real plans (chance.rs line 863) is `#[ignore]`, so the drift isn't seen.

**Fix:** Smallest fix: in `by_hand`, also put an `unheld` line without `noauto` into `forced`. `not_shown` then writes its `storage.mounts` row, and `load` mounts it as this module expects. The other way is to make `passed_over` and `idle` follow today's `unmounted_kind` and `needs_line`, including the places that the boot needs. In both cases plan the `not-mounted` and `in-one-not-mounted` machines with bko-holt in a test that isn't ignored.

**What the second check found:** Traced by reading, not run. On the module's own machine `not-mounted`, by_hand puts /data in `unheld`, so `not_shown` writes no storage.mounts row and `sources` leaves /data out. In bko-holt, `unmounted_kind` then finds backup_sources, was_mounted false, no /boot place, and needs_line false (`/` is a source with `from`). It returns Some(false), and is_unmounted_line passes the line over. In mondo, `passed_over` returns false because the line has no `noauto`, so unpack::is_mounted stops with "isn't mounted". By mondo-guided.md step 13 the disk is already erased then. The only test against real plans is `#[ignore]`. Severity lowered: it needs a fstab btrfs line that wasn't mounted, and the same subvolume (or one inside it) mounted by hand elsewhere. In other cases `not_shown` does write the row. The stop is loud, comes before any file is written, loses nothing from the backup, and goes away once /data is mounted by hand.

**Correction to the fix (this one counts):** The small fix is right. A row in storage.mounts makes `was_mounted` true, so `load` mounts /data. /data stays out of `held` in both programs, so /mnt/x is still mounted as well. Add to `forced` only where the line lacks `noauto` (one with x-systemd.automount does no harm). Extend the comment on `forced`, correct mondo-layout.md ("With such a list load also passes over...") and mondo-unpack.md, and add a test that isn't ignored.


#### 48. An F2FS with only nocompress_extension= in fstab gets a feature list that mkfs.f2fs refuses

`mondo/src/layout/mkfs.rs:297` · edge-case · older than the rewrite · review id 33-1

**State:** fixed in batch 5, commit 460e17735.

**Problem:** The row ("nocompress_extension", ["compression"]) adds the feature `compression` without `extra_attr`. The comment relies on `mount` always listing `compress_algorithm` beside it, which would add the other one. But `asked` also reads the options in fstab, where nothing guarantees a second option. The design says that each of these features comes "with `extra_attr`" (docs/design/mondo-layout.md, line 1008).

**Why it matters:** Input: an F2FS whose fstab line has `nocompress_extension=txt` and no `compress_...` option, with the log missing or with `mount` showing no compression (the kernel ignores the option on a file system without the feature). The layout then has features = ["compression"], and bko-holt runs `mkfs.f2fs -O compression`. mkfs.f2fs 1.16.0 prints "compression feature should always be enabled with extra attr feature" and exits with 1. That happens after the disk was erased, so the restore stops halfway. `verify::f2fs` doesn't check this dependency, so the self-check passes the layout. The option alone is unusual, so this is rare.

**Fix:** Change the row to ("nocompress_extension", &["compression", "extra_attr"]) and drop the comment above it. Correct the expected value in the test `an_f2fs_is_made_with_what_its_options_need`. In verify.rs, let `f2fs()` refuse compression, project_quota, inode_checksum, flexible_inline_xattr and inode_crtime without extra_attr, as `NEEDS` does for ext and XFS.

**What the second check found:** The row gives `compression` alone, and `asked` also reads fstab, where nothing brings a second option. The test pins "compression" alone for mount "rw" with fstab nocompress_extension=txt, so the layout really is made so. verify::f2fs checks only known names, and bko-holt passes the list to `mkfs.f2fs -O` unchanged. mkfs.f2fs refuses compression without extra_attr (from my knowledge of its source; not run). So `load` fails in the format stage, after the disk is erased. The design says each such feature comes with extra_attr. It is very rare: the option means nothing without another compress option or on a file system without the feature.

**Correction to the fix (this one counts):** ok. The case in `an_f2fs_is_made_with_what_its_options_need` becomes "compression extra_attr".


### bko-rescue

#### 49. A filesystem chosen in Advanced makes Disks refuse every smaller disk, and stops it offering to grow

`rescue/src/app/disks.rs:573` · correctness · older than the rewrite · review id 36-1

**State:** fixed in batch 5, commit a982ad791.

**Problem:** full_load puts the Advanced choice (`--reformat MOUNT=TYPE`) into every plan, including the overview's plan and fit_refusal's second plan. bko-holt edits the layout for --reformat before it works out any size. The edited filesystem entry (holt/src/load/reformat.rs `content`) has no size_bytes, blocks or block_size, so fit.rs `resize_fs` refuses it with "the dump doesn't give the size of the ext4 on DEV". map_to is meant to drop the Advanced choice when a fit is agreed, but the user can never get as far as agreeing one.

**Why it matters:** The largest partition is `/` on btrfs. The user maps the old disk, opens Review > Advanced and picks ext4 for `/`, then goes back to Disks to use a disk 5 % smaller. The row now says "too small: / can't be made smaller here" and can't be chosen, although the shrink works without the Advanced choice. On a bigger disk the grow offer is gone too. Nothing on the screen says that the Advanced choice is the cause.

**Fix:** Clear `l.reformat` in overview_plan (line 573) and in fit_refusal (line 1069), so the size verdicts are those of the layout as backed up. Keep it in check_targets and review_load. map_to already clears self.reformat when a fit is taken. Add a test that sets app.reformat and checks that neither plan's arguments hold --reformat.

**What the second check found:** Traced. full_load adds self.reformat to overview_plan. bko-holt edits the layout before everything else (load/mod.rs 1322-1327), and reformat.rs `content` writes no size_bytes, blocks or total_bytes. jsonout's verdict() works from that edited layout. resize_content -> resize_fs then finds size 0 and refuses with "the dump doesn't give the size of the ext4 on DEV", so the verdict is cant_resize for a smaller disk, and grow is refused for a bigger one. The row is blocked. map_to clears reformat only once a fit is agreed, which can't be reached. rescue-tui.md says "a fit agreed later drops the choice", so this contradicts the design. It happens only when the largest partition is the one reformatted and the user returns from Review to Disks. No data is at risk, and undoing Advanced helps, but nothing tells the user so.

**Correction to the fix (this one counts):** ok: clear l.reformat in overview_plan and in fit_refusal; keep it in check_targets and Review. In fit_refusal it also removes bko-holt's "--reformat and --fit don't go together" problem from that plan. It would help to tell the user that the Advanced choice is dropped when a fit is taken; today map_to does that silently.


#### 50. Backups made under another host name are hidden from the Snapshot screen without a word

`rescue/src/app/mod.rs:2290` · edge-case · older than the rewrite · review id 36-2

**State:** fixed in batch 5, commit a982ad791.

**Problem:** For a machine chosen on the stick, the list keeps only snapshots whose hostname equals the one in the stick's system.json. bko-backup keeps one repository per machine and passes the current host name as `--host`, so a renamed machine has snapshots under two names in its own repository. The rest are dropped, and nothing says so. The first one left is still tagged "newest".

**Why it matters:** A machine is renamed from `old` to `new`, and its backups run while the rescue stick isn't plugged in, so the stick still says `old`. bko-rescue then lists only the backups from before the rename and marks the last of them "newest". The user restores an outdated backup, although newer ones are in the repository. If the stick was updated after the rename, all the older backups are missing instead.

**Fix:** When a machine is chosen on the stick (its repository is its own, and its ID was checked in `open`), don't filter by host name, as is already done for a store's machine. If shared repositories must stay supported, keep the filter but add a line under the list with the number and host names of the backups not shown, and tag "newest" only when no hidden backup is newer.

**What the second check found:** snapshot() filters by the stick's hostname for a machine chosen on the stick, and nothing counts or names what was dropped. The first one left is tagged "newest". bko-backup passes the dump's current host name (host_of), and one repository per machine is the design. bko-backup.md itself treats a host name change as possible and has its own `stick` command take snapshots of "any host name: one repository per machine". After a rename with the stick not plugged in, the newer backups are hidden and an old one is called newest. The host name filter is documented (rescue-screens.md, rescue-tui.md 1922), but this effect isn't mentioned anywhere. Limits: a rename is rare, the date of each backup is shown, and nothing is lost from the repository.

**Correction to the fix (this one counts):** Correct it in one point: drop the filter only when the stick's repository_id was there and matched (IdCheck::Matches). With NoneKept the repository was not checked and may be a shared one, so keep the filter there. In every case where the filter stays, add a line with the number and host names of the backups not shown, and don't tag "newest" when a hidden one is newer. If names are mixed in the list, show each row's host name where it differs. Amend rescue-screens.md and rescue-tui.md.


#### 51. If the plan made after the secrets are wiped keeps failing, the Restore screen loops and never ends

`rescue/src/app/restore.rs:1151` · edge-case · older than the rewrite · review id flow-rescue-2, 37-2

**State:** fixed on the branch feat/snapshots, commit 6e68a203c, not on this branch; it comes with that branch's merge.

**Problem:** replan_after_wipe turns Back on the 'couldn't plan' screen into Go::Stay while the restore has no `end` and no run. restore_screen then calls replan_after_wipe again at once, and the same screen returns. Back from the passphrase screen that keys_again opens loops in the same way.

**Why it matters:** Go on runs its stages one by one. After the boot stage's keys_done, close needs a new plan. If that plan fails each time (for example a failing disk makes the probe exceed the 300 s limit, or bko-holt answers with an error), Try again and Back both lead to the same screen. The user never reaches Failure or Done, so close isn't run, the restore log isn't saved (restore_ended isn't called), and no Power off or Restart is offered. Only Shell is left. try_again and no_entry use the same Back-to-Stay rule safely, because their restore already has an end and Stay shows Failure.

**Fix:** In replan_after_wipe, when plan_run gives Err(Go::Back), end the restore as failed instead of returning Stay: set End::Failed with stage `close` and a code such as plan_failed, call restore_ended(), and return None, so that restore_screen shows Failure with Try again, Report and Power off. Do the same when the user comes back from keys_again's passphrase screen without typing the key.

**What the second check found:** Traced. In replan_after_wipe the restore has no `end` and no `run`. Go::Back from plan_failed becomes Go::Stay, restore_screen returns it, and steps() calls restore_screen again, which plans again at once. Try again also gives Stay. The passphrase screen that keys_again opens loops too: Back pops to Restore, key_retry is taken with the key still missing, and the replan asks again. try_again and no_entry are safe because their restore has an `end`. Only Shell, Report and Raw output are left, and the failure or close screen is never reached. It needs a Go on run whose plan fails every time, or a passphrase the user can't give.

**Correction to the fix (this one counts):** Incomplete. disks_moved, which replan_after_wipe also calls, has back: Some(Go::Stay), so its Back loops in the same way. End the restore as failed for that Back too, for plan_run's Err(Go::Back), and for a return from keys_again without the key. Keep Go::Stay from plan_run (Try again) as a retry. Use end_with(End::Failed{..}), which sets the time taken and calls restore_ended().


#### 52. Done never says that the next start asks for the passphrase the user chose

`rescue/src/app/restore.rs:1805` · correctness · older than the rewrite · review id 37-1

**State:** fixed in batch 5, commit a982ad791.

**Problem:** done() adds DONE_PASSPHRASE ("At the next start, type the passphrase you chose for the disks.") only if self.keys isn't empty. keys_wiped_now (line 1640) clears self.keys as soon as the run's keys_done event is read. bko-holt sends that event in every committed boot stage. So by the time Done is drawn, the list is always empty.

**Why it matters:** Restore a machine with encrypted disks using the current bko-holt. The boot stage sends keys_done, self.keys.clear() runs, and Done omits the line that rescue-screens.md 10a shows. The user may have chosen a new passphrase and isn't told that the restored system asks for it. The unit test and golden screens pass only because their fixture (testvm/rescue/scenarios/app-rec-restore) has no keys_done event.

**Fix:** Don't use self.keys as the evidence. Add a flag such as `passphrase_typed`: set it where passphrase() pushes to self.keys, leave it alone in keys_wiped_now and forget_secrets, and clear it in forget_disks. Test that flag in done(). Add keys_done to the app-rec-restore fixture, or check the sentence in the app-rec-wiped test.

**What the second check found:** I traced it. Every boot stage has the wipe command, and exec.rs 2807 sends keys_done after it. run_ended (1557) and the follow loop (1345) then call keys_wiped_now, which clears self.keys before done() tests it at 1805. So no encrypted restore with today's bko-holt shows the line that rescue-screens.md 10a draws. The unit test and app-test.py line 900 pass only because the app-rec-restore events hold no keys_done. The harm is limited to a missing reminder: Review has already said that the disks open with the passphrase chosen.

**Correction to the fix (this one counts):** The idea is right, but set the flag at the wipe, not in passphrase(). review.rs line 301 drops keys whose group is no longer in the plan, so a flag set when a passphrase is typed can go stale. In keys_wiped_now, before self.keys.clear(), do `self.keys_used |= !self.keys.is_empty()` (a field of App, so it survives Try again). In done(), test `self.keys_used || !self.keys.is_empty()`. Clear it in forget_disks. Add keys_done to the app-rec-restore events, or check the sentence in the app-rec-wiped test.


## Low

### bko-holt

#### 53. A failed write in a D9 sweep worker makes the test hang for ever instead of failing

`holt/src/d9.rs:1448` · correctness · older than the rewrite · review id 07-3

**State:** fixed in batch 5, commit e7ac9919e.

**Problem:** The watchdog thread loops until `done` is set, and `done` is set only after every worker was joined with `h.join().unwrap()`. If a worker panics outside a guarded parser call, that unwrap panics in the scope's closure before `done.store(true)`. std::thread::scope then waits for all its threads, and the watchdog never ends. The worker's own panic isn't printed either, because IN_D9 is set on that thread and the hook only stores it.

**Why it matters:** Input: the temporary directory fills up during the sweep, so one of the file writes in sweep_dev (create, set_len, write_all_at, all with unwrap) fails with ENOSPC. `cargo test` then hangs with no message until someone kills it. The watchdog doesn't help: it only looks at calls that are running, and `since` is 0.

**Fix:** Set `done` whatever happens: collect the join results first (`let r: Vec<_> = workers.into_iter().map(|h| h.join()).collect();`), then `done.store(true, ...)`, then resume_unwind the first Err. Also print the worker's LAST_PANIC when it ends that way, for example by a catch_unwind around the worker's loop.

**What the second check found:** Traced. The unwraps on file writes in sweep_dev are outside Worker::call's catch_unwind. When one panics, h.join().unwrap() panics in the scope's closure before done.store(true). std::thread::scope then waits for the watchdog, which loops on `done` for ever; `since` is 0 outside a parser call, so it never aborts. The hook only stores the worker's panic because IN_D9 is set. d9.rs is unchanged since c756c90c0. It is test code only, and needs a failing write.

**Correction to the fix (this one counts):** Ok, but a small drop guard that sets `done` when the scope's closure ends in any way is simpler. It also covers the `.unwrap()` on spawn_scoped, which would hang in the same way if a thread can't be started. Print the worker's LAST_PANIC as proposed, or the failure has no cause shown.


#### 54. A directory deleted while a live EasyOS dump runs makes the whole dump refused

`holt/src/easyos.rs:724` · edge-case · older than the rewrite · review id 07-1

**State:** fixed in batch 5, commit e7ac9919e.

**Problem:** fscrypt_dirs lists every directory of the working partition first and visits each one later. A directory that is gone by the time it is visited gives Ok(None) from dir_flags (NotFound is allowed there). Then subdirs' read_dir fails with NotFound, and that error goes into `unread`. check_fscrypt turns any `unread` entry into an FSCRYPT refusal. The comment in subdirs says that one that can't be looked at any more is gone, but that rule covers only the short gap between readdir and lstat, not the much longer wait in `todo`.

**Why it matters:** Live EasyOS writes its session straight to this partition (.session/session1 is the overlay's upper). Example: a browser removes a cache or temporary directory under .session/session1/root after its parent was listed and before the walk reaches it. The dump then fails with "whether the working partition's ... has an fscrypt policy couldn't be read (... No such file or directory)", although nothing is encrypted. The walk covers the whole partition, so the gap can be long. Running the dump again may or may not work.

**Fix:** In fscrypt_dirs, when subdirs fails with ErrorKind::NotFound for a directory other than the top (`rel` not empty), skip it as gone and don't add it to `unread`. Keep every other error as unread. Do this together with the non-UTF-8 fix below, or a directory with such a name would be skipped unchecked. Change the unit test fscrypt_folders, which now expects "gone (No" among the unread ones.

**What the second check found:** Traced. fscrypt_dirs lists a directory's children into `todo` and visits them later. For one deleted in between, dir_flags gives Ok(None) (NotFound), subdirs' read_dir fails with NotFound, and that error goes into `unread`. check_fscrypt then makes an FSCRYPT refusal, and lib.rs:231 fails the whole dump. The c756c90c0 version does the same. easyos.md item 6 refuses 'flags or entries that can't be read (unknown is not no)', but a directory that is gone is not unknown, and the comment in subdirs already treats a vanished one as gone. I lowered the severity: a directory must vanish within one metadata walk, nothing wrong is written, and running the dump again normally works.

**Correction to the fix (this one counts):** Mostly ok. Skip only ErrorKind::NotFound, only when `rel` is not empty, and only together with 07-2 (otherwise directories with non-UTF-8 names would be passed unchecked). subdirs already returns the io::Error, so its kind can be tested in fscrypt_dirs. Update the unit test fscrypt_folders, which expects 'gone (No...', and add a sentence to easyos.md item 6.


#### 55. A refused plan reads every container head again for each target disk

`holt/src/load/anew.rs:819` · performance · older than the rewrite · review id 09-1

**State:** fixed in batch 5, commit 7af114bd1.

**Problem:** `problems` calls `stuck(...)` inside its loop over the targets. `stuck` calls `older`, which calls `known` and then `looked_at` for all assemble and format places of ALL targets. Each place is read with O_DIRECT: 8 MiB for a file system, 48 MiB for a container (`CONTAINER_HEAD`), and a mirror's half on top. The answer depends only on `p.stage`, not on the target, so each round after the first reads the same data for the same result.

**Why it matters:** State: this session's partition stage ran over used disks (so the marks have `older` lines), somebody then assembled, formatted and restored by hand on an array of 12 disks, and runs `--through close` without --erase. Every target is refused, and `stuck` runs 12 times over 12 members: about 12 x 12 x 48 MiB = 7 GiB of uncached reads before the refusal is printed. That is most of a minute on hard disks, and it grows with the square of the number of disks. The message is right; only the wait is wrong.

**Fix:** Compute the parts that don't depend on the target once, before `for (src, d, t) in targets`: for example a `std::cell::OnceCell` that holds `older(...)`'s result, and one for the `there is no file system on NODE` look. Pass these to `stuck`, so that it reads the disks at most once for each call of `problems`.

**What the second check found:** Traced. `problems` calls stuck(...) in its loop over the targets. With no `unfinished` stage and with OLDER or HELD lines in the marks, stuck calls older, which runs looked_at over every assemble and format place of all targets. Each one is read with O_DIRECT, 48 MiB for a container. The arguments that decide the result don't change with the target, apart from `p.stage`. A file system on an array counts as on each of its disks, so every target reaches stuck. The old code called its `stuck` closure in the same loop. It only happens on the way to a refusal, and only the wait is affected, so low is right. The estimate of about 7 GiB for 12 members holds for that rare case.

**Correction to the fix (this one counts):** ok. A OnceCell for older(...)'s result, and one for the 'no file system on NODE' look, filled only when first needed, keep the order of the answers: `stopped` first, then older, then the look for Stage::Format only. Don't compute them before the loop unconditionally, or runs that are not refused would pay for the reads.


#### 56. About 6,100 lines `// autorewritten` or `// autoreviewed: original kept` stand in the code, explained nowhere

`holt/src/load/commands.rs:296` · readability · came with the rewrite · review id flow-holt-6, 01-4, 03-8, 04-5 and more

**Problem:** Most function bodies in holt/src begin with one of these two markers. They say how the text came about, not what the code does. No document, module comment or CLAUDE.md says what they mean or whether a later change should keep them; the only other uses are in test patches (testvm/og2/plants/*.diff), which have them as context lines.

**Why it matters:** A maintainer can't tell if `original kept` is a warning not to touch the function, or if the marker must go when the function is changed. After the first normal change it is untrue, and it takes the place where the reader looks for the reason of the code.

**Fix:** Remove the markers in one commit and make the two or three plant patches again; the commits of the rewrite have the record. If a tool needs them, say so in one place and name the tool.

**What the second check found:** Counted 5,926 `// autorewritten` and 173 `// autoreviewed: original kept` in holt/src (6,099). No document, CLAUDE.md or module comment explains them. The only explanation is the message of commit f354d1f76: a rewrite is in the source, or rewrites were compared and the original stayed, and 'random draws of functions to rewrite skip both'. So they are bookkeeping for the rewriting process, not information for a reader.

**Correction to the fix (this one counts):** Right, with two additions. Ask the user first whether more rewriting rounds are planned, as the draws use the markers to skip functions. Do all programs in one commit (this is the same matter as flow-mondo-3): backup/ and rescue/ have them too, as does testvm/realworld/backshot1/bs1-manifest. The three patches in testvm/og2/plants and the testvm/test2 tests that contain the text need checking.


#### 57. Two comments send the reader to functions that the rewrite removed

`holt/src/load/commands/atimes.rs:22` · comment · came with the rewrite · review id 09-2

**Problem:** The long comment on `atimes_cmd_in` says that the apart lists are made by `atimes_apart`. No such function exists any more: it became `struct Apart` with `Apart::all`. In the same way, holt/src/load/commands.rs line 442 explains the field `grub_efi_written` by `lost_esp_entry`, which is now `lost_esp_target` and `is_on_lost_esp` in commands/efientries.rs. The `atimes_cmd_in` comment and that of `Builder::atimes` also list the systems with a `RUN_KEEP` directory without EasyOS (and, in the first one, without Puppy), though the code has both.

**Why it matters:** These comments are the only description of the order of reads and of who uses the field. A maintainer who searches for the names finds nothing, and one who goes by the list of systems would miss EasyOS's T/run/easyos when changing what is pruned.

**Fix:** In atimes.rs line 22 write `Apart` for `atimes_apart`; add Puppy (run/puppy) and EasyOS (run/easyos) to the `RUN_KEEP` paragraph, and EasyOS to the comment on `Builder::atimes`. In commands.rs line 442 write `lost_esp_target`, `is_on_lost_esp` for `lost_esp_entry`.

**What the second check found:** Checked by grep. `atimes_apart` is only in the comment at atimes.rs:22, and in holt/src `lost_esp_entry` is only in the comment at commands.rs:442. Both were functions in c756c90c0's commands.rs (lines 14473 and 19702). The code now has `struct Apart` with `Apart::all`, and `lost_esp_target` and `is_on_lost_esp` in efientries.rs. The lists of systems are incomplete as well: Builder::atimes has arms for puppy and easyos, but the atimes_cmd_in comment names neither and the Builder::atimes comment lacks EasyOS. Those gaps in the lists are older than the rewrite.

**Correction to the fix (this one counts):** ok (`Apart::all` is the more exact name for atimes.rs line 22).


#### 58. Close misses the target's mounts in other namespaces when --target has a space, a double slash or a symbolic link

`holt/src/load/commands/close.rs:36` · edge-case · older than the rewrite · review id 10-2

**Problem:** unmount_elsewhere compares the target as the user typed it with the paths in /proc/PID/mountinfo. The kernel writes those paths resolved, and with a space as `\040`, a tab as `\011` and a backslash as `\134`. The second form of the script (`t='...'`, `grep -Fq -- "$t"`, awk with ENVIRON) exists for names that need quoting, but it never encodes them, so for a name with a space it can never match. `--target` is only checked for a leading `/` and stripped of end slashes.

**Why it matters:** With `--target '/mnt/my disk'`, `--target /mnt//x`, or a target reached through a symbolic link, the script finds nothing and ends with 0. The copies of the mounts that udevd or logind hold in their own namespaces stay, and the next steps (`zpool export`, `cryptsetup close`, `vgchange -an`) fail as busy, with nothing that points to the cause. umounttree.rs was already fixed for the double slash and the link (`leads_to`), but this script wasn't. Even a match would then pass the `\040` form to umount, which wants the real name.

**Fix:** Resolve the target once before the script is built (reuse umounttree.rs `leads_to`), encode it as mountinfo does for the grep and awk comparisons, and decode each found mount point before it goes to `umount`. Or move the job into bko-holt itself beside umount-tree, whose parse_mountinfo already decodes names. Add a case with a space to `close_namespaces_survive_a_process_gone`: its fake mountinfo should have `\040`.

**What the second check found:** Traced. --target is checked only for a leading / and has its end slashes cut; nothing resolves it. The script compares that text with field 5 of mountinfo, which the kernel writes resolved and with \040 for a space. grep then finds nothing, each process is skipped, and the step ends with 0. umounttree.rs was fixed for the double slash and the link, and this script was not. The test covers only plain names and one with a dot. The effect is a busy pool or container at close, for an unusual --target only; the data is already restored.

**Correction to the fix (this one counts):** ok. Moving the job into bko-holt beside umount-tree is the sounder choice, as parse_mountinfo decodes names and leads_to resolves them. If the script stays, resolve the target when close runs, or accept that leads_to keeps the parts that don't exist yet at plan time.


#### 59. ds_props takes a flag for the pool's root dataset that it never uses

`holt/src/load/commands/datasets.rs:167` · readability · older than the rewrite · review id 10-3

**Problem:** `ds_props(&mut self, ds, _root: bool)` ignores its second argument. pool.rs passes true, make_dataset passes false, and the test helper passes `is_pool`, so the calls read as if root datasets were treated differently.

**Why it matters:** A maintainer who changes how a pool's own dataset is made will expect that flag to do something, for example to filter properties that `zpool create -O` can't take, and may rely on it. The test helper's parameter gives the same false impression that both cases are covered.

**Fix:** Remove the parameter from ds_props, from its callers in pool.rs:381 and datasets.rs:498, and from the helper in tests/datasets.rs:220.

**What the second check found:** ds_props(&mut self, ds, _root: bool) never uses the flag. Its three callers are pool.rs:381 (true), datasets.rs:498 (false) and the test helper at tests/datasets.rs:220 (is_pool). The underscore hints that it is unused, but only at the definition, not at the calls.


#### 60. The comment on EFI_UBUNTU_IDS begins 'Of those', but the list it means is now in another file

`holt/src/load/commands/efidirs.rs:10` · comment · came with the rewrite · review id 10-4

**Problem:** The comment says 'Of those, the ones that install their loader in EFI/ubuntu'. 'Those' were the IDs in DEBIAN_GRUB_IDS and UBUNTU_GRUB_IDS. When commands.rs was split, those two lists went to grub.rs and this constant went to efidirs.rs, where it is the first item and refers to nothing.

**Why it matters:** Someone who adds a derivative of Ubuntu can't tell from here that the ID must also be in grub.rs's lists. With it only in EFI_UBUNTU_IDS, `grub_install_is_ubuntus` is false for a dump without a GRUB package version, and EFI/ubuntu can then count as another system's directory (`others_vendor_dir`).

**Fix:** Name the list: 'Of the systems in grub.rs's UBUNTU_GRUB_IDS, the ones that install their loader in EFI/ubuntu ...', and say that a new ID belongs in both.

**What the second check found:** The comment is on the first item of efidirs.rs and begins 'Of those', with nothing before it. The lists it means are in grub.rs. Commit 21d419809, which split commands.rs, moved it there. The use in grub_install_is_ubuntus and others_vendor_dir is as the finding says.


#### 61. Messages for an OpenRC dmcrypt container name crypttab, which that system may not have

`holt/src/load/commands/luks.rs:802` · correctness · older than the rewrite · review id 11-6

**Problem:** `crypttab_entry` also returns entries from /etc/conf.d/dmcrypt, and `tab_called` exists to name the right file. It is used in `lost_passphrase_note` and `luks_slots`, but not in `ask_for_keys` (lines 802 and 818), `add_passphrase` (line 1045), or keys.rs's `needs_key_file` and `needs_key_file_link` (keys.rs 32 and 44).

**Why it matters:** On Gentoo with OpenRC, a container whose dmcrypt `key=` is on another device is refused with "crypttab's key ... isn't a file the restore brings back". The user looks in /etc/crypttab, which is empty or absent, while the next note about the same container names /etc/conf.d/dmcrypt.

**Fix:** Pass `self.tab_called(ct)` to these texts: give `needs_key_file` and `needs_key_file_link` a parameter for the file's name, and use it in the messages of `ask_for_keys` and `add_passphrase`. `replaces_temp_key` in keys.rs needs the same name from `dmcrypt_entry`, so that both stages give one text (`problem_once_coded` compares the text).

**What the second check found:** crypttab_entry also returns OpenRC's dmcrypt entries, and tab_called exists to name the right file. lost_passphrase_note and luks_slots use it. ask_for_keys, add_passphrase, needs_key_file and needs_key_file_link write 'crypttab' in every case. The refusal still names the container and the option to give, so the harm is small.

**Correction to the fix (this one counts):** ok. Both callers of needs_key_file and needs_key_file_link (luks.rs and keys.rs replaces_temp_key) must pass the same name, or the problem is listed twice. crypttab_entry also returns ugrd's containers, which tab_called calls crypttab too: name that file as well.


#### 62. An ext line with errors=panic in fstab still panics the rescue system on a disk error

`holt/src/load/commands/mount.rs:868` · edge-case · older than the rewrite · review id 11-5

**Problem:** `restore_only_option` adds `errors=remount-ro` when the superblock says panic, so that a failing target fails the stage and doesn't panic the rescue system. It does so only when fstab names no `errors=`. When fstab itself says `errors=panic`, that option is passed on unchanged.

**Why it matters:** Source fstab: `/dev/vda2 / ext4 errors=panic 0 1`. The mount stage mounts the target with `errors=panic`. One write error or inconsistency on the target during the restore then panics the rescue kernel, which is just what the code above it is there to prevent. The run and its messages are lost.

**Fix:** Test the option in force: where fstab's last `errors=` is `panic`, replace it with `errors=remount-ro` for the restore, with the same reason text. Keep the present rule where fstab names none and the superblock says panic. The restored fstab and superblock stay the source's.

**What the second check found:** restore_only_option adds errors=remount-ro only when no errors= is among the options, so fstab's own errors=panic goes to the restore's mount. The code's comment states the condition ('whose fstab names no errors=') but gives no reason for leaving out an explicit panic, and ledger row cmds-8 is about the superblock only. It needs both that option and a disk error during the restore.

**Correction to the fix (this one counts):** ok. For ext the last errors= wins and with_option adds at the end, so adding errors=remount-ro whenever the option in force is panic is enough. FAT also takes errors=panic and could get the same.


#### 63. A SIGTERM or SIGHUP during a snapshot's clean-up step is swallowed, and the text-mode restore runs on

`holt/src/load/exec.rs:2704` · edge-case · older than the rewrite · review id 13-1

**Problem:** The restore stage runs three clean-up steps through `step(...)`: the owed undo (line 2704), the FREE step (line 2758) and the DROP step (line 2777). Each treats any error as a clean-up that failed. In text mode a signal that arrives during such a step comes back as the error "stopped by SIGTERM" (`term_stop`), and nothing looks at `term_taken()` there. The code records the failed clean-up and starts the next command. Under --json a stop asked for during the undo or FREE step is also only seen after one more command has been started.

**Why it matters:** State: a btrfs snapshot failed earlier, and its undo is deleting or moving it (this can take minutes). The operator sends SIGTERM to bko-holt, or the SSH session hangs up. The undo is ended and `late.undone` files "stopped by SIGTERM" as the reason that the snapshot stays. Then `step(c, ...)` runs. `term_begin` sets the state back to 1, so the pending signal is not passed on to that command. If that command and the later ones succeed, the `Ok` branch never checks `term_taken()`: load goes on through the restore, boot and close stages although it was told to stop. The log then also gives a wrong reason for the snapshot. A second signal does work.

**Fix:** After each of the three `step` calls, ask whether a stop came: `ev.stop_asked() || crate::sys::term_taken().is_some()`. If so, don't start `c` or the next command. Leave the way the loop's own stop does: `nothing_copied` if needed, then `part_way`, then `die_of(sig)` in text mode or `stopped(...)` under --json. The existing `is_stopped` closure can be split so that it also works without a StepFail. Add a test with a stand-in step that sets the signal during the undo.

**What the second check found:** Traced. In text mode a signal during a step is only recorded. term_stop then returns Err("stopped by SIGTERM"). The undo's error goes to late.undone, the FREE step's to a status, and the DROP step's is dropped. None of the three asks term_taken(). The next step() calls term_begin(), which sets TERM_STATE back to 1, so the old signal is not passed on. The loop's top asks only ev.stop_asked(), which is for --json, and the Ok branch asks nothing. So the run goes on if every later command succeeds. If a later command fails, the run does die of the old signal. Under --json only one extra command is started before the stop is seen. It stays low: it needs a failed btrfs snapshot and a signal within its clean-up step, a second signal works, and nothing is written outside the target.

**Correction to the fix (this one counts):** Right idea, but leaving directly after the undo or FREE step would skip the cmd_done event for a `cmd` event already sent. Simpler: when a stop came during the undo, don't run `c`; set `ran = Err(StepFail { stopped: true, .. })`. In the FREE loop, break before the retry and leave `ran` an Err. is_stopped() then keeps goes_on false, and the existing Err arm does cmd_done, nothing_copied, part_way, die_of and stopped(). For the DROP step, where goes_on is already true, also ask term_taken() at the top of the command loop, beside ev.stop_asked(), and end with die_of there after part_way. Add the test proposed.


#### 64. Comments still say that text mode takes no lock, but it has taken one since 2026-12-28

`holt/src/load/exec.rs:4153` · comment · older than the rewrite · review id 13-2

**Problem:** The doc of `unmount_leftovers` ends: "A second load at the same time, by hand, isn't noticed between two of its commands: text mode has no lock." The doc of `lock_path` (line 3531) calls it "The lock a --json --commit run holds", and the module doc (lines 14-15) lists the lock under --json only. `run_core` (lines 1768-1771) takes the lock for every --commit run, "In text mode too".

**Why it matters:** A maintainer who reads these comments would believe that two text-mode loads can still meet here. They could add a second guard, or judge a race by the wrong rule. They could also take the lock out of the text path, thinking that it was never meant to be there.

**Fix:** In `unmount_leftovers`, delete the last sentence, or say that `Lock::take` in `run_core` refuses a second --commit run, so only commands left over from a killed run can be there. In `lock_path` write "The lock a --commit run holds", and move the lock out of the "Under --json" paragraph of the module doc.

**What the second check found:** run_core takes Lock::take for every --commit run that may write (`opts.commit && commit_ok`), and its own comment says "In text mode too". Commit 704b3773c (2026-12-28) added that, after the comment in unmount_leftovers was written (49cfd2cc9, 2026-12-26). "text mode has no lock" is now false. The doc of lock_path ("The lock a --json --commit run holds") and the module doc, which names the lock only in its "Under --json" paragraph, are out of date too.


#### 65. The size verdict tries up to 99 percentages, though each refusal already names the one needed

`holt/src/load/fit.rs:1481` · performance · older than the rewrite · review id 14-3

**Problem:** For a smaller disk, `verdict` calls `one_by(v, &t, By::Pct(pct))` for pct = 1, 2, 3 and so on until one is taken. Each call works the whole fit out again: it reads and sorts the partitions, deep-copies partition values and, for LVM, all volume groups and logical volumes. The refusal that makes it go on (`FitOverPct`) carries `needed_pct`, which the loop ignores.

**Why it matters:** `plan_doc` asks for a verdict for every used source disk on every disk here, and again for each mapped pair. A target that needs a 60 % shrink costs 60 full fits instead of 2, and one that needs `fill` costs 99. With several disks and a volume group of many LVs, that is thousands of deep copies of the layout for one `--json` plan, which bko-rescue asks for again after a choice.

**Fix:** In the `FitOverPct` arm, take the next percentage from the refusal: `pct = max(pct + 1, needed)`, where `needed` is the largest `needed_pct` among the problems (`p.field("needed_pct")`), and stop once it is over VERDICT_PCT_MAX. The result is the same: the partition test and the LV test both give the least percentage that passes.

**What the second check found:** The loop does step pct from 1 upwards and ignores needed_pct, which both FitOverPct refusals set with div_ceil. The shrink, and the extents needed from the LV, don't depend on pct, so jumping gives the same result. The cost is overstated: a refusal on the partition's percentage returns before resize_vg, so no volume group is copied in those rounds. The groups are copied on each round only where the LV's percentage is the one refused. It is work in memory on a small JSON tree, with no disk access, so the delay is probably not noticeable. A small clean-up.

**Correction to the fix (this one counts):** ok. Keep `last` set to the last FitOverPct refusal when the needed percentage is over VERDICT_PCT_MAX, so that the fill attempt after the loop still runs. The loop for a bigger disk, and `wrote`, step through the percentages too, but they get no needed_pct and can't use this.


#### 66. Comments still send the reader to load/commands.rs and to names the split of that file removed

`holt/src/load/kept.rs:93` · comment · came with the rewrite · review id flow-holt-4

**Problem:** commands.rs was split into some 40 modules, but 56 comments outside it still say 'commands.rs, `X`'. In kept.rs the list of files that the boot stage puts back names `boot_stage`, `mkinitrd_wrap` and `atimes_script` there, which are now in commands/boot.rs, slackware.rs and atimes.rs. Some names exist nowhere now: `format_slot` and `file_added` (keylink.rs 545 and 557), `lost_esp_entry` (commands.rs 442), `atimes_apart` (commands/atimes.rs 22) and `tab_key` (layout.rs 1461).

**Why it matters:** These comments state contracts between files: which script writes a file that another module may delete, and which keyslot the format stage gives its key. keylink.rs's advice names a keyslot number to kill by hand and rests on 'luks's `format_slot`'; a maintainer who looks for it finds nothing and can't check that the advice still holds.

**Fix:** Replace each `commands.rs, X` with the module that has X now (a script over the 56 lines can do it, as the function names are given), and the dead names with today's: Slots::format and Builder::luks_slots for `format_slot` and `file_added`, healed_esp for `lost_esp_entry`.

**What the second check found:** Checked: 56 lines outside load/commands* name commands.rs. mkinitrd_wrap is now in commands/slackware.rs, boot_stage in commands/boot.rs, atimes_script in commands/atimes.rs. format_slot, file_added, lost_esp_entry, atimes_apart and tab_key exist only in comments now; all five were in load/commands.rs at c756c90c0. A reader who follows them finds nothing, though grep for the function name still finds those that only moved.

**Correction to the fix (this one counts):** Right, but not by a blind script. commands.rs still exists and holds `build`, so comments that mean that (reformat.rs line 1512) or the module as a whole stay. Change only those that name a function that moved. For the dead names: format_slot is Slots::format, file_added is in Builder::luks_slots, and lost_esp_entry is is_on_lost_esp / healed_esp (commands/efientries.rs). atimes_apart (commands/atimes.rs 22) and tab_key (layout.rs 1461) need rewording as well. The keylink.rs in question is holt/src/keylink.rs, not under load/.


#### 67. A crypttab line with tmp=ext4 on an md partition makes load refuse the whole layout

`holt/src/load/layout.rs:1354` · edge-case · older than the rewrite · review id 15-2

**Problem:** `md_partition_use` passes by crypttab lines whose device is made afresh at each boot, but it knows only the exact options `swap` and `tmp`. systemd's documented form is `tmp=ext4` (or xfs, btrfs). `random_key_crypt`, 16 lines above, accepts `tmp=...`, and lukscopy.rs `opens_otherwise` does too.

**Why it matters:** Example: the crypttab line `crypttmp /dev/md0p2 /dev/urandom plain,tmp=ext4`. The dm device on md0p2 is passed by, as `random_key_crypt` knows it. The crypttab line isn't, so the function returns `MdUse::Stack`. `md_partitions` then adds a problem and load refuses the layout. The dump warns that it will. With the option written `tmp`, the same system gets only a note.

**Fix:** Use one test for both functions, for example `fn made_each_boot(o: &str) -> bool { o == "swap" || o == "tmp" || o.starts_with("tmp=") }`, in `random_key_crypt` and in `md_partition_use`. Add a test with `tmp=ext4` on an md partition.

**What the second check found:** Traced. random_key_crypt accepts `swap`, `tmp` and `tmp=...`; md_partition_use accepts only `swap` and `tmp`. With `crypttmp /dev/md0p2 /dev/urandom plain,tmp=ext4` the dm device is passed by, but the crypttab line still counts as a use. The function returns MdUse::Stack and md_partitions adds a problem, so load refuses the layout. The old version matched the same two words. The sizes.rs and lukscopy.rs tests use `tmp=xfs` and `tmp=ext4`, so the form is known elsewhere. An encrypted /tmp on a partition inside an md array is very rare, and the refusal comes before anything is written.


#### 68. The help offers `--new-uuids` as working, but every plan with it is refused

`holt/src/load/mod.rs:518` · comment · older than the rewrite · review id 16-6

**Problem:** USAGE says `--new-uuids  new identifiers everywhere instead of the original ones`, with no word that it isn't built. commands.rs refuses it for every layout: "--new-uuids isn't built yet: it also has to rewrite the restored fstab, crypttab and boot configuration".

**Why it matters:** Someone who restores a copy beside the original machine reads the help, picks this flag and plans around it. `load L --new-uuids` then always ends with exit 4. The list of exit statuses at the end of the same help (lines 710-713) also leaves out 6: a text-mode run on Haiku returns EXIT_RESTART after the partition stage, and a script's author can't learn from the help what it means.

**Fix:** In USAGE write `--new-uuids  not built yet: a plan with it is refused`, or take the flag out of the help until it works. Add to the exit statuses `6 restart this system, then run the same again (Haiku)` and `5 stopped on request (--json)`.

**What the second check found:** USAGE line 518 offers `--new-uuids` with no reservation, and option_problems in commands.rs adds an Unsupported problem for every layout when it is set. The design documents (reformat.md, bazzite.md) know that it isn't built; the help doesn't say so. The plan's message is clear and nothing is written, so the harm is a wasted attempt. The exit-status list does leave out 6 (exec.rs returns EXIT_RESTART after the partition stage on Haiku, with a text-mode line) and 5.

**Correction to the fix (this one counts):** Use the first form: keep the flag in the help, marked 'not built yet: a plan with it is refused'. Don't take it out of the help: the user has said that they are reluctant to hide options. The additions for 5 and 6 are right: 5 is for --json only, and 6 comes in text mode too.


#### 69. `--target //`, `/.` and `/mnt/..` get past the check that refuses `/`

`holt/src/load/mod.rs:819` · edge-case · older than the rewrite · review id 16-2

**Problem:** The check is `!v.starts_with('/') || v == "/"`, on the text as typed. The trailing slashes are trimmed only afterwards, and `.` and `..` parts are never looked at.

**Why it matters:** `--target //` passes and `o.target` becomes the empty string. Every place is then built as `{target}{path}`: the root is mounted at "", /boot at the rescue system's own /boot, and the archiver's destination is "". The plan has no problem for it, so the failure comes in the mount stage, after partition and format have erased the disks. `--target /mnt/..` or `/.` names the running system's own root, which this check is there to refuse.

**Fix:** Trim the trailing slashes first, then refuse an empty result and any path with an empty, `.` or `..` part: `let t = v.trim_end_matches('/'); if !t.starts_with('/') || t[1..].split('/').any(|c| matches!(c, "" | "." | ".."))`. Add `//`, `/.` and `/mnt/..` beside the `/` case in the parse_args tests.

**What the second check found:** Traced. mod.rs:819 tests the text as typed and trims after, so `//` gives an empty o.target, and `/.` and `/mnt/..` pass. No later check of the form exists (place() in mount.rs, restore.rs:569 and the others use it as it is). With an empty target it is a little worse than stated: target.rs:530 and under_target() then take every mount (all start with `/`) for load's own, so the 'is mounted at' refusal of a target disk is off. It needs a very unlikely typed argument, and --erase is still needed for a disk that isn't blank, so low.

**Correction to the fix (this one counts):** ok. `//` trims to an empty string, which fails starts_with('/'), so the slice isn't reached. It also refuses `/mnt//x`, which works today; that is acceptable, but the message should then say that the path may have no empty, `.` or `..` part.


#### 70. Two doc comments stand on the wrong function: main's on cap_from_env, run_core's on wipe_run_keys

`holt/src/load/mod.rs:1082` · comment · older than the rewrite · review id flow-holt-5, 13-3, 16-5

**Problem:** cap_from_env begins with '`bko-holt load ARGS`: prints the result and returns the exit status. Each run is recorded in RUN_DIR for report-bug', which is about main(), 14 lines below and without a comment. In exec.rs line 1658, wipe_run_keys begins with 'The writing run, each step run by STEP, its events to EV.', which is run_core's; run_core, the 1,600-line function that runs every writing stage, has no comment.

**Why it matters:** A reader of cap_from_env is told that it prints and records a run, though it only sets one option. The function that wipes the keys is described as the one that runs the stages, and the most important function of the program has no description.

**Fix:** Move the first two sentences in mod.rs onto `pub fn main`, and the first line at exec.rs 1658 onto `fn run_core`, with a line there on the order it keeps (lock, plan check, then per stage: skip, checks, marks, commands, settle, read-back).

**What the second check found:** Read both places. The first two sentences on cap_from_env describe main, which has no comment. The first line on wipe_run_keys describes run_core, which has none. The text is the same at c756c90c0.


#### 71. A repository password with a `/` in it isn't seen by the check that refuses passwords

`holt/src/load/plan.rs:1029` · security · older than the rewrite · review id 16-3

**Problem:** repo_has_password cuts the URL at its first `/` before it looks for `@`. redact::address, which decides what is hidden in logs, takes the password up to the last `@`, because a password may have a `/` in it. So one program has two rules, and the weaker one decides the refusal.

**Why it matters:** `load L --json --password-file P --repo rest:https://me:pa/ss@nas:8000/r`. The part looked at is `me:pa`, with no `@`, so the answer is false. `repo_has_password` isn't reported, and rawlist::may_list lets the plan start the archiver with the address, password included, as an argument that `ps` shows. holt-json.md, "Secrets" 9, says such a `--repo` is refused under --json. repofile::chosen and stick.rs `url_refused` use the same function, so the stick would also take that URL and keep it in its settings. The logs do hide it.

**Fix:** Use the rule of urls_redacted: a `:` before the first `/` of what follows `://`, and an `@` anywhere after that `:`, except for an address that address::is_plain_sftp accepts. Do the same in repo_redacted, so that the two still agree. Add the `/` case to the tables in repo_password_redacted and a_password_in_the_repositorys_url.

**What the second check found:** Traced. For `rest:https://me:pa/ss@nas:8000/r` repo_has_password looks at `me:pa` only and returns false, so the --json run isn't refused, may_list is true, and the archiver gets the address as an argument. holt-json.md 'Secrets' 9 says that such a --repo is refused, and its redaction rule does cover a `/` in a password. stick.rs url_refused and repofile::chosen share the gap. The harm is small: an unencoded `/` makes the URL invalid (`invalid port ":pa"`), so such an address never works with an archiver, and logs and documents hide the password. What is left is a short exposure in `ps`, or a useless address kept in the stick's settings.

**Correction to the fix (this one counts):** The rule proposed is wrong as it stands: it would refuse valid repositories with a port and an `@` in the folder, such as `rest:http://nas:8000/me@home`. holt-json.md accepts hiding too much there, but refusing would stop a restore that works today. Keep the present test, and add: true also where what stands between the first `:` and the first `/` is neither empty nor all digits (so no port) and an `@` follows later. Except is_plain_sftp addresses. Make repo_redacted cut at that same last `@`. Test both `me:pa/ss@nas` (refused) and `nas:8000/me@home` (accepted).


#### 72. One check reads all disks again up to four times for the same status rows

`holt/src/load/plan.rs:1547` · performance · older than the rewrite · review id 16-4

**Problem:** check_listed calls `super::status::rows(given, opts, sys)` in separate closures at lines 1458, 1547, 1624, 1644 and 1655. Each call is a whole status read: target::prepare scans every disk, commands::build makes the whole plan again, and each filesystem and ZFS dataset is probed. Nothing keeps the first answer, though the disks don't change during a check.

**Why it matters:** A text-mode plan whose target isn't blank and isn't named with --erase, and whose layout has a kept LUKS2 header, reads the rows three times (1547, 1644, 1655) after prepare has scanned the disks already. A layout with left-out items adds a fourth (1458). A --json plan runs check_listed twice, so it does all this again. On a machine with many disks, or slow ones, each plan and each stage's check waits for the same reads several times.

**Fix:** Keep the rows in a `std::cell::OnceCell` beside `planned`, filled on first use, and give `would_run` a clone. Use one cell for `opts`, and share it with `planned` when they are the same options. rawlist::Listed already does this for the archiver's list.

**What the second check found:** Traced. rows() is called in separate closures at 1458, 1547, 1624, 1644 and 1655. would_run evaluates it whenever no writing --only is given, and each call runs target::prepare and commands::build again and probes the filesystems. In one text-mode check at most four can run (1458, 1547, 1644, 1655), and a --json plan runs check_listed twice. It costs seconds at most, only for targets that aren't blank or for layouts with kept headers or left-out items. The results are right.

**Correction to the fix (this one counts):** ok. would_run takes FnOnce() -> Vec, so a clone from a OnceCell fits. The 1458 closure uses `planned`: share the cell only when `opts.only` isn't Plan, or use `planned` everywhere as in 16-1.


#### 73. A mount unit for a folded btrfs subvolume keeps Type=btrfs, and nothing warns

`holt/src/load/rewrite.rs:569` · edge-case · older than the rewrite · review id 17-3

**Problem:** mount_unit edits a unit only when its Where= is the mount that stays (c.mount). A unit in /etc/systemd/system for a mount that --reformat folds into a directory (c.folded) is left as it was, though its fstab line is removed. The leftovers scan misses it too: it needs the UUID and the old type's name (or "subvol") on one line, and a unit has What=, Type= and Options= on separate lines.

**Why it matters:** Example: a btrfs source with /home in fstab and /etc/systemd/system/home.mount, as `systemctl edit --full home.mount` leaves it. After `--reformat /=ext4` the fstab line is gone, but the unit still says Type=btrfs, Options=subvol=/@home. A service with RequiresMountsFor=/home pulls it in, the mount fails because the filesystem is ext4, and that service doesn't start. The restore log says nothing.

**Fix:** In Run::rewrite, for each unit whose Where= is in c.folded and whose Type= is c.from, either report it as an error or a "left over" line that names the unit and says to remove it, or disable it. At least make leftovers() check .mount files as a whole (What= with the UUID together with Type=) and not line by line.

**What the second check found:** Traced. mount_unit returns the text unchanged unless Where= is c.mount, and Run::rewrite calls it for no folded mount. leftovers() tests line by line for the UUID together with the type's name or 'subvol'; a unit has them on separate lines (What=, Type=, Options=), so nothing is logged. After the fstab line is removed, /etc/systemd/system/home.mount still asks for btrfs with subvol=. That fails when something pulls it in: RequiresMountsFor=, or WantedBy=local-fs.target if it is enabled. It needs both an fstab line and an own full unit for a folded mount, together with --reformat from btrfs, so low.

**Correction to the fix (this one counts):** Log it as a 'left over' line that names the unit and says to remove or disable it. Don't push it as an error: that would stop the restore before close, with the disks already written, over a file that may never be used. Take a unit with Type= missing or auto too, where What= names the UUID. Add the case to reformat.md's table.


#### 74. Any disk with a label that only begins with BACKOTTER is refused as the disk the system booted from

`holt/src/load/target.rs:592` · correctness · older than the rewrite · review id 19-2

**Problem:** The test for the rescue stick is `s.contains("LABEL=BACKOTTER")` on the signature text (`vdb1: ext4 UUID=... LABEL=...`). It matches every label that starts with BACKOTTER, not only the stick's own. The udev test a few lines above compares the whole label.

**Why it matters:** A disk with an ext4 labelled `BACKOTTER-OLD` or `BACKOTTER2` gets `boot_medium = true`. `check_target` and `refusal_on` then say it 'is the disk this system booted from; never a target'. That is false, and `--erase` doesn't help: the user has to relabel or wipe the disk by hand first.

**Fix:** Compare the whole label. `signatures_of` always writes the label last, so `s.ends_with(&format!(" LABEL={STICK_CONFIG_LABEL}"))` does it. Better, have `signatures_of` report the label itself and compare that with `==`.

**What the second check found:** The signature text is `NAME: KIND UUID=... LABEL=<label>`, and the test is contains("LABEL=BACKOTTER"), so any label that starts with BACKOTTER sets boot_medium. check_target and refusal_on then refuse the disk as the one the system booted from, which --erase can't override. The udev tests in the same function and the other systems' scan (other/load.rs, `c.label.as_deref() == Some(STICK_CONFIG_LABEL)`) compare the whole label. It fails on the safe side and needs an unusual label. One such label is real: the root of BackOtter's own FreeBSD image is `BACKOTTER-<8 hex>`, though that stick also has a partition labelled exactly BACKOTTER.

**Correction to the fix (this one counts):** ok. Comparing the label itself, as other/load.rs does, is better than ends_with on the text.


#### 75. The note on a noauto /boot or ESP line says the backup has none of its files, though they come back elsewhere

`holt/src/load/unlisted.rs:694` · correctness · older than the rewrite · review id 20-2

**Problem:** In line_unmounted, a noauto line at /boot or for an ESP is mounted for the restore all the same (anyway == true). Its note then depends only on by_hand(src), which finds a filesystem that no fstab line mounts, and never a btrfs. In every other case the note says 'the backup has none of its files, and it is made empty'. That is wrong when the same filesystem was mounted and backed up through another fstab line, or when it is a btrfs subvolume that was mounted by hand. line_notes corrects such notes later, but only for lines in self.unmounted, and this branch returns before it adds the line there.

**Why it matters:** Example: fstab has the ESP twice, 'UUID=F /efi vfat defaults' and 'UUID=F /boot/efi vfat noauto', and only /efi was mounted at the dump. unmounted_kind gives Some(true) for /boot/efi. by_hand gives None, since /efi is an fstab place and so not in unlisted_sources. The plan says of /boot/efi: 'the backup has none of its files, and it is made empty', while the restore puts the ESP's files back through /efi. With a noauto btrfs /boot whose subvolume was mounted by hand, unlisted_unheld's note ('its files restored at ...') contradicts this one in the same plan. The user is told that boot files are lost when they aren't.

**Fix:** In the None arm, ask self.is_read(e, src), which already tells whether the backup was read from that filesystem or subvolume. If it is true, say that its files come back through the place where the backup has them, and that the line is mounted as well because the boot stage writes there. Keep 'made empty' only where is_read is false. Add a test with two fstab lines for one ESP.

**What the second check found:** Traced. For a noauto second line of one ESP (at /boot/efi, with /efi mounted at the dump), unmounted_kind gives Some(true). by_hand searches unlisted_sources, which leaves out every place that fstab lists, so it is None, and the note says 'the backup has none of its files, and it is made empty'. The files do come back through /efi. line_notes can't correct it, as this branch returns before self.unmounted gets the line. by_hand also leaves out btrfs, so with a noauto btrfs /boot mounted by hand the note contradicts unlisted_unheld's. The restore itself is right: only a note is false, in a rare fstab.

**Correction to the fix (this one counts):** Ok. is_read(e, src) in the None arm gives the right answer for both cases. It returns only a bool, so either word the note without the place or have it return the path. Don't say 'comes back through X' for a btrfs whose Unheld note already says it. Add tests for the two-line ESP and the btrfs.


#### 76. The plan doesn't check a kept ESP image, so a bad one stops the restore only after the disk is erased

`holt/src/load/writetable.rs:265` · edge-case · older than the rewrite · review id 21-1

**Problem:** `check`, which the plan asks through `unmakeable::misfit` before anything is wiped, calls `writes(disk, size, false)`. That skips `esp_writes`, and with it every test of the image: `esp_image_format`'s version and kind, the base64, chunks that overlap or leave the partition, and the CRC-32. These run only in `plan`, inside `bko-holt write-table`. By then the partition stage has already run `freebsd_erase` (gpart destroy, both ends zeroed) and `zero_parts`, or the other systems' `dd` over the old table.

**Why it matters:** Take a FreeBSD, illumos, NetBSD, OpenBSD or Haiku dump with an unmounted ESP, whose `esp_image_format.version` is not this bko-holt's `ESP_IMAGE_VERSION` (2): for example a later bko-holt's dump loaded from an older rescue stick. A layout with one damaged chunk does the same. The plan reports no problem and the user agrees to the erase. The disk is erased, and only then does write-table say 'its format is version 3, and this bko-holt reads version 2' or 'the image is damaged'. If the target is the source's own disk, the running system is gone although the refusal was knowable beforehand. The backup itself is not harmed.

**Fix:** In `check`, for each partition with an `esp_image`, call `esp_checksum(p)` always, and `esp_writes(p, img, ss, size)` (result dropped) unless the layout is a bug report's copy (a chunk has `b64_omitted`, or the redaction mark is there). `misfit` then turns the error into a plan problem before the erase. If decoding up to 64 MiB for each plan is too slow, check at least the version, the kind and that the value is a list.

**What the second check found:** Traced. unmakeable::misfit calls writetable::check, which passes images = false, so esp_checksum and esp_writes run only inside `bko-holt write-table`. other_partition puts freebsd_erase or the dd, and zero_parts, before that command, and I found no other plan-time check of the image. The comment on `check` makes the skip deliberate, but only for a bug report's copy; a real dump is skipped too. The severity is overstated: version 2 is the only format version that this source knows, so a version mismatch needs a future format, and the other trigger is a damaged layout file. The backup isn't harmed, and a right bko-holt or layout can restore it afterwards.

**Correction to the fix (this one counts):** The idea is right, but don't put the test inside writetable::check. misfit and bigger_that_fits read any error there as a bad table, so the plan would say 'correct that table on the source', which is wrong for an image of another version or a damaged one. The dump's warning also goes through misfit. Make a separate plan problem with its own advice: use a bko-holt that reads that version, or take the layout from the backup again. Skip redacted layouts as a whole, not only chunks with b64_omitted: a redacted copy with changed bytes fails the CRC, and bug reports compare its plan with the original's.


#### 77. A bad last usable LBA is reported as 'the device is smaller than the source disk' for equal sizes

`holt/src/load/writetable.rs:429` · correctness · older than the rewrite · review id 21-2

**Problem:** When the target is exactly as big as the source, `last_usable` is the dump's own `last_usable_lba`. If that lies in the backup GPT's area, `last_usable > max_last` returns `smaller_than_source()`, whose text compares two equal numbers.

**Why it matters:** A source GPT with `last_usable_lba` 32735 on a 32768-sector disk, restored to a 32768-sector disk, gives 'the device (32768 sectors) is smaller than the source disk (32768)'. The module's own test table (line 1874) has exactly that text. The user is told the disk is too small, while the fault is the source's table, so the reason shown in the plan is false.

**Fix:** In `Gpt::new`, return an own error at that branch, such as 'the source GPT's last usable LBA {last_usable} is in the backup table's sectors (the last one it can have is {max_last})', and keep `smaller_than_source()` for `total < src_total` only. Change the expected text at line 1874.

**What the second check found:** With total == src_total, last_usable is the dump's own last_usable_lba, uncapped. If it is above max_last, smaller_than_source() is returned, and its text compares two equal sizes. The module's test table expects exactly 'the device (32768 sectors) is smaller than the source disk (32768)'. A smaller target was refused earlier, and a bigger one is capped by min(max_last), so this branch is reached only for equal sizes and its text is always false. It needs an out-of-spec source GPT on a system whose table write-table writes. Refusing is right; only the reason given is wrong.

**Correction to the fix (this one counts):** ok. Change the expected text in the test row too.


#### 78. The openKylin comment says 3.1 isn't accepted yet, but the row accepts it

`holt/src/osrel.rs:501` · comment · older than the rewrite · review id 22-7

**Problem:** The comment on the row says "By the major: a 3.1 is checked before it's claimed". The row is ("openkylin", "3", ...), and supported() compares only the part before the first dot, so VERSION_ID="3.1" is accepted. check_supported has no clause of its own for openKylin, as it has for ZimaOS and Qubes OS.

**Why it matters:** A maintainer who relies on the comment believes that an openKylin 3.1, with its own ostree layout and overlays that no one has looked at, is refused. In fact it is dumped and restored as 3.0 with no word of it. The test tries only 2.0 and 4.0, so it doesn't show this.

**Fix:** Decide which is meant. To refuse 3.1, add a clause to check_supported for openkylin with a VERSION_ID other than 3.0, as for ZimaOS, and test "3.1". Else change the comment to "by the major, so a 3.1 passes too, unchecked".

**What the second check found:** supported() compares only the part before the first dot with the row's "3", and check_supported has no openKylin clause, so VERSION_ID 3.1 is accepted. The comment 'By the major: a 3.1 is checked before it's claimed' says the opposite, or at best states a wish that nothing enforces. The test tries only 2.0 and 4.0. docs/design/openkylin.md says 'VERSION_ID 3.0; not 2.x, nor a 4 until one shows' and doesn't settle 3.1.

**Correction to the fix (this one counts):** ok. Which of the two is meant is the user's decision; changing the comment is the smaller fix and keeps today's behaviour.


#### 79. The GELI backup script is one-letter shell on very long lines, which nobody can safely change

`holt/src/other/flags.rs:86` · readability · not known · review id 22-5

**Problem:** GELI_WRITE is some 30 shell functions in raw strings, many lines over 500 characters, all sharing global variables with one-letter names (y, e, g, a, c, u, w, k, r, z, l, o, x, n, f, q, s, i). Only a few are explained, some in the middle of a function. Names collide in meaning: `held` is a function here and `$held` is a variable of unheld; `gone` is another function in NO_SNAP; `is` is another function in BACKUP_CHECK.

**Why it matters:** This script renames and deletes files whose misuse destroys a GELI provider, and it has had many fix rounds already. In `look` alone a maintainer has to keep about 15 globals in mind to see whether an edit still leaves each provider with a whole backup. A mistake there wouldn't stand out in a review.

**Fix:** Move the script to its own .sh file taken in with include_str!, one statement per line, with words for the state (stays, empty_file, taken_name, new_owner, flags) and one table at the top of what each global means and which function sets it. Better still, do the decision part (hold, look) in Rust as a bko-holt helper, as is done for key-path, and leave only the writes to shell.

**What the second check found:** GELI_WRITE is about 30 functions with one-letter globals on lines of several hundred characters. The doc comment explains many of them, but look, hold and take share state that is explained only in scattered comments, and names do differ in meaning (function held and variable $held, gone here and in NO_SNAP, is here and in BACKUP_CHECK). A maintainer would really struggle. The file isn't in c756c90c0 and came with later fixes (2026-12-29 to 2026-12-31), so it is newer than the base but not from the ParthianShot rewrite.

**Correction to the fix (this one counts):** ok for the .sh file and longer names. Note that the script is built with concat! from the shared macros unheld!, salt! and seen!, so include_str! must go inside that concat!, and it must stay correct when it is joined with text before and after it on one line. Moving the decisions to Rust is a larger, optional step that needs the interrupted-run tests again.


#### 80. The FreeBSD dump runs sysctl again for every mount of every partition

`holt/src/other/freebsd.rs:1106` · performance · older than the rewrite · review id 22-4

**Problem:** The closure `device` calls real_spec, which for a /dev/ufs/, /dev/ufsid/, /dev/msdosfs/ or /dev/ext2fs/ spec runs `sysctl -n kern.geom.conftxt` (geom::labelled). `mounted_at(name)` calls `device` for each mount, and is itself called once or twice for each partition and disk; ufs_facts, on_out, the mounts, fstab and swap lists call it again. In the same way geli::dump_partition runs `geli list` and reads four files again for each GELI partition (Source::read, geli.rs line 319).

**Why it matters:** With M mounts by UFS or FAT label and P partitions the dump starts more than M x P processes for one unchanged answer: 40 partitions and 5 such mounts are over 200 runs of sysctl, each printing the whole GEOM tree. The answers can also differ within one dump if a device comes or goes.

**Fix:** Resolve each entry of mount_list once, after it is read, into a Vec<(FstabEntry, Option<String>)> as dfly.rs's `Mount` now does, and let mounted_at, ufs_facts and the lists use that. Read kern.geom.conftxt once and pass its text to labelled. Read geli::Source once in report_only and pass it to dump_partition.

**What the second check found:** device() calls real_spec, which calls geom::labelled, which runs sysctl for each ufs/, ufsid/, msdosfs/ or ext2fs/ spec. mounted_at and ufs_facts call it for each mount of each partition, and nothing caches it. geli::dump_partition calls Source::read (geli list and the files) for each GELI partition. The cost is only when mounts are by such labels, and each run is short, so low.

**Correction to the fix (this one counts):** ok. real_spec is also used in geli.rs, for fstab and swaps, and by the load side, so keep a version that reads the conftxt itself for those callers.


#### 81. Ctrl-C at the GELI passphrase question leaves the terminal without echo

`holt/src/other/geli.rs:707` · edge-case · older than the rewrite · review id 23-3

**Problem:** prompt()'s script runs `stty -echo`, then `read`, then `stty echo`, with no trap. An interrupt during the read ends the shell before echo comes back. The recovery key question in snapcore.rs:1388 has a trap for exactly this and says why.

**Why it matters:** State: attended FreeBSD load with a passphrase GELI provider and no --key-file. The person presses Ctrl-C at "GELI passphrase for the new ...". load stops, and the rescue system's shell no longer shows what is typed. The next command, such as load with other arguments, is typed blind, and on a one-console rescue system that looks like a hang.

**Fix:** Begin the script with `trap 'stty echo </dev/tty' EXIT; trap 'exit 130' HUP INT TERM;` before `stty -echo`, as snapcore.rs does, and drop the separate `stty echo`. The tests at geli.rs 3614, 4010 and 4382 look for `stty -echo </dev/tty`, which stays.

**What the second check found:** prompt()'s script turns echo off, reads and turns it on again with no trap, and in text mode the terminal's Ctrl-C reaches the shell itself, which ends before `stty echo`. Nothing in holt restores the terminal. snapcore.rs has the trap for exactly this. The harm is smaller than stated: stick/freebsd/checks.sh says that FreeBSD's interactive sh (libedit) echoes despite stty -echo, so commands typed at that shell still show. What stays without echo is input that the terminal reads itself, such as another program's question.


#### 82. FreeBSD: a UFS that no fstab line mounts keeps the .snap that newfs made, though the source had none

`holt/src/other/load.rs:1663` · correctness · older than the rewrite · review id 23-2

**Problem:** other_boot removes newfs's .snap only while it walks fstab lines that have `resolves_to`. geom.rs by_hand_mounts makes and mounts file systems that no fstab line lists: those mounted by hand or by a script, and / where loader.conf's vfs.root.mountfrom names it. The dump records snap_dir for each mounted UFS, these too, but nothing reads it for them. The same holds for a UFS on a ZFS volume: its fstab line has no resolves_to, and add_zvol_ufs doesn't record snap_dir. The comment "a source without it gets none" is untrue for all of these.

**Why it matters:** Source: / on ada0p2, no fstab line for / (loader.conf has vfs.root.mountfrom), .snap removed by the installer, so the dump has "snap_dir": false. The plan runs newfs, which makes .snap, mounts the partition through by_hand_mounts, and the boot stage has no NO_SNAP step for it. The restored system has a /.snap that the source didn't have, and no note says so.

**Fix:** Build the list of (mount point, source) from the fstab lines plus no_fstab_line() (its `at` and `src`), and run the snap_dir check on that list. For a UFS on a ZFS volume, record snap_dir in add_zvol_ufs and add its fstab line to the list by zvol_ufs. Add a test with snap_dir false and no fstab line.

**What the second check found:** The only reader of snap_dir is other_boot's loop over fstab lines with resolves_to. by_hand_mounts makes and mounts partitions that no fstab line lists, and the dump records snap_dir for them, but no NO_SNAP step follows and no note says so. For a UFS on a ZFS volume the line has no resolves_to and add_zvol_ufs records no snap_dir. The result is an extra empty .snap directory, a small fidelity fault in a rare setup.

**Correction to the fix (this one counts):** Right in outline, with a correction: Unlisted.src has gone through geli::fstab_src, so for a UFS inside GELI it is the provider (X.eli), whose record has no snap_dir. Look up snap_dir by the mount's own `device` (the partition), as the fstab loop does with resolves_to. no_fstab_line is private to geom.rs and must be opened to load.rs. Restore output changes, so the user must approve it.


#### 83. illumos_boot's comment says `installboot -m` writes the MBR, but the code leaves -m out on purpose

`holt/src/other/load.rs:1825` · comment · older than the rewrite · review id 23-4

**Problem:** The function's doc comment says that the BIOS boot blocks, "pmbr and gptzfsboot", come "from the restored system's /boot (installboot -m)". The code runs `installboot -f -b T/boot RAW`, and a comment inside the function says "No -m: the partition stage wrote the source's MBR code".

**Why it matters:** The two comments say opposite things about who writes the MBR. A maintainer who trusts the doc comment could add the "missing" -m, which would replace the source's own MBR boot code with the restored system's pmbr after write-table had put it back exactly.

**Fix:** Change the doc comment to: "and gptzfsboot in the pool's boot area, from the restored system's /boot (installboot without -m: the source's MBR code went on with the table)".

**What the second check found:** The doc comment says the BIOS boot blocks 'pmbr and gptzfsboot' come from installboot -m. The code passes no -m, and an inner comment says why (the partition stage wrote the source's MBR code). The two contradict each other, and a maintainer could add -m.

**Correction to the fix (this one counts):** ok, but also settle the third comment, in the middle of the function (about line 1863), which says that installboot 'always writes' pmbr and gptzfsboot. It contradicts the '(No -m ...)' comment as well.


#### 84. other_close and Haiku's boot step hold leftover code whose results are thrown away

`holt/src/other/load.rs:2003` · readability · older than the rewrite · review id 23-5

**Problem:** other_close clones self.mount_points, sorts them deepest first, never uses the list and silences the compiler with `let _ = mps` (line 2055). Its parameter is called `_fam`, which says "unused", though the function branches on it five times. In other_boot, Haiku's loop over the disk pairs looks up each disk, discards it with `let _ = (&d, &tgt)` (line 1717) and pushes the same `makebootable TARGET` once per disk.

**Why it matters:** A maintainer reads the sorted list as what sets the order of unmounting. In fact `sort -r` in the shell script does, so an edit to the Rust sort changes nothing. With two mapped Haiku disks the plan shows and runs the same makebootable step twice, as if each disk got its own boot block.

**Fix:** Delete `mps`, its sort and `let _ = mps`, and rename `_fam` to `fam`. Replace the Haiku loop with one push of `makebootable TARGET`, made when the mapping has any pair.

**What the second check found:** mps is cloned, sorted and dropped with `let _ = mps`; the order of unmounting comes from `sort -r` in the script. _fam is used five times in spite of its name. Haiku's loop throws d and tgt away and pushes the same makebootable TARGET for each pair, so two mapped disks give the same step twice (harmless, but misleading in the plan).

**Correction to the fix (this one counts):** ok. Keep the present condition that the pair's source disk is in the layout.


#### 85. A comment says entries already warned of as "left" are skipped, but they are checked and counted again

`holt/src/ovlorigin.rs:1459` · comment · older than the rewrite · review id 24-4

**Problem:** The comment on the skip condition in entries_step says that it covers "a paired name already warned of (left, failed)". The condition skips Rewritten, Current and Failed only: Applied::Left goes on to the check. A test comment ("left-link isn't" skipped) and the later warning's text ("or it was left, above") show that the code is what was meant.

**Why it matters:** A maintainer who trusts the comment could add Applied::Left to the matches!. That would silence the warning that a left metacopy file's origin names another inode, which makes its lookup fail with ESTALE at boot. The summary line has the same slip: it says "of the other non-directories", but the left ones are counted there again, so its numbers can add up to more than the total.

**Fix:** Change the comment to: "or a paired name whose write failed (warned of above). One that was left is still tried: its old value may name another inode here." In the summary, say "of the non-directories not rewritten" and "directories left as they are" in place of "other".

**What the second check found:** The comment says a paired name 'already warned of (left, failed)' is skipped, but the matches! has Rewritten, Current and Failed only. The test's comment ('left-link isn't') and the warning's text ('or it was left, above') show that the code is what is meant. In the summary the left entries are counted in `left` and again among the 'other' non-directories or directories.


#### 86. An NTFS with clusters over 64 KiB is reported with a cluster size many times too small

`holt/src/probe/fat.rs:203` · correctness · older than the rewrite · review id 24-2

**Problem:** For a sectors-per-cluster byte above 0x80, ntfs() takes 2^(256 - n) as a number of bytes. It is a number of sectors: Linux's ntfs3 (true_sectors_per_clst), ntfs-3g and blkid all multiply it by the sector size. The comment on line 201 states the same wrong unit, and the unit test fixes it in place (0xf4 gives 4096).

**Why it matters:** Input: an NTFS volume formatted with 256 KiB clusters on 512-byte sectors, which Windows 10 and later allow. The byte is 0xf7, so the volume has 2^9 = 512 sectors a cluster, or 262144 bytes. The dump says cluster_size 512. No load code was found that uses an NTFS's cluster_size, so the harm is a wrong value in the report.

**Fix:** Use `n => (1u64 << (256 - u32::from(n)).min(31)) * bytes_per_sector` (this can't overflow: at most 2^31 * 4096). Change the comment to "encode a cluster of 2^(256 - n) sectors". Correct the expected values in the test's list, which uses 1024-byte sectors.

**What the second check found:** For a byte above 0x80 the value 2^(256 - n) is a number of sectors in ntfs3, ntfs-3g and blkid (from knowledge of them). The code takes it as bytes, so 0xf7 on 512-byte sectors gives 512 in place of 262144. The comment and the test have the same mistake. No load code uses an NTFS's cluster_size (only ext and FAT do), so only the report is wrong.


#### 87. LVM metadata text is accepted without checking its CRC, and the first readable area wins

`holt/src/probe/lvm.rs:230` · edge-case · older than the rewrite · review id 24-1

**Problem:** read_metadata checks the magic, sizes and offsets of a metadata area, but not the CRC of the text (raw_locn's checksum, at byte 56 of the area header) nor the header's own CRC at byte 0. In probe, the first area that parses ends the loop (`break`), so a PV's second area is never compared with it. LVM itself checks both CRCs and uses another copy when one fails.

**Why it matters:** State: a PV whose first metadata area has a damaged byte in its text, for example a digit of start_extent or extent_count, with a good copy in its second area or on another PV. LVM ignores the bad copy and runs from the good one. bko-holt parses the damaged text, sets no metadata_error, and records the wrong layout. report.rs keeps the first copy when the seqno is equal (`*s < seq`), so a good copy on a later PV does not replace it. The restore then rebuilds the volume group from wrong extents, or fails at vgcfgrestore, with no warning in the dump.

**Fix:** In read_metadata, compute LVM's CRC (the usual CRC-32 polynomial, initial value 0xf597a6cf, no final inversion) over the text before it is turned into a string, and compare it with le32(&header, 56). On a mismatch return Err("metadata text fails its checksum"). The existing loop then tries the next area, and metadata_error says why. The parttable module already treats GPT entries this way.

**What the second check found:** read_metadata checks magic, sizes and offsets but neither CRC, probe stops at the first area that parses, and report.rs keeps the first copy when the seqno is equal. A damaged byte that still parses would therefore be taken over the good copy. LVM's own check is from knowledge of its format. It needs corruption inside the text that leaves valid syntax while the volume group still runs from another copy, which is very rare: low.

**Correction to the fix (this one counts):** ok. The offset is right (raw_locn at 40: offset, size at 48, checksum at 56, flags at 60). bytes::crc32 has the usual start value and final inversion, so a variant with start 0xf597a6cf and no inversion is needed. Compute it over the bytes as read, both parts of a wrapped text in order and with the closing NUL. The unit tests' sample areas need right checksums.


#### 88. A Puppy partition named by a label with a hyphen gets a false "they find nothing there" warning

`holt/src/puppy.rs:1024` · correctness · older than the rewrite · review id 24-3

**Problem:** The mismatch check takes every name in SAVESPEC's SS_ID and grub.cfg's pdrv= that contains '-' for a UUID, and compares it only with the partition's UUID. parse_savespec's own comment says that SS_ID is "the partition's label or UUID", and docs/design/puppy.md says that FrugalPup uses the UUID when the partition has no label. The label is never compared.

**Why it matters:** State: the ext4 is labelled `puppy-data`, and SAVESPEC has SS_ID='puppy-data'. The names are right, and load keeps the label. The dump still warns that SAVESPEC or grub.cfg "names puppy-data where the frugal install's partition is <uuid>: restored as they are, they find nothing there", and records the code uuid_mismatch. The user may then edit a boot configuration that is correct.

**Fix:** Read the label with s(&f.save, &["content", "label"]) and leave out of `other` any name equal to it. Better, also drop the '-' test for SS_ID and pdrv= names and warn when a name is neither the UUID nor the label, so that a stale label is reported too.

**What the second check found:** build() takes each name with a '-' from SS_ID and grub.cfg and compares it only with the partition's UUID. SS_ID may be the label by parse_savespec's own comment, and docs/design/puppy.md says FrugalPup uses the UUID when there is no label. A label such as puppy-data therefore gives the false warning. It is a warning only.

**Correction to the fix (this one counts):** Use the first form: leave out names equal to the partition's label. Don't drop the '-' test as the 'better' form says: Puppy's pdrv= can also be a device name (sda2), as far as I know, which would then give a new false warning, and grub_uuids mixes pdrv= names with `search --fs-uuid` ones, to which a label doesn't apply.


#### 89. default_grub_var keeps only the last assignment, so a self-referencing GRUB_CMDLINE_LINUX loses its earlier words

`holt/src/qubes.rs:1914` · correctness · older than the rewrite · review id 25-2

**Problem:** The function returns the text of the last `VAR=` line as it is. /etc/default/grub is a shell file, and lines such as `GRUB_CMDLINE_LINUX="$GRUB_CMDLINE_LINUX rd.qubes.hide_all_usb"` are the usual way to add a word there (from my knowledge of Qubes, its own USB-qube setup adds this very line; I could not check that here). The recorded value is then the literal `$GRUB_CMDLINE_LINUX rd.qubes.hide_all_usb`.

**Why it matters:** State: a Qubes dom0 whose /etc/default/grub has the installer's `GRUB_CMDLINE_LINUX="rd.luks.uuid=luks-... rd.lvm.lv=..."` and then the self-referencing line. `boot.xen.cmdline_linux` in the dump has no `rd.luks.uuid=`. `qubes_boot_cmds` in load/qubes.rs looks in it for containers the layout doesn't have, finds no word to check, and so never raises its problem "names no LUKS container of the layout, so dom0's initramfs wouldn't unlock its disk". The restore itself is unchanged, as grub2-mkconfig reads the real file; only the safety check is silently off.

**Fix:** In `default_grub_var`, replace `$VAR` and `${VAR}` of the same variable in the new value by the value found so far (empty if none) before storing it. Add a test with the two lines above. Also say in the doc comment that other variables and command substitutions stay as written.

**What the second check found:** `default_grub_var` returns the last assignment as it is written, so a self-referencing last line gives the literal `$GRUB_CMDLINE_LINUX ...`. The only code that uses `cmdline_linux` is the `rd.luks.uuid=` loop in load/qubes.rs, which then finds no word and reports no problem. The restore itself doesn't change, because grub2-mkconfig reads the real file. The check matters only when a named container isn't in the layout, so low is right. That Qubes adds such a line itself agrees with what I know of its USB qube setup, but the checkout doesn't show it.

**Correction to the fix (this one counts):** Right, with two additions. Match `$VAR` only at a name boundary: a plain text replace of `$GRUB_CMDLINE_LINUX` would also damage `$GRUB_CMDLINE_LINUX_DEFAULT`. Don't expand inside single quotes. It would also help to take `VAR+="..."`, which is ignored today.


#### 90. The doc comment of `mounted_esps` stands on `without_tree_esps`, a function that does the opposite

`holt/src/report.rs:3563` · comment · older than the rewrite · review id 26-1

**Problem:** The first two lines of `without_tree_esps`'s doc comment ("The mounted ESPs, as (device, mount point): vfat mounts of an ESP partition, or at /boot/efi or /efi.") describe `mounted_esps`, which is about 155 lines further down (line 3718) and has no comment of its own. `without_tree_esps` returns the mount table without the ESP copies and boot environments that source open mounted.

**Why it matters:** rustdoc and an editor's hover show `without_tree_esps(sys, mountinfo)` as returning the mounted ESPs as (device, mount point), though it returns `Vec<Mount>` with some mounts filtered out. `mounted_esps`, whose rule isn't obvious (a vfat at /efi or /boot/efi counts even when its partition isn't of the ESP type, but one at /boot does not), looks undocumented. A maintainer who changes which ESPs `boot.esps` lists can miss that rule.

**Fix:** Move lines 3563-3564 to directly above `fn mounted_esps` (line 3718), so that `without_tree_esps`'s comment starts at "MOUNTINFO without the ESP copies of an opened source (D9)".

**What the second check found:** Lines 3563-3564 describe `mounted_esps`, but they stand at the head of `without_tree_esps`'s doc comment. That function returns the mount table with some mounts left out. `mounted_esps` (line 3718) has no comment, and its rule (/efi or /boot/efi counts whatever the partition type) isn't obvious.


#### 91. Saved item 4: test what_load_cant_make_keeps_the_table can still fail by chance

`holt/src/scenarios/wholeitself.rs:194` · correctness · older than the rewrite · review id saved-4

**Problem:** `text` compares two dumps made one after the other. It drops `available_bytes` and `used_bytes`, but keeps `size_bytes` of the mounts. On a ZFS dataset the size is what the pool has left for it, so it changes when anything else writes to the pool.

**Why it matters:** On a test host whose files are on ZFS, another job writes between the two dumps. The mount's `size_bytes` differs, and the assertion `silent(&v) == silent(&before)` fails though nothing is wrong.

**Fix:** Apply accept.diff's hunk for this file. It applies without offsets. It drops a `size_bytes` line only where `used_bytes` follows it, which is still the order in which `Mount::to_json` writes them.

**What the second check found:** text() drops only lines with available_bytes, used_bytes and one more name. Mount::to_json writes size_bytes from the file system's total, and on a ZFS dataset that total changes when something else writes to the pool between the two dumps. The assertion then fails by chance. It affects a test only.

**Correction to the fix (this one counts):** ok. Mount::to_json still writes size_bytes directly before used_bytes, so the hunk's rule fits, and it applies without offsets.


#### 92. An Ubuntu Core change with status Abort isn't counted as in progress

`holt/src/snapcore.rs:100` · edge-case · older than the rewrite · review id 27-3

**Problem:** IN_PROGRESS lists Do, Doing, Undo, Undoing and Wait. snapd also has the status `Abort`: a change that was told to stop while one of its tasks still runs, before it is undone. The comment above the list calls these `The modeenv's statuses`, but they are the Status column of `snap changes`; the modeenv has no such field.

**Why it matters:** State: the user runs `snap abort` on a hung refresh, or an auto-refresh is aborted while a task runs, and dumps before that task ends. `snap changes` shows Abort, changes_in_progress returns nothing, and dump isn't refused. The backup can then mix two states of the snaps, which this refusal exists to prevent. The wrong comment sends a maintainer who checks the list to the modeenv format instead of snapd's change states.

**Fix:** Add "Abort" to IN_PROGRESS (array size 6) and to the test at line 1549. Change the comment to: `snapd's statuses in the Status column of `snap changes` that mean a change is under way`.

**What the second check found:** IN_PROGRESS has no `Abort`. As I know snapd, a change's status is worked out from its tasks', `Abort` is one of them, and a running task has it from `snap abort` until its handler ends, so `snap changes` can show it. The checkout has no snapd source to prove this. The window is short, and a dump in it isn't refused. The comment is plainly wrong: these are the Status column of `snap changes`, as `changes_in_progress`'s own comment says, and not anything of the modeenv.

**Correction to the fix (this one counts):** ok (the test `changes_under_way` counts the lines, so add an Abort line and change its 2 to 3)


#### 93. Opener::extra's comment says its mounts are in the tree, but most kinds are outside it

`holt/src/source/open.rs:326` · comment · older than the rewrite · review id 27-5

**Problem:** The field's comment reads `D9's mounts: what the installed system never mounts but boots from, mounted in the tree too`. Since E2 and F6, the list also holds the ESP copies and the inactive ZFS boot environments. Those are mounted on the stick under the work directory, outside the tree, with their place in `at`.

**Why it matters:** Someone who goes by this comment and reads each entry's `target` as a path under the altroot finds nothing there for the kinds esp_copy and zfs_be: `target` is their path in the backup, and `at` is where they are mounted. The module comment in extra.rs says it right, so the two contradict each other.

**Fix:** Change it to: `D9's mounts, for the document's `extra`: what the installed system never mounts but boots from. Mounted in the tree, or, where the entry has `at`, on the stick outside it (ESP copies, inactive boot environments); `target` is the path in the backup.`

**What the second check found:** The field's comment says the mounts are `in the tree too`. `list_extra` also records entries with `at`, which are mounted on the stick outside the tree (ESP copies, inactive ZFS boot environments), and extra.rs's module comment says so. A reader who takes `target` as a path under the altroot would be wrong for those.


#### 94. stick --copy prints text from the untrusted stick to the terminal with its control characters

`holt/src/stick.rs:343` · security · older than the rewrite · review id 28-3

**Problem:** The refusal line of `stick --copy` goes to standard error as it is. It can hold the hostname from a machine's system.json (`let host = ...`, up to 4096 bytes), the file name given in a .sha256 file, or stick.json's image_id. The module's header says nothing on the partition is trusted. dump's warnings replace control characters before they are printed (main.rs, print_warnings); this path doesn't.

**Why it matters:** Input: a stick whose system.json has a hostname such as `\u001b]0;x\u0007\u001b[2J...` and no matching .sha256. `bko-holt stick --copy ID OUT --json`, run by hand as root, prints `machine ID (HOSTNAME) is checksum_missing: ...` with the raw escape sequences. They can clear the screen, change the terminal's title or forge the lines that follow. The JSON on standard output is escaped; only standard error is affected.

**Fix:** At line 343, print `line.replace(char::is_control, " ")`, as main.rs's print_warnings does. Do the same at lines 401 and 405 in boot_main, whose lines can hold names read from the stick or from udev.

**What the second check found:** fields() limits only the length of the hostname and passes it on when the checksum is missing or bad. copy_layout puts it in the MachineNotOk line, and stick.rs 343 prints that line with a plain eprintln!. The only control-character checks in stick.rs are for settings.json's name and URL. main.rs's print_warnings does replace control characters, so this path is an oversight. It needs a hostile stick and a person who runs the command by hand; bko-rescue reads the JSON.

**Correction to the fix (this one counts):** ok: print `line.replace(char::is_control, " ")` at line 343, and do the same for both eprintln! calls in boot_main. The JSON document needs no change.


#### 95. Comments say that the backup tool isn't built, but bko-backup calls this code

`holt/src/stick.rs:2277` · comment · older than the rewrite · review id 28-4

**Problem:** room_check's doc says 'The backup tool isn't built: `stick_write` is what it calls'. HINT_KEY's doc (line 161) calls the hint 'a new field the backup tool isn't writing yet'. SECTIONS_FROM_LAYOUT's doc (line 156) and the comment at line 1932 speak of the time 'before the backup tool writes' keyboard and time. bko-backup does all of this now.

**Why it matters:** A maintainer who believes these comments may change stick_write, write_steps, the hint's key or the sections as if nothing called or wrote them. They are the live contract between bko-backup's stick writer and every stick's bko-holt.

**Fix:** State the present: bko-backup (backup/src/stick/write.rs) calls stick_write and write_steps; bko-backup writes password_hint, keyboard and time; and SECTIONS_FROM_LAYOUT is for system.json files that lack those sections.

**What the second check found:** The comments at stick.rs 156, 161, 1932 and 2277 say that the backup tool isn't built or doesn't write these fields yet. bko-backup does: backup/src/stick/write.rs 441 and 473 call stick_write and write_steps, and backup/src/system.rs 274-283 writes keyboard, time and the hint. A maintainer could take this live contract for unused code.

**Correction to the fix (this one counts):** ok, with one pointer corrected: system.json's hint is written in backup/src/system.rs 283, through bko_holt::stick::HINT_KEY. backup/src/config.rs 306 writes the tool's own config file, not system.json. Keep the statement that the layout's sections stand in where system.json has none.


#### 96. The check 'no BIOS GRUB in the Nix store' can never fire

`holt/src/store.rs:129` · correctness · older than the rewrite · review id 28-2

**Problem:** bios_grub_pick loops over the glob `T/nix/store/*-grub-2.*/lib/grub/i386-pc`. When nothing matches, sh leaves the pattern as it is, so the loop runs once with the literal pattern. `g` becomes `/nix/store/*-grub-2.*`, which isn't empty, and `[ -n "$g" ]` passes. The second form (a target that needs quoting) has the same fault. It also cuts field 2 at a blank, so a target with a blank after its first `-` (`/mnt/a-b c`) gives a wrong path.

**Why it matters:** State: a BIOS NixOS restore whose store holds no GRUB with an i386-pc platform. Instead of the clear message, the step runs `chroot T "/nix/store/*-grub-2.*/bin/grub-install"` and fails with 'No such file or directory' on a path with stars in it. The doc comment promises that it 'fails saying there is none'.

**Fix:** Skip a pattern that didn't match: put `[ -d "$d" ] || continue;` first in the loop, in both forms. In the quoted form, separate the sort key and the path with a tab and use `cut -f2`. Update the golden plan and the test bios_grub_pick_quotes_the_target.

**What the second check found:** I ran the loop in sh with no match: g is '/nix/store/*-grub-2.*', which isn't empty, so the message 'no BIOS GRUB in the Nix store' can't appear when nothing matches. The step still fails, but on a chroot path with stars in it, so only the message is wrong. The cut at a blank is real too, for a target with a '-' followed by a blank; a blank before the first '-' does no harm. The case is rare: a BIOS NixOS that uses GRUB normally has it in its store.

**Correction to the fix (this one counts):** ok: `[ -d "$d" ] || continue;` as the first command of the loop in both forms leaves g empty. The test compares the two forms by replacing the target's text, so if the quoted form gets a tab and `cut -f2`, give the bare form the same or change the test. The NixOS golden plan changes as well.


#### 97. Sys::list gives one layer, or a replaced folder's old files, when an /etc overlay path goes through a link

`holt/src/sys.rs:1549` · edge-case · older than the rewrite · review id 29-2

**Problem:** list() merges the upper and lower directories only when etc_overlay(abs) is Layer::Upper and the path isn't reached through a link. (1) For Layer::Via (a link in the upper above the last part), it falls to `names(&self.p(abs))`, which is one physical directory, so the other layer's entries are missing. (2) When the last part is itself a link in the upper, `upper.is_dir()` follows it on the raw file system, and the lower directory of the link's own name, which the link replaced, is merged in. is_opaque uses lgetxattr on the link, so it doesn't stop that.

**Why it matters:** State: an offline dump of Vanilla OS (etc_upper set) where the upper has `alias -> real` and `real/d/f`, and the lower /etc has `real/d/g`. read("/etc/alias/d/g") finds the file, as the existing test checks, but list("/etc/alias/d") gives only `f`. For case 2: the upper has `/etc/default/grub.d -> grub.local`, and the lower has a real /etc/default/grub.d. list() still names the lower's files, which the running system wouldn't show. Callers that read a folder's drop-ins then miss some or see names that can't be read. It needs an unusual link in /etc.

**Fix:** In list(), resolve the path first, as p_at does: for Layer::Via(next), and for an Upper that is a symbolic link, call list again on the link_target path with a depth limit of 8. Merge the layers only once the path is a real directory. Add list("/etc/alias/d") and a replaced-by-link case to etc_read_through_the_overlay_upper_only_offline.

**What the second check found:** For Layer::Via, list() reads names(self.p(abs)), which is one physical directory, so list("/etc/alias/d") gives only the upper's f, though read() finds the lower's g. For a link in the upper as the last part, upper.is_dir() follows it on the raw file system, and the lower directory of the link's own name is merged in. It needs an offline ABRoot (Vanilla OS) source with a directory link in /etc's upper. The callers that list /etc there read few folders, such as /etc/default/grub.d, so the harm is small.

**Correction to the fix (this one counts):** ok. Follow an upper link with link_target from its directory in /etc, as p_at does, and list the result again with a depth limit of 8. A target outside /etc then has no overlay and is read plainly. The running system isn't affected, as etc_overlay gives None there.


#### 98. A BSD UFS filled past its reserve loses its size figures, because a negative Available isn't parsed

`holt/src/sys.rs:2424` · edge-case · older than the rewrite · review id 29-1

**Problem:** parse_df_pk accepts a line only when the three columns before NN% all parse as u64. On FreeBSD, NetBSD, OpenBSD and DragonFly, `df -Pk` prints a negative Available (and a capacity over 100%) once root has written into the reserve (minfree). The `c.parse::<u64>().is_ok()` test then fails, find() returns None, and the whole reading is dropped with no warning.

**Why it matters:** Input: `/dev/ada0p2 1000000 950000 -30000 103% /`. The result is None, so other::add_usage writes no size_bytes, used_bytes or available_bytes for that mount, although size and used are valid. `load plan --json` then has no used_bytes for the partition (fit::used_at_mount; fit::used_beyond_mounts gives None for the whole slice when one label partition lacks the figure). The nearly full file system is the one where the figure matters most. No restore goes wrong: fit refuses to shrink on those systems anyway.

**Fix:** In parse_df_pk, parse the third number as i64 and take a negative one as 0 available (as bko-rescue's free_room already does for a negative f_bavail). Keep u64 for size and used. Add a test with a line such as `x 1000 990 -70 108% /`, expecting (1024000, 10240, 0).

**What the second check found:** parse_df_pk needs all three columns before NN% to parse as u64, so '-30000' makes find() give None. df_usage then returns None with no warning, and add_usage writes none of the three figures. The BSDs' df prints a negative Available once root has used the reserve (known behaviour, not run here). Only figures shown to the user are lost: used_beyond_mounts says it is for the screens only, and fit refuses to shrink these systems anyway.

**Correction to the fix (this one counts):** ok. The change is needed both in find()'s test of the three columns and where avail_k is parsed: parse as i64, and take a negative value as 0. The expected (1024000, 10240, 0) for 'x 1000 990 -70 108% /' is right.


### bko-backup

#### 99. The hook runner's header says a REST login's password is filtered from hook output, but it isn't

`backup/src/hook/exec.rs:23` · comment · older than the rewrite · review id 01-3, flow-backup-4

**Problem:** The header says each line goes through the run's Redactor, which knows "the repository's password, a REST login's, bko-holt's scrubs: no secret reaches a log through a hook". The only Redactor that hooks get is `hook::redactor(state)`, and it learns the repository password alone. `Redactor::learn_url_password` exists for the REST login, but `hook::redactor` doesn't call it.

**Why it matters:** With a REST target that has a login, a hook that prints the bare password (a script under `set -x` that calls the same server with `curl -u user:PASS`) writes it to run.log. Only the form `https://user:PASS@host` is hidden, by the general scrub. A maintainer who relies on the comment believes this case is handled. The design document lists only the repository password and bko-holt's scrubs.

**Fix:** In `hook::redactor`, also read the state's `rest-url` file when it is there, take the password out of its login, and call `r.learn_url_password` with it, then wipe the copy. Otherwise correct the header (lines 21-24) to name only the repository's password and bko-holt's scrubs, and drop "no secret reaches a log through a hook".

**What the second check found:** hook::redactor learns only state::PASSWORD. learn_url_password's only non-test caller is Rustic::new (rustic/mod.rs 406), whose Redactor the hooks don't get. The header names 'a REST login's' and says no secret reaches a log. The design lists only the repository password and bko-holt's scrubs.

**Correction to the fix (this one counts):** ok. Correcting the header is enough and matches the design. Learning the login too is a small, harmless addition (redact::url_password already takes the password out of the URL).


#### 100. The doc of `Host::start` says it does the sweep and mounts Solus's ESP, but `Host::sweep` does

`backup/src/run/mod.rs:187` · comment · older than the rewrite · review id 02-7

**Problem:** The trait doc of `start` ends "the signal handlers, then for a run the sweep and Solus's ESP". `live::System::start` does neither. Both are in `Host::sweep`, a method of its own, which `steps` calls only after the pending `post` hooks have run.

**Why it matters:** The order matters: a killed run's `post` hooks must run before its snapshots are swept. A maintainer who trusts this comment could write a Host that sweeps in `start`, or drop the `h.sweep` call as a repeat. Either breaks that order or leaves the sweep out.

**Fix:** End the sentence at "the signal handlers." and add: "The sweep and Solus's ESP are `sweep`'s, after the `post` hooks a killed run left."

**What the second check found:** live::System::start takes the lock, the namespace and the signal handlers only. sweep() does the sweep and prepare::solus_esp, and steps() calls it after run_pending. The doc of sweep, just below, says so, which contradicts the doc of start.


#### 101. A signal during the read-back is recorded as `readback_failed`, not `interrupted`

`backup/src/run/mod.rs:2323` · correctness · older than the rewrite · review id 02-3

**Problem:** All rustic-bko and bko-holt failures in `readback` go through `unchecked(rep, "readback_failed", e)`, without asking `e.interrupted()`. The owed read in the same step (owed.rs `rfailed`), step 14 (`forget::interrupted`) and the backup itself do ask, and use the code `interrupted`.

**Why it matters:** The check is one of a run's longest steps, so a shutdown or Ctrl-C often lands in it. result.json then has code `readback_failed`, and `status --json` shows a failed read-back. A person or monitor that goes by the code sees a possible fault of the drive, where the run was only stopped. owed.rs's own comment gives "so `status` shows the real cause" as the reason for the separate code.

**Fix:** Add a helper beside `unchecked` that takes a `&rustic::Failed` and uses the code `interrupted` when `e.interrupted()`, keeping the "stays bko-unchecked" words. Use it for the calls at lines 2301, 2307, 2323, 2359 and 2386. In `holt_call`, use `interrupted` when `out.end` is `End::Stopped`.

**What the second check found:** readback maps every rustic::Failed through unchecked(.., 'readback_failed', ..), and nothing later changes the code. 'read?' returns it as it is. owed.rs rfailed, the backup step and forget.rs all use 'interrupted', and rfailed's comment gives the reason. The text still contains the call's own 'stopped' wording, so only the code misleads.

**Correction to the fix (this one counts):** ok. tool::Out has the same End type, so holt_call can test out.end == End::Stopped.


#### 102. File names from rustic-bko's warnings reach root's terminal with their escape sequences intact

`backup/src/run/report.rs:67` · security · older than the rewrite · review id 02-2

**Problem:** `Report::say` writes each line to standard error and run.log without treating control characters. `backup_step` says every `[WARN]` line of a partial backup, and those lines hold paths as the file system gives them. rustic_core puts the path in with `path.display()`, which escapes nothing. Neither `Redactor::line` nor `api::write_stderr` cleans it.

**Why it matters:** Input: on a file system that is read live (for example ext4 without LVM), an ordinary user keeps creating and deleting files whose names hold ESC sequences. One that is listed and then gone when rustic opens it counts as a source error, so the backup exits 3 (partial). `run` then prints "  error: archival /home/u/<ESC>]52;..." on the terminal of the administrator who runs it. The sequence can set the title, hide or rewrite earlier lines, or fill the clipboard on terminals that allow it. The same happens when run.log is shown with cat.

**Fix:** In `Report::say`, write every control character other than a tab as `\xNN` before the line goes to standard error and to run.log. Do the same in `exec::log_line` for rustic.log. Keep the unescaped text only in `Report::unreadable`, where the JSON writer escapes it.

**What the second check found:** The path is real: rustic_core's open() attaches path.display(), Progress::error warns with it, and exec::read_stderr, Redactor::line, Report::say and api::write_stderr clean nothing. A file listed and then gone counts as a source error. I found no decision that accepts it, and bko-rescue does clean such text. Lowered: a local user must win a race on a file system read live while root runs it at a terminal (the timer's run has none) or shows the log raw, and the effect depends on the terminal.

**Correction to the fix (this one counts):** ok. char::is_control covers ESC and the C1 controls. Escape only at the output (say and log_line): the parser must still get the raw line. 'bko-backup status' and other commands that print result.json's texts need the same treatment.


#### 103. The last line of a damaged run says "repository damaged: repository damaged:" and gives the advice twice

`backup/src/run/report.rs:199` · readability · older than the rewrite · review id 02-4

**Problem:** `last_line` puts "repository damaged: " before, and "(runs stop until `bko-backup check --repair`)" after, the text of every Stop with `Exit::Damaged`. Both texts that a run can stop with already say this: `owed::mark_damaged` starts with "repository damaged:" and ends with "later runs refuse until `bko-backup check --repair`". `open_repository`'s says "the repository is marked damaged ... until `bko-backup check --repair`".

**Why it matters:** A read-back that finds a bad pack ends with: "repository damaged: repository damaged: the read-back found pack(s) X failing their read; later runs refuse until `bko-backup check --repair` (runs stop until `bko-backup check --repair`)". This is the most important line the tool can print, and it reads like a fault of the tool.

**Fix:** Remove the `Exit::Damaged` arm from `last_line`, since `stop.text` is complete. In `open_repository`, start the text with "repository damaged: " so both begin alike. Change the test at report.rs 334 to match.

**What the second check found:** A run has only two sources of Exit::Damaged: owed::mark_damaged, which starts with 'repository damaged:' and ends with the advice, and open_repository, which also names the advice. last_line adds both again, so the message is doubled exactly as quoted.

**Correction to the fix (this one counts):** ok. Also adjust any test that expects open_repository's text.


#### 104. Some wipes of secrets use a plain fill(0) that the compiler may remove

`backup/src/rustic/exec.rs:210` · security · older than the rewrite · review id flow-backup-5

**Problem:** Buffers that can hold LUKS2 headers or passwords are wiped with `fill(0)` just before they are freed: exec.rs 210, 242, 372 and 377, rustic/mod.rs 1132, and setup/mod.rs 2223 (the repository password and the REST URL). An optimised build may drop such a write as dead, since nothing reads the memory again. bko-holt has `zeroize_bytes` for this reason, and hook/exec.rs and run/mod.rs's `Zeroed` already guard against it.

**Why it matters:** In the release build (lto on), the 64 KiB chunk that carried a dumped LUKS2 header, or setup's copy of the new password, can stay in freed memory although the code and comments say that it is wiped.

**Fix:** Replace these `fill(0)` calls with bko_holt::recovery::zeroize_bytes(&mut buf), and hold the bytes of state::Change::Write in setup's write_state in `Zeroed` or wipe them the same way.

**What the second check found:** The plain fill(0) calls are at the places named, each just before the buffer is freed. The project's own comment in recovery.rs says why such a wipe can be left out and why it uses volatile writes. Two of the places call themselves 'a best effort', but about other copies, not about this. It is defence in depth in root's own process memory. The compiled code wasn't looked at, so whether the writes are really dropped isn't known.

**Correction to the fix (this one counts):** ok: bko_holt::recovery::zeroize_bytes is pub and hook/exec.rs uses it already. Change `Zeroed`'s Drop in run/mod.rs to it too, as recovery.rs says that std's hint (black_box) promises nothing.


#### 105. `unindexed_packs` starts one rustic-bko, which opens the repository anew, for every index file

`backup/src/rustic/mod.rs:1217` · performance · not known · review id 02-5

**Problem:** For each ID that `list index` gives, `unindexed_packs` runs `rustic-bko cat index ID` as a process of its own. Each of these opens the repository again: it derives the key from the password (scrypt, made slow on purpose) and reads the config and keys.

**Why it matters:** Every backup adds at least one index file, and a first backup of millions of small files writes many. With 100 index files, `check --repair` makes 100 key derivations and process starts one after another, and with a REST server many round trips each. `check.rs` can call the function twice in one repair (`read_whole`, then `all_indexed`). It says nothing meanwhile, so it looks hung.

**Fix:** Have rustic-bko list the marked packs in one call, for example a `list` type in the fork that prints `packs_to_delete` and `packs_to_recover` from the same stream of index files that `indexpacks` reads. Until then, stop the loop as soon as `unnamed` is empty, and say before it how many index files are read.

**What the second check found:** The loop runs one 'cat index ID' process for each index file, and each opens the repository again with its own key derivation. It runs only in 'check --repair', and only when some pack isn't named by the index, so it is rare. It was added by 3551b8ce9 (2026-12-30), after c756c90c0, by a bug fix and not by the rewrite.

**Correction to the fix (this one counts):** ok. Stopping once 'unnamed' is empty is safe, since the set only shrinks, but it doesn't help when packs are really unindexed. Only the single call in the fork removes the cost.


#### 106. Pack findings are gathered in quadratic time, so a check of a badly damaged large repository crawls

`backup/src/rustic/parse.rs:437` · performance · older than the rewrite · review id 02-6

**Problem:** `Findings::add_pack` scans all of `packs` for each new finding. `add_packs` also scans all of `errors` for each error of the second check (`self.errors.contains(&e)`). Both lists can hold one entry per pack. The rewrite gave `packs_with` and `index_packs` a set, but left these two.

**Why it matters:** State: the `data/` folder of a 4 TB repository is lost, so about 100,000 packs are missing, each with an `[ERROR]` line. `add_pack` makes about 5 thousand million string comparisons. It does so in the thread that reads rustic-bko's standard error, so rustic-bko waits on a full pipe meanwhile. `add_packs` then compares up to 100,000 lines with 100,000 others. The check takes minutes longer just when the user wants the answer.

**Fix:** Keep a private `HashSet<(String, PackTrouble)>` of the findings already in `packs` (derive Hash for `PackTrouble`), and update it in `read_again` too. In `add_packs`, build a `HashSet` of `self.errors` once before the loop.

**What the second check found:** add_pack scans self.packs for each finding, and packs has no limit. add_packs scans errors, which MAX_LISTED limits to 100,000 on each side. With about 100,000 missing packs that is thousands of millions of short comparisons: an estimated half a minute to a few minutes, only in a repository that has lost most of its packs. The second scan matters only when the packs are then read by name.

**Correction to the fix (this one counts):** ok. Keep the set in step in read_again's retain and push. Tests that build Findings with a 'packs' list by hand would have an empty set, so leave the set out of the comparison (Findings derives PartialEq) or build it on use.


#### 107. A password typed in the REST URL stays on screen when the line wraps

`backup/src/setup/ask.rs:785` · security · older than the rewrite · review id 03-2

**Problem:** Terminal::target removes a URL that may hold a password with "\x1b[1A\x1b[2K\r", which clears exactly one screen row. The prompt takes 40 columns and the suggested path is the install ID (normally a 36-character UUID), so a URL with a login nearly always takes two or more rows on an 80-column terminal. In addition, has_login looks for '@' only before the first '/', so a password with a raw '/' in it is not cleared at all.

**Why it matters:** Input on an 80-column terminal: rest:https://bob:hunter22@backup.example.org:8000/<uuid>. The cursor goes up one row and clears only the tail of the URL. The first row, with `bob:hunter22@`, stays on the screen and in the scroll-back, though the comment says the password is taken off the screen. The case rest:http://bob:pa/ss@host/x is never cleared.

**Fix:** Clear all the rows the line took: (prompt length + typed length) / terminal width, rounded up, with the width from TIOCGWINSZ. Or use Self::CLEAR here, as words() does, then show the question's header again. Decide whether to clear with the rule url_shown uses (a ':' before the last '@' after ://), not has_login.

**What the second check found:** The sequence clears one row. The prompt is 40 columns wide, so a URL with a login and the suggested UUID path wraps at 80 columns, and the first row with user:password stays. has_login cuts at the first '/', so 'bob:pa/ss@host' is never cleared. Lowered: setup tells the person to give only USER@ and refuses a password in the URL, so this is a typing mistake shown on that person's own terminal.

**Correction to the fix (this one counts):** Use Self::CLEAR (it clears the scroll-back too), then show the question's header again if wanted. Counting rows is fragile: answer() trims the text and doesn't give the typed length, and wide characters differ. Decide with url_shown's rule (a ':' before the last '@' after '://'). Change the test at ask.rs 1573.


#### 108. Ctrl-C at a setup prompt leaves the new bundle's folder in /usr/local/lib

`backup/src/setup/ask.rs:983` · edge-case · older than the rewrite · review id 03-4

**Problem:** The comment on interrupted_at_prompt says nothing is lost when the signal ends the program at a prompt, because the work folder is the namespace's own tmpfs. But steps() writes the whole bundle to /usr/local/lib/.backotter.new (running.stage) before the password, keyboard, hint, recovery, excludes and hooks prompts. The handler ends the process with the signal's default action, so Staged's Drop never runs.

**Why it matters:** Setup from a tarball, then Ctrl-C at the password prompt: .backotter.new, with the bundle's three programs, stays in /usr/local/lib. A later setup removes it only when it has to write a new bundle. If the installed bundle is already the same one (Held::Same), setup never removes it, because only `bko-backup install` calls clear_leftovers. The same holds for `.backotter.old` from a swap that was killed.

**Fix:** In steps(), call install::clear_leftovers for a tarball bundle after commit, as place_only does, and say its lines. Correct the comment: the staged bundle beside the installed one is left, and the next setup removes it.

**What the second check found:** steps() stages into .backotter.new before the password, keyboard, hint, recovery, excludes and hooks prompts. on_stop restores the default action and kills the process, so Staged's Drop never runs. stage() returns Held::Same before its remove(&new), and the only non-test caller of install::clear_leftovers is place_only.rs. The leftover is harmless, and the next setup that writes a bundle removes it.

**Correction to the fix (this one counts):** ok: only for Kind::Local, after commit. The comment should say that the staged bundle can be left behind.


#### 109. Setup offers locked LUKS partitions and swap as backup targets

`backup/src/setup/mod.rs:450` · edge-case · older than the rewrite · review id 03-7

**Problem:** target_offers lists every device in facts.uuid_of, which is every link in /dev/disk/by-uuid. udev makes such links for LUKS containers and swap areas too. The offer shows no type, and check_target accepts such a UUID.

**Why it matters:** A backup drive with a locked LUKS partition is plugged in. The list has "sdb1, UUID ..., on sdb (...)", and the person picks it. Setup then asks about the disks, dumps the layout and stages the bundle, and fails only in mount_drive with mount's own error about the type. check_target's helpful text ("is the backup drive plugged in, and unlocked if it is encrypted?") is never shown, because the UUID was found.

**Fix:** Pass the type from the dump of all disks (inv.full, `content.type`) or from udev to target_offers and check_target. Leave out what isn't in TARGET_TYPES, or show it as "encrypted, locked: unlock it first". Refuse a LUKS or swap UUID in check_target with that text.

**What the second check found:** gather_links puts every by-uuid link in uuid_of, and target_offers and check_target look at no type. udev's standard rule makes by-uuid links for the usages filesystem, other (swap) and crypto (known from udev, not checked on a host). mount_target then tries to mount the node, so the failure comes only after the disk questions and the staging, with mount's own error. Nothing is written to the drive.

**Correction to the fix (this one counts):** ok. Refuse LUKS and swap in check_target with its existing 'unlocked if it is encrypted?' advice. When the type isn't known, keep the offer: mount_drive still checks TARGET_TYPES.


#### 110. An error at the hooks question doesn't say that a new repository was made

`backup/src/setup/mod.rs:1266` · correctness · older than the rewrite · review id 03-5

**Problem:** ask_hooks runs after open_with_key has made the repository and added the recovery key, but its error goes out with a plain `?`. The later steps up to the writing of the state use opened.left_by to add "a new repository was made at ...: setup again takes it". The module doc says "A setup that stops after making a repository says so".

**Why it matters:** First setup at a terminal, with the end of the input (Ctrl-D) at "Add this hook?" or "Keep it?": setup ends with only "setup stopped: the terminal gave no answer". The person isn't told in the error that a repository now exists or that running setup again takes it, and may choose another target or delete it.

**Fix:** Map the error: `s.ask_hooks(...).map_err(|e| opened.left_by(e))?`. Or ask the hooks before open_with_key, as with the other questions, since the answer doesn't depend on the repository.

**What the second check found:** ask_hooks(...)? is the one failing step between open_with_key and write_state that lacks left_by, while the module doc promises the text. Ctrl-D there gives no_answer. Its effect is small: make_repository has already said 'made a new repository at ...' on the terminal, and SETUP_MADE is written, so setup again does take it. Only the advice is missing from the error.

**Correction to the fix (this one counts):** ok: map the error with opened.left_by. Leave the order of the questions as it is.


#### 111. The reason given for a btrfs read live names swap files that aren't there

`backup/src/snap/btrfs.rs:517` · correctness · older than the rewrite · review id 03-6

**Problem:** The swap-file rule drops every bind below the path of the subvolume that holds the swap file, separately mounted entries too. When none is left, the reason is "every subvolume it has in the tree holds an active swap file". When some are left, `said` names only the subvolume with the file, and the entries below it are read live with no line of their own (snap/mod.rs gives them the reason "it holds an active swap file").

**Why it matters:** A usual layout: @ at /, @home at /home, and an active swap file directly in @ (/swapfile). /home has no swap file, but the result says every subvolume holds one. The user looks for a swap file in /home, finds none, and doesn't learn that moving the one file to a subvolume of its own would bring all the snapshots back. (Reading what is below it live is the documented design. Only the message is wrong.)

**Fix:** Keep the paths that binds.retain removes and name them in the `said` line: "... read live, and with it what is under it: /home". For the last case say "nothing is left to snapshot: PATH holds the active swap file FILE, and what is under it is read live with it". Give those entries in snap/mod.rs the reason "it is under PATH, which holds an active swap file".

**What the second check found:** binds.retain drops every bind under the swap holder's path, separately mounted entries included. With @ at / and @home at /home, nothing is left and the reason claims that every subvolume holds a swap file. When some are left, snap/mod.rs gives the dropped entries 'it holds an active swap file'. The tests (btrfs.rs, '/' and '/srv' with /swapfile) fix the wrong text. The live reading itself is the documented design; only the words are wrong.

**Correction to the fix (this one counts):** ok. The test at btrfs.rs 1078-1082 and those that compare 'said' must change with it.


#### 112. The LVM watch ignores a thin pool whose fill level lvs leaves blank

`backup/src/snap/lvm_live.rs:338` · edge-case · older than the rewrite · review id 03-1

**Problem:** check() resets found.unread to 0 as soon as `lvs` exits 0. check_room() then calls lvm::at_ceiling(p.data, p.meta, stop_pct), which returns None ("not at the ceiling") when both percentages are None. So a pool whose data_percent and metadata_percent are blank counts as healthy and as read, on every check.

**Why it matters:** State: a thin snapshot is held, and `lvs` lists the pool but leaves its percentages empty (dm-thin status failed, or the pool can't be queried). The watch never counts the read as failed and never sets HALT, so the backup goes on while nobody knows whether the pool is filling. A full pool gives write errors to every thin LV of the running system. The module doc and docs/design/bko-backup.md ("the room unreadable 3 times in a row with a thin snapshot held sets a halt flag") promise a stop. lvm::thin_blocked already treats the same blank as "couldn't be read" before the snapshot is made.

**Fix:** In check(), after read_lvs succeeds, treat the read as failed for a thin snapshot whose pool is listed with data or meta None: raise found.unread instead of resetting it, and call room_unread at UNREAD_MAX. Still run check_room, for the classic snapshots and for a percentage that is known. Add a test with a blank data_percent and metadata_percent.

**What the second check found:** check() sets unread to 0 when lvs exits 0, and at_ceiling(None, None) is None, so a pool with blank percentages counts as read and healthy for ever. thin_blocked treats the same blank as unreadable, and the design promises a halt after 3 unreadable reads. Lowered: percentages must turn blank during the run while the pool still works and is filling. lvs mostly leaves them blank for a pool that has already failed, where the harm is done.

**Correction to the fix (this one counts):** Mostly right. room_unread marks every thin LV held, so with two pools it would also put the healthy pool's LVs in lvm-live until setup is run again. Count unread per pool, or pass room_unread only the pools that are blank. Treat a blank data or metadata percentage as unread, as thin_blocked does, and still run check_room.


#### 113. Removing a run's ZFS snapshot takes any error with "busy" in it, a dataset's name too, for a busy snapshot

`backup/src/snap/zfs_live.rs:371` · correctness · older than the rewrite · review id 04-4

**Problem:** `destroy` tests o.stderr.contains("busy"). sweep.rs had the same test and it was fixed there (commit 69c0b7591, `says_busy`), as a name such as tank/busybox matches whatever went wrong. This copy was left, and its comment says so.

**Why it matters:** For the dataset tank/busybox, whose run snapshot somebody cloned meanwhile, zfs says that the snapshot of tank/busybox has dependent clones. `destroy` retries for 5 seconds, then says the snapshot is busy, held by a process in .zfs/snapshot, and that the next run reads the pool live. None of that is true: the next run's sweep judges the same error by `says_busy`, counts it as a failure, and stops the run with sweep_failed (exit 1). The person looks for a process that doesn't exist.

**Fix:** Move `says_busy` out of sweep.rs's private `linux` module (pub(crate)), use it in zfs_live.rs `destroy`, and delete the comment that excuses the loose match.

**What the second check found:** destroy() in zfs_live.rs tests stderr.contains("busy"), so any failure for tank/busybox@... is retried 10 times at 500 ms and then reported as busy, with the promise that the next run reads the pool live. The next run's sweep uses says_busy, counts the same error as a failure and stops with sweep_failed. Commit 69c0b7591 fixed exactly this in sweep.rs only. The comment here describes the loose match but doesn't justify it. It needs a dataset name with 'busy' in it and a destroy that fails for another reason. The harm is a wrong message and a 5-second wait.

**Correction to the fix (this one counts):** ok. says_busy is a private function inside sweep.rs's private `mod linux`, so it must be made pub(crate) and re-exported or moved. zfs_live.rs is Linux-only too, so that works.


#### 114. Text read from a plugged-in stick is printed to the terminal with its control characters

`backup/src/stick/find.rs:417` · security · older than the rewrite · review id 04-2

**Problem:** Strings from the stick's own files go unfiltered into messages: the marker's `platform` (line 417), `label` and `fat_serial`, stick.json's `image_id` (line 689), the other machine's `install_id` in write.rs `other_machine`, and the label and serial in the YES prompt in cmd.rs `make_again`. parse_marker accepts any string for these, the JSON parser decodes \u001b, and Report::say and api::write_stderr write the text as it is.

**Why it matters:** A stick whose marker has "platform": "\u001b[2J\u001b[1;1H..." makes `bko-backup run` or `stick`, typed at a terminal as root, send those escape codes to it. They can clear or rewrite what was said, or change the wording of the prompt that asks for YES. The same bytes go into the log and are acted on when somebody prints it.

**Fix:** Clean the text in one place: in Report::say, `note` and Live::confirm, replace every char::is_control character (line ends are already split off) with a visible escape or a space, as store.rs `clean` does for README.txt. Or refuse a marker or stick.json whose strings hold control characters, in parse_marker and stick_document.

**What the second check found:** parse_marker takes any string for platform, label, fat_serial and image_id. refusal() and read_config put them in messages, and make_again puts label and serial in the YES prompt. Report::say and api::write_stderr write them unfiltered. store.rs cleans the same kind of text for README.txt, and bko-rescue filters it too. It needs a hostile stick and somebody at a terminal, and the effect is only on what is displayed.

**Correction to the fix (this one counts):** ok. Filtering in Report::say and in the confirm prompt covers most of it. Errors printed through exit/api (Stop texts) need the same filter, since they don't go through Report::say.


#### 115. A stick whose marker can't be looked at counts as no stick, not as unreadable

`backup/src/stick/live.rs:108` · edge-case · older than the rewrite · review id 04-3

**Problem:** Any error of metadata() on the marker gives Ok(None), which means "some other image's stick". Only a missing file should. Media::marker's contract in mod.rs says None is for "no such file" and a failed read is an error, and the design gives an unreadable marker the code `unreadable`, exit 3.

**Why it matters:** A rescue stick going bad gives an I/O error on the `.disk` folder. `bko-backup stick` then exits 4 with "no BackOtter rescue stick is plugged in" while it is plugged in. A run says "no rescue stick is plugged in: none written", which isn't kept in the result, so nobody learns that the stick is failing. The function's comment admits that it ignores the kind of error, but gives only "as a rule there is no such file" as the reason.

**Fix:** Match on the error's kind: NotFound and NotADirectory give Ok(None), and any other error gives Err(format!("/{MARKER}: {e}")). find() then puts the disk in `unreadable`, and `no_stick` gives exit 3. Correct the comment on read_marker too.

**What the second check found:** `let Ok(md) = metadata(..) else { return Ok(None) }` turns EIO into 'some other image's stick', so the disk isn't put in Finding.unreadable and no_stick gives 'no stick' in place of the code `unreadable`. The trait's contract (stick/mod.rs 68-75) says None is for 'no such file' and a failed read is an error. The design gives an unreadable marker the code `unreadable`. The function's comment admits the behaviour but gives no reason to want it. It needs an error on the lookup only, as a failed mount or read is already reported. Older.


#### 116. The tree module's text says that everything is read live, but entries may come from snapshots

`backup/src/tree/mod.rs:26` · comment · older than the rewrite · review id 05-4

**Problem:** The module text ends with `Everything is read live in this step (live in the capture table): the snapshots are BB8's.` Since the snapshots were built, the types in this same file say otherwise: `Origin::View` and `Origin::Nested` are read-only mounts of snapshots, and build.rs binds them into the tree.

**Why it matters:** A maintainer who relies on it would take the `View` and `Nested` arms in build.rs, `hidden_by` and `check_source` for dead code, or would record a tree entry as `live` in the capture table when it was read from a snapshot.

**Fix:** Replace the sentence with: `The plan made here has each source live, by its hint, or as a dataset to mount for the run; snap::apply then swaps in the views of the snapshots the run made, and build.rs binds what the plan has by then.` Keep the last sentence, that nothing here writes to the machine's disks.

**What the second check found:** The module text says 'Everything is read live in this step (`live` in the capture table): the snapshots are BB8's', while Origin::View and Origin::Nested in the same file are read-only mounts of snapshots, snap::apply puts them in the plan, and build.rs binds them. The sentence is from build step BB5 and is out of date. The enum's own comments soon correct a reader, so the harm is small.


#### 117. The layout that a backup keeps is worked out twice for each plan, with a full load plan each time

`backup/src/tree/mod.rs:431` · performance · older than the rewrite · review id 05-3

**Problem:** `judge` calls `stored::stored(layout, setup)` for the warnings, and `restorable::refused` on the next line calls it again with the same arguments. Each call clones the whole layout, works out the devices again and, in `without_refused`, plans a complete `bko-holt load`: once, and once more for each left-out device while load still refuses something. A run also calls `stored` itself just before `tree::plan`.

**Why it matters:** A run does this work three times. Setup does it twice for each question, since `leave_out_uncovered` calls `tree::uncovered` again after every answer. With several left-out partitions that load can't make (HFS+, say), each `stored` clones and plans the layout once per left-out device, so the cost doubles for nothing.

**Fix:** In `judge`, compute `let kept = stored::stored(layout, setup);` once. Pass it to `restorable::warnings(&kept)`, and give `restorable::refused` a parameter `kept: &Value` to use in place of its own call. A run can hand over the `kept` it already has in the same way.

**What the second check found:** judge calls stored::stored(layout, setup) for the warnings, and restorable::refused calls it again with the same arguments. run/mod.rs calls it once more just before tree::plan. Each call clones the layout, and without_refused runs load's whole plan at least once ('Each count is a whole plan of load'). It is pure CPU work, small beside a backup. Older; the rewrite removed a further call.

**Correction to the fix (this one counts):** ok. refused() still needs `layout` for labels_taken and unusable_disks, so `kept` is an extra parameter, not a replacement. Three tests in stored.rs call refused() and need the new argument.


### bko-mondo

#### 118. check says nothing of a path in an attribute list that unpack will report as bad_name

`mondo/src/check.rs:523` · edge-case · older than the rewrite · review id flow-mondo-1

**Problem:** `lists` in check.rs cleans the path of an xattr block only to count its room, and drops the error: `if let (Some(room), Ok(path)) = (&mut room, RelPath::clean(&block.path))`. ACL blocks' paths are not looked at at all. `unpack` (`meta::clean`, called by `xattr_block` and `acl_block`) puts the same path on the report as `bad_name`, which is a loss.

**Why it matters:** Input: an otherwise sound backup whose xattr_list.N.gz or acl_list.N.gz has a block `# file: ../x` (or one with a name over 255 bytes). `check` ends with exit 0 and "no damage found"; after the disks are erased, `unpack` of the same media ends with exit 4 and a bad_name line. The doc comment of `check::run` promises that what is damaged is on the report "under the codes `unpack` would give it". gzip's CRC makes chance damage of this kind unlikely, so mostly a crafted or wrongly made list is concerned.

**Fix:** In `lists`, clean the path once for each block of both lists. On an error, call `report.incomplete(Item { set: n, ..Item::about(Code::BadName, no_slash(&block.path), why) })`, and use the clean path for `room.attributes`. `each_block` must then hand the closure the report instead of only `&mut Counts`. Add a test beside the one that expects `bad_name /../x` for a big file.

**What the second check found:** Traced: check.rs `lists` uses RelPath::clean(&block.path) only inside `if let (Some(room), Ok(path))`, so a bad path is dropped without a word, and ACL blocks' paths are never looked at. XattrList::block and AclList::block pass the path on unchecked. unpack's meta::clean reports the same path as incomplete with bad_name. This breaks check::run's promise that damage is on the report under the codes unpack would give. Only a wrongly made or crafted list triggers it, and what is lost is that block's attributes.

**Correction to the fix (this one counts):** ok. Hand the closure `&mut Report` in place of `&mut Counts` (each_block uses the report only between calls, so the borrow is fine). Clean the path whether or not there is a room. Keep the counts as they are, or skip a refused block as unpack does.


#### 119. A subvolume mounted by hand above its own place comes back as plain files, though `load` can now mount it

`mondo/src/layout/btrfs.rs:1186` · correctness · older than the rewrite · review id 31-3

**Problem:** `Plan::way` says that it follows bko-holt's `unlisted_btrfs`, but lacks a rule that is there now (`hides`, from f30ffb115): a mount by hand at a directory above the subvolume's own place hides that place, so the own place doesn't count as a second copy. mondo still returns `Way::Twice` and leaves the mount out of `backup_sources`.

**Why it matters:** Input: @rootfs at /, and @rootfs/var/www/html mounted by hand at /var/www. `shown_at` gives /var/www/html through /, which is held, so the result is `Twice("/var/www/html")`. The restored html subvolume is empty and its files lie as plain files in /var/www. bko-holt's own rule would mount the subvolume at /var/www and put the files back into it. The user is told by `mount_empty`, but the misplacement is avoidable. A user who adds the source to the layout is refused, because `not_mounted` uses the same old rule.

**Fix:** In `way`, drop from `shown` each place that isn't AT itself but lies below AT, where AT lies below the mount that shows it: `place != at && is_below(place, at) && is_below(at, by)`. Then update the table row for `@rootfs/var/www/html` in mondo-layout.md, and compare with bko-holt's plans.

**What the second check found:** bko-holt's unlisted_btrfs now drops a place that the mount by hand itself hides (`hides`), and Plan::way has no such rule. For @rootfs/var/www/html at /var/www it returns Twice, so the mount isn't in backup_sources and `load` doesn't mount it. The files become plain files in /var/www and the subvolume stays empty. The design says that the layout decides "by the same rule", so this is drift. The harm is small: the setup is odd, no file is lost, and the open point mount_empty (level loss) names both places and says to move the files. The present result is also written in the design's table and pinned by the test a_subvolume_whose_own_place_was_hidden_is_told_to_stay_empty.

**Correction to the fix (this one counts):** The condition matches bko-holt's `hides`. Its extra guard `may_be_hidden` isn't needed here, since `shown` has only mounts that nothing hid. The fix must also change the case `itself` in that test and the table row in mondo-layout.md. It changes restore output, so by the project's rules it needs the user's approval and a comparison.


#### 120. Comments send the reader to bko-holt functions that are gone or have moved

`mondo/src/layout/btrfs.rs:1198` · comment · older than the rewrite · review id 31-6

**Problem:** The comments on `idle` (line 1198) and `passed_over` (line 2402) name `noauto_unmounted_kind` in holt/src/load/unlisted.rs. It is now `unmounted_kind`, with another rule. The comment on `timeshift` (line 1363) names `timeshift_snapshot` in holt/src/load/commands.rs, which is in commands/btrfsplan.rs and leaves the test of the name to `shared::timeshift_name`.

**Why it matters:** These functions are copies that must agree with bko-holt, and the comments are the only link between the two. A maintainer who looks for the name finds nothing and can't see that the rule has changed. That is how the first finding stayed unseen.

**Fix:** Name the present functions (`unmounted_kind` with `needs_line`; `shared::timeshift_name` and `unbacked` in commands/btrfsplan.rs). Put a comment at each of them in bko-holt that mondo/src/layout/btrfs.rs copies the rule.

**What the second check found:** grep finds `noauto_unmounted_kind` only in mondo's two comments. bko-holt has `unmounted_kind`, with a wider rule. `timeshift_snapshot` still exists, but in commands/btrfsplan.rs, and its name test is in shared::timeshift_name. The code is a copy that must agree with bko-holt, so a stale pointer does mislead.

**Correction to the fix (this one counts):** ok. `idle` and `passed_over` follow the old rule, so say so in the comments, or change the rule together with 31-1.


#### 121. `is_part_of` takes sda10 for a partition on sda1, so sda1 is left out of the unknown devices

`mondo/src/layout/btrfs.rs:1909` · edge-case · older than the rewrite · review id 31-5

**Problem:** The function accepts any digits after the disk's name, and doesn't ask for a `p` where that name itself ends in a digit. So `sda10` counts as a partition on `sda1`, and `nvme0n1p10` as one on `nvme0n1p1`.

**Why it matters:** Input: a disk that fdisk's list lacks and /proc/partitions has, with ten or more partitions (sda, sda1 to sda10). `whole` is true for sda1, so it is passed over as if it were a whole disk. If the others are known, `btrfs_devices` isn't raised at all. Otherwise its text doesn't name sda1.

**Fix:** If DISK ends in a digit, require the `p`: `let rest = if disk.ends_with(|c: char| c.is_ascii_digit()) { rest.strip_prefix('p') } else { Some(rest) };`. disks.rs (`ends_in_digit`) and fdisk.rs (`part_number`) already have this rule.

**What the second check found:** is_part_of("sda10", "sda1") leaves "0", all digits, so it is true. In the last loop of unknown_devices `whole` is then true for sda1, which is passed over. It needs a disk that fdisk's list lacks and /proc/partitions has, with a partition numbered 10 or more. The effect is a missing name, or in a narrow case a missing point.

**Correction to the fix (this one counts):** ok, if the function returns false where the `p` is missing (strip_prefix gives None), and also where PART doesn't begin with DISK.


#### 122. An extended partition on NVMe or eMMC is reported as an unknown device that the btrfs could have been on

`mondo/src/layout/btrfs.rs:1949` · edge-case · older than the rewrite · review id 31-4

**Problem:** The closure `number` in `unknown_devices` gets a partition's number by cutting off everything before the first digit of its name. For `/dev/nvme0n1p5` that leaves `0n1p5`, and for `/dev/mmcblk0p5` `0p5`. Neither parses. The test "does this extended partition hold logical ones" then always says no.

**Why it matters:** Input: an MBR disk nvme0n1 with the extended partition nvme0n1p4, the logical nvme0n1p5, and a btrfs. `can` is true for the extended one, and no record uses it. The layout gets the open point `btrfs_devices` (level `loss`): "There was something that nothing in the backup knows: nvme0n1p4", and a warning that the files may not fit. The same machine with /dev/sda has no such point.

**Fix:** Use the number that the parser already has: replace the closure and its use with `d.parts.iter().any(|p| p.number > 4)`. Add an nvme0n1 case to `what_can_hide_another_device_is_named`.

**What the second check found:** `p.device` is the whole path. Cutting `/dev/nvme0n1p5` before its first digit leaves `0n1p5`, which doesn't parse, so "holds logical ones" is always false on NVMe and eMMC. The extended partition is in no record, so it is named as unknown and btrfs_devices is raised. The design says that an extended one with others in it doesn't count. The harm is one false open point, on an MBR disk with an extended partition on NVMe or eMMC, plus a btrfs. The layout itself is right.

**Correction to the fix (this one counts):** ok: Part.number is parsed with the `p` handled. Remove the closure `number`; the import of Part is still needed by `can`.


#### 123. After --set vda.id=..., the page names fdisk as the source of an id that came from BOOTLOADER.MBR

`mondo/src/layout/disks.rs:879` · correctness · older than the rewrite · review id 32-1

**Problem:** In disk_id, the value to compare the answer with is `mbr.as_deref().or(log.as_deref()).map(|id| (id, FDISK))`. The MBR's signature is taken first, but the source is always given as "fdisk in Mondo's log". The normal path of the same function names BOOTLOADER.MBR correctly.

**Why it matters:** State: an MBR boot disk where BOOTLOADER.MBR has signature 6fbfc5db and fdisk has 11111111. The refusal says so and asks for `--set vda.id=...`. The user gives fdisk's value, 11111111. The open point then says: "the backup says 6fbfc5db ... the other value is from fdisk in Mondo's log". That is false: fdisk has the value that the user gave. The user is choosing between exactly these two sources, so the page misleads at the point of decision. The layout itself is right. The test at disks.rs line 2798 pins the wrong text and its comment admits it.

**Fix:** Keep the source with the value: `let backup = mbr.as_deref().map(|id| (id, "BOOTLOADER.MBR")).or(log.as_deref().map(|id| (id, FDISK)));`, as uuid_of in fs.rs does. Change the expected `why` in the test at lines 2798-2804 to match.

**What the second check found:** disk_id pairs `mbr.or(log)` with the constant FDISK, so the MBR's signature is said to be from fdisk. `answered` prints the source as given. The test at disks.rs 2798 pins exactly this text, with fdisk itself holding 11111111, and its comment admits it. The normal path of the function and nolog::id name BOOTLOADER.MBR correctly. Only the text is wrong; the values shown and the layout are right.

**Correction to the fix (this one counts):** ok. Change the test's comment too.


#### 124. Without fdisk's list, partitions laid out again can overrun the known disk size, and the refusal blames fdisk

`mondo/src/layout/nolog.rs:57` · edge-case · older than the rewrite · review id 33-2

**Problem:** `place` puts the partitions one after the other by number, rounds each start up to 1 MiB, and may add a 1 MiB BIOS boot partition. `size` then takes the disk's real size from /proc/partitions. Nothing compares the two here. `disks::one` finds the overrun through `impossible()` and refuses with `odd`, whose text says that the log's fdisk section isn't understood.

**Why it matters:** Example: a Debian cloud image on a 20 GiB disk with BIOS and GPT. vda14 (3 MiB) and vda15 (124 MiB) lie before vda1, which fills the rest up to the last usable sector. The fdisk section is missing from the log, but /proc/partitions is there. By number the order becomes vda1, a new 1 MiB vda2 (vda14 is over the 2 MiB limit for a BIOS boot partition), vda14, vda15. That ends at sector 41945088 on a disk of 41943040. The user gets "the log's fdisk section isn't understood: vda: vda15 isn't on the disk", though there is no such section and the backup is sound. The message doesn't say that `--set vda1.start=` and the like would help.

**Fix:** In `nolog::disk`, after `size`, compare the end of the last partition (plus the GPT copy) with `bytes`. If it is over, return a refusal of its own, such as `needs_log("the partitions of vda, one after the other by number, don't fit on the disk")`, and name the answers `--set vdaN.start=SECTOR` that put them right. Raising the limit for a BIOS boot partition that no row has from 2 MiB to 4 MiB would also avoid the needless extra partition on Debian and Ubuntu cloud images.

**What the second check found:** I worked the numbers again. vda1 from 2048, a new 1 MiB vda2, vda14 (3 MiB, over the 2 MiB limit) and vda15 end at sector 41945088 of 41943040. disks::one then finds "vda15 isn't on the disk" and uses `odd`, which blames the log's fdisk section although there is none. It is a refusal before anything is written, so only the message is wrong. It needs a log without a usable fdisk list but with /proc/partitions.

**Correction to the fix (this one counts):** Partly. A bare check in nolog::disk after `size` would come before two rules in disks::one: nothing is refused while a need is open, and with answers given the refusal is USAGE. It is better to choose the text in disks::one: needs_log instead of odd where the disk came from nolog. The higher BIOS boot limit is needed, not optional: with the extra vda2 there is no free 1 MiB on such an image, so start answers alone can't fix it. The limit alone doesn't help either: the layout still ends at 41943040, past the last usable sector.


#### 125. Two messages name a volume as dm-1, a name that the page shows nowhere else

`mondo/src/layout/refs.rs:1307` · readability · older than the rewrite · review id 33-4

**Problem:** The note `swap_unused` joins the layout's internal names (`dm-1`) without `work.called`. The open point `not_known` in `mounts` (line 1348) does the same with `{name}` and `{other}`. All other messages in this file use `work.called`, which gives GROUP/VOLUME.

**Why it matters:** Input: a machine with its swap on LVM and no line for it in fstab. The note says "made, but not used by /etc/fstab: the swap on dm-1", while the table of volumes on the same page has only `rl/swap`. The user can't tell which volume is meant.

**Fix:** In `unused`, map each name with `work.called(name)` before the join. In `mounts`, use `work.called(&name)` and `work.called(&other)` in the `why` text.

**What the second check found:** The keys of work.contents are the layout's names, `dm-N` for a volume, and `unused` joins them as they are. `mounts` does the same with `{name}` and `{other}`. The table of volumes shows only GROUP/VOLUME, and Work::called exists for this. The tests use partitions only, where both names are the same.

**Correction to the fix (this one counts):** ok. `idle` becomes a Vec<String>.


#### 126. The page marks the volumes of every LVM group as guesses when one is, and none for lvm_unchecked

`mondo/src/layout/show.rs:416` · correctness · older than the rewrite · review id 33-3

**Problem:** `volumes` works out one flag for the whole list: whether any guessed path ends with `/logical_volumes`. It doesn't look at which group that path belongs to. The other guess about volumes, `lvm_unchecked`, has the path of the group itself (`/storage/lvm/volume_groups/1`), so it never matches.

**Why it matters:** Case 1: two groups, one with a good /etc/lvm/backup file and one without. The sizes of the good group's volumes are shown with ` ?` too, although they are recorded. Case 2: a group whose file nothing confirms (`lvm_unchecked`, level `stop`). Its volumes are shown without ` ?`, although their sizes are a guess that can stop the restore. In both cases the table contradicts the list of open points below it.

**Fix:** Decide it for each volume. Find the index G of the volume's group (dm.vg) in storage.lvm.volume_groups, and set the mark if `guessed` has `/storage/lvm/volume_groups/G` or `/storage/lvm/volume_groups/G/logical_volumes`. Correct the comment above the line as well.

**What the second check found:** `volumes` works out one flag from any guessed path that ends with /logical_volumes, whichever group it belongs to. lvm_unchecked is a guess with the bare group path, so it never matches. With two groups, one without a file, the good group's sizes get ` ?`. With lvm_unchecked (level stop) no size gets one. The open points below the table are right, so only the marks mislead.

**Correction to the fix (this one counts):** ok. Compare for equality with the group's path: lvm_uuids and lvm_start use longer paths and must not set the mark.


#### 127. The test machine "/ on md0" never gets its RAID partition type: the text to replace isn't in the fixture

`mondo/src/layout/silent.rs:1628` · correctness · older than the rewrite · review id 34-2

**Problem:** `everywhere(&mut b, "28G 83 Linux", "28G fd Linux raid autodetect")` is meant to give vda3 the type fd. The deb fixture's fdisk line is `/dev/vda3 6000640 33552383 27551744 13.1G 83 Linux`, so nothing matches. `everywhere` doesn't check that it replaced anything, so the call does nothing, silently.

**Why it matters:** The modelled machine keeps the plain type 83. The partition type is a RAID sign of its own (signs.rs, `PartKind::Mbr(t) => *t == 0xfd`). The tests that remove one or two sources from this machine therefore never cover it, though the test's text says they do. Any other call of `everywhere` whose text goes stale is hidden in the same way.

**Fix:** Use `"13.1G 83 Linux"` -> `"13.1G fd Linux raid autodetect"`. Let `everywhere` count its replacements and assert that there was at least one; calls that may find nothing would need a variant without that check.

**What the second check found:** The deb fixture's fdisk lines are "976M 83 Linux" and "13.1G 83 Linux". "28G" occurs nowhere in that fixture, so the replacement at silent.rs 1628 does nothing, and `everywhere` checks nothing. The type sign is a separate check (signs.rs 497-503). vda3 is unused once the other records say md0, so it would count here. The modelled machine therefore lacks that sign in the tests that remove sources. This is test coverage only: signs.rs line 919 tests type fd by itself on another partition. The line is the same in c756c90c0.

**Correction to the fix (this one counts):** ok: use "13.1G 83 Linux" -> "13.1G fd Linux raid autodetect", and make `everywhere` assert at least one replacement. All 30-odd calls must be checked when the assert goes in, and the changed machine's tests must be run, as neither was done here.


#### 128. verify.rs says it uses only two tables of the maker's code, but it relies on much more of it

`mondo/src/layout/verify.rs:2` · comment · older than the rewrite · review id 34-3

**Problem:** The module comment says the checks "use nothing of `make`'s but `refuse`'s two tables". The code also calls `btrfs::for_load`, `btrfs::passed_over`, `btrfs::timeshift`, `btrfs::not_mounted`, `refs::hardware`, `refs::unhex`, `volumes::unlinked` and `tables::unescape`. Several of these are what the maker itself uses to build the layout.

**Why it matters:** A maintainer who trusts the comment believes that a fault in the maker is caught here by independent code. It isn't for these: refs.rs line 614 rewrites fstab's options with `for_load`, and check 17 asks the same `for_load` whether they are right. A wrong rule there passes both. The comment at `dm_name` shows that independence is the aim.

**Fix:** Name the shared functions in the module comment, and say that a fault in them isn't found by these checks (so their own tests have to). Or write out the small ones here, as was done for `dm_name`.

**What the second check found:** The module comment says the checks use nothing of make's but refuse's two tables. The code imports and calls btrfs::for_load, passed_over, timeshift and not_mounted, refs::hardware and unhex, volumes::unlinked and tables::unescape. The maker uses for_load itself (refs.rs 614, btrfs.rs 2354), and odd_subvolume asks the same function whether the result is right, so a wrong rule there passes both. The comment on dm_name shows that independence is intended. The comment is false and can mislead a maintainer. The old file has the same comment and imports.

**Correction to the fix (this one counts):** ok. Correcting the comment (name the shared functions, and say that their own tests must catch their faults) is enough. Writing copies of for_load or passed_over here isn't advisable.


#### 129. Two constants in volumes.rs hold the same LVM default for the first extent

`mondo/src/layout/volumes.rs:768` · readability · came with the rewrite · review id 34-4

**Problem:** `LVM_START` (line 655, "Where LVM has the first extent") and `FIRST_EXTENT` (line 768, "Where the first extent of a new PV is: LVM's usual") are both 1 << 20 and mean the same thing. Neither mentions the other.

**Why it matters:** `made_pvs` writes one of them as `pe_start_bytes`, and `odd_starts` measures a file's value against the other. Someone who changes one, for example for a disk that needs more, will not see that the other has to follow.

**Fix:** Keep `LVM_START` alone, move it above its first use, and use it in `made_pvs` too.

**What the second check found:** LVM_START (line 655) and FIRST_EXTENT (line 768) are both 1 << 20 and both described as LVM's usual first extent. odd_starts uses the first; made_pvs uses the second. Neither mentions the other. The old version had LVM_START and a bare `1 << 20` in made_up, so the rewrite named the literal a second time instead of using the constant. There is no wrong result today.

**Correction to the fix (this one counts):** Delete FIRST_EXTENT and use LVM_START in made_pvs (two places). It needn't be moved: it already stands above both uses. The text "from 1 MiB on" in guesses() is a third copy of the same number and should be derived from it or mentioned beside it.


#### 130. An overruled volume size is said to come from "the log" when it came from i-want-my-lvm

`mondo/src/layout/volumes.rs:973` · correctness · older than the rewrite · review id 34-1

**Problem:** In `sizes`, the known size of an LV comes either from the log (fdisk's bytes) or, where the log has none, from Mondo's record i-want-my-lvm (`LvmSize::Extents`). If the user gives `--set VG/LV.extents=N`, the backup's value is always passed on as `(n, "the log")`.

**Why it matters:** State: no usable /etc/lvm/backup file, no log or no fdisk section for the LV, and i-want-my-lvm has `lvcreate -l 12`. With `--set vg/swap.extents=20` the open point `overruled` says "the backup says 12 ... the other value is from the log". The log has no such value and may not be in the backup at all, so the user looks in the wrong place before accepting a layout.

**Fix:** Let the match return the source with the number: `(Some(bytes), _) => Some((bytes.div_ceil(extent), "the log"))` and `(None, Some(LvmSize::Extents(n))) => Some((n, "i-want-my-lvm"))`. Filter on n > 0 and pass that source to `work.marks.answered`.

**What the second check found:** Traced. In sizes() (volumes.rs 955-975) `known` is the log's bytes, or, when the log has no entry for the LV, LvmSize::Extents(n) from i-want-my-lvm. Both are passed on as (n, "the log"). Marks::answered (make.rs 198-222) prints "the other value is from the log" when --set differs. made_up() reaches this when no /etc/lvm/backup file is usable. The layout itself is right; only the source named in the open point is wrong. The old version has the same fixed text.

**Correction to the fix (this one counts):** ok. The match should return (n, source), the n > 0 filter should work on the pair, and the source should go to `answered`. For consistency, the `lvm_layout` guess in guesses() ("the mountlist and the log") has the same gap when a size came from i-want-my-lvm.


#### 131. unpack's percentage counts partition images that it never reads, so it stays far too low

`mondo/src/media.rs:954` · correctness · older than the rewrite · review id flow-mondo-2

**Problem:** `Media::total` adds the sizes of all big files' slices, partition images too. `unpack::Run::big_files` skips images (`filter(|b| !b.info.is_image())`) and never adds their size to `done`. `check` does read the images, so there the total is right.

**Why it matters:** State: a backup with 5 GB of file sets and a 45 GB image slice set (`-x`, NTFS), restored with `unpack` without `--layout`. The last progress lines ("attributes", "directory times", "writing to disk") say about 10 %, though all is restored. Whoever watches thinks that it hangs or stopped early.

**Fix:** Give `unpack` a total of its own: in cli.rs `run`, for `Command::Unpack`, sum the sets and only the big files with `!b.info.is_image()`, for instance by `Media::total(with_images: bool)`. Leave `check` and the counting pass of `room::enough`, which runs `check::run`, with the whole sum.

**What the second check found:** Traced: Media::total sums all big files' parts. cli.rs gives that one total to both commands. unpack's big_files filters out images and adds only what it reads to `done`, and the later steps report the same `done`. check reads images, so its percentage is right. The mondo-guided design has its front end work out the time left from these lines, so that estimate would be wrong too. Only the display is concerned.

**Correction to the fix (this one counts):** ok. Give the image-free total to unpack's Progress only; check and room::enough's counting pass keep the whole sum. The tests that call media.total() (media.rs 1431 and 2327, three in unpack.rs) need the new form.


### bko-rescue

#### 132. Pressing OK turns a disk found by its serial into "chosen by you" and drops its warning

`rescue/src/app/disks.rs:701` · correctness · older than the rewrite · review id 36-5

**Problem:** name_targets turns each automatic match into a --map when OK is pressed. The next plan then says matched_by "map", and where_it_goes treats that as the user's choice (`same = same_identity && !by_you`). The row loses "the same disk, found by its serial", says "chosen by you", and the line under the list that warns about newer files on the machine's own disk is gone.

**Why it matters:** Old disk 2 is matched by its serial. The user presses OK and comes back from Passphrases, or OK reports a problem with another disk. The overview now says that the user chose disk 2, and no longer says "It will be erased and refilled ... anything saved on it after that is lost". The warning is missing in the same way when the user picks that same disk by hand. Review still gives the warning, which limits the harm.

**Fix:** Return `own` from `t.same_identity` alone, so the warning shows however the disk was matched. For the row's words, remember which mappings name_targets made itself (a flag in self.map), and show "chosen by you" only for the others. The test at disks.rs 2131 pins the present behaviour and must change with it.

**What the second check found:** name_targets calls map_to for each automatic match on OK, so the next plan has matched_by "map". where_it_goes computes same = same_identity && !by_you, so the row changes to "chosen by you" and the own-disk line goes. bko-holt gives same_identity independently of --map (jsonout.rs 1156, holt-json.md 925). rescue-screens.md says a disk matched by its serial gets the line under the list. The row still says ERASED, and Review repeats the warning from same_identity alone before anything is written, so the harm is small. The old code has the same logic, and the test at disks.rs 2113 pins it.

**Correction to the fix (this one counts):** ok in substance: return own = t.same_identity, and let the plain-mode line (plain_own or PLAIN_ERASED) follow it too, not only the third value. That small part is enough for the warning. Telling automatic mappings from the user's own needs a mark in self.map or a separate list, set in name_targets and cleared when map_to is called from the disk list. The test must change with it.


#### 133. Two old disks put on each other's targets can't be exchanged on the Disks screen

`rescue/src/app/disks.rs:839` · edge-case · older than the rewrite · review id flow-rescue-4

**Problem:** one_disk offers only disks that no old disk uses, and this old disk's own. A disk used by another old disk is only listed as 'Already used', and no row or button frees a disk.

**Why it matters:** Input: a backup of two disks and a computer with two usable disks. The user puts old disk 1 on B and old disk 2 on A by mistake. Now old disk 1's list has only B, and old disk 2's only A. The screen doesn't say how to undo it. Going back to Snapshot and choosing the same backup keeps the mapping, as forget_disks runs only when the snapshot changes. The way out is to go back to the password screen and open the repository again, or to choose another backup and then this one. A user who doesn't find that restores the system to the wrong disk.

**Fix:** Offer the disks that other old disks use as rows too, marked 'used for old disk N; that one is asked again'. map_to already drops the other mapping of the same node, so the overview would then show old disk N without a target. Drop that old disk's --fit there as well, since map_to clears `fit` only for the disk being mapped.

**What the second check found:** Traced. one_disk offers only candidates whose target_of is None or this old disk. self.map changes only in map_to (from this list), in forget_disks, and in Review when a disk is left out. With two old disks on two usable disks, each list holds only its own target, so they can't be exchanged. Choosing the same snapshot again doesn't call forget_disks. The overview and Review name both pairs, so the user can see the mistake. Opening the repository again, or choosing another backup, clears it.

**Correction to the fix (this one counts):** Incomplete. Besides map_to dropping the other old disk's `fit`, fit_refusal must also drop the other old disk's --map to the same target from its trial plan. It now retains every mapping but this source's, so the trial plan would put two old disks on one target. The candidates' `sizes` do cover every source disk, so the rows can be drawn. Update rescue-screens.md section 5 as well.


#### 134. The comment on `headers` starts with "Their", which now refers to nothing

`rescue/src/app/mod.rs:351` · comment · older than the rewrite · review id 36-6

**Problem:** "Their directory in the session's, and the snapshot they are from" described the LUKS2 headers when it followed layout_headers. Four fields about the layout now stand between the two, so it reads as if it were about layout_note.

**Why it matters:** A maintainer can take this for the layout's directory and snapshot. The layout's snapshot is layout_for, and mixing the two up would match headers with the wrong backup.

**Fix:** Write: "The directory in the session's that holds the LUKS2 headers fetched (layout.rs, `header_dir`), and the snapshot they are from." Or move the field up to just after layout_headers.

**What the second check found:** mod.rs 351: "Their directory in the session's, and the snapshot they are from" stands after layout_for, layout_own, layout_none_in_backup and layout_note, so "Their" has nothing to refer to. The LUKS2 headers it means are described five fields earlier. The field's name, `headers`, limits the confusion. The old version is the same.


#### 135. A comment points to report.rs's stale_dev, which the rewrite removed

`rescue/src/app/mod.rs:796` · comment · came with the rewrite · review id 37-5

**Problem:** The comment where fat_id is read says it is for "the check before a write there (report.rs's stale_dev; rescue-ram.md, L4)". The rewrite of report.rs folded stale_dev into stick_gone and is_still, so no function has that name now.

**Why it matters:** This check stops a report or log being written to another disk that took the stick's device name. A maintainer who follows the comment finds nothing and may conclude that the check is gone.

**Fix:** Change the comment to "(report.rs's stick_gone and is_still; rescue-ram.md, L4)".

**What the second check found:** A grep finds stale_dev only in the comment at mod.rs 796. The old report.rs had the function (line 270). The new one has its check in stick_gone and is_still.


#### 136. After Back from Which machine?, the first machine chosen is used again without asking

`rescue/src/app/mod.rs:1745` · correctness · older than the rewrite · review id flow-rescue-3

**Problem:** open() asks Which machine? only while self.host is None. Nothing clears self.host when the user goes back from Which machine? to the password screen.

**Why it matters:** State: a typed address whose repository has backups of two hosts, A and B. The user picks A, goes back from Snapshot to Which machine?, and back again to the password. Enter with the kept password now goes straight to A's snapshots, and Back from there is the password screen. B can't be chosen unless the user goes back to Type a location and presses OK on the same address again. rescue-screens.md also says that Which machine? goes back to Type a location, which the code doesn't do.

**Fix:** In open(), for a typed location, work out the hosts each time the repository is opened: with more than one, set self.host = None and go to Step::Which; with one, set it. Or clear self.host in which() on Answer::Back when no store is chosen. Bring the sentence in rescue-screens.md into line with what the code then does.

**What the second check found:** Traced. which() sets self.host, and nothing clears it on Back. open() goes to Step::Which only while self.host is None, so Enter with the kept password goes straight to the first machine's snapshots. For a typed location only typed_address clears the host. The Snapshot screen shows whose backups they are, and typing the address again resets it, so the harm is small.

**Correction to the fix (this one counts):** ok. The smallest fix is to set self.host = None in which() on Answer::Back, for a typed location only; open_store already resets it for a store. Correct the sentence in rescue-screens.md that says 'Which machine?' goes back to Type a location.


#### 137. Wrong recovery words wipe the password that is still said to be kept

`rescue/src/app/mod.rs:2165` · edge-case · older than the rewrite · review id 36-4, flow-rescue-1

**Problem:** recovery() wipes `recovery-password` before it checks the new words. When the password in use came from an earlier recovery, self.password names that same file. If the new words are refused, self.password still points to the file that was wiped.

**Why it matters:** The user recovers with the words, reaches Snapshot, goes Back to the password screen, opens Recovery key again and mistypes a word, then goes Back. The password screen says "The password typed before is kept". Enter then runs rustic-bko with a --password-file that doesn't exist, and the user gets a general repository error.

**Fix:** Before the wipe, set self.password to None when it equals out_path. Or have bko-holt write to a second name and replace the kept file only once the words are accepted; that name must be added to SECRET_NAMES in sys.rs.

**What the second check found:** out_path is always session/recovery-password, and wipe_file unlinks it before the new words are checked. If self.password already names that file (an earlier recovery), the two refusal branches, a missing holt_cmd and a stopped job all return without clearing it. Repository then says the password is kept, and Enter calls open() with a --password-file that no longer exists, so rustic-bko fails with a general error. The user can get out by typing the password or the words again.

**Correction to the fix (this one counts):** ok: before the wipe, set self.password to None if it equals out_path. That covers every early return too. The second-file variant isn't needed.


#### 138. After the recovery key was accepted, Try again or a new login asks for all the words again

`rescue/src/app/mod.rs:2193` · correctness · older than the rewrite · review id 36-3

**Problem:** recovery() stores the recovered password and calls open() while the step is still Recovery. The step moves to Repository (opened_from_recovery) only when the open succeeds. On any other failure, Try again returns Go::Stay and shows the words screen again. < Use a key > goes to Login, and Login's Go::Back returns to the words screen as well. The comments on `login` and `retry_open` say that the kept password is then tried at once, but only repository() reads retry_open.

**Why it matters:** An sftp repository needs a key file, and the user starts with the recovery key. The 12 words are right and the server refuses the login. The user gives the key file and is then asked to type the 12 words again. The same happens with Try again after a short network failure. The password is in fact kept, but only Back shows that.

**Fix:** In recovery(), once `self.password = Some(out_path)` is set, call opened_from_recovery() and then open(). The step is then Repository for every later answer, and Try again and Login lead there. wrong_password() looks at the step to choose recovery_note, so give it that fact another way, for example a flag passed to open().

**What the second check found:** Traced through steps(). recovery() calls open() while step is Recovery. On a login failure, Go::To(Login) pushes Recovery; login() sets retry_open and returns Go::Back, which leads to Recovery, and recovery() never reads retry_open, so it asks for the words again. Try again returns Go::Stay, which is Recovery too. Only Back to Repository uses the kept password. This contradicts the comments on login() and retry_open. The harm is typing 12 words again.

**Correction to the fix (this one counts):** The fix as proposed is incomplete: with the step already moved to Repository, a wrong recovery password returns Go::Stay and lands on the password screen, where recovery_note is never shown. Simpler: keep open() as it is, and in recovery() look at its answer afterwards. If self.password is still set (so it wasn't refused as wrong) and the step is still Recovery, call opened_from_recovery() before returning the answer. steps() then pushes Repository for Login, and Try again stays on the password screen, which says the password is kept. wrong_password() needs no change.


#### 139. The marker `c002` matches inside hex IDs, so another repository error can be shown as a wrong password

`rescue/src/app/repo.rs:272` · correctness · older than the rewrite · review id flow-rescue-5

**Problem:** classify() looks for the bare text `c002` anywhere in rustic-bko's lower-cased standard error, and before every other marker. rustic-bko's errors also contain repository paths and object IDs in hex.

**Why it matters:** Input: a drive repository at .../backotter/machines/<install ID>/repo whose UUID contains `c002`, or an unreadable snapshot file whose 64-digit ID does. A read error or 'No repository config file found for `PATH`' that names it is then classified as WrongPassword. The right password is counted as wrong and its file wiped, each new try gives the same answer, and the real fault isn't named. For a given install ID the chance is small, but it then happens on every failure that names the path.

**Fix:** Match the code only as rustic_core prints it, at the end of its 'For more information, see: URL/C002' line: use the marker "/c002" followed by the end of the line. Or drop it, as the message 'no suitable key found' is matched as well. Add a test with `c002` inside a path and inside an ID.

**What the second check found:** classify() lower-cases the whole standard error and looks for the bare text `c002` before any other marker. rustic_core's errors carry paths and IDs, so an install ID or a 64-digit ID that contains c002 turns another failure into WrongPassword, and the password file is wiped. The chance is about 0.1 % for each 64-digit ID, and less for a UUID.

**Correction to the fix (this one counts):** The marker '/c002' alone breaks repo.rs's test what_rustic_said, which expects 'error [C002]' and 'Permission denied. [C002]' to be WrongPassword. Either match both '/c002' at the end of a line and '[c002]', or change those two test lines along with the marker. Dropping the marker needs the same test change. 'no suitable key found' already catches the real message.


#### 140. A copy to the stick that fails part-way leaves a cut-off file under the real name

`rescue/src/app/report.rs:651` · edge-case · older than the rewrite · review id 37-4

**Problem:** copy_in creates the file under its final name, then writes and syncs it. If write_all or sync_all fails, it returns the error and leaves the partial file. Restore logs go through save_to_stick_dir, which checks no room first and prunes only after a copy that succeeded.

**Why it matters:** The BACKOTTER partition has 200 KB free and the restore log is 1 MB compressed. The write fails with "no space left". The screen says the log is in RAM only, but the stick now holds a broken STAMP.log.gz that has used the last free space. Pruning is skipped, so later saves fail too. A later prune counts the broken file as one of the 10 kept logs. A second save under the same name fails with "File exists".

**Fix:** In copy_in, when write_all or sync_all fails, remove dir.join(name) (this call created it, by create_new) before returning the error.

**What the second check found:** copy_in opens the final name with create_new, and returns on a write_all or sync_all error without removing the file. save_to_stick_dir checks no room, and prunes only after a copy that succeeded. So a full partition keeps a cut-off .log.gz that uses the last space, and later saves don't prune. The log is still in RAM and the screen says so.

**Correction to the fix (this one counts):** ok. Remove the file only on an error after the create_new open succeeded, never when the open itself failed with "File exists". Then sync the folder.


#### 141. A followed restore's Done says how long it was watched, not how long the restore took

`rescue/src/app/restore.rs:2866` · correctness · older than the rewrite · review id 37-3

**Problem:** follow_run sets r.began to the time at which this bko-rescue began to follow. end_with and run_ended compute took_ms from it, and Done and end_elsewhere print it as "in N min". The earlier runs and the part of this run before the follow aren't counted.

**Why it matters:** bko-rescue is started again 34 minutes into a 36-minute restore, and the user chooses Follow. Done then says "[x] Finish   in 2 min" for the whole restore.

**Fix:** Write the restore's start time (r.began) into run.json in write_run_json, read it in run_file, and use it in follow_run. When run.json has none (an older bko-rescue), leave took_ms as None for a followed restore, so that no time is shown. The field Restore.t0 is set and never read: remove it.

**What the second check found:** follow_run sets r.began to the time the follow began, for a new Restore. end_with and run_ended compute took_ms from it, and done() and end_elsewhere print it as "in N min". write_run_json records no start time, so the figure is wrong for each restore followed from another bko-rescue. Only the displayed time is wrong. Restore.t0 is set and never read: the only read of a t0 is Run's, at line 348.

**Correction to the fix (this one counts):** ok. The start time read from run.json must be optional. When it is missing, both places that compute took_ms (end_with and run_ended) must leave it as None.


#### 142. The screen's look at a running restore's unit has no time limit, though systemd is known not to answer at times

`rescue/src/app/sys.rs:740` · edge-case · older than the rewrite · review id 38-3

**Problem:** `unit_show` runs `systemctl show` with `.output()`, which waits until systemctl ends. `OtherLoad::unit_ended` calls it from the screen's own tick, every 2 seconds, for the whole of a detached restore. The other questions to systemd (`ask`, `start_unit`, `unit_pid`) are bounded, because systemd may give no answer.

**Why it matters:** State: a real restore in its unit while systemd is slow or stuck, for instance under memory pressure or heavy disk load. Each tick that asks blocks until systemctl gives up by its own bus timeout, or for as long as it hangs. The gauge stands still and Cancel, the log and Shell don't react, then the next look blocks again. The restore itself goes on.

**Fix:** Spawn systemctl with its output to a pipe, wait with the file's own `end_within(&mut child, Duration::from_secs(5))`, and on no end kill it, `reap` it and return None (`unit_ended` then asks again later). The answer is three short lines, so the pipe can't fill.

**What the second check found:** unit_show uses .output() with no limit. Run::poll calls it through ended() and unit_ended from the screen's tick, for each detached load that this bko-rescue started. The other questions to systemd have a limit, because it may give no answer. A slow or stuck systemd therefore freezes the screen until systemctl's own bus timeout. The restore goes on.

**Correction to the fix (this one counts):** Right, but incomplete. `asked` is set before the question, so after a 5 s timeout the 2 s pause has already passed and the next tick blocks again at once. Set `asked` after the answer or the timeout, and wait longer after a timeout.


#### 143. systemd expands `$$` and `${NAME}` in a detached load's arguments, so it gets other text than was reviewed

`rescue/src/app/sys.rs:787` · edge-case · older than the rewrite · review id 38-1

**Problem:** `systemd_run_args` appends the program's arguments as they are. For a service unit, systemd-run leaves environment expansion on by default, so the service manager turns `$$` into `$` and replaces `${NAME}` inside any argument. The plan, status and dry run start bko-holt directly, so only the real restore is affected.

**Why it matters:** State: a Linux stick with systemd, and a typed backup folder `/mnt/usb/back$$up` (`repo::place` only refuses control characters and spaces in a path; `--snapshot ID:/path` can carry a `$` too). The password, snapshot list and plan all work with that address. The restore's `bko-holt load --repo` then gets `/mnt/usb/back$up`. Its commands name another repository, so by the code its hash differs from `--expect-plan` and it refuses with `plan_changed`. The restore can never start from the screens, and the message sends the person back to the disks.

**Fix:** In `systemd_run_args`, double every `$` in the arguments after `--` (work on the bytes, as paths needn't be UTF-8). That works with every systemd version. Or add `--expand-environment=no` before `--`, which needs systemd 254 or newer. Add a case with `$$` and `${X}` to the test `systemd_runs_load_with_kill_mode_mixed_and_the_small_environment`.

**What the second check found:** systemd_run_args passes c.args unchanged. For a service, systemd-run leaves expansion to the service manager, which turns `$$` into `$` and replaces `${NAME}` inside a word. repo::place accepts `$` in a local or sftp path. Plan and status start bko-holt directly, so only the committed load gets another repository, and --expect-plan or the repository itself then fails. The expansion rule is from systemd's documented behaviour; I didn't run it. It fails safely, before any disk is written, and needs `$$` or `${...}` in the address, which is very rare. A single `$` inside a word is left alone.

**Correction to the fix (this one counts):** Double each `$` only in c.args, not in everything after `--`. The program's path comes right after `--` and isn't expanded, so doubling a `$` there would break it. Don't double the --setenv values either. `--expand-environment=no` fails on systemd older than 254, so doubling is the better choice. Add the test case.


#### 144. Stopping a dry run waits for its bko-holt with no time limit, so a stuck disk hangs the console

`rescue/src/app/sys.rs:888` · edge-case · older than the rewrite · review id 38-2

**Problem:** `ChildLoad::kill` sends SIGKILL and then calls `c.wait()`. `RealJob::kill`, in the same file, explains why that must not be done: a child in uninterruptible sleep never ends, and the wait hangs the console for good. That fix (`reap` with KILL_WAIT) was made for jobs only, not for a dry run's load. `Drop` for `ChildLoad` calls the same `kill`.

**Why it matters:** State: a dry run whose bko-holt is itself blocked in a read of a failing disk, or of a repository on one. The screen calls `kill` when the events make no sense or the run isn't the dry run asked for, and `Drop` calls it when the person leaves. SIGKILL can't end the process, so `wait()` never returns: no key, no shell and no exit on that console, only a power cycle.

**Fix:** Replace `self.finish(c.wait().ok())` with `self.finish(reap(&mut c, KILL_WAIT))`, and repeat the reason in the comment. `finish` already takes an Option and gives status `Some(None)`.

**What the second check found:** ChildLoad::kill sends SIGKILL and then calls wait() with no limit. RealJob::kill in the same file avoids exactly that, and rescue-tui.md ("A job that won't die") records why. The trigger is narrow. Only a dry run is affected. The kill runs only when the events make no sense, when the run isn't a dry run, or when the program ends by a signal or hang-up with the run open; Cancel sends SIGTERM instead. bko-holt itself, not one of its child commands, must also be stuck in uninterruptible sleep at that moment. No restore is at risk.

**Correction to the fix (this one counts):** ok. `self.finish(reap(&mut c, KILL_WAIT))` fits, as finish takes an Option<ExitStatus>.


#### 145. A port with only an IPv6 address is shown as "cable in, but no address yet"

`rescue/src/app/sys.rs:1127` · correctness · older than the rewrite · review id 38-4

**Problem:** `has_route` reads /proc/net/route, which lists IPv4 routes only, and its answer is stored as `Port::has_address`. The rewrite renamed it from `ipv4_on`, so neither its name nor its comment says any more that IPv6 isn't looked at.

**Why it matters:** State: a network that gives IPv6 addresses only, and a backup server that is off. The Network screen says the port has no address yet. The person looks for a fault in the cable or router, when the port is up and the server is the problem. IPv6 servers are otherwise supported (`repo::host_and_port` takes `[...]`).

**Fix:** Also look in /proc/net/if_inet6 for a line whose last field is the port's name and whose scope field isn't `20` (link-local), and return true for either. Rename the function to `has_address`, and say in the comment that both families are read.

**What the second check found:** has_route reads only /proc/net/route, which holds IPv4 routes, and linux_ports stores the result as has_address. A port with only IPv6 therefore shows PORT_NO_ADDRESS ("cable in, but no address yet"), though IPv6 servers are accepted. The rewrite renamed ipv4_on to has_route, which dropped the only hint. It is one advisory line on the Network screen.

**Correction to the fix (this one counts):** ok. In /proc/net/if_inet6 the fields are address, index, prefix length, scope, flags, name; skip scope 20. Note one side effect: a port that has an automatic IPv6 address but still waits for IPv4 will then say "with an address".


#### 146. In plain mode a typed backup address over 256 characters is dropped without a word

`rescue/src/plain.rs:683` · edge-case · older than the rewrite · review id 39-2

**Problem:** In `choose_inner`, a typed line longer than INPUT_MAX (256 characters), or longer than LINE_MAX, falls into the same arm as an empty line and goes back to the choices with no message. The arm's comment, "No address in it: back to the choices", is wrong for those two cases.

**Why it matters:** A person who pastes a long address (for example a REST or sftp address with a long path) at `t) type the address` sees only the `Choose [...]` line again and isn't told why. They will probably try the same thing again. `input_inner` in the same file says "That's longer than N characters: type it again." for the same mistake.

**Fix:** Split the arm: for `Read::TooLong`, and for a `Read::Line(s)` with more than INPUT_MAX characters, call `self.out_too_long(ui::INPUT_MAX, "characters")?` before going back to the choices. Keep the silent return, and its comment, for a blank line only.

**What the second check found:** In choose_inner, a typed line over INPUT_MAX, or Read::TooLong, falls into the arm commented "No address in it: back to the choices", with no message. input_inner reports the same mistake. The silent drop is older; the rewrite added the comment, which is wrong for those two cases. An address over 256 characters is rare.

**Correction to the fix (this one counts):** ok. The words "type it again" would be followed by the choices, where `t` must be pressed again. Asking again at `> ` after that message would match the words better.


#### 147. While the Network screen waits for a server, plain mode ignores Ctrl-C and SIGTERM, and full screen reads no keys

`rescue/src/plain.rs:1070` · edge-case · older than the rewrite · review id 39-1

**Problem:** The time of the next tick is counted from a clock reading taken BEFORE `tick()` runs (`now` at line 1031, then `command_until(now + next_ms.max(10), ..)`). When a tick itself takes longer than `next_ms`, that time has already passed: `command_until` returns None at once, without a single `read`. In plain mode, `read` is also the only place that sees a caught signal. widgets/run.rs has the same fault (`now` at line 192, `tick_at = now + next_ms` at line 205): `Events::next` (term/event.rs line 188) then answers `Tick` before it reads fd 0. pipe/mod.rs `listen` (line 805) does it right: it reads the clock after the tick.

**Why it matters:** Choose Try again on the Network screen while the server silently drops packets, or its name doesn't resolve. Each tick is `sys.reachable(host, port, 1_500)`, which takes 1.5 to 3 s, with `next_ms: 500` (app/mod.rs lines 1417-1427). In plain mode, Ctrl-C, SIGTERM and SIGHUP are caught by app::run and so do nothing for all 16 ticks, about 24 to 48 s. In full screen, signals still work, but no key is read: `p` and `s` on the too-small notice are dead, and an Enter typed meanwhile lands in the next dialog, where it presses that dialog's button. The "N of 30 s" figure is also wrong: it adds 2 s a tick (1.5 + 0.5), but the 0.5 s never happens.

**Fix:** In plain.rs `progress_inner`, pass `self.line.now_ms() + next_ms.max(10)` to `command_until`, read after `tick()` returns. In widgets/run.rs `run_inner`, set `tick_at = self.io.now_ms().saturating_add(next_ms.max(10))` after the tick. Add a test for each with a ticker that moves the fake clock past `next_ms`, and check that a waiting key and a waiting signal are taken.

**What the second check found:** Both loops count the next tick from a clock read before tick(). The Network ticker blocks 1.5 to 3 s with next_ms 500, so the time has already passed. command_until then returns None without a read, and Events::next returns Tick before it reads fd 0. In plain mode read_polled is the only place that sees a caught signal, so Ctrl-C and SIGTERM wait for all 16 ticks. In full screen, signals are still seen, but keys stay in the terminal's buffer for the next dialog, and I found no flush. It is a bounded delay of 24 to 48 s, on one screen, while a server doesn't answer.

**Correction to the fix (this one counts):** ok. In run_inner, next_second is computed from the old clock and may also have passed. That costs one extra pass without a read, then the loop waits and reads as it should.


### Test scripts (from the saved list)

#### 148. Saved item 7: E2 is still not run in full on four systems, though every listed test name now exists

`testvm/holttest1d/holt-e2-accepted.md:7` · correctness · older than the rewrite · review id saved-7

**Problem:** Changed. The list was brought up to date on 2026-12-30 and 2026-12-31: all 655 lines name a test that exists now, so 0 names are gone. The 13 names of the old list that the rewrites removed were replaced. But the file itself says that only freebsd's run of 2026-12-29 is whole, and that the new `load::commands` lines have run on none of these systems.

**Why it matters:** About 3,000 test names are new since 625a1e316, and 45 of them are in the list. The file describes a check of the rewritten `load::commands` tests in a build that takes itself for FreeBSD, but none for the other rewritten modules. A new test there that assumes Linux makes step 2 FAIL on its first run, which can hide a real difference.

**Fix:** After accept.diff and ref.diff are in, run the unit tests once in a Linux build that takes itself for FreeBSD, as the file describes, and add the lines that are missing. Then run E2 in full on netbsd, illumos, openbsd and dragonfly. accept.diff's hunks for this file still apply (offsets only), and the names it adds exist.

**What the second check found:** The facts hold. The list has 655 lines. Its own header says that only freebsd's run of 2026-12-29 is whole, and that the new load::commands lines have run on none of these systems. A rough script found some 2,600 new test names since 625a1e316, and about 30 that aren't listed and that use a Linux disk tree or a mapping, so a false FAIL in step 2 is likely on the first run. This is known, unfinished test work that the file itself records, not a fault in the programs.

**Correction to the fix (this one counts):** ok. It is work to do, not a code fix. The full runs need the farm and the user's go-ahead.


#### 149. Saved item 6: three small gaps in the E2 scripts remain, with or without ref.diff

`testvm/holttest1d/holt-ref.py:139` · edge-case · older than the rewrite · review id saved-6

**Problem:** (a) holt-cross.sh's `make_sysroot` starts a guest and has no trap that stops it if the script is ended. (b) holt-ref.py's rsync of the results has no time limit. (c) holt-ref.py copies the results into the Mac's e2/PLAT without clearing it first, and ignores rsync's exit status.

**Why it matters:** (a) TERM during the sysroot copy leaves a 2 GiB guest and its port in use on a shared host. ref.diff makes this more likely, since it runs holt-cross.sh under `timeout`. (b) A host that stops answering during the rsync blocks the whole comparison. (c) If the copy fails, or the new run has fewer files, an older run's logs stay in e2/PLAT and are read as this run's.

**Fix:** (a) In holt-cross.sh's `make_sysroot`, just before `vm_boot`, set `trap 'vm_halt; exit 143' TERM`, and the same for INT and HUP; clear them after `vm_halt`. (b) Give the rsync call `timeout=1800` and handle `TimeoutExpired` as a failure of that platform. (c) Use `shutil.rmtree(dir, ignore_errors=True)` before `makedirs`, and make a non-zero rsync exit fail the platform.

**What the second check found:** All three hold. (a) make_sysroot has no trap, and vm_boot starts vm-run under setsid, so ending the script leaves the guest running. ref.diff's `timeout` around holt-cross.sh makes that more likely. (b) The rsync call has no timeout. (c) e2/PLAT on the Mac is only created, never cleared, and rsync runs with check=False. For (c), the verdict comes from the ssh output and not from those files, so an old log can mislead only a reader who uses the same NAME again.

**Correction to the fix (this one counts):** Mostly ok. For (a), `trap vm_halt EXIT` set before vm_boot, as holt-e2.sh does, is simpler and also covers the die paths. Clear it after vm_halt. A trap on TERM waits until the ssh in the foreground ends, unless the whole process group gets the signal, as it does from `timeout`. (b) and (c) are ok.


#### 150. Saved item 5: the E2 comparison can still say PASS when not every test ran

`testvm/holttest1d/holt_e2.py:484` · correctness · older than the rewrite · review id saved-5

**Problem:** `cmd_tests` reads a side's `failed` file only where that side has no results at all, and never checks that each built test binary has a row in tests.tsv. holt-e2.sh also keeps an earlier run's results in OUT, and has no time limit for the whole run.

**Why it matters:** The guest is lost after some test binaries have run on both sides. The binaries that never ran are not in `set(n) | set(x)`, so nothing reports them, and step 2 can print PASS. Results left in OUT by an earlier run can be judged as this run's.

**Fix:** Apply ref.diff. `git apply --check` passes with no offsets. None of its eight files has changed since 625a1e316, nor have vm-lib.sh, cmp-run.sh and build-round.sh, which they use. In a scratch copy with ref.diff, test_holt_cross and test_holtbuild pass on the Mac (66 run, 20 of them skipped there). Fix saved item 6 in the same commit.

**What the second check found:** Reproduced with made-up result folders: the native side had a `failed` file and one binary with exit 255 whose results were complete, and a second binary ran on the cross side only. holt_e2.py printed 'E2 step 2 netbsd: PASS'. The way there is narrower than described. A guest lost in the middle of a binary, or before the next one, leaves a row with exit 255 and no result line, and that is already a DIFF. PASS needs the guest to be lost just after a binary's last line on the native side, or old results in OUT from a run by hand (holt-ref.py clears the host's OUT first). A guest lost on the cross side leaves no native results, which already fails.

**Correction to the fix (this one counts):** ok. ref.diff applies with no offsets. Its ended_early and never_ran checks and its `fresh` function close both ways.


#### 151. Saved item 8: the og2 inventory test still fails, now for three functions of the split commands.rs

`testvm/og2/inventory.tsv:7` · correctness · came with the rewrite · review id saved-8

**Problem:** Changed. The four entries that were missing are no longer the cause. The check now misses three others, all new names from the rewrite of load/commands: `read_only_subvolumes` in commands/boot.rs, `read_back` in commands/format.rs, and `read_only` in commands/sharing.rs. No row names a function that is gone.

**Why it matters:** `the_inventory_holds` and `og2 self-test` fail on main, so a parser that really is new and untested would not stand out.

**Fix:** Add three rows to inventory.tsv, each `waiver` with its reason, because none of them parses untrusted text. boot.rs `read_only_subvolumes`: picks subvolumes from the parsed layout. format.rs `read_back`: builds a read-back step. sharing.rs `read_only`: builds the steps that make snapshots read-only.

**What the second check found:** Checked with a script of my own that uses the same prefixes. The three functions read_only_subvolumes (commands/boot.rs), read_back (commands/format.rs) and read_only (commands/sharing.rs) have no row in inventory.tsv. The other names my script printed that I looked at are test code, which the real check leaves out. The old commands.rs had only read_back, whose row now names commands/cmd.rs. So the_inventory_holds fails on this checkout.

**Correction to the fix (this one counts):** ok. Add three rows with four tab-separated columns, each `waiver` with a note; the check refuses a waiver without one. For format.rs's read_back, `layout` would match the cmd.rs row, and either passes.


## Left over from the batches

Each batch adds to these three lists. The details of a fix are in its commit message.

### Needs a comparison run (fsmeta/judge) and the user's approval before `main`

These fixes change what a restore writes, in the set-ups named.

- 1: BIOS, several disks: the boot loader comes from the disks under / and /boot.
- 2: md RAID 4, 5 and 6: made with a resync due, so parity is computed.
- 4: a ZFS pool renamed at the restore keeps a received mountpoint.
- 7: FreeBSD, GELI: a key file named only in loader.conf.local, loader.conf.d or rc.conf.d/geli is used.
- 8: a new backup holds a pool's bootfs that has its own mount point.
- 12: stick backup of openSUSE with systemd-boot behind shim: GRUB's tools don't run.
- 13: Gentoo's bls layout with the kernels on an XBOOTLDR /boot: restored, was refused.
- 15: a GRUB line that extends itself: the key file gets its LUKS keyslot back.
- 16: btrfs quota limits are set at the end of the boot stage.
- 18: GRUB_ENABLE_CRYPTODISK=yes: a keyslot that GRUB can open is kept.
- 19: fstab lines with norecovery, rescue= and the like: load mounts without those words.
- 21: XFS with an external log under 64 MiB: made, failed before.
- 27: --reformat onto btrfs, with a swap file whose fstab line has its own path as the second field: made again without copy-on-write. A system that hibernates into a swap file on another filesystem: restored, was refused.
- 28: --reformat of a system that boots only from unified kernel images: the boot stage ends, failed before.
- 32: OpenRC's conf.d/dmcrypt with a target= or swap= line that can't be read: the volume before it gets a keyslot for its own key file, not for the next one's; the unread volume gets none.
- 33: FreeBSD, GELI: a key file in rc.conf's flags as -k/FILE, or in single quotes, is used; one that the flags name twice is used twice.
- 45: a new backup with a mount point missing beside a mounted one: made, failed before. Where a mounted neighbour held only directories, it has that mount's own, not copies of them.
- 47: a Mondo backup with a btrfs line of fstab that wasn't mounted: `load` mounts it, and the files that the backup has from there go into it; `unpack` stopped before, after the wipe.
- 48: a Mondo backup with an F2FS whose only compression option is nocompress_extension=: made with compression and extra_attr, failed before.

### Choices for the user (the code has the first one)

- 2: the parity resync starts at once; or it waits until the restore ends.
- 8: a dataset that something else has mounted stops a backup made with `source open`; bko-stick-backup has no --allow-uncovered.
- 10: while an unreadable leftover pack is in the repository, damaged backups are kept and a prune is refused; or they are forgotten as before.
- 16: a btrfs limit that the files already exceed is set, with a warning; or it is left out, as for ZFS.
- 21: an XFS of one whole group and a last one under 16 MiB, with a small external log, comes back as one group, with a note; or it is refused before the wipe.
- 24: on GNOME OS --removable still makes the UEFI entries, and a note says so; or it leaves them out, as on ZimaOS and Puppy.
- 30: off Linux, an old data disk that now stands where the pool's log was isn't asked about, if it has no serial number and its partition has the log's start and size; or load compares the device's own GUID, and then asks about a log from an earlier restore too.
- 41: a backup drive that stays in use for 30 s puts the run off (exit 4, `target_busy`), which systemd doesn't count as a failure; or the run fails (exit 1).
- 46: a tab or carriage return in a tool's message becomes a space in bko-backup's report; or those two are kept.
- 50: where the stick's repository ID matches, every backup in it is listed with its host name, another machine's too if two share the repository; or only those under the stick's host name are, and the others are counted.

### Faults seen beside the issues, not fixed

Found by reading, not proved, unless it says otherwise.

- fstab `journal_path=` and `journal_dev=` (ext4) still name the source's device; load doesn't handle an external ext4 journal.
- efi.rs, `machine_is_uefi`: old boot code on a data disk counts as a sign of BIOS for a system opened from the stick.
- grub.rs, `grub_bios_devices`: without debconf's answer GRUB goes on every mapped disk that had GRUB 2 code.
- zfsbootmenu.rs, `root_is_be` takes "mounted anywhere" for "the running root".
- GELI settings in files that the user named in `loader_conf_files` and the like are missed, and the dump doesn't warn.
- openSUSE's shim with no NVRAM entry, or only the fallback path, in a stick backup: load could run `bootctl install` over the shim.
- Gentoo's uki layout with the UKIs on an XBOOTLDR /boot is refused, with advice that doesn't help.
- nilfs2's `cp=N` and bcachefs's `nochanges` in fstab, as in issue 19.
- puppy.rs `frugal_dirs` and boot.rs `esp_inventory` skip names that aren't UTF-8, without a message.
- Two bko-rescue tests (`..._keeps_the_log_pending`) fail when TMPDIR is in /mnt/bko-ram (shown; the base has it too).
- report.rs, `multi_device` and `device_of`: under mdev a source /dev/mapper/NAME isn't matched in sysfs, so the dump doesn't find the other disks of such a btrfs.
- target.rs, `scan`: a btrfs mounted through a loop device, or with /dev/root as its source, isn't tied to its disks.
- An XFS whose log the dump didn't find, and that fstab doesn't name: load makes the log inside without a word.
- Issue 25's refusal also comes where --reformat makes another type of that XFS, so that the log doesn't matter.
- KDE Linux and SteamOS: no note says what --removable does there.
- reformat.rs, `holds`: a swap file reached through a bind mount of the reformatted filesystem isn't made again for btrfs.
- --reformat: where EFI/Linux has only another system's .efi file and the restored system has no image of its own, the check passes, with a log line.
- FreeBSD's `geli_groups`: a key file named only there is missed, and the dump doesn't warn.
- A GELI key file `-` (standard input) counts as a file, and a single-quoted rc.conf value is cut at a # inside it.
- NetBSD, other/load.rs `stale_wedges`: when dkctl doesn't answer for a target whose table stays, its old wedges count as right, so an old one could be formatted or mounted. A test holds this on purpose.
- NetBSD, other/mod.rs `node_path`: after a failed sysctl or dkctl, status and the read-back don't find the device of a NAME= line; cgd, ccd, raid and vnd units are never looked at.
- NetBSD, stick.rs, two places: a failed `dkctl listwedges` counts as "no wedge here".
- NetBSD: a ZFS volume with a space in its name, or a device-mapper volume made by hand with a name like `data1`, is taken for a disk that can't be listed, and refused (issue 34).
- redact/scrub.rs: the rest of a mount password with a space still shows where `mount` is joined to the text before it (`CMD="mount ...`, `"cmd":"mount ...`) and no `-t cifs` comes before -o (shown).
- redact/scrub.rs: the same in some rarer forms, all as before: a password with a space and a quote inside `sh -c`; a `"` inside the options of a mount that isn't a network one; an argument list with one string a line; each string of a parsed JSON document (shown in part).
- `source open`: an XFS line's logdev= and rtdev= keep the installed system's names, so the open is refused where the stick gives the disks other names.
- bko-stick-lib, `ro_release`: a partition that has gone stays on the list, and each later run says that it stays read-only.
- load, where the source's / isn't ZFS: a dataset with mountpoint=/ that was mounted by hand is mounted on the target's / (the plan was looked at, no restore). Its fix changes restore output.
- zfs_be.rs: with an overlay at /, or no / in the mount table, a boot environment mounted by hand still gets no warning.
- bko-backup: two containers without a unit, with the same data folder path inside, are one entry, so a hook for one counts for both, and only the design document says so (shown).
- bko-backup: a hook for a unit that runs several databases counts for all of them; setup says so, a run doesn't.
- bko-backup: a snapshot list stopped by a signal has the code `snapshots`, not `interrupted`, in check.rs, prune.rs, setup/mod.rs and run/mod.rs `open_repository` (beside issue 101).
- bko-backup, `Rustic::tag`: if its own list of the snapshots fails once, step 10's `inconsistent:*` tags aren't written; the run says so.
- bko-backup: where the system has the drive mounted read-only at a place that the run can't use, the run fails with a store error, not `target_read_only`.
- stick/write.rs reads system.json and .sha256 on a stick's config partition with no size limit.
- setup's check of the words file doesn't see an overlay whose upper layer is on the backup drive.
- Issue 115 asks for "no marker" where .disk is a plain file; since issue 44 that is refused (`unreadable`) on purpose.
- The checks of issues 41 and 43 against a real kernel run only as root (tests/target_root.rs; the unit tests `words_files`).
- test2's test_holt.py: five tests fail in one process after test_gate_holt_pins.py, which leaves another host table behind; alone they pass (shown; the base has it too).
- bko-mondo: a place that a later mount hid during the backup isn't mounted by bko-holt, and the layout doesn't say so, so `unpack --layout` stops after the disks are erased (shown with bko-holt's plans: 206 of 5022 made-up machines). To decide: follow bko-holt's rule, or refuse such a backup before the wipe.
- bko-mondo: a `noauto` line of fstab that names a Timeshift snapshot which isn't there counts as hiding what is below its place, and `unpack` stops in the same way (shown, 1 of 5022). The ignored test `load_mounts_the_places_that_the_layout_has` fails until this and the one above are fixed.
- bko-backup: four or more staged directories with nearly 256 directories each reach the limit of 1024 open files, and the run stops with that cause (shown).
- bko-backup: a line break in the path of a file system in the tree can still split a line of the report in run/report.rs `capture_line`, run/mod.rs, snap/ (lvm.rs, lvm_live.rs, zfs.rs, mod.rs), tree/prepare.rs `walk_automounts` and tree/restorable.rs; a user's own FUSE mount doesn't get there.
- EasyOS: a directory with an fscrypt policy that is moved during the dump to where the walk has already been is missed, and the dump doesn't say so.
- puppy.rs, `count_upper` passes over every error below the top without a message, so its counts can be too low.
- bko-rescue: Done can speak of a passphrase that no restored disk asks for, if the encrypted disk was left out on a second try after the wipe.
- bko-rescue: on Done with snapshots missing and encrypted disks, the warnings no longer fit; only their number is there, and Warnings shows them.
- bko-rescue: with one backup that can't be read, the list says "1 backups in the list couldn't be read".
