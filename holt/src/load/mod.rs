//! `bko-holt load`: rebuilds a machine's disks from a `bko-holt dump`, in
//! stages that each do only what they're told (docs/design/layload.md).
//!
//! `plan` runs every check and prints every command the writing stages will
//! run, and `status` reports what's on the target disks and which stage
//! comes next; neither writes anything.  The writing stages (partition,
//! assemble, format, mount, restore, boot, snapshots, close) make the same
//! checks, run those commands with --commit (else print them), and read the disks back
//! after each stage (exec.rs).
//!
//! `restore` runs the archiver (rustic-bko) between `mount` and `boot`;
//! bko-holt never copies file data itself.  Without --repo it's left to the
//! administrator: `--through mount`, restore by hand, then `--only boot`.

pub mod abroot;
#[cfg(test)]
mod again;
pub(crate) mod anew;
pub(crate) mod apart;
pub mod archcap;
pub mod archprofile;
pub(crate) mod asmade;
pub mod atimesback;
pub mod biosboot;
pub(crate) mod bootarea;
pub mod codes;
pub mod easyos;
pub mod commands;
pub(crate) mod covered;
pub mod deepin;
pub mod dmcrypt;
pub mod efidedupe;
pub(crate) mod elsewhere;
pub mod espdir;
pub mod exec;
pub mod fatset;
pub mod fit;
mod found;
pub mod gentoo_bls;
pub mod gnomeos;
pub mod grubmeta;
pub mod grubprefix;
pub(crate) mod inbackup;
pub mod jsonout;
pub mod kdelinux;
pub mod kernelfs;
pub(crate) mod kept;
pub mod keptwipe;
pub(crate) mod landing;
pub mod late;
pub mod layout;
pub(crate) mod left_out;
pub(crate) mod leftvg;
pub mod logcopy;
pub mod luks1digest;
pub(crate) mod lukskeys;
pub(crate) mod luksunread;
pub(crate) mod mdlacks;
pub mod mkinitfs;
pub mod mkinitrd_rh;
pub(crate) mod misread;
pub mod mocaccino;
pub mod nitrux;
pub mod nolabel;
pub mod open;
pub mod ostree;
pub mod peppermint;
pub mod plan;
pub mod puppy;
pub mod qubes;
pub mod rawlist;
pub mod rawvol;
pub mod readback;
pub mod reformat;
pub mod release;
pub(crate) mod reposecrets;
pub mod rewrite;
pub mod rootmeta;
pub(crate) mod seeds;
pub mod settle;
pub mod shared;
pub(crate) mod shtools;
pub mod sizes;
pub mod snapcore;
pub(crate) mod snapid;
pub(crate) mod space;
pub mod snapshots;
pub(crate) mod snapstage;
pub mod state;
pub mod status;
pub mod steamos;
pub mod target;
pub mod tinyhat;
pub mod transactional;
pub mod treestate;
pub(crate) mod trial;
pub mod truenas;
pub mod ugrd;
pub mod ufsid;
pub mod umounttree;
pub mod unflag;
pub(crate) mod unbacked;
pub(crate) mod unlisted;
pub(crate) mod unmakeable;
pub(crate) mod unrecognised;
pub(crate) mod unseen;
pub(crate) mod vgname;
pub mod writetable;
pub mod zfs_be;
pub mod zfsbootmenu;
pub mod zfslost;
pub mod zfsmount;
pub mod zimaos;

use crate::sys::{FakeRunner, Sys};

/// Where `mount` builds the restored system's tree, unless --target says.
pub const DEFAULT_TARGET: &str = "/mnt/bko-target";
/// Stage state, logs and temporary keys, in RAM: nothing is written to the
/// target disks before there's a filesystem on them.  /run is Linux's;
/// elsewhere it's /var/run, which the BSD rescue images keep in memory under
/// a read-only / with no /run (Haiku's / is virtual: its /var is the boot
/// volume's).
pub const RUN_DIR: &str = if cfg!(target_os = "linux") {
    "/run/bko-holt"
} else {
    "/var/run/bko-holt"
};
/// restore's archiver, and the snapshot it restores unless --snapshot says.
pub const DEFAULT_ARCHIVER: &str = "rustic-bko";
pub const DEFAULT_SNAPSHOT: &str = "latest";

/// The most --fit-largest takes: half a partition is as far as version 1
/// goes either way.
pub const FIT_MAX: u64 = 50;
/// The most --fit SRC=PCT takes (J16): fit's data check decides how far a
/// shrink may go; 100 would be no partition at all.
pub const FIT_PCT_MAX: u64 = 99;

pub const EXIT_OK: u8 = 0;
pub const EXIT_FAILED: u8 = 1;
pub const EXIT_BAD_ARGS: u8 = 2;
pub const EXIT_UNSUPPORTED: u8 = 3;
pub const EXIT_PLAN_PROBLEMS: u8 = 4;
/// Under --json only: a writing run stopped on request (SIGTERM, SIGHUP or
/// SIGINT, J7).
pub const EXIT_STOPPED: u8 = 5;
/// A writing run that stopped after the partition stage because this
/// system sees a new table's partitions only once restarted (Haiku): the
/// `restart_needed` event says so; after the restart the same run goes on
/// from its next stage (RT14).
pub const EXIT_RESTART: u8 = 6;
/// The live system is restored, but not all of its btrfs snapshots
/// (load/late.rs): every stage of the run has ended, and nothing is wrong with
/// what the system needs.
pub const EXIT_SNAPSHOTS: u8 = 7;
/// bko-holt panicked: Rust's own status for it.
pub const EXIT_PANIC: u8 = 101;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    Plan,
    Status,
    Partition,
    Assemble,
    /// Opens what assemble made, never making anything (holt-json.md, J14):
    /// a resume's way on after a reboot or `--only close`.  Not one of
    /// `WRITING`, so `--through` never runs it: only `--only open`.
    Open,
    Format,
    Mount,
    Restore,
    Boot,
    /// Makes the btrfs snapshots that the system starts without.  Only a plan that has
    /// some has it (`commands::Built::late`).
    Snapshots,
    Close,
}

impl Stage {
    pub const ALL: [Self; 11] = [
        Self::Plan,
        Self::Status,
        Self::Partition,
        Self::Assemble,
        Self::Open,
        Self::Format,
        Self::Mount,
        Self::Restore,
        Self::Boot,
        Self::Snapshots,
        Self::Close,
    ];
    /// The stages that change something, in the order they run.
    pub const WRITING: [Self; 8] = [
        Self::Partition,
        Self::Assemble,
        Self::Format,
        Self::Mount,
        Self::Restore,
        Self::Boot,
        Self::Snapshots,
        Self::Close,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Status => "status",
            Self::Partition => "partition",
            Self::Assemble => "assemble",
            Self::Open => "open",
            Self::Format => "format",
            Self::Mount => "mount",
            Self::Restore => "restore",
            Self::Boot => "boot",
            Self::Snapshots => "snapshots",
            Self::Close => "close",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|st| st.name() == s)
    }

    /// Whether it makes what the restore goes into, over what is there.
    pub(crate) fn makes(self) -> bool {
        matches!(self, Self::Partition | Self::Assemble | Self::Format)
    }

    pub fn writes(self) -> bool {
        Self::WRITING.contains(&self)
    }

    /// Whether status's `resume.stages` may name it (the tests' check of
    /// the document): a writing stage, or open.
    #[cfg(test)]
    pub fn runs(self) -> bool {
        self.writes() || self == Self::Open
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub layout: String,
    pub through: Option<Stage>,
    pub only: Option<Stage>,
    pub commit: bool,
    /// --map SRC=DST: a source disk's kernel name, and the target disk as
    /// given (a /dev path, a /dev/disk/by-* link or a kernel name).
    pub maps: Vec<(String, String)>,
    pub erase: Vec<String>,
    pub target: String,
    /// --fit-largest PCT: a target a little smaller or bigger may be used by
    /// contracting or expanding each disk's largest partition by at most
    /// this many percent (fit.rs).
    pub fit_largest: Option<u64>,
    /// --fit SRC=PCT|fill (J16): source disk SRC alone has its largest
    /// partition contracted or expanded by at most PCT percent (1 to
    /// `FIT_PCT_MAX`), or (fill) take the whole target, the data deciding a
    /// shrink.  A disk named here doesn't take --fit-largest's PCT.
    pub fits: Vec<(String, fit::By)>,
    pub new_uuids: bool,
    /// --reformat MOUNT=TYPE: the filesystem mounted at MOUNT is made as
    /// TYPE instead of its own (reformat.rs).
    pub reformats: Vec<(String, String)>,
    /// --key-file NAME=FILE: a LUKS container (by its crypttab name), a
    /// ZFS encryption root (by dataset) or a GELI provider (by partition or
    /// GPT label path; NAME:1 for its key slot 1).
    pub key_files: Vec<(String, String)>,
    /// --wipe-secret FILE: the caller's own key and password files, zeroed
    /// and removed by the boot stage's wipe of `RUN_DIR/keys`, before
    /// anything runs from the restored system (holt-json.md's open
    /// question 25).
    pub wipe_secrets: Vec<String>,
    pub no_nvram: bool,
    pub removable: bool,
    /// restore: the archiver's repository; without it, restore is by hand.
    /// With `repo_file`, `repofile::STANDS_FOR`: a repository, its address
    /// not here.
    pub repo: Option<String>,
    /// --repo-file FILE: the file that holds a rest-server repository's
    /// address, its login included (crate::repofile): only the path is
    /// ever in an argument, a plan or a log.
    pub repo_file: Option<String>,
    pub password_file: Option<String>,
    /// --ssh-key FILE: the private key that logs in to an sftp repository's
    /// server (crate::sftp): opendal's `OPENDAL_KEY`, the file left where
    /// it is.
    pub ssh_key: Option<String>,
    pub snapshot: String,
    pub archiver: String,
    /// --archiver-threads N (else `BKO_ARCHIVER_THREADS`, `cap_from_env`):
    /// every archiver step runs on at most N CPUs (archcap.rs).  None: no
    /// cap.
    pub archiver_threads: Option<u32>,
    /// Whether --archiver-threads was given (0 included): then
    /// `cap_from_env` leaves `archiver_threads` as it is.
    pub archiver_threads_given: bool,
    /// --btrfs-snapshots copy: btrfs snapshots restored as full copies, as
    /// before shared snapshots (docs/design/btrfs-snapshots.md).
    pub btrfs_copy: bool,
    /// --no-space-check: a live system that can't fit the target is a
    /// warning, not a refusal (load/space.rs).
    pub no_space_check: bool,
    /// --pools NAME[,NAME]: only these ZFS pools and their disks are
    /// planned; the layout's other pools are left untouched
    /// (layout.rs `only_pools`).  Empty: every pool.
    pub pools: Vec<String>,
    /// --accept-empty VG/LV|DEV: an LV whose content the dump couldn't read
    /// (inactive then), or a raw volume whose image the backup hasn't and
    /// that load makes nothing on, may come back empty (load/rawvol.rs), or
    /// a mounted device with nothing recognised on it may be left empty and unmounted
    /// (load/unrecognised.rs), or a filesystem mounted nowhere at the dump,
    /// or only in part, or hidden, or outside an own tree, whose only copy a target holds, or
    /// may hold, may be made anew, empty (load/unbacked.rs
    /// `only_copy_problems`), or a stale same-named ZFS pool's device a
    /// target holds may be erased (`stale_pool_problems`),
    /// or a boot area the dump holds no copy of may come back without it
    /// (load/bootarea.rs), or a target (`/dev/vdb`) though something isn't
    /// in the backup (load/left_out.rs).
    pub accept_empty: Vec<String>,
    /// --accept-luks-defaults DEV: a LUKS2 container whose header metadata
    /// the dump couldn't read (`json_error`) may be made anew with
    /// cryptsetup's defaults (commands.rs `luks`; `luks_unread`).
    pub accept_luks_defaults: Vec<String>,
    /// --leave-out-disk SRC: source disks (as the layout names them) that get
    /// no target and aren't made, whose files aren't in the backup
    /// (`SteamOS`, and the other systems whose backup is their own tree,
    /// unbacked.rs `own_tree`; layout.rs `leave_out_disks`).
    pub leave_out: Vec<String>,
    /// --leave-out-vg VG: volume groups, by name or UUID, that LVM can't make
    /// or activate again, and that aren't made (load/leftvg.rs).
    pub leave_out_vgs: Vec<String>,
    /// --only-disk DISK: the disks attached here load may use; every other
    /// disk here is a bystander.  As given until `run` resolves every form
    /// to the kernel name (target.rs `choose_disks`).
    pub only_disks: Vec<String>,
    /// --exclude-disk DISK: disks attached here that are bystanders: never a
    /// target, never written.  Kernel names once `run` resolved them.
    pub exclude_disks: Vec<String>,
    /// --new-machine: an encrypted Ubuntu Core restored to another TPM (or
    /// other Secure Boot variables) boots recover mode first
    /// (load/snapcore.rs).
    pub new_machine: bool,
    /// --no-inactive-bes: illumos' boot environments that aren't booted come
    /// back empty, though the backup has them (`load/zfs_be.rs`).
    pub no_inactive_bes: bool,
    /// --luks-header-dir DIR: where the LUKS2 headers the dump kept are
    /// (`crate::luksheader`); else beside the layout.
    pub luks_header_dir: Option<String>,
    /// For tests: read the system load runs on from this tree, running no
    /// commands.
    pub sysroot: Option<String>,
    /// --json: the run writes bko-rescue's documents on standard output
    /// instead of text (docs/design/holt-json.md; jsonout.rs).
    pub json: bool,
    /// --expect-plan SHA256 (--json only): the plan document's `plan_sha256`
    /// this run must have, or it's a plan problem (J20).
    pub expect_plan: Option<String>,
    /// load's arguments as given, for the plan document's `args`.
    pub argv: Vec<String>,
    /// Not an argument: what the snapshot holds of the raw images, once the
    /// checks listed it (load/rawlist.rs).
    pub raw_images: Option<rawlist::Listing>,
    /// Not an argument: the ID `snapshot`'s word has, once the archiver was
    /// asked (load/snapid.rs).
    pub snapshot_id: snapid::Asked,
}

impl Options {
    pub fn new(layout: &str) -> Self {
        Self {
            layout: layout.to_string(),
            through: None,
            only: None,
            commit: false,
            maps: vec![],
            erase: vec![],
            target: DEFAULT_TARGET.to_string(),
            fit_largest: None,
            fits: vec![],
            new_uuids: false,
            reformats: vec![],
            key_files: vec![],
            wipe_secrets: vec![],
            no_nvram: false,
            removable: false,
            repo: None,
            repo_file: None,
            password_file: None,
            ssh_key: None,
            snapshot: DEFAULT_SNAPSHOT.to_string(),
            archiver: DEFAULT_ARCHIVER.to_string(),
            archiver_threads: None,
            archiver_threads_given: false,
            btrfs_copy: false,
            no_space_check: false,
            pools: vec![],
            accept_empty: vec![],
            accept_luks_defaults: vec![],
            leave_out: vec![],
            leave_out_vgs: vec![],
            only_disks: vec![],
            exclude_disks: vec![],
            new_machine: false,
            no_inactive_bes: false,
            luks_header_dir: None,
            sysroot: None,
            json: false,
            expect_plan: None,
            argv: vec![],
            raw_images: None,
            snapshot_id: snapid::Asked::default(),
        }
    }

    /// The stages this run asks for, in order.  Neither --through nor
    /// --only: plan.
    pub fn stages(&self) -> Vec<Stage> {
        match (self.only, self.through) {
            (Some(s), _) => vec![s],
            (None, Some(s)) if s.writes() => {
                Stage::WRITING.into_iter().filter(|w| *w <= s).collect()
            }
            (None, Some(s)) => vec![s],
            (None, None) => vec![Stage::Plan],
        }
    }

    /// Why the disk here named NAME (a kernel name) is a bystander, which
    /// load never makes a target nor writes: the flag that makes it one
    /// (--exclude-disk names it, or --only-disk doesn't).
    pub fn bystander(&self, name: &str) -> Option<&'static str> {
        if self.exclude_disks.iter().any(|d| d == name) {
            Some("--exclude-disk")
        } else if !self.only_disks.is_empty() && !self.only_disks.iter().any(|d| d == name) {
            Some("--only-disk")
        } else {
            None
        }
    }

    /// How source disk DISK is fitted: its own --fit, else --fit-largest's
    /// PCT, else not at all.
    pub fn fit_by(&self, disk: &str) -> Option<fit::By> {
        self.fits
            .iter()
            .find(|(d, _)| d == disk)
            .map(|(_, b)| *b)
            .or(self.fit_largest.map(fit::By::Largest))
    }

    /// Whether any disk is fitted: --fit-largest, or a --fit.
    pub fn fitting(&self) -> bool {
        self.fit_largest.is_some() || !self.fits.is_empty()
    }

    /// The fit flags given, as a text names them: `--fit-largest`,
    /// `--fit`, or both.
    pub fn fit_flags(&self) -> &'static str {
        match (self.fit_largest.is_some(), !self.fits.is_empty()) {
            (true, true) => "--fit-largest and --fit",
            (true, false) => "--fit-largest",
            _ => "--fit",
        }
    }

    pub fn key_file(&self, name: &str) -> Option<&str> {
        self.key_files
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, f)| f.as_str())
    }
}

pub const USAGE: &str =
    "Usage: bko-holt load LAYOUT.json [--through STAGE | --only STAGE] [--commit]
                     [--map SRC=DST]... [--erase DEV]... [--fit-largest PCT]
                     [--fit SRC=PCT|SRC=fill|SRC=fill-lv]...
                     [--target DIR] [--new-uuids] [--key-file NAME=FILE]...
                     [--wipe-secret FILE]...
                     [--reformat MOUNT=TYPE]... [--accept-empty VG/LV|DEV]...
                     [--accept-luks-defaults DEV]...
                     [--no-nvram] [--removable] [--pools NAME[,NAME]]
                     [--luks-header-dir DIR] [--new-machine]
                     [--leave-out-disk SRC]... [--leave-out-vg NAME|UUID]...
                     [--no-inactive-bes]
                     [--only-disk DISK]... [--exclude-disk DISK]...
                     [--repo REPO|--repo-file FILE
                      [--password-file FILE] [--ssh-key FILE] [--snapshot ID]
                      [--archiver PROGRAM]
                      [--archiver-threads N]]
                     [--btrfs-snapshots shared|copy] [--no-space-check]
                     [--json [--expect-plan SHA256]]

Rebuilds the disks LAYOUT.json (from `bko-holt dump`) describes, in stages:

  plan       checks everything and prints every command the stages below
             would run; the default, and it writes nothing
  status     what's on the target disks now, and which stage comes next
  partition  partition tables
  assemble   md arrays, LUKS containers, LVM, ZFS pools
  open       (--only open) opens what assemble made and a reboot or
             close left closed, making nothing: a resume's way on
  format     filesystems, swap, btrfs subvolumes, ZFS datasets
  mount      the target tree under --target, for the archiver to fill
  restore    the archiver restores the backup into it (needs --repo;
             without it, restore by hand and go on with --only boot)
  boot       after the restore: initramfs, boot loader, UEFI entries
  snapshots  the btrfs snapshots that the system starts without, if it
             has any (needs --repo); a later run makes those missing
  close      unmount, export pools, close containers, stop arrays

  --through STAGE   run the writing stages up to and including STAGE
  --only STAGE      run just STAGE
  --commit          let the writing stages write; without it they print
                    their commands
  --map SRC=DST     the source disk SRC (its name in the JSON, e.g. vda)
                    goes to DST (/dev/sdb, /dev/disk/by-id/...)
  --erase DEV       a target disk that isn't blank may be wiped
  --fit-largest PCT a target disk a little smaller or bigger than its
                    source may be used: each disk's largest partition
                    contracts or expands by at most PCT percent (1 to 50),
                    and everything else keeps its size.  Linux layouts
                    only; plan prints what changes
  --fit SRC=PCT     the same for source disk SRC alone, PCT 1 to 99: a
                    shrink goes as far as the data on the partition lets
                    it; no other disk changes
  --fit SRC=fill    source disk SRC's largest partition takes the whole
                    target disk: grows to fill a bigger one, or shrinks to
                    a smaller one as far as its data lets it
  --fit SRC=fill-lv as fill on a bigger disk, where the largest partition
                    holds LVM (on it, or inside LUKS on it): the new room
                    goes to one logical volume, the root's (else the
                    largest), and its filesystem grows with it
  --target DIR      where mount builds the tree (default /mnt/bko-target)
  --new-uuids       new identifiers everywhere instead of the original ones
  --reformat MOUNT=TYPE
                    make the filesystem mounted at MOUNT as TYPE (ext4, xfs
                    or btrfs) instead of its own, on the same partition;
                    boot rewrites what names it (fstab, kernel command
                    lines).  Linux layouts only; plan says what changes
  --accept-empty VG/LV
                    an LV that wasn't active when the dump was made, so that
                    nothing read its content, or a raw volume whose image
                    isn't in the backup (--repo), comes back empty rather than
                    being a problem: a thin LV with nothing in it, a linear
                    or striped one with its old signatures cleared, a thin
                    snapshot as an empty thin LV of its own; plan says which.
                    Not a raw volume that load makes something on (a LUKS
                    container, LVM, md, ZFS or a btrfs over other devices
                    too): the source must be dumped and backed up again.
                    An LV whose content the backup has can't be named, but for:
  --accept-empty DEV
                    a partition, volume or disk (sda3, sd0d, vg/data) that
                    the system mounts and that bko-holt recognised nothing on
                    (GEFS, ReiserFS) gets no filesystem and isn't mounted,
                    rather than being a problem.  Not /.  Or a filesystem
                    mounted nowhere when the dump was made, or only in part
                    (a bind of a directory), or hidden by another mount, or a
                    partition of your own beside those of KDE Linux, Tiny Hat
                    or Ubuntu Core (or a LUKS container, LV or md array
                    there), so not in the backup,
                    whose only copy a target holds now (the source's own
                    disk): made anew, without those files, rather than being
                    a problem.  Such a partition of your own of a type that
                    load can't make (UFS) is left empty, on any target.  Or
                    the seed device a btrfs is built on: it comes back empty,
                    and all the files go to the btrfs's own device.  Or
                    a ZFS pool (rpool), one of its devices, or a volume or
                    dataset of it with all below it (rpool/data), which no
                    backup has, as a volume is no file, or the dataset was
                    mounted nowhere or hidden by another mount: the pool is
                    made anew with those empty.  Or a partition, array or
                    container, mounted nowhere, whose content bko-holt knows
                    by its name alone (BitLocker, ReiserFS), or that it
                    doesn't make (NTFS, exFAT): erased, and
                    nothing is made there.  Or a device of an exported ZFS pool with an
                    imported pool's name but another GUID (not in the
                    backup) whose label a target this run wipes holds now:
                    erased with the rest, rather than being a problem.  Or a
                    boot area the dump holds no copy of, as it couldn't be
                    read or was too big (an unmounted EFI partition, a boot
                    partition; a whole disk for the code in or after its
                    MBR): comes back without it, and plan says what is left
                    to do.  Or a device of a ZFS pool that wasn't imported
                    when the dump was made: that pool isn't made again,
                    rather than being a problem.  Or a target (/dev/vdb)
                    that isn't blank, where the backup names something that
                    bko-backup left out of it: erased, rather than being a
                    problem
  --accept-luks-defaults DEV
                    a LUKS2 container (sda3, or an LV as VG/LV) whose
                    header metadata the dump couldn't read is made with
                    cryptsetup's defaults, rather than being a problem: the
                    source's cipher, key size, keyslot cost, tokens and
                    persistent options (such as allow-discards) aren't
                    known, so they don't come back; its UUID, label and
                    subsystem do, and its data offset and sector size,
                    worked out from the opened container (refused where the
                    dump doesn't show them, and on Ubuntu Core and GNOME OS,
                    whose TPM and recovery keys open only the source's
                    volume key).  Not needed where the dump kept
                    the header, unless its file can't be read either: then
                    the header isn't written back.  Give every stage the
                    same
  --key-file NAME=FILE
                    a LUKS container's (crypttab name; for a kept header its
                    LUKS label too, ubuntu-data-enc) or ZFS encryption
                    root's (dataset) key or passphrase, instead of a prompt;
                    cryptsetup takes the file's bytes as they are, so a
                    passphrase's file must not end in a newline.  On
                    FreeBSD, a GELI provider's passphrase (NAME its
                    partition, vtbd0p3, or GPT label path, gpt/zfs0;
                    NAME:1 for key slot 1), or for one a key file alone
                    unlocks, that key file.  On OpenBSD, a softraid CRYPTO
                    volume's new passphrase (NAME its device in the dump,
                    sd1, or its DUID); bioctl takes the file's first line
                    (load adds the final newline bioctl wants, if missing).
                    A NAME given twice must name the same FILE
  --wipe-secret FILE
                    a key or password file of the caller's (--key-file's,
                    --password-file's) that the boot stage zeroes and
                    removes with its own temporary keys, right after its
                    key steps and before anything runs from the restored
                    system; a symbolic link is removed, not followed.  Only
                    a run that reaches those steps wipes it
  --no-nvram        boot writes no UEFI variables
  --removable       boot also installs the loader to EFI/BOOT/BOOTX64.EFI
  --luks-header-dir DIR
                    where the LUKS2 headers the dump kept are (bko-holt dump
                    --keep-luks-header; Ubuntu Core's always): written back
                    with luksHeaderRestore and opened with --key-file, no new
                    volume key.  Default: the layout's own directory.
                    `bko-holt luks-headers` fetches them from the backup
  --new-machine     Ubuntu Core with FDE onto another machine (another TPM,
                    or other Secure Boot variables): its first boot is recover
                    mode, which asks for the recovery key and unlocks the
                    data; run mode there needs a reinstall
  --no-inactive-bes illumos: the boot environments that aren't booted come
                    back empty, though the backup has them (they're full
                    copies, which can need more room than on the source);
                    the pool's bootfs is the booted one.  Give every stage
                    the same
  --no-space-check  go on, with a warning, where load would refuse because
                    the live system's files can't fit the disk by the dump's
                    figures and by the backup's
  --pools NAME[,NAME]
                    restore only these ZFS pools (TrueNAS: boot-pool): the
                    layout's other pools and the disks they're on are left
                    untouched, and a target holding one is refused
  --leave-out-disk SRC
                    a backup that is the system's own tree (SteamOS, KDE
                    Linux, Tiny Hat, Puppy, EasyOS, Ubuntu Core, ZimaOS): the
                    source disk SRC (a disk in the layout, not one attached
                    here), which holds none of that tree (a Steam Deck's SD
                    card, a data disk) and whose files aren't in the
                    backup, gets no target and isn't made; a target that is
                    that disk is refused.  Without it, a layout with such a
                    disk is a problem; give every stage the same.  An image
                    the backup has of an LV on it isn't written either.  Any
                    other system's: a disk whose partition table load can't
                    make, or on DragonFly one with a mount load refuses (a
                    backup drive; the plan says so), and that the system
                    doesn't need
  --leave-out-vg NAME|UUID
                    an LVM volume group that LVM can't make or activate
                    again, which is a problem otherwise (an exported one,
                    one of two with the same name, one with a physical
                    volume bigger than its device), isn't made, and
                    everything else is restored: for when the source machine
                    is gone and the group can't be put right there.  What it
                    was on is made and left blank.  Plan, and close at the
                    end, say what is missing and what the backup has of it.
                    The restored system's fstab and crypttab lines for it
                    get nofail, so that it starts without them.  Refused for
                    a group that load can make, and where the system needs
                    it (its / or /usr is on it, say).  Of two groups with the
                    same name, give the UUID.  Give every stage the same
  --only-disk DISK  a disk attached here that load may use (repeat for
                    more); every other disk here is left alone: never a
                    target, never written.  --only-disk nvme0n1
  --exclude-disk DISK
                    a disk attached here to leave alone (repeat for more):
                    the rescue stick, a backup drive.  It is never a target,
                    even when its serial is a source disk's, and never
                    written; a --map or --erase of it is a problem, as is a
                    layout whose making would touch it.  --exclude-disk sdb.
                    Both flags name disks attached here, not the layout's
                    (that is --leave-out-disk): a kernel name, a /dev path,
                    a /dev/disk/by-id link or the disk's serial.  plan and
                    status list the disks left alone; give every stage the
                    same
  --repo REPO       restore from this repository (rustic-bko's -r).  An
                    sftp one is sftp://[USER@]HOST[:PORT]/PATH, its path
                    from / (not from the login's home), the login name
                    root when it names none; the server's key must be in
                    root's known_hosts already (nothing asks), and only a
                    key logs in.  rustic-bko reads it through opendal
                    (--repository opendal:sftp, the address in OPENDAL_*
                    variables)
  --repo-file FILE  instead of --repo: the rest-server repository whose
                    address, login included
                    (rest:http[s]://USER:PASSWORD@HOST[:PORT]/PATH, the
                    password percent-encoded), is FILE's one line.  FILE is
                    a regular file of bko-holt's own user, mode 0600.  The
                    archiver gets the address in its environment, never on
                    its command line; plans and logs name FILE only
  --password-file FILE
                    the repository's password; without it rustic-bko asks
  --ssh-key FILE    the private key (no passphrase) that logs in to an sftp
                    repository's server; without it, ssh's own keys
  --snapshot ID     the snapshot to restore (default latest)
  --archiver PROGRAM
                    the archiver to run (default rustic-bko)
  --archiver-threads N
                    the archiver runs on at most N CPUs (1 to 1024; 0: no
                    cap, the default): pinned to N of them, with
                    GOMAXPROCS and RAYON_NUM_THREADS N, so that a restore
                    needs less RAM (rustic-bko's has 4 readers a CPU it is
                    pinned to).  The pinning is Linux's; on FreeBSD and
                    illumos only the variables apply, which leave
                    rustic-bko's readers as they are.
                    Without it, the variable BKO_ARCHIVER_THREADS gives N.
                    It changes how fast the restore goes, not what it writes
  --btrfs-snapshots shared|copy
                    shared (the default): btrfs snapshots in the backup
                    (snapper's, or a mounted one of Timeshift's) are made
                    as snapshots of the one before them or of the live
                    subvolume, then only their changes restored, so they
                    share their extents; needs rustic-bko's restore --exact.
                    One that fails is left out and named, and load ends
                    with 7; the live system is restored all the same.
                    copy: each is restored in full.  Give every stage
                    the same (format and restore must agree); to restore
                    by hand, give copy
  --json            write bko-rescue's JSON documents on standard output
                    instead of text (docs/design/holt-json.md): a plan run's
                    lists the keys and passphrases the restore needs
  --expect-plan SHA256
                    with --json: the plan document's plan_sha256 this run
                    must have, else it is a plan problem
  -h, --help        show this help

Exit status: 0 done, 1 a stage failed (or the text of a plan, a status or a
run without --commit was cut short), 2 bad arguments, 3 the layout isn't one
bko-holt can load, 4 plan found problems, 7 the system is restored but not all
of its btrfs snapshots are.
";

/// The flags `parse_args` takes a value after: the table `--json`'s first pass
/// walks (`jsonout::find_json_flag`), so that `--snapshot --json` names a
/// snapshot and isn't the flag.  `parse_args` asserts every flag it takes a
/// value for is here, and a test that every one here takes one.
pub const VALUE_FLAGS: &[&str] = &[
    "--through",
    "--only",
    "--map",
    "--erase",
    "--target",
    "--fit-largest",
    "--fit",
    "--reformat",
    "--accept-empty",
    "--accept-luks-defaults",
    "--key-file",
    "--wipe-secret",
    "--repo",
    "--repo-file",
    "--password-file",
    "--ssh-key",
    "--snapshot",
    "--archiver",
    "--archiver-threads",
    "--btrfs-snapshots",
    "--pools",
    "--leave-out-disk",
    "--leave-out-vg",
    "--only-disk",
    "--exclude-disk",
    "--luks-header-dir",
    "--sysroot",
    "--expect-plan",
];

// Parsed once per run, so Options' size doesn't matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, PartialEq)]
pub enum Parsed {
    Run(Options),
    Help,
}

fn pair(flag: &str, v: &str) -> Result<(String, String), String> {
    match v.split_once('=') {
        Some((a, b)) if !a.is_empty() && !b.is_empty() => Ok((a.to_string(), b.to_string())),
        _ => Err(format!("{flag} wants NAME=VALUE, not {v:?}")),
    }
}

/// Whether V names a device or a disk as a layout has it (--accept-empty,
/// --accept-luks-defaults, --leave-out-disk), or an LV as VG/LV: what `dump
/// --disk` was given, less /dev/ (sda3, disk/by-id/ata-X1, an image's whole
/// path), in the letters udev leaves in a link; never a /dev path, `.`,
/// `..` or a part that starts with `-`.
fn layout_name(v: &str) -> bool {
    !v.starts_with("/dev/")
        && v.strip_prefix('/').unwrap_or(v).split('/').all(|p| {
            !matches!(p, "." | "..") && !p.starts_with('-') && crate::sys::safe_name(p, b"#+-.:=@_")
        })
}

pub fn parse_args(args: &[String]) -> Result<Parsed, String> {
    let mut layout: Option<String> = None;
    let mut o = Options::new("");
    let mut schema: Option<String> = None;
    let mut it = args.iter();
    let value = |it: &mut std::slice::Iter<'_, String>, flag: &str| {
        debug_assert!(
            VALUE_FLAGS.contains(&flag),
            "{flag} takes a value: add it to VALUE_FLAGS"
        );
        it.next()
            .cloned()
            .ok_or_else(|| format!("{flag} needs a value"))
    };
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => return Ok(Parsed::Help),
            "--through" | "--only" => {
                let v = value(&mut it, a)?;
                let st = Stage::parse(&v).ok_or_else(|| format!("{a}: no stage called {v:?}"))?;
                // open is a stage of its own, never part of a --through run.
                if a == "--through" && st == Stage::Open {
                    return Err("--through open: open only opens what assemble made; give --only open".into());
                }
                if a == "--through" {
                    o.through = Some(st);
                } else {
                    o.only = Some(st);
                }
            }
            "--commit" => o.commit = true,
            "--map" => {
                let v = value(&mut it, a)?;
                let (src, dst) = pair(a, &v)?;
                if o.maps.iter().any(|(s, _)| *s == src) {
                    return Err(format!("--map {src}=...: {src} is mapped twice"));
                }
                o.maps.push((src, dst));
            }
            "--erase" => o.erase.push(value(&mut it, a)?),
            "--target" => {
                let v = value(&mut it, a)?;
                if !v.starts_with('/') || v == "/" {
                    return Err(format!(
                        "--target {v}: give an absolute directory other than /"
                    ));
                }
                o.target = v.trim_end_matches('/').to_string();
            }
            "--fit-largest" => {
                let v = value(&mut it, a)?;
                let n: u64 = v.strip_suffix('%').unwrap_or(&v).parse().map_err(|_| {
                    format!("--fit-largest {v}: give a whole percentage, 1 to {FIT_MAX}")
                })?;
                if !(1..=FIT_MAX).contains(&n) {
                    return Err(format!(
                        "--fit-largest {v}: give a whole percentage, 1 to {FIT_MAX}"
                    ));
                }
                o.fit_largest = Some(n);
            }
            "--fit" => {
                let v = value(&mut it, a)?;
                let bad = || format!("--fit {v}: give SRC=PCT, PCT a whole percentage 1 to {FIT_PCT_MAX}, or SRC=fill, or SRC=fill-lv");
                let (src, how) = pair(a, &v).map_err(|_| bad())?;
                let by = if how == "fill" {
                    fit::By::Fill
                } else if how == "fill-lv" {
                    fit::By::FillLv
                } else {
                    let n: u64 = how
                        .strip_suffix('%')
                        .unwrap_or(&how)
                        .parse()
                        .map_err(|_| bad())?;
                    if !(1..=FIT_PCT_MAX).contains(&n) {
                        return Err(bad());
                    }
                    fit::By::Pct(n)
                };
                if o.fits.iter().any(|(s, _)| *s == src) {
                    return Err(format!("--fit {v}: {src} is given --fit twice"));
                }
                o.fits.push((src, by));
            }
            "--new-uuids" => o.new_uuids = true,
            "--reformat" => {
                let v = value(&mut it, a)?;
                let (m, ty) = pair(a, &v)?;
                if !m.starts_with('/') {
                    return Err(format!("--reformat {v}: MOUNT is a mount point, such as /"));
                }
                if !reformat::TYPES.contains(&ty.as_str()) {
                    return Err(format!(
                        "--reformat {v}: TYPE is one of {}",
                        reformat::TYPES.join(", ")
                    ));
                }
                let m = if m == "/" {
                    m
                } else {
                    m.trim_end_matches('/').to_string()
                };
                if o.reformats.iter().any(|(x, _)| *x == m) {
                    return Err(format!("--reformat {m}=...: {m} is given twice"));
                }
                o.reformats.push((m, ty));
            }
            "--key-file" => {
                let v = value(&mut it, a)?;
                let (name, file) = pair(a, &v)?;
                // One file per NAME: a second one would be ignored
                // (`key_file` takes the first), so it is refused; the same
                // pair again (bko-rescue's groups can share a name) is
                // the same key (ext-audit 013).
                match o.key_files.iter().find(|(n, _)| *n == name) {
                    Some((_, f)) if *f == file => {}
                    Some((_, f)) => {
                        return Err(format!(
                            "--key-file {name}=...: {name} is given twice, as {f} and {file}"
                        ));
                    }
                    None => o.key_files.push((name, file)),
                }
            }
            "--wipe-secret" => {
                let f = value(&mut it, a)?;
                if !f.starts_with('/') {
                    return Err(format!("--wipe-secret {f}: not an absolute path"));
                }
                if !o.wipe_secrets.contains(&f) {
                    o.wipe_secrets.push(f);
                }
            }
            "--no-nvram" => o.no_nvram = true,
            "--removable" => o.removable = true,
            "--repo" => o.repo = Some(value(&mut it, a)?),
            "--repo-file" => {
                let f = value(&mut it, a)?;
                if !f.starts_with('/') {
                    return Err(format!("--repo-file {f}: not an absolute path"));
                }
                o.repo_file = Some(f);
            }
            "--password-file" => o.password_file = Some(value(&mut it, a)?),
            "--ssh-key" => o.ssh_key = Some(value(&mut it, a)?),
            "--snapshot" => o.snapshot = value(&mut it, a)?,
            "--archiver" => o.archiver = value(&mut it, a)?,
            "--archiver-threads" => {
                let v = value(&mut it, a)?;
                o.archiver_threads =
                    archcap::parse(&v).map_err(|e| format!("--archiver-threads {e}"))?;
                o.archiver_threads_given = true;
            }
            "--btrfs-snapshots" => {
                o.btrfs_copy = match value(&mut it, a)?.as_str() {
                    "shared" => false,
                    "copy" => true,
                    v => return Err(format!("--btrfs-snapshots {v}: give shared or copy")),
                }
            }
            "--pools" => {
                let v = value(&mut it, a)?;
                for n in v.split(',').map(str::trim) {
                    if n.is_empty() {
                        return Err(format!("--pools {v:?}: give pool names, comma-separated"));
                    }
                    if !o.pools.iter().any(|p| p == n) {
                        o.pools.push(n.to_string());
                    }
                }
            }
            "--accept-empty" => {
                let v = value(&mut it, a)?;
                // As layout_name, or a target.
                let ok = match v.strip_prefix("/dev/") {
                    Some(t) => layout_name(t) && !t.contains('/'),
                    None => layout_name(&v),
                };
                if !ok {
                    return Err(format!(
                        "--accept-empty {v}: give an LV as VG/LV, a device by its name in the layout (sda3), a ZFS pool or dataset, or a target (/dev/vdb), as the plan names it"
                    ));
                }
                if !o.accept_empty.contains(&v) {
                    o.accept_empty.push(v);
                }
            }
            "--accept-luks-defaults" => {
                let v = value(&mut it, a)?;
                if !layout_name(&v) {
                    return Err(format!(
                        "--accept-luks-defaults {v}: give an LV as VG/LV, or a device by its name in the layout (sda3), as the plan names it"
                    ));
                }
                if !o.accept_luks_defaults.contains(&v) {
                    o.accept_luks_defaults.push(v);
                }
            }
            "--leave-out-disk" => {
                let v = value(&mut it, a)?;
                // As the layout has it, which `leave_out_disks` looks it up
                // in: disk/by-id/ata-X of a `dump --disk` given a link.
                if !layout_name(&v) {
                    return Err(format!(
                        "--leave-out-disk {v:?}: give a source disk's name in the layout, such as mmcblk0"
                    ));
                }
                if !o.leave_out.contains(&v) {
                    o.leave_out.push(v);
                }
            }
            "--leave-out-vg" => {
                let v = value(&mut it, a)?;
                if !crate::sys::safe_lvm_name(&v) && !crate::sys::safe_lvm_id(&v) {
                    return Err(format!(
                        "--leave-out-vg {v:?}: give a volume group's name or UUID, as the plan names it"
                    ));
                }
                if !o.leave_out_vgs.contains(&v) {
                    o.leave_out_vgs.push(v);
                }
            }
            "--only-disk" | "--exclude-disk" => {
                let v = value(&mut it, a)?;
                if v.is_empty() {
                    return Err(format!("{a} needs a disk attached here, such as sdb"));
                }
                let list = if a == "--only-disk" {
                    &mut o.only_disks
                } else {
                    &mut o.exclude_disks
                };
                if !list.contains(&v) {
                    list.push(v);
                }
            }
            "--new-machine" => o.new_machine = true,
            "--no-inactive-bes" => o.no_inactive_bes = true,
            "--no-space-check" => o.no_space_check = true,
            "--luks-header-dir" => o.luks_header_dir = Some(value(&mut it, a)?),
            "--sysroot" => o.sysroot = Some(value(&mut it, a)?),
            "--expect-plan" => {
                let v = value(&mut it, a)?;
                if v.len() != 64
                    || !v
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                {
                    return Err(format!(
                        "--expect-plan {v}: give the plan document's plan_sha256 (64 lower-case hex digits)"
                    ));
                }
                o.expect_plan = Some(v);
            }
            s if jsonout::is_json_flag(s) => {
                // A schema this bko-holt doesn't write: refused once every
                // argument is read, so a --help after it is still the help.
                if let Err(e) = jsonout::check_schema(s) {
                    schema.get_or_insert(e);
                }
                o.json = true;
            }
            s if s.starts_with('-') => {
                let s = crate::redact::address::refused(s);
                return Err(format!("unknown argument {s:?}"));
            }
            s => {
                if layout.is_some() {
                    let s = crate::redact::address::refused(s);
                    return Err(format!("one layout file only, not also {s:?}"));
                }
                layout = Some(s.to_string());
            }
        }
    }
    if let Some(e) = schema {
        return Err(e);
    }
    if o.through.is_some() && o.only.is_some() {
        return Err("--through and --only don't go together".into());
    }
    if o.expect_plan.is_some() && !o.json {
        return Err(
            "--expect-plan is for --json runs: it checks the plan document's plan_sha256".into(),
        );
    }
    o.argv = args.to_vec();
    if o.repo_file.is_some() {
        if o.repo.is_some() {
            return Err("--repo and --repo-file: give one".into());
        }
        o.repo = Some(crate::repofile::STANDS_FOR.to_string());
    }
    if o.repo.is_none()
        && (o.password_file.is_some()
            || o.snapshot != DEFAULT_SNAPSHOT
            || o.archiver != DEFAULT_ARCHIVER)
    {
        return Err(
            "--password-file, --snapshot and --archiver are for restore; give --repo too".into(),
        );
    }
    if let Some(why) = crate::sftp::check(&o.archiver, o.repo.as_deref(), o.ssh_key.as_deref()) {
        return Err(why);
    }
    if o.repo.is_none() && o.stages().contains(&Stage::Restore) {
        return Err(format!(
            "restore needs --repo; to restore by hand, run --through mount, restore into {}, then --only boot",
            o.target
        ));
    }
    o.layout = layout.ok_or("which layout? Give the JSON file bko-holt dump wrote")?;
    Ok(Parsed::Run(o))
}

/// `bko-holt load ARGS`: prints the result and returns the exit status.
/// Each run is recorded in `RUN_DIR` for `bko-holt report-bug`.
/// Without --archiver-threads, the cap bko-holt's own environment names
/// (`BKO_ARCHIVER_THREADS`, archcap.rs): a script exports it once for
/// every run.  Only a run that runs reads it (`main_inner`), not
/// `parse_args`, so that report-bug's plan of the last run, the scenarios
/// and the tests never take their own environment's.
pub fn cap_from_env(o: &mut Options) -> Result<(), String> {
    if !o.archiver_threads_given {
        o.archiver_threads = archcap::from_env()?;
    }
    Ok(())
}

pub fn main(args: &[String]) -> u8 {
    let _ = plan::KNOWN.set(crate::redact::address::Known::of(args));
    let (mut code, mut err) = or_panicked(|| main_inner(args));
    if let Some(e) = crate::print::lost() {
        err += &format!("bko-holt: standard output: {e}\n");
        // A script goes on to erase the disks by a plan's 0, and looks for
        // what must stop it in the plan's text: cut short, it isn't 0.
        if code == EXIT_OK && !acts_on_disks(args) {
            code = EXIT_FAILED;
        }
    }
    eprint!("{err}");
    if records_itself(args) {
        // Under --json a password in --repo's URL is refused and never
        // recorded (holt-json.md, "args"); text mode's is recorded as
        // `REDACTED`, in ARGS and ERR alike (record_load_run).
        crate::bugreport::record_load_run(args, code, &err);
    }
    code
}

/// Whether a load run of ARGS acts on the disks (open too: it assembles and
/// unlocks what is on them): its status then says what became of them,
/// whatever became of its text.  Any other run's text (a plan's, a
/// status's, a stage's without --commit) is its result.
fn acts_on_disks(args: &[String]) -> bool {
    matches!(parse_args(args), Ok(Parsed::Run(o))
        if o.commit && o.stages().iter().any(|s| s.writes() || *s == Stage::Open))
}

/// What RUN returns; if it panics, `EXIT_PANIC` and a line with the panic's
/// own words, so that such a run is recorded for report-bug too.  The panic
/// has been told on standard error by then, the command it ran killed
/// (exec.rs, `Running`; under --json the panic hook) and its locks let go.
fn or_panicked(run: impl FnOnce() -> (u8, String)) -> (u8, String) {
    caught(run).unwrap_or_else(|why| {
        // The command run_cmd held signals back for is over: one from here
        // on ends bko-holt at once again.
        let _ = crate::sys::term_end();
        (
            EXIT_PANIC,
            format!("bko-holt load: internal error, the run ended here: {why}\n"),
        )
    })
}

/// What F returns, or its panic's own words, a password= among them left
/// out.
pub(crate) fn caught<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    // Nothing F could have left half changed is used after it.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|p| {
        let why = p
            .downcast_ref::<&str>()
            .map(ToString::to_string)
            .or_else(|| p.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic".to_string());
        crate::redact::scrub_passwords(&why).into_owned()
    })
}

/// `run` for report-bug: the run it plans again may be one that panicked,
/// whose report is wanted all the more.
pub(crate) fn run_or_panicked(
    opts: &Options,
    layout_text: &str,
    sys: &Sys,
) -> (u8, String, String) {
    let mut out = String::new();
    let (code, err) = or_panicked(|| {
        let (code, o, err) = run(opts, layout_text, sys);
        out = o;
        (code, err)
    });
    (code, out, err)
}

/// Whether a load run of ARGS records itself in RUN_DIR/last-load.json for
/// report-bug: every run but --help in text mode, as ever; under --json,
/// not a plan or a status run (holt-json.md, "Bug reports": the status
/// bko-rescue reads right after a failed run mustn't take its place).  A
/// --json run whose arguments don't parse records itself: it is no plan
/// or status run that ran.
fn records_itself(args: &[String]) -> bool {
    match parse_args(args) {
        Ok(Parsed::Help) => false,
        Ok(Parsed::Run(o)) if o.json => {
            !matches!(o.stages().as_slice(), [Stage::Plan | Stage::Status])
        }
        _ => true,
    }
}

/// The exit status and standard error; standard output is printed.
fn main_inner(args: &[String]) -> (u8, String) {
    // --json in a flag's place, found before parsing, so that a bad
    // argument is reported as a bko-holt-error document too.
    let json = jsonout::find_json_flag(args, VALUE_FLAGS);
    // Under --json, a refusal's document on standard output and its text
    // line on standard error (with TAIL after it, the usage for a bad
    // argument); in text mode the line and TAIL alone, as ever.
    let refuse = |exit: u8, code: jsonout::ErrorCode, line: String, tail: &str| -> (u8, String) {
        if json.is_some() {
            jsonout::write_stdout(&jsonout::error_doc(exit, code, &line));
        }
        (exit, format!("{line}\n{tail}"))
    };
    let parsed = parse_args(args);
    if let Ok(Parsed::Help) = parsed {
        // For people, --json or not.
        print!("{USAGE}");
        return (EXIT_OK, String::new());
    }
    if let Some(e) = jsonout::schema_error(args, VALUE_FLAGS) {
        return refuse(
            EXIT_BAD_ARGS,
            jsonout::ErrorCode::SchemaUnknown,
            format!("bko-holt load: {e}"),
            &format!("\n{USAGE}"),
        );
    }
    let opts = match parsed.and_then(|p| match p {
        Parsed::Run(mut o) => cap_from_env(&mut o).map(|()| Parsed::Run(o)),
        help => Ok(help),
    }) {
        Ok(Parsed::Run(o)) => o,
        Ok(Parsed::Help) => return (EXIT_OK, String::new()),
        Err(e) => {
            return refuse(
                EXIT_BAD_ARGS,
                jsonout::ErrorCode::BadArgs,
                format!("bko-holt load: {e}"),
                &format!("\n{USAGE}"),
            );
        }
    };
    // The dry-run lock: after --help, before the layout is read.
    if opts.commit {
        if let Some(v) = jsonout::no_commit() {
            return refuse(
                EXIT_BAD_ARGS,
                jsonout::ErrorCode::NoCommit,
                jsonout::no_commit_refusal(&v),
                "",
            );
        }
    }
    let text = match crate::bytes::read_to_string_bounded(
        std::path::Path::new(&opts.layout),
        crate::LAYOUT_MAX,
    ) {
        Ok(t) => t,
        Err(e) => {
            return refuse(
                EXIT_BAD_ARGS,
                jsonout::ErrorCode::LayoutUnreadable,
                format!("bko-holt load: {}: {e}", opts.layout),
                "",
            );
        }
    };
    let sys = match &opts.sysroot {
        Some(d) if !std::path::Path::new(d).is_dir() => {
            return refuse(
                EXIT_BAD_ARGS,
                jsonout::ErrorCode::BadArgs,
                format!("bko-holt load: --sysroot {d}: not a directory"),
                "",
            );
        }
        Some(d) => Sys::new(d, Box::new(FakeRunner::default()), crate::sys::euid() == 0),
        None => Sys::host(),
    };
    let writes = !matches!(opts.stages().as_slice(), [Stage::Plan | Stage::Status]);
    if opts.json || writes {
        // cryptsetup and the archiver hold keys.
        crate::sys::no_core_dumps();
    }
    if writes && opts.json {
        // The stop signals' handler and the panic hook.
        exec::arm();
    } else if writes {
        // Text mode: a SIGTERM or SIGHUP to bko-holt alone ends the command
        // it runs and its ssh masters before bko-holt.
        crate::sys::catch_term_signals();
    }
    let (code, out, err) = run(&opts, &text, &sys);
    if opts.json {
        jsonout::write_stdout(&out);
    } else {
        print!("{out}");
    }
    (code, err)
}

/// Runs what `opts` asks for on `sys` (the system load runs on, whose disks
/// are the targets): the exit status, standard output and standard error,
/// neither of them with a secret in it (a password= item's value in a dry
/// run's copy of lilo.conf or a Problem that quotes an item, a network
/// mount's options; `crate::redact::scrub_passwords`, `RustAudit1` HD1-01,
/// audit P-7).
pub fn run(opts: &Options, layout_text: &str, sys: &Sys) -> (u8, String, String) {
    let (code, out, err) = run_raw(opts, layout_text, sys);
    let shown = |t: &str| crate::redact::scrub_passwords(t).into_owned();
    (code, shown(&out), shown(&err))
}

fn run_raw(opts: &Options, layout_text: &str, sys: &Sys) -> (u8, String, String) {
    // A refusal: under --json its document is the whole of standard output.
    let refuse = |exit: u8, code: jsonout::ErrorCode, line: String| -> (u8, String, String) {
        let out = if opts.json {
            jsonout::error_doc(exit, code, &line)
        } else {
            String::new()
        };
        (exit, out, line + "\n")
    };
    let json = match crate::json::parse(layout_text) {
        Ok(v) => v,
        Err(e) => {
            return refuse(
                EXIT_UNSUPPORTED,
                jsonout::ErrorCode::LayoutNotJson,
                format!("bko-holt load: {}: not JSON ({e})", opts.layout),
            );
        }
    };
    // --reformat: every stage works from the edited layout (reformat.rs).
    let json = if opts.reformats.is_empty() {
        json
    } else {
        reformat::apply(json.clone(), &reformat::work_out(&json, &opts.reformats))
    };
    // A LUKS2 container whose metadata the dump couldn't read: what its kept
    // header's file or the opened container tells of it (luksunread.rs).
    let json = luksunread::completed(&json, opts).unwrap_or(json);
    let layout = match layout::Layout::from_json(json) {
        Ok(l) => l,
        Err(e) => {
            return refuse(
                EXIT_UNSUPPORTED,
                jsonout::ErrorCode::LayoutRefused,
                format!("bko-holt load: {}: {e}", opts.layout),
            );
        }
    };
    // A dump of another architecture than this rescue system's is refused
    // here, before any stage (plan and status too) reads or writes a disk
    // (crate::arch).
    if let Err(e) = crate::arch::check_load(&layout.v, sys) {
        return refuse(
            EXIT_UNSUPPORTED,
            jsonout::ErrorCode::ArchMismatch,
            format!("bko-holt load: {}: {e}", opts.layout),
        );
    }
    // --only-disk and --exclude-disk: every form of a disk's name as its
    // kernel name, before any stage looks at the disks (target.rs
    // `choose_disks`); a name that is no whole disk here is a bad argument.
    let chosen;
    let opts = if opts.only_disks.is_empty() && opts.exclude_disks.is_empty() {
        opts
    } else {
        match target::choose_disks(sys, opts) {
            Ok(o) => {
                chosen = o;
                &chosen
            }
            Err(e) => {
                return refuse(
                    EXIT_BAD_ARGS,
                    jsonout::ErrorCode::BadArgs,
                    format!("bko-holt load: {e}"),
                );
            }
        }
    };
    let stages = opts.stages();
    if opts.json {
        // The writing stages' events go out as they happen; the documents
        // are written whole.
        match stages.as_slice() {
            [Stage::Plan] => return plan::json_run(&layout, opts, sys, layout_text),
            [Stage::Status] => return status::json_run(&layout, opts, sys),
            _ => {
                return exec::json_run(&layout, opts, sys, &stages, &mut |l| {
                    jsonout::write_stdout(l);
                });
            }
        }
    }
    match stages.as_slice() {
        [Stage::Plan] => plan::run(&layout, opts, sys),
        [Stage::Status] => status::run(&layout, opts, sys),
        _ => exec::run(&layout, opts, sys, &stages),
    }
}

/// The source-to-target disk pairs `plan` makes of `LAYOUT_TEXT` here, with
/// OPTS's --map or else by WWID or serial (report-bug gives them as --map to
/// a run on the redacted layout, whose serials match no disk), and none for a
/// disk that --leave-out-disk or --pools leaves out; and whether a target
/// holds what load knows by the layout's identifiers: an earlier stage's work,
/// or the source system itself.
pub fn disk_pairs(opts: &Options, layout_text: &str, sys: &Sys) -> (Vec<(String, String)>, bool) {
    let Some(layout) = crate::json::parse(layout_text)
        .ok()
        .and_then(|j| layout::Layout::from_json(j).ok())
    else {
        return (Vec::new(), false);
    };
    // Disk names that don't resolve: no pairs, as load itself would refuse
    // to go on (exit 2) rather than map with them unresolved.
    let Ok(chosen) = target::choose_disks(sys, opts) else {
        return (Vec::new(), false);
    };
    let p = target::prepare(&layout, &chosen, sys);
    let uuids = target::layout_uuids(&p.layout);
    let known = p.mapping.pairs.iter().any(|(src, tgt)| {
        matches!((p.layout.disk(src), p.system.disk(tgt)), (Some(d), Some(t))
            if t.is_ours(d, &uuids) || target::load_wrote(&p.layout, d, t, sys))
    });
    (p.mapping.pairs, known)
}

/// What `dump` warns of in the report V as load refuses V for it.  A layout
/// made of V may have the reason for some of it no longer: bko-backup's, which
/// is without what its setup left out.
pub fn refusals_warned(v: &crate::json::Value) -> Vec<String> {
    let all = unrecognised::dump_warnings(v).into_iter().map(|(t, _)| t);
    let areas = bootarea::dump_warnings(v).into_iter();
    let areas = areas.filter(|(_, refused)| *refused).map(|(t, _)| t);
    all.chain(areas).collect()
}

/// The suffix `report-bug` gives a boot-area or ESP image's key when it
/// leaves the image out of a report (`KEY_omitted`: its size and CRC-32).
pub const OMITTED: &str = "_omitted";

/// Whether V has an image `report-bug` left out: such a layout can be
/// planned, but not written.
pub fn has_omitted(v: &crate::json::Value) -> bool {
    use crate::json::Value;
    match v {
        Value::Obj(kv) => kv
            .iter()
            .any(|(k, x)| k.ends_with(OMITTED) || has_omitted(x)),
        Value::Arr(a) => a.iter().any(has_omitted),
        _ => false,
    }
}

/// A word for a shell command line: quoted when it needs to be.
pub fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./:=,+@%^".contains(&b))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// The shell word at the start of S as `shell_quote` writes one
/// (bare, or in single quotes with `'\''` for a quote), and how many
/// bytes of S it takes.
pub(crate) fn shell_word(s: &str) -> (String, usize) {
    let mut word = String::new();
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            ' ' | '\n' => return (word, i),
            '\'' => {
                for (_, q) in chars.by_ref() {
                    if q == '\'' {
                        break;
                    }
                    word.push(q);
                }
            }
            '\\' => {
                if let Some((_, e)) = chars.next() {
                    word.push(e);
                }
            }
            _ => word.push(c),
        }
    }
    (word, s.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(ToString::to_string).collect()
    }

    fn opts(a: &[&str]) -> Options {
        match parse_args(&args(a)).unwrap() {
            Parsed::Run(o) => o,
            Parsed::Help => panic!("help"),
        }
    }

    /// The runs whose status stands though their text was cut short.
    #[test]
    fn runs_that_act_on_the_disks() {
        let acts = |a: &[&str]| {
            let a: Vec<String> = ["l.json"].iter().chain(a).map(ToString::to_string).collect();
            assert!(matches!(parse_args(&a), Ok(Parsed::Run(_))), "{a:?}");
            acts_on_disks(&a)
        };
        for a in [
            &["--through", "mount", "--commit"][..],
            &["--only", "partition", "--commit"],
            &["--only", "close", "--commit"],
            &["--only", "open", "--commit"],
        ] {
            assert!(acts(a), "{a:?}");
        }
        for a in [
            &[][..],
            &["--commit"],
            &["--only", "partition"],
            &["--only", "open"],
            &["--through", "mount"],
            &["--through", "plan", "--commit"],
            &["--only", "status", "--commit"],
        ] {
            assert!(!acts(a), "{a:?}");
        }
        assert!(!acts_on_disks(&["--help".to_string()]) && !acts_on_disks(&[]));
    }

    /// A panic in a run: exit 101 and the panic's words, a password= among
    /// them left out; any other run's result as it is.
    #[test]
    fn a_panic_is_a_runs_result() {
        let ok = or_panicked(|| (4, "bko-holt load: x\n".to_string()));
        assert_eq!(ok, (4, "bko-holt load: x\n".to_string()));
        let (code, err) = or_panicked(|| panic!("no slot {}", 7));
        assert_eq!(code, 101);
        assert_eq!(err, "bko-holt load: internal error, the run ended here: no slot 7\n");
        let (_, err) = or_panicked(|| panic!("in password=s3cret"));
        assert!(err.contains("password=") && !err.contains("s3cret"), "{err}");
        let (code, err) = or_panicked(|| std::panic::panic_any(1u8));
        assert_eq!((code, err.ends_with("here: a panic\n")), (101, true), "{err}");
    }

    /// slackware15's dump (holt/tests/corpus) with a password= in its
    /// lilo.conf's global items and another in its image's: neither is in
    /// what load prints, its plan, a dry run of the boot stage (which
    /// writes the copy of lilo.conf lilo runs on) or the plan document
    /// (`RustAudit1` HD1-01).
    #[test]
    fn lilo_passwords_are_never_shown() {
        use crate::sys::FakeRunner;
        let l = include_str!("../../tests/corpus/slackware15/src.json");
        let l = l
            .replacen(
                "\"disk=/dev/vda\",",
                "\"password=s3cret\", \"disk=/dev/vda\",",
                1,
            )
            .replacen(
                "\"label=Linux\",",
                "\"label=Linux\", \"password=my img pass\",",
                1,
            );
        assert!(l.contains("s3cret") && l.contains("my img pass"));
        let t = crate::testutil::Tree::new("load-lilo-password");
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "41943040\n");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let run_of = |a: &[&str]| {
            let mut v = vec!["layout.json".to_string(), "--map".into(), "vda=vdb".into()];
            v.extend(a.iter().map(ToString::to_string));
            let Ok(Parsed::Run(o)) = parse_args(&v) else {
                panic!("{v:?}")
            };
            run(&o, &l, &s)
        };
        let shown = |what: &str, out: &str, err: &str| {
            for gone in ["s3cret", "img pass"] {
                assert!(
                    !out.contains(gone) && !err.contains(gone),
                    "{what}: {gone} in:\n{out}{err}"
                );
            }
        };
        let (_, out, err) = run_of(&[]);
        shown("the plan", &out, &err);
        assert!(
            out.contains("lilo.conf.bko-holt <<'EOF'\n")
                && out.contains("password=\"<password>\"\n")
                && out.contains("  password=\"<password>\"\n"),
            "{out}{err}"
        );
        // The dry run of the boot stage, the restored tree there and the
        // rescue's tools.
        t.file("/mnt/bko-target/etc/fstab", "");
        for p in [
            "wipefs", "dd", "sh", "udevadm", "sfdisk", "mkswap", "mke2fs", "tune2fs", "mkdir",
            "mount", "chroot", "rm", "cp", "umount", "bash",
        ] {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.bko_holt();
        let (_, out, err) = run_of(&["--only", "boot"]);
        shown("the dry run", &out, &err);
        assert!(
            out.contains("lilo.conf.bko-holt <<'EOF'\n")
                && out.contains("password=\"<password>\"\n"),
            "{out}{err}"
        );
        let (_, out, err) = run_of(&["--json"]);
        shown("the plan document", &out, &err);
    }

    /// `RT10i`: under --json, plan and status runs leave last-load.json to
    /// the writing run before them; text mode records every run but
    /// --help, as ever.
    #[test]
    fn which_runs_record_themselves() {
        let rec = |a: &[&str]| records_itself(&args(a));
        for a in [
            &["l.json"][..],
            &["l.json", "--only", "status"],
            &["l.json", "--through", "close"],
            &["l.json", "--through", "format", "--commit"],
            &["l.json", "--bogus"],
        ] {
            assert!(rec(a), "text mode: {a:?}");
        }
        assert!(!rec(&["l.json", "--help"]) && !rec(&["--json", "-h"]));
        assert!(!rec(&["l.json", "--json"]), "a --json plan");
        assert!(
            !rec(&["l.json", "--only", "status", "--json"]),
            "a --json status"
        );
        assert!(
            !rec(&["l.json", "--through", "plan", "--json"]),
            "--through plan is a plan"
        );
        assert!(
            rec(&["l.json", "--through", "close", "--json"]),
            "a --json writing run, --commit or not"
        );
        assert!(rec(&["l.json", "--only", "boot", "--json", "--commit"]));
        assert!(
            rec(&["l.json", "--json", "--frob"]),
            "arguments that don't parse: no plan or status ran"
        );
        // `--json` as --snapshot's value is a text run's.
        assert!(rec(&["l.json", "--repo", "/r", "--snapshot", "--json"]));
    }

    #[test]
    fn stage_names_and_order() {
        for s in Stage::ALL {
            assert_eq!(Stage::parse(s.name()), Some(s));
        }
        assert_eq!(Stage::parse("restore"), Some(Stage::Restore));
        assert_eq!(Stage::parse("backup"), None);
        assert!(Stage::Mount < Stage::Restore && Stage::Restore < Stage::Boot);
        assert!(Stage::Partition < Stage::Close);
        assert!(!Stage::Plan.writes() && !Stage::Status.writes() && Stage::Boot.writes());
        // open runs as a writing stage does, but --through never runs it.
        assert!(!Stage::Open.writes() && Stage::Open.runs() && !Stage::Plan.runs());
        assert!(!Stage::WRITING.contains(&Stage::Open));
        assert!(Stage::Assemble < Stage::Open && Stage::Open < Stage::Format);
    }

    #[test]
    fn defaults_and_stage_selection() {
        let o = opts(&["layout.json"]);
        assert_eq!(o.layout, "layout.json");
        assert_eq!(o.target, DEFAULT_TARGET);
        assert!(!o.commit && !o.new_uuids && !o.no_nvram && !o.removable);
        assert_eq!(o.stages(), vec![Stage::Plan]);
        assert_eq!(
            opts(&["l", "--through", "mount"]).stages(),
            vec![
                Stage::Partition,
                Stage::Assemble,
                Stage::Format,
                Stage::Mount
            ]
        );
        assert_eq!(
            opts(&["l", "--through", "close", "--repo", "/r"]).stages(),
            Stage::WRITING.to_vec()
        );
        assert_eq!(opts(&["l", "--through", "mount"]).repo, None);
        assert_eq!(opts(&["l", "--only", "boot"]).stages(), vec![Stage::Boot]);
        assert_eq!(
            opts(&["l", "--only", "status"]).stages(),
            vec![Stage::Status]
        );
        assert_eq!(
            opts(&["l", "--through", "plan"]).stages(),
            vec![Stage::Plan]
        );
        assert_eq!(opts(&["l", "--only", "open"]).stages(), vec![Stage::Open]);
        assert!(
            parse_args(&["l".to_string(), "--through".into(), "open".into()])
                .is_err_and(|e| e.contains("--only open"))
        );
    }

    #[test]
    fn every_flag() {
        let o = opts(&[
            "--map",
            "vda=/dev/sdb",
            "x.json",
            "--map",
            "vdb=/dev/disk/by-id/ata-X",
            "--erase",
            "/dev/sdb",
            "--target",
            "/mnt/t/",
            "--new-uuids",
            "--fit-largest",
            "15%",
            "--key-file",
            "root_crypt=/tmp/k",
            "--no-nvram",
            "--removable",
            "--commit",
            "--only",
            "partition",
            "--sysroot",
            "/tmp/fake",
            "--repo",
            "sftp:nas:/bko",
            "--password-file",
            "/run/pw",
            "--snapshot",
            "1a2b3c",
            "--archiver",
            "/usr/local/bin/rustic-bko",
        ]);
        assert_eq!(o.repo.as_deref(), Some("sftp:nas:/bko"));
        assert_eq!(o.password_file.as_deref(), Some("/run/pw"));
        assert_eq!(o.snapshot, "1a2b3c");
        assert_eq!(o.archiver, "/usr/local/bin/rustic-bko");
        assert_eq!(o.layout, "x.json");
        assert_eq!(
            o.maps,
            vec![
                ("vda".to_string(), "/dev/sdb".to_string()),
                ("vdb".to_string(), "/dev/disk/by-id/ata-X".to_string())
            ]
        );
        assert_eq!(o.erase, vec!["/dev/sdb".to_string()]);
        assert_eq!(o.target, "/mnt/t");
        assert!(o.new_uuids && o.no_nvram && o.removable && o.commit);
        assert_eq!(o.fit_largest, Some(15));
        assert_eq!(opts(&["l", "--fit-largest", "1"]).fit_largest, Some(1));
        assert_eq!(opts(&["l", "--fit-largest", "50"]).fit_largest, Some(50));
        assert_eq!(opts(&["l"]).fit_largest, None);
        assert_eq!(o.key_file("root_crypt"), Some("/tmp/k"));
        assert_eq!(o.key_file("other"), None);
        assert_eq!(o.only, Some(Stage::Partition));
        assert_eq!(o.sysroot.as_deref(), Some("/tmp/fake"));
    }

    #[test]
    fn bad_arguments() {
        let err = |a: &[&str]| parse_args(&args(a)).unwrap_err();
        assert!(err(&[]).contains("which layout"));
        assert!(err(&["a.json", "b.json"]).contains("one layout file"));
        assert!(err(&["a", "--frob"]).contains("unknown argument"));
        assert!(err(&["a", "--through", "backup"]).contains("no stage called"));
        assert!(err(&["a", "--through", "boot"]).contains("restore needs --repo"));
        assert!(err(&["a", "--only", "restore"]).contains("restore needs --repo"));
        assert!(err(&["a", "--snapshot", "x"]).contains("give --repo too"));
        // --repo-file (crate::repofile): instead of --repo, an absolute path.
        assert!(err(&["a", "--repo-file", "k"]).contains("absolute"));
        assert!(err(&["a", "--repo", "/r", "--repo-file", "/k"]).contains("give one"));
        assert!(err(&["a", "--repo-file", "/k", "--ssh-key", "/s"]).contains("sftp repository"));
        let o = opts(&[
            "a",
            "--through",
            "boot",
            "--repo-file",
            "/k",
            "--snapshot",
            "x",
        ]);
        assert_eq!(o.repo_file.as_deref(), Some("/k"));
        assert_eq!(o.repo.as_deref(), Some(crate::repofile::STANDS_FOR));
        // --ssh-key: an absolute path, for rustic-bko's sftp repository
        // only, whose address must be one it can be given (crate::sftp).
        assert!(err(&["a", "--ssh-key", "/k"]).contains("give --repo sftp://"));
        assert!(err(&["a", "--repo", "/r", "--ssh-key", "/k"]).contains("sftp repository"));
        assert!(err(&["a", "--repo", "sftp://n/r", "--ssh-key", "k"]).contains("absolute"));
        assert!(
            err(&["a", "--repo", "sftp://n/r", "--archiver", "restic-bko", "--ssh-key", "/k"])
                .contains("ssh's own keys")
        );
        assert!(err(&["a", "--repo", "sftp://-x/r"]).starts_with("--repo: an sftp address"));
        assert!(err(&["a", "--repo", "sftp://n"]).contains("names no path"));
        let o = opts(&["a", "--repo", "sftp://bko@n/r", "--ssh-key", "/k"]);
        assert_eq!(o.ssh_key.as_deref(), Some("/k"));
        // --archiver-threads (archcap.rs): 1 to 1024, 0 no cap; none given:
        // no cap (parse_args never reads BKO_ARCHIVER_THREADS; a run reads
        // it, cap_from_env, and only when the flag wasn't given).
        assert_eq!(opts(&["a"]).archiver_threads, None);
        assert!(!opts(&["a"]).archiver_threads_given);
        let mut zero = opts(&["a", "--archiver-threads", "0"]);
        assert!(zero.archiver_threads_given);
        zero.archiver_threads = Some(5);
        cap_from_env(&mut zero).unwrap();
        assert_eq!(zero.archiver_threads, Some(5), "a given flag isn't overridden");
        assert_eq!(opts(&["a", "--archiver-threads", "2"]).archiver_threads, Some(2));
        assert_eq!(opts(&["a", "--archiver-threads", "0"]).archiver_threads, None);
        assert_eq!(
            opts(&["a", "--archiver-threads", "3", "--archiver-threads", "1"]).archiver_threads,
            Some(1)
        );
        for bad in ["x", "-1", "1025", ""] {
            assert!(
                err(&["a", "--archiver-threads", bad])
                    .starts_with(&format!("--archiver-threads {bad:?}: give the archiver's threads")),
                "{bad}"
            );
        }
        assert!(err(&["a", "--archiver-threads"]).contains("needs a value"));
        assert!(err(&["a", "--through", "mount", "--only", "boot"]).contains("don't go together"));
        assert!(err(&["a", "--map", "vda"]).contains("NAME=VALUE"));
        assert!(err(&["a", "--map", "=x"]).contains("NAME=VALUE"));
        assert!(err(&["a", "--map", "vda=x", "--map", "vda=y"]).contains("mapped twice"));
        assert!(err(&["a", "--target", "relative"]).contains("absolute"));
        assert!(err(&["a", "--target", "/"]).contains("absolute"));
        assert!(err(&["a", "--erase"]).contains("needs a value"));
        assert!(err(&["a", "--fit-largest"]).contains("needs a value"));
        for v in ["0", "51", "100", "lots", "", "5%%", "-5"] {
            assert!(
                err(&["a", "--fit-largest", v]).contains("whole percentage, 1 to 50"),
                "{v:?}"
            );
        }
        assert_eq!(parse_args(&args(&["--help"])).unwrap(), Parsed::Help);
    }

    /// `--fit SRC=PCT|fill` (RT10n): 1 to 99, an optional %, or fill; each
    /// SRC once; beside --fit-largest, a disk's own wins.
    #[test]
    fn fit_per_disk_arguments() {
        let o = opts(&["l", "--fit", "vda=1", "--fit", "vdb=99%", "--fit", "vdc=fill", "--fit", "vde=fill-lv"]);
        assert_eq!(
            o.fits,
            vec![
                ("vda".to_string(), fit::By::Pct(1)),
                ("vdb".to_string(), fit::By::Pct(99)),
                ("vdc".to_string(), fit::By::Fill),
                ("vde".to_string(), fit::By::FillLv)
            ]
        );
        assert_eq!(o.fit_by("vde"), Some(fit::By::FillLv));
        assert_eq!(fit::By::FillLv.flag("vde"), "--fit vde=fill-lv");
        assert_eq!(fit::By::FillLv.to_json(), crate::json::Value::from("fill-lv"));
        assert_eq!((o.fit_by("vdc"), o.fit_by("vdd")), (Some(fit::By::Fill), None));
        assert_eq!(o.fit_flags(), "--fit");
        let o = opts(&["l", "--fit-largest", "8", "--fit", "vda=fill"]);
        assert_eq!(o.fit_by("vda"), Some(fit::By::Fill), "a disk's own --fit wins");
        assert_eq!(o.fit_by("vdb"), Some(fit::By::Largest(8)));
        assert_eq!(o.fit_flags(), "--fit-largest and --fit");
        assert_eq!(opts(&["l", "--fit-largest", "8"]).fit_flags(), "--fit-largest");
        let err = |a: &[&str]| parse_args(&args(a)).unwrap_err();
        for v in ["vda=0", "vda=100", "vda=fill%", "vda=fill-lv%", "vda=fill-LV", "vda=filllv", "vda", "vda=", "=5", "vda=lots", "vda=-5", "vda=5%%"] {
            assert!(err(&["a", "--fit", v]).contains("give SRC=PCT, PCT a whole percentage 1 to 99, or SRC=fill, or SRC=fill-lv"), "{v:?}");
        }
        assert!(err(&["a", "--fit"]).contains("needs a value"));
        assert!(err(&["a", "--fit", "vda=5", "--fit", "vda=fill"]).contains("vda is given --fit twice"));
        assert!(err(&["a", "--fit", "vda=fill-lv", "--fit", "vda=fill-lv"]).contains("vda is given --fit twice"));
        assert!(err(&["a", "--fit", "vda=fill", "--fit", "vda=fill-lv"]).contains("vda is given --fit twice"));
    }

    #[test]
    fn json_argument() {
        assert!(!opts(&["l"]).json);
        assert!(opts(&["l", "--json"]).json);
        assert!(opts(&["--json=1", "l"]).json);
        let err = |a: &[&str]| parse_args(&args(a)).unwrap_err();
        assert!(err(&["l", "--json=2"]).contains("writes schema 1"));
        // A flag's value is its value.
        let o = opts(&["l", "--repo", "/r", "--snapshot", "--json"]);
        assert!(!o.json);
        assert_eq!(o.snapshot, "--json");
        assert_eq!(
            jsonout::find_json_flag(
                &args(&["l", "--repo", "/r", "--snapshot", "--json"]),
                VALUE_FLAGS
            ),
            None
        );
        assert_eq!(
            parse_args(&args(&["l", "--json", "--help"])).unwrap(),
            Parsed::Help
        );
        // The help wherever it stands, a bad schema too.
        assert_eq!(
            parse_args(&args(&["l", "--json=2", "--help"])).unwrap(),
            Parsed::Help
        );
        assert!(err(&["l", "--json", "--json=2"]).contains("writes schema 1"));
    }

    #[test]
    fn value_flags_table() {
        // Every flag in the table takes a value (parse_args's debug_assert
        // holds the other way: every flag it takes a value for is listed).
        for f in VALUE_FLAGS {
            let e = parse_args(&args(&["l", f])).unwrap_err();
            assert!(e.contains("needs a value"), "{f}: {e}");
        }
        // And none of the switches does.
        for f in [
            "--commit",
            "--new-uuids",
            "--no-nvram",
            "--removable",
            "--new-machine",
            "--no-inactive-bes",
            "--no-space-check",
            "--json",
        ] {
            assert_eq!(opts(&[f, "l"]).layout, "l", "{f}");
        }
    }

    #[test]
    fn usage_names_every_flag() {
        // The help names every flag load takes but --sysroot (tests only):
        // bko-stick-restore probes `load --help` for --json before it asks
        // for the encrypted volumes' keys.
        let (head, list) = USAGE.split_once("\n\nRebuilds").unwrap();
        for f in VALUE_FLAGS.iter().filter(|f| **f != "--sysroot").chain(&[
            "--commit",
            "--new-uuids",
            "--no-nvram",
            "--removable",
            "--new-machine",
            "--no-inactive-bes",
            "--no-space-check",
            "--json",
        ]) {
            assert!(
                head.contains(&format!("{f} ")) || head.contains(&format!("{f}]")),
                "{f} isn't in load's usage line"
            );
            assert!(
                list.contains(&format!("\n  {f} ")) || list.contains(&format!("\n  {f}\n")),
                "{f} isn't in load's flag list"
            );
        }
    }

    #[test]
    fn json_refusals() {
        let t = crate::testutil::Tree::new("load-json");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let doc = |out: &str| crate::json::parse(out).unwrap();
        // Text mode: nothing on standard output, as ever.
        let (code, out, err) = run(&opts(&["l.json"]), "{not json", &s);
        assert_eq!((code, out.as_str()), (EXIT_UNSUPPORTED, ""));
        let (jcode, jout, jerr) = run(&opts(&["l.json", "--json"]), "{not json", &s);
        assert_eq!((jcode, &jerr), (code, &err));
        assert_eq!(doc(&jout).get_str("code"), Some("layout_not_json"));
        assert_eq!(doc(&jout).get_str("text"), Some(err.trim_end()));
        let e = crate::json::parse("{not json").unwrap_err();
        assert_eq!(
            err,
            format!(
                "bko-holt load: l.json: not JSON ({} at byte {})\n",
                e.message, e.offset
            )
        );
        let (code, out, _) = run(&opts(&["l.json", "--json"]), r#"{"format": "x"}"#, &s);
        assert_eq!(code, EXIT_UNSUPPORTED);
        assert_eq!(doc(&out).get_str("code"), Some("layout_refused"));
        // The writing stages write their events on standard output as they
        // happen (RT10f): json_cli.rs runs them as a program, and exec.rs's
        // tests read them from a sink.
    }

    #[test]
    fn leave_out_vg_arguments() {
        for name in [
            "debvg",
            "vg_0.a+b-c",
            "bkoLVM-0000-0000-0000-0000-0000-000012",
        ] {
            assert_eq!(opts(&["l", "--leave-out-vg", name]).leave_out_vgs, [name]);
        }
        let two = [
            "l",
            "--leave-out-vg",
            "a",
            "--leave-out-vg",
            "b",
            "--leave-out-vg",
            "a",
        ];
        assert_eq!(opts(&two).leave_out_vgs, ["a", "b"]);
        for bad in ["", "-a", "/dev/debvg", "a/b", "a b", ".."] {
            let e = parse_args(&args(&["l", "--leave-out-vg", bad])).unwrap_err();
            assert!(
                e.starts_with("--leave-out-vg") && e.contains("name or UUID"),
                "{bad}: {e}"
            );
        }
        let e = parse_args(&args(&["l", "--leave-out-vg"])).unwrap_err();
        assert_eq!(e, "--leave-out-vg needs a value");
    }

    #[test]
    fn leave_out_disk_arguments() {
        for name in ["mmcblk0", "disk/by-id/ata-X_1", "/srv/data.img"] {
            assert_eq!(opts(&["l", "--leave-out-disk", name]).leave_out, [name]);
        }
        for bad in ["", "/dev/sda", "/dev/disk/by-id/ata-X_1", "a//b", "../sda", "disk/-x", "a b", "/"] {
            let e = parse_args(&args(&["l", "--leave-out-disk", bad])).unwrap_err();
            assert!(e.contains("give a source disk's name in the layout"), "{bad}: {e}");
        }
    }

    #[test]
    fn accept_empty_arguments() {
        let o = opts(&[
            "l",
            "--accept-empty",
            "pve/vm-100-disk-0",
            "--accept-empty",
            "vg/x",
            "--accept-empty",
            "vg/x",
        ]);
        assert_eq!(o.accept_empty, vec!["pve/vm-100-disk-0", "vg/x"]);
        // A device by its name in the layout (load/unrecognised.rs).
        let o = opts(&[
            "l",
            "--accept-empty",
            "sd0d",
            "--accept-empty",
            "vtbd0p4.eli",
        ]);
        assert_eq!(o.accept_empty, vec!["sd0d", "vtbd0p4.eli"]);
        // A target (load/left_out.rs).
        let o = opts(&["l", "--accept-empty", "/dev/vdb"]);
        assert_eq!(o.accept_empty, vec!["/dev/vdb"]);
        // Of a disk that dump --disk was given by a link, or an image.
        for name in [
            "disk/by-id/ata-X_1-part1",
            "disk/by-path/pci-0000:00:04.0-ata-1.0p2",
            "/srv/redox.img2",
        ] {
            assert_eq!(opts(&["l", "--accept-empty", name]).accept_empty, [name]);
        }
        for bad in [
            "", "-x", "a b", "/dev/vg/x", "/dev/", "vg/", "/", "vg//b", "vg/../b", "vg/-b",
            "vg/a b",
        ] {
            let e = parse_args(&args(&["l", "--accept-empty", bad])).unwrap_err();
            assert!(e.contains("give an LV as VG/LV"), "{bad}: {e}");
        }
    }

    #[test]
    fn accept_luks_defaults_arguments() {
        let o = opts(&[
            "l",
            "--accept-luks-defaults",
            "sda3",
            "--accept-luks-defaults",
            "vg/data",
            "--accept-luks-defaults",
            "sda3",
        ]);
        assert_eq!(o.accept_luks_defaults, vec!["sda3", "vg/data"]);
        assert!(o.accept_empty.is_empty());
        assert!(opts(&["l", "--accept-empty", "sda3"]).accept_luks_defaults.is_empty());
        for bad in ["", "-x", "a b", "/dev/sda3", "vg/", "vg//b"] {
            let e = parse_args(&args(&["l", "--accept-luks-defaults", bad])).unwrap_err();
            assert!(e.starts_with("--accept-luks-defaults") && e.contains("give an LV as VG/LV"), "{bad}: {e}");
        }
    }

    #[test]
    fn reformat_arguments() {
        let o = opts(&["l", "--reformat", "/=xfs", "--reformat", "/srv/=ext4"]);
        assert_eq!(
            o.reformats,
            vec![
                ("/".to_string(), "xfs".to_string()),
                ("/srv".to_string(), "ext4".to_string())
            ]
        );
        assert!(opts(&["l"]).reformats.is_empty());
        let err = |a: &[&str]| parse_args(&args(a)).unwrap_err();
        assert!(err(&["l", "--reformat", "root=xfs"]).contains("MOUNT is a mount point"));
        assert!(err(&["l", "--reformat", "/=zfs"]).contains("TYPE is one of ext4, xfs, btrfs"));
        assert!(err(&["l", "--reformat", "/="]).contains("NAME=VALUE"));
        assert!(
            err(&["l", "--reformat", "/=xfs", "--reformat", "/=ext4"]).contains("/ is given twice")
        );
    }

    /// One key file per NAME: another FILE for it is refused, the same
    /// pair again kept once (ext-audit 013).
    #[test]
    fn key_file_arguments() {
        let o = opts(&[
            "l",
            "--key-file",
            "root=/k/a",
            "--key-file",
            "srv=/k/a",
            "--key-file",
            "root=/k/a",
        ]);
        assert_eq!(
            o.key_files,
            vec![
                ("root".to_string(), "/k/a".to_string()),
                ("srv".to_string(), "/k/a".to_string())
            ]
        );
        assert_eq!(o.key_file("root"), Some("/k/a"));
        let e = parse_args(&args(&[
            "l",
            "--key-file",
            "root=/k/a",
            "--key-file",
            "root=/k/b",
        ]))
        .unwrap_err();
        assert!(e.contains("root is given twice, as /k/a and /k/b"), "{e}");
    }

    #[test]
    fn writing_stages_check_first() {
        let t = crate::testutil::Tree::new("load-run");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let layout = r#"{"format": "bko-holt", "schema": 1, "os": {"id": "debian", "version_id": "13"}, "storage": {"disks": []}}"#;
        // The same checks as plan's: this layout mounts no /.
        let (code, out, err) = run(
            &opts(&["l.json", "--through", "mount", "--commit"]),
            layout,
            &s,
        );
        assert_eq!(code, EXIT_PLAN_PROBLEMS);
        assert!(out.is_empty());
        assert!(
            err.contains("nothing in fstab or the ZFS datasets mounts /"),
            "{err}"
        );
        assert!(err.contains("nothing was written"), "{err}");
        let (code, _, err) = run(&opts(&["l.json"]), "{not json", &s);
        assert_eq!(code, EXIT_UNSUPPORTED);
        assert!(err.contains("not JSON"));
    }

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("/dev/sda1"), "/dev/sda1");
        assert_eq!(
            shell_quote("feature@encryption=enabled"),
            "feature@encryption=enabled"
        );
        assert_eq!(shell_quote("EFI System"), "'EFI System'");
        assert_eq!(shell_quote("it's"), "'it'\\''s'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(
            shell_quote("\\EFI\\DEBIAN\\SHIMX64.EFI"),
            "'\\EFI\\DEBIAN\\SHIMX64.EFI'"
        );
    }

    /// `shell_word` reads back what `shell_quote` writes, and says where
    /// the word ends.
    #[test]
    fn shell_word_reads_shell_quote() {
        for s in ["/dev/sda1", "EFI System", "it's", "", "\\EFI\\X", "潲瑯 ' x"] {
            let q = shell_quote(s);
            assert_eq!(shell_word(&format!("{q} rest")), (s.to_string(), q.len()));
            assert_eq!(shell_word(&q), (s.to_string(), q.len()));
        }
    }
}
