//! The writes of `stick update` (renew.rs): a new rescue system put beside the
//! backups of a stick (`carry_out`).
//!
//! Each write goes through `Guard`, which knows where partition 4 is and refuses
//! an address in it.  Nothing else in this program writes to such a stick.
//!
//! The order keeps one good partition table with partition 4 in it on the stick
//! at every moment:
//!
//! 1. Mended: a copy of the table that is bad is written again from the good one.
//! 2. Closed: the table that lists partition 4 alone, at the end, then at the
//!    start, then a boot sector without boot code.
//! 3. The rescue system, all of it compared.
//! 4. Open: the full table, at the end, then at the start, and the image's own
//!    boot sector last.
//!
//! Each write is flushed and read back from the stick before the next.  Only
//! step 3 can be stopped half-way by the person.

use super::gpt::{self, BACKUPS, Entry, SECTOR, Table};
use super::raw::{Bad, Raw};
use bko_holt::bytes::{ByteSource, Sha256};
use std::cell::RefCell;
use std::fs::File;
use std::ops::Range;
use std::os::unix::fs::FileExt as _;
use std::sync::atomic::{AtomicBool, Ordering};

// ---- The guard

/// A stick that is written everywhere but in KEEP, partition 4's bytes.
pub struct Guard<'a> {
    out: &'a mut dyn Raw,
    keep: Range<u64>,
    /// Whether a write was asked of the stick.
    wrote: bool,
}

impl<'a> Guard<'a> {
    /// OUT, whose partition 4 is BACKUPS.
    pub fn new(out: &'a mut dyn Raw, backups: &Entry) -> Self {
        Guard {
            keep: backups.start()..backups.end(),
            out,
            wrote: false,
        }
    }

    /// B written at AT, flushed, and read back from the stick.
    fn put(&mut self, at: u64, b: &[u8]) -> Result<(), Bad> {
        self.write(at, b)?;
        self.compare(at, b)
    }

    /// B written at AT, and flushed: whole sectors, none of them in partition 4.
    ///
    /// # Errors
    ///
    /// They are, and nothing was written; or the write failed.
    pub fn write(&mut self, at: u64, b: &[u8]) -> Result<(), Bad> {
        let end = at.checked_add(b.len() as u64);
        let allowed = end.is_some_and(|end| {
            let whole = at.is_multiple_of(SECTOR) && end.is_multiple_of(SECTOR);
            whole && end <= self.out.size() && (end <= self.keep.start || at >= self.keep.end)
        });
        if !allowed {
            let why =
                "this write would reach into the backups, and was refused: a fault in this program";
            return Err(Bad::Write(at, why.into()));
        }
        self.wrote = true;
        self.out
            .write(at, b)
            .and_then(|()| self.out.sync())
            .map_err(|e| Bad::Write(at, e.to_string()))
    }

    /// Whether the stick gives B back at AT.
    fn compare(&mut self, at: u64, b: &[u8]) -> Result<(), Bad> {
        if self.out.read(at, b.len()).map_err(Bad::Compare)? == b {
            Ok(())
        } else {
            Err(Bad::Compare(format!(
                "other bytes came back near byte {at}"
            )))
        }
    }

    /// The two tables as the stick has them now.
    fn tables(&mut self) -> gpt::Both {
        gpt::both(&Reader(RefCell::new(&mut *self.out)))
    }
}

/// A `Raw`, to be read.
pub struct Reader<'a>(pub RefCell<&'a mut dyn Raw>);

impl ByteSource for Reader<'_> {
    fn size(&self) -> u64 {
        self.0.borrow().size()
    }

    fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
        let left = self.size().saturating_sub(offset);
        let len = usize::try_from(left).map_or(len, |left| left.min(len));
        if len == 0 {
            return Vec::new();
        }
        self.0.borrow_mut().read(offset, len).unwrap_or_default()
    }
}

// ---- What is written

/// A file whose pieces' sums were taken while its whole sum was: each read
/// gives those very bytes, or nothing.
pub struct Checked {
    file: File,
    bytes: u64,
    sums: Vec<String>,
    /// The last piece read, and its number.
    last: RefCell<Option<(usize, Vec<u8>)>>,
}

/// What is summed at a time.
const SUMMED: usize = 4 << 20;

impl Checked {
    /// FILE, and the sum of all of it.  STOP is looked at before each piece.
    ///
    /// # Errors
    ///
    /// It can't be read, or this was stopped.
    pub fn new(file: File, stop: Option<&AtomicBool>) -> Result<(Self, String), Bad> {
        let bad = |e: std::io::Error| Bad::Image(e.to_string());
        let bytes = file.metadata().map_err(bad)?.len();
        let mut all = Sha256::new();
        let mut sums = Vec::new();
        let mut at = 0;
        while at < bytes {
            stopped(stop)?;
            let mut piece = vec![0; len(bytes - at, SUMMED)];
            file.read_exact_at(&mut piece, at).map_err(bad)?;
            all.update(&piece);
            sums.push(bko_holt::bytes::sha256_hex(&piece));
            at += piece.len() as u64;
        }
        let checked = Checked {
            file,
            bytes,
            sums,
            last: RefCell::new(None),
        };
        Ok((checked, all.hex()))
    }

    /// LEN bytes at AT.
    ///
    /// # Errors
    ///
    /// The file isn't what it was any more.
    pub fn get(&self, at: u64, len: usize) -> Result<Vec<u8>, Bad> {
        let b = self.read_at(at, len);
        if b.len() == len {
            Ok(b)
        } else {
            Err(Bad::Image("other bytes than were checked".into()))
        }
    }

    /// Piece N, if it is still what was summed.
    fn piece(&self, n: usize) -> Option<Vec<u8>> {
        let sum = self.sums.get(n)?;
        let at = n as u64 * SUMMED as u64;
        let mut piece = vec![0; len(self.bytes - at, SUMMED)];
        self.file.read_exact_at(&mut piece, at).ok()?;
        (bko_holt::bytes::sha256_hex(&piece) == *sum).then_some(piece)
    }
}

impl ByteSource for Checked {
    fn size(&self) -> u64 {
        self.bytes
    }

    fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
        let mut got = Vec::new();
        let mut last = self.last.borrow_mut();
        let Ok(mut at) = usize::try_from(offset) else {
            return got;
        };
        while got.len() < len {
            let n = at / SUMMED;
            if last.as_ref().is_none_or(|(have, _)| *have != n) {
                *last = self.piece(n).map(|piece| (n, piece));
            }
            let Some(rest) = last.as_ref().and_then(|(_, p)| p.get(at % SUMMED..)) else {
                break;
            };
            if rest.is_empty() {
                break;
            }
            let take = rest.len().min(len - got.len());
            got.extend(&rest[..take]);
            at += take;
        }
        got
    }
}

fn len(n: u64, most: usize) -> usize {
    usize::try_from(n).map_or(most, |n| n.min(most))
}

fn stopped(stop: Option<&AtomicBool>) -> Result<(), Bad> {
    if stop.is_some_and(|f| f.load(Ordering::SeqCst)) {
        Err(Bad::Stopped)
    } else {
        Ok(())
    }
}

/// What a stick gets.
#[derive(Debug)]
pub struct Plan {
    /// The stick's size in sectors.
    sectors: u64,
    /// Partition 4 alone.
    closed: Table,
    full: Table,
    /// The image's boot sector, byte for byte.
    boot: Vec<u8>,
}

/// Why an image doesn't go onto a stick.
#[derive(Debug, PartialEq, Eq)]
pub enum NoFit {
    /// So many bytes are missing before partition 4.
    Room(u64),
    /// The stick's table can't say it.
    Table,
}

impl Plan {
    /// For a stick of SECTORS whose table is STICK: the image's partitions 1 to
    /// 3, as its table IMAGE has them, with GUIDS for their own, beside the
    /// stick's partition 4.  BOOT: the image's first sector.
    ///
    /// # Errors
    ///
    /// They don't go together.
    pub fn new(
        sectors: u64,
        stick: &Table,
        image: &Table,
        guids: &[[u8; 16]; 3],
        boot: Vec<u8>,
    ) -> Result<Self, NoFit> {
        let backups = stick.part(BACKUPS);
        let end = image.part(3).end();
        if end > backups.start() {
            return Err(NoFit::Room(end - backups.start()));
        }
        if image.part(1).first() < stick.first_usable || boot.len() as u64 != SECTOR {
            return Err(NoFit::Table);
        }
        let mut parts = [Entry::NONE; BACKUPS];
        for (n, guid) in (1..).zip(guids) {
            parts[n - 1] = image.part(n).with_guid(*guid);
        }
        parts[BACKUPS - 1] = backups;
        let none = Entry::NONE;
        Ok(Plan {
            sectors,
            closed: stick.with(&[none, none, none, backups]),
            full: stick.with(&parts),
            boot,
        })
    }

    pub fn full(&self) -> &Table {
        &self.full
    }

    /// Whether the stick has the full tables and the image's boot sector: step 4
    /// was done.
    pub fn is_open(&self, both: &gpt::Both, boot: &[u8]) -> bool {
        let full = |t: &Result<Table, String>| t.as_ref() == Ok(&self.full);
        full(&both.start) && full(&both.end) && boot == self.boot
    }

    /// The bytes that the rescue system takes.
    fn system(&self) -> Range<u64> {
        self.full.part(1).start()..self.full.part(3).end()
    }

    /// The backups' entry, which neither table changes.
    fn backups(&self) -> Entry {
        self.full.part(BACKUPS)
    }
}

/// What is done with the bytes that belong at a place.
type Act<'a> = dyn FnMut(u64, &[u8]) -> Result<(), Bad> + 'a;

/// Why `carry_out` didn't do it all.
#[derive(Debug, PartialEq, Eq)]
pub struct Torn {
    pub bad: Bad,
    /// Whether the stick may have been written; else it is as it was.
    pub wrote: bool,
}

/// Does what PLAN says on OUT: IMAGE's bytes, but for partition 3, which is
/// SETTINGS.  PIECE: how much is written between two flushes.  SAY gets a line
/// at each tenth.
///
/// # Errors
///
/// It isn't all done.  The backups are as they were, and the same call again
/// finishes it.
pub fn carry_out(
    out: &mut dyn Raw,
    plan: &Plan,
    image: &Checked,
    settings: &Checked,
    piece: usize,
    stop: Option<&AtomicBool>,
    say: &mut dyn FnMut(&str),
) -> Result<(), Torn> {
    let mut out = Guard::new(out, &plan.backups());
    let done = steps(&mut out, plan, image, settings, piece, stop, say);
    done.map_err(|bad| Torn {
        bad,
        wrote: out.wrote,
    })
}

fn steps(
    out: &mut Guard<'_>,
    plan: &Plan,
    image: &Checked,
    settings: &Checked,
    piece: usize,
    stop: Option<&AtomicBool>,
    say: &mut dyn FnMut(&str),
) -> Result<(), Bad> {
    stopped(stop)?;
    mend(out, plan)?;
    tables(out, plan, &plan.closed)?;
    out.put(0, &gpt::protective(plan.sectors))?;

    let system = plan.system();
    let config = plan.full.part(3).start();
    let bytes_at = |at: u64, n: usize| match at.checked_sub(config) {
        Some(at) => settings.get(at, n),
        None => image.get(at, n),
    };
    let mut pass = |what: &str, act: &mut Act<'_>| {
        let (mut at, mut told) = (system.start, 0);
        while at < system.end {
            stopped(stop)?;
            // (No piece goes over partition 3's start: it is another file's.)
            let end = if at < config { config } else { system.end };
            let n = len(end - at, piece);
            act(at, &bytes_at(at, n)?)?;
            at += n as u64;
            let tenth = (at - system.start) * 10 / (system.end - system.start);
            if tenth > told {
                told = tenth;
                say(&format!("{what}: {tenth}0%"));
            }
        }
        Ok(())
    };
    pass("writing", &mut |at, b| out.write(at, b))?;
    pass("comparing", &mut |at, b| out.compare(at, b))?;

    tables(out, plan, &plan.full)?;
    out.put(0, &plan.boot)
}

/// A copy of the stick's table that is bad written again from the good one.
fn mend(out: &mut Guard<'_>, plan: &Plan) -> Result<(), Bad> {
    let now = out.tables();
    let good = now.table().filter(|t| t.part(BACKUPS) == plan.backups());
    let Some(good) = good.filter(|_| !now.at_odds()) else {
        let why = "its partition table isn't the one that was read before";
        return Err(Bad::Compare(why.into()));
    };
    if now.start.is_err() {
        let (at, b) = good.at_start(plan.sectors);
        out.put(at, &b)?;
    } else if now.end.is_err() {
        let (at, b) = good.at_end(plan.sectors);
        out.put(at, &b)?;
    }
    Ok(())
}

/// T put on the stick: its copy at the end first, and at the start only when
/// that one is good.
fn tables(out: &mut Guard<'_>, plan: &Plan, t: &Table) -> Result<(), Bad> {
    for (at, b) in [t.at_end(plan.sectors), t.at_start(plan.sectors)] {
        out.put(at, &b)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::gpt::sample::{part, put, table};
    use super::super::gpt::{BACKUPS_NAME, both};
    use super::*;
    use bko_holt::bytes::MemSource;
    use bko_holt::testutil::TempDir;
    use std::io::Error;

    const SECTORS: u64 = 1024;
    const P4: u64 = 400;
    const PIECE: usize = 40 * 512;

    /// What of the writes since the last sync a cut leaves.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Left {
        All,
        Nothing,
        /// The first half of each.
        Half,
        /// Every other sector.
        Odd,
    }
    const LEFT: [Left; 4] = [Left::All, Left::Nothing, Left::Half, Left::Odd];

    /// A stick in memory that is pulled out at a write or sync.
    struct Mem {
        disk: Vec<u8>,
        calls: usize,
        /// The write or sync that doesn't work any more, counted from 1.
        cut: Option<(usize, Left)>,
        /// The writes since the last sync: where, and what was there.
        open: Vec<(usize, Vec<u8>)>,
        /// This byte comes back as another.
        wrong: Option<usize>,
        log: Vec<(u64, usize)>,
    }

    impl Mem {
        fn new(disk: Vec<u8>) -> Self {
            Mem {
                disk,
                calls: 0,
                cut: None,
                open: Vec::new(),
                wrong: None,
                log: Vec::new(),
            }
        }

        fn works(&mut self) -> std::io::Result<()> {
            self.calls += 1;
            match self.cut {
                Some((at, left)) if self.calls >= at => {
                    for (place, was) in std::mem::take(&mut self.open).iter().rev() {
                        for (n, old) in was.chunks(512).enumerate() {
                            let lost = match left {
                                Left::All => false,
                                Left::Nothing => true,
                                Left::Half => n * 512 * 2 >= was.len(),
                                Left::Odd => n % 2 == 0,
                            };
                            if lost {
                                self.disk[place + n * 512..][..512].copy_from_slice(old);
                            }
                        }
                    }
                    Err(Error::other("no such device"))
                }
                _ => Ok(()),
            }
        }
    }

    impl Raw for Mem {
        fn size(&self) -> u64 {
            self.disk.len() as u64
        }
        fn write(&mut self, at: u64, b: &[u8]) -> std::io::Result<()> {
            let start = usize::try_from(at).unwrap();
            let place = start..start + b.len();
            self.open.push((start, self.disk[place.clone()].to_vec()));
            self.disk[place].copy_from_slice(b);
            self.log.push((at, b.len()));
            self.works()
        }
        fn sync(&mut self) -> std::io::Result<()> {
            self.works()?;
            self.open.clear();
            Ok(())
        }
        fn read(&mut self, at: u64, len: usize) -> Result<Vec<u8>, String> {
            if self.cut.is_some_and(|(at, _)| self.calls >= at) {
                return Err("no such device".into());
            }
            let start = usize::try_from(at).unwrap();
            let mut b = self.disk.get(start..start + len).ok_or("the end")?.to_vec();
            if let Some(wrong) = self.wrong.and_then(|w| w.checked_sub(start)) {
                b.get_mut(wrong).into_iter().for_each(|b| *b ^= 1);
            }
            Ok(b)
        }
        fn sees_a_swap(&self) -> bool {
            true
        }
    }

    fn noise(seed: u64, sectors: u64) -> Vec<u8> {
        (0..sectors * 64)
            .flat_map(|i| (i + seed).wrapping_mul(0x9e37_79b9_7f4a_7c15).to_le_bytes())
            .collect()
    }

    /// The old stick, its partition 4 right up to its last table.
    fn stick() -> (Vec<u8>, Table) {
        let t = table(
            0x55,
            SECTORS,
            &[
                part(1, "old", 64, 199),
                part(2, "old", 200, 299),
                part(3, "old", 300, 390),
                part(4, BACKUPS_NAME, P4, SECTORS - 64),
            ],
        );
        let mut disk = noise(1, SECTORS);
        put(&mut disk, &t);
        (disk, t)
    }

    struct Work {
        dir: TempDir,
        plan: Plan,
        image: Checked,
        settings: Checked,
        bytes: Vec<u8>,
        config: Vec<u8>,
    }

    /// An image whose partition 3 ends in sector LAST, for the stick T.
    fn work(t: &Table, last: u64) -> Result<Work, NoFit> {
        let image = table(
            0x77,
            500,
            &[
                part(0x11, "ISO", 64, 249),
                part(0x12, "EFI", 250, 260),
                part(0x13, "config", 270, last),
            ],
        );
        let bytes = noise(1000, 500);
        let config = noise(5000, last - 269);
        let guids = [1, 2, 3].map(|n| t.part(n).guid());
        let plan = Plan::new(SECTORS, t, &image, &guids, bytes[..512].to_vec())?;
        let dir = TempDir::new("bko-backup-carry");
        let checked = |name: &str, b: &[u8]| {
            let p = dir.path().join(name);
            std::fs::write(&p, b).unwrap();
            let (c, sum) = Checked::new(File::open(p).unwrap(), None).unwrap();
            assert_eq!(sum, bko_holt::bytes::sha256_hex(b));
            c
        };
        Ok(Work {
            image: checked("image", &bytes),
            settings: checked("settings", &config),
            dir,
            plan,
            bytes,
            config,
        })
    }

    impl Work {
        fn run(&self, out: &mut Mem) -> Result<(), Torn> {
            carry_out(
                out,
                &self.plan,
                &self.image,
                &self.settings,
                PIECE,
                None,
                &mut |_| {},
            )
        }

        /// The stick OLD when all was done.
        fn done(&self, old: &[u8]) -> Vec<u8> {
            let mut want = old.to_vec();
            put(&mut want, &self.plan.full);
            want[..512].copy_from_slice(&self.bytes[..512]);
            want[64 * 512..270 * 512].copy_from_slice(&self.bytes[64 * 512..270 * 512]);
            want[270 * 512..][..self.config.len()].copy_from_slice(&self.config);
            want
        }
    }

    fn backups(disk: &[u8]) -> &[u8] {
        &disk[400 * 512..(1024 - 63) * 512]
    }

    #[test]
    fn the_rescue_system_is_replaced_and_nothing_else() {
        let (old, t) = stick();
        let w = work(&t, 399).unwrap();
        let mut out = Mem::new(old.clone());
        let mut said = Vec::new();
        let mut say = |l: &str| said.push(l.to_string());
        carry_out(
            &mut out,
            &w.plan,
            &w.image,
            &w.settings,
            PIECE,
            None,
            &mut say,
        )
        .unwrap();
        assert!(out.disk == w.done(&old));
        assert_eq!(said.first().unwrap(), "writing: 10%");
        assert_eq!(said.last().unwrap(), "comparing: 100%");

        // The full table: the image's partitions with the stick's GUIDs, and
        // partition 4 as it was.
        let now = both(&MemSource(out.disk.clone()));
        assert!(w.plan.is_open(&now, &out.disk[..512]));
        assert!(!w.plan.is_open(&now, &old[..512]));
        let full = now.start.unwrap();
        assert_eq!((full.guid, full.part(4)), (t.guid, t.part(4)));
        for n in [1, 2, 3] {
            assert_eq!(full.part(n).guid(), t.part(n).guid());
            assert_eq!(full.part(n).0[0], 0xb0 + u8::try_from(n).unwrap());
        }

        // The order: last table, first table, boot sector; the system; again.
        let at = |n: usize| out.log[n];
        let (end, tables) = ((1024 - 63) * 512, 63 * 512);
        assert_eq!(
            [at(0), at(1), at(2)],
            [(end, tables), (512, tables), (0, 512)]
        );
        assert_eq!(at(3), (64 * 512, PIECE));
        let n = out.log.len();
        assert_eq!([at(n - 3), at(n - 2), at(n - 1)], [at(0), at(1), at(2)]);
    }

    /// Cut at each write and each sync, whatever then reached the stick, and
    /// run again.
    #[test]
    fn cut_at_every_write_and_run_again() {
        let (old, t) = stick();
        let w = work(&t, 399).unwrap();
        let want = w.done(&old);
        let mut calls = Mem::new(old.clone());
        w.run(&mut calls).unwrap();
        let calls = calls.calls;
        assert!(calls > 30, "{calls}");
        for cut in 1..=calls {
            for left in LEFT {
                let mut out = Mem::new(old.clone());
                out.cut = Some((cut, left));
                w.run(&mut out).unwrap_err();
                let what = format!("cut at {cut}, {left:?}");
                let tables = both(&MemSource(out.disk.clone()));
                let good = tables.table().expect(&what);
                assert!(good.part(4) == t.part(4) && !tables.at_odds(), "{what}");
                assert!(backups(&out.disk) == backups(&old), "{what}");
                // Cut once more on the way.
                let mut again = Mem::new(out.disk);
                again.cut = Some((3, left));
                let _ = w.run(&mut again);
                assert!(both(&MemSource(again.disk.clone())).table().is_some());
                let mut last = Mem::new(again.disk);
                w.run(&mut last).unwrap();
                assert!(last.disk == want, "{what}");
            }
        }
    }

    #[test]
    fn a_bad_copy_is_mended_first() {
        let (old, t) = stick();
        let w = work(&t, 399).unwrap();
        for (bad, at) in [(600, 512), ((1024 - 1) * 512, (1024 - 63) * 512)] {
            let mut out = Mem::new(old.clone());
            out.disk[bad] ^= 1;
            w.run(&mut out).unwrap();
            assert_eq!(out.log[0], (at, 63 * 512));
            assert!(out.disk == w.done(&old));
        }
        // No good copy, or one of other backups: nothing is written.
        let mut none = Mem::new(old.clone());
        none.disk[600] ^= 1;
        none.disk[1023 * 512] ^= 1;
        let mut other = Mem::new(old);
        put(
            &mut other.disk,
            &t.with(&[t.part(1), t.part(2), t.part(3), part(4, "x", 401, 500)]),
        );
        for mut out in [none, other] {
            let torn = w.run(&mut out).unwrap_err();
            assert!(matches!(torn.bad, Bad::Compare(_)) && !torn.wrote);
            assert!(out.log.is_empty());
        }
    }

    #[test]
    fn a_fit_to_the_last_sector_and_one_short() {
        let (_, t) = stick();
        assert!(work(&t, P4 - 1).is_ok());
        assert_eq!(work(&t, P4).err(), Some(NoFit::Room(512)));
        // The stick's table begins its data later than the image does.
        let mut later = t;
        later.first_usable = 65;
        assert_eq!(work(&later, 399).err(), Some(NoFit::Table));
    }

    #[test]
    fn the_guard_keeps_partition_4() {
        let (old, t) = stick();
        let mut out = Mem::new(old.clone());
        let mut guard = Guard::new(&mut out, &t.part(4));
        let (first, after) = (P4 * 512, (SECTORS - 63) * 512);
        for (at, n) in [
            (first, 512),
            (first - 512, 1024),
            (0, 1024 * 512),
            (after - 512, 512),
            (after - 512, 1024),
            (first + 512, 0),
            // No whole sectors; past the end.
            (first - 1, 1),
            (1, 512),
            (1024 * 512, 512),
            (u64::MAX - 511, 1024),
        ] {
            let Err(Bad::Write(_, why)) = guard.write(at, &vec![1; n]) else {
                panic!("{at}+{n}");
            };
            assert!(why.contains("into the backups"), "{why}");
        }
        for at in [first - 512, after] {
            guard.write(at, &[1; 512]).unwrap();
        }
        assert_eq!(out.log.len(), 2);
        assert!(backups(&out.disk) == backups(&old));
    }

    #[test]
    fn a_stick_that_forgets_and_a_file_that_changes() {
        let (old, t) = stick();
        let w = work(&t, 399).unwrap();
        // The last table's, then the system's.
        for (wrong, writes) in [(1000 * 512, 1), (300 * 512, 3 + 10)] {
            let mut out = Mem::new(old.clone());
            out.wrong = Some(wrong);
            let torn = w.run(&mut out).unwrap_err();
            assert!(matches!(torn.bad, Bad::Compare(_)) && torn.wrote);
            assert_eq!(out.log.len(), writes, "{wrong}");
        }
        // (Another reader: that one still has the piece it checked.)
        let w = work(&t, 399).unwrap();
        std::fs::write(w.dir.path().join("image"), noise(7, 500)).unwrap();
        let mut out = Mem::new(old.clone());
        assert!(matches!(w.run(&mut out).unwrap_err().bad, Bad::Image(_)));
        assert!(out.disk[64 * 512..300 * 512] == old[64 * 512..300 * 512]);
    }

    #[test]
    fn stopped_between_two_pieces_only() {
        let (old, t) = stick();
        let w = work(&t, 399).unwrap();
        let stop: &'static AtomicBool = Box::leak(Box::new(AtomicBool::new(false)));
        let run = |out: &mut Mem, say: &mut dyn FnMut(&str)| {
            let (image, settings) = (&w.image, &w.settings);
            carry_out(out, &w.plan, image, settings, PIECE, Some(stop), say)
        };
        let mut out = Mem::new(old.clone());
        let mut say = |_: &str| stop.store(true, Ordering::SeqCst);
        let stopped = |wrote| {
            let bad = Bad::Stopped;
            Err(Torn { bad, wrote })
        };
        assert_eq!(run(&mut out, &mut say), stopped(true));
        assert_eq!(out.log.len(), 4);
        // Stopped at the last line: the full table is written all the same.
        stop.store(false, Ordering::SeqCst);
        let mut say = |l: &str| stop.store(l == "comparing: 100%", Ordering::SeqCst);
        run(&mut out, &mut say).unwrap();
        assert!(out.disk == w.done(&old));
        // Before the first write.
        let mut out = Mem::new(old);
        assert_eq!(run(&mut out, &mut |_| {}), stopped(false));
        assert!(out.log.is_empty());
    }

    #[test]
    fn a_checked_file_over_several_pieces() {
        let dir = TempDir::new("bko-backup-checked");
        let p = dir.path().join("f");
        let b = noise(3, 2 * SUMMED as u64 / 512 + 1);
        std::fs::write(&p, &b).unwrap();
        let (c, _) = Checked::new(File::open(&p).unwrap(), None).unwrap();
        for (at, n) in [(0, 10), (SUMMED - 5, 10), (5, SUMMED * 2), (b.len() - 1, 1)] {
            assert!(c.get(at as u64, n).unwrap() == b[at..at + n]);
        }
        assert!(c.get(b.len() as u64 - 1, 2).is_err());
        assert!(c.get(u64::MAX, 2).is_err());
        let stop = AtomicBool::new(true);
        let file = File::open(&p).unwrap();
        assert_eq!(Checked::new(file, Some(&stop)).err(), Some(Bad::Stopped));
    }
}
