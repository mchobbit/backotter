//! The cylinder groups that `DragonFly`'s newfs gives a UFS
//! (sbin/newfs/mkfs.c), and the `-i` and `-c` that give it the source's.
//! Its dumpfs -m prints neither ("-i calculated"), so newfs would take its
//! default of an inode per four fragments, and a source made with more
//! inodes than that could come back with too few for its files.

use crate::json::Value;

/// The smallest `-i` worth a try. An inode is 128 bytes, so below this the
/// rounds that newfs works a group's inodes out in (calcipg) never settle:
/// it refuses most such, and the others get fewer inodes than some above.
const LEAST_DENSITY: u64 = 128;
/// From this `-i` up, a bigger one never makes more inodes. Below it those
/// rounds may not have settled yet, and it can: each is to be tried.
const STEADY_DENSITY: u64 = 512;
/// newfs's largest `-i`: it reads the number as an int.
const MOST_DENSITY: u64 = i32::MAX as u64;
/// The cylinders per group newfs starts from without `-c` (DESCPG).
const MOST_CYLINDERS: u64 = 65536;

/// The cylinder groups of a UFS: how many, and the cylinders and inodes of each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Groups {
    count: u64,
    cylinders: u64,
    inodes: u64,
}

/// What newfs works them out of, in bytes but for `sectors`, `cylinder`
/// (512-byte sectors, both) and `contiguous` (-a).
#[derive(Clone, Copy, Debug)]
struct Newfs {
    sectors: u64,
    cylinder: u64,
    block: u64,
    fragment: u64,
    contiguous: u64,
}

impl Newfs {
    /// newfs's with WORDS on a device of BYTES and sectors of SECTOR bytes;
    /// None for words that dumpfs -m doesn't print, or sizes newfs refuses.
    fn new(words: &[String], bytes: u64, sector: u64) -> Option<Newfs> {
        let word = |flag: &str| {
            let at = words.iter().position(|w| w == flag)?;
            words.get(at + 1)?.parse::<u64>().ok()
        };
        let (block, fragment) = (word("-b")?, word("-f")?);
        let good = block.is_power_of_two()
            && fragment.is_power_of_two()
            && (4096..=65536).contains(&block)
            && (block / 8..=block).contains(&fragment)
            && fragment >= 512;
        let it = Newfs {
            sectors: bytes / 512,
            // 4096 of the device's sectors.
            cylinder: 4096 * (sector / 512).max(1),
            block,
            fragment,
            contiguous: word("-a")?,
        };
        (good && it.sectors > 0).then_some(it)
    }

    fn all_cylinders(&self) -> u64 {
        self.sectors.div_ceil(self.cylinder)
    }

    fn inodes_per_block(&self) -> u64 {
        self.block / 128
    }

    /// The fragments of a group before its data: the boot blocks' place, two
    /// superblocks, the group's header, and INODES.
    fn overhead(&self, inodes: u64) -> u64 {
        let whole_blocks = |bytes: u64| bytes.next_multiple_of(self.block) / self.fragment;
        whole_blocks(16384)
            + whole_blocks(8192)
            + self.block / self.fragment
            + inodes / (self.fragment / 128)
    }

    /// calcipg: the inodes of a group of CYLINDERS, at one for each DENSITY bytes.
    fn inodes(&self, cylinders: u64, density: u64) -> u64 {
        let [all, size, per, density] =
            [self.sectors, self.cylinder, cylinders, density].map(u128::from);
        let groups = u128::from(self.all_cylinders().div_ceil(cylinders));
        let mut inodes = 0;
        // (The inodes take room of their own.)
        for _ in 0..10 {
            let used = u128::from(self.overhead(inodes) * self.fragment);
            let data = (per * size * 512).saturating_sub(used);
            let n = data / density * all / groups / size / per;
            let n = u64::try_from(n)
                .unwrap_or(u64::MAX / 2)
                .next_multiple_of(self.inodes_per_block());
            if n == inodes {
                break;
            }
            inodes = n;
        }
        inodes
    }

    /// CGSIZE: the bytes of a group's header, which must fit in a block.
    fn header(&self, cylinders: u64, inodes: u64) -> u64 {
        let fragments = cylinders * self.cylinder * 512 / self.fragment;
        let clusters = match self.contiguous {
            0 | 1 => 0,
            n => n.min(16) * 4 + (fragments * self.fragment / self.block).div_ceil(8),
        };
        176 + cylinders * 6 + inodes.div_ceil(8) + fragments.div_ceil(8) + clusters
    }

    /// What newfs makes at DENSITY (-i), with CYLINDERS (-c) or as many as
    /// fit; None where it refuses.
    fn groups(&self, density: u64, cylinders: Option<u64>) -> Option<Groups> {
        let most_inodes = (self.block * 8 / 3).next_multiple_of(self.inodes_per_block());
        // The smallest group it takes.
        let track = (self.cylinder * 4).next_multiple_of(self.inodes_per_block());
        let used = self.overhead(track.min(most_inodes)) * self.fragment / 512;
        let smallest = used.div_ceil(self.cylinder);
        if self.inodes(smallest, density) > most_inodes {
            return None;
        }
        let few = |c: &u64| self.inodes(*c, density) <= most_inodes;
        // (From the device's size up, a bigger group never has fewer.)
        let all = self.all_cylinders().min(MOST_CYLINDERS);
        let first = cylinders.unwrap_or_else(|| {
            if few(&MOST_CYLINDERS) {
                MOST_CYLINDERS
            } else {
                least(all, MOST_CYLINDERS, |c| !few(&c)) - 1
            }
        });
        // (Without the inodes first, which take long to work out.)
        let fits = |c: &u64| {
            self.header(*c, 0) <= self.block
                && self.header(*c, self.inodes(*c, density)) <= self.block
        };
        let most = (smallest..=first).rev().find(few)?;
        // (No more than the header has bits for the fragments of.)
        let most = most.min(self.block * 8 * self.fragment / 512 / self.cylinder);
        let per = (smallest..=most).rev().find(fits)?;
        if cylinders.is_some_and(|c| c != per) {
            return None;
        }
        let inodes = self.inodes(per, density);
        let group = per * self.cylinder * 512 / self.fragment;
        let fragments = self.sectors * 512 / self.fragment;
        let mut count = fragments.div_ceil(group);
        // A last group with no room for data is left out.
        let last = fragments.checked_sub(count.checked_sub(1)? * group)?;
        if last < self.overhead(inodes) {
            count -= 1;
        }
        (count > 0 && self.overhead(inodes) < group).then_some(Groups {
            count,
            cylinders: per,
            inodes,
        })
    }

    /// The `-i` that gives groups of CYLINDERS each INODES: a power of two
    /// where there is one, as people give it, else the middle of those that do.
    fn density(&self, cylinders: u64, inodes: u64) -> u64 {
        let first = |at_most: u64| {
            least(STEADY_DENSITY, MOST_DENSITY, |d| {
                self.inodes(cylinders, d) <= at_most
            })
        };
        let (from, end) = (first(inodes), first(inodes.saturating_sub(1)));
        if end == STEADY_DENSITY {
            let mut small = (LEAST_DENSITY..STEADY_DENSITY).rev();
            return small
                .find(|d| self.inodes(cylinders, *d) == inodes)
                .unwrap_or(STEADY_DENSITY);
        }
        let round = from.next_power_of_two();
        if round < end {
            round
        } else {
            from.midpoint(end)
        }
    }
}

/// The smallest number from FROM up for which TEST holds, as it does for
/// every larger one; END where there is none below it.
fn least(mut from: u64, mut end: u64, test: impl Fn(u64) -> bool) -> u64 {
    while from < end {
        let mid = from.midpoint(end);
        if test(mid) {
            end = mid;
        } else {
            from = mid + 1;
        }
    }
    from
}

/// What to give `DragonFly`'s newfs besides WORDS, dumpfs -m's, for the UFS
/// that CONTENT tells of, on a device of BYTES with sectors of SECTOR bytes:
/// nothing where its defaults make the same groups.  And a note, where they
/// can't be, or may not be, the source's.
// DECISION(dragonfly-ufs-groups): cylinder groups that newfs can't be told to
// make: at least as many inodes as the source's, or else the most that an -i
// gives, and a note. Alternative: refuse. Default, not asked.
pub(super) fn density_words(
    words: &[String],
    content: &Value,
    bytes: u64,
    sector: u64,
) -> (Vec<String>, Option<String>) {
    let number = |key: &str| content.get(key).and_then(Value::as_u64).filter(|n| *n > 0);
    let Some(((newfs, count), inodes)) = Newfs::new(words, bytes, sector)
        .zip(number("cylinder_groups"))
        .zip(number("inodes_per_group"))
    else {
        return (vec![], None);
    };
    // (Not in dumps from before 2027.)
    let recorded = number("fragments_per_group")
        .map(|f| f.saturating_mul(newfs.fragment / 512) / newfs.cylinder);
    let same = |g: Option<Groups>| {
        g.is_some_and(|g| {
            (g.count, g.inodes) == (count, inodes) && recorded.is_none_or(|c| c == g.cylinders)
        })
    };
    let by_default = newfs.groups(4 * newfs.fragment, None);
    if same(by_default) {
        return (vec![], None);
    }
    let option = |flag: &str, n: u64| [flag.to_string(), n.to_string()];
    let all = newfs.all_cylinders();
    // The fewest cylinders that make no more groups than the source's, and
    // those that make one more, where newfs left out the last.
    let fewest = all.div_ceil(count);
    let one_more = all.div_ceil(count.saturating_add(1));
    let too_many = least(1, MOST_CYLINDERS, |c| newfs.header(c, inodes) > newfs.block);
    let tries = match recorded {
        Some(c) => c..=c,
        None => one_more..=too_many,
    };
    for c in tries.rev().filter(|c| (1..=MOST_CYLINDERS).contains(c)) {
        let density = newfs.density(c, inodes);
        // (Groups this big fit, and make fewer than the source's.)
        if all.div_ceil(c) < count && c < too_many && newfs.inodes(c, density) == inodes {
            continue;
        }
        if same(newfs.groups(density, None)) {
            return (option("-i", density).to_vec(), None);
        }
    }
    // Its -c wasn't newfs's own.
    let (tries, left_out) = match recorded {
        Some(c) => (c..=c, 0..0),
        None => (
            fewest..=too_many.min(all.div_ceil(count.saturating_sub(1).max(1))),
            one_more..fewest,
        ),
    };
    let tries = tries.chain(left_out.rev());
    for c in tries.filter(|c| (1..=MOST_CYLINDERS).contains(c)) {
        let density = newfs.density(c, inodes);
        if newfs.inodes(c, density) != inodes || !same(newfs.groups(density, Some(c))) {
            continue;
        }
        let unsure = recorded.is_none() && count > 1 && all.div_ceil(c + 1) == count;
        let note = unsure.then(|| format!("this dump doesn't say how big the cylinder groups of this UFS are (an older bko-holt made it).  The new one gets as many groups ({count}) with as many inodes ({inodes} each), but the groups may be a little smaller or bigger than the source's"));
        return ([option("-i", density), option("-c", c)].concat(), note);
    }
    // No such groups: at least as many inodes.
    let wanted = count.saturating_mul(inodes);
    let total = |g: &Groups| g.count * g.inodes;
    let too_few = least(STEADY_DENSITY, MOST_DENSITY, |d| {
        newfs.groups(d, None).is_some_and(|g| total(&g) < wanted)
    });
    let made = |d| newfs.groups(d, None).map(|g| (d, g));
    let from = (too_few - STEADY_DENSITY).max(LEAST_DENSITY);
    let mut below = (from..too_few).rev().filter_map(made);
    let most = below.find(|(_, g)| total(g) >= wanted).or_else(|| {
        // It can't make so many: the most, which one of the smallest it
        // takes gives.
        let most = (from..too_few + STEADY_DENSITY).filter_map(made);
        most.max_by_key(|(_, g)| total(g))
    });
    let note = match most.map(|(_, g)| g).or(by_default) {
        g if same(g) => None,
        Some(g) => Some(format!("{} groups of {} inodes, {} in all", g.count, g.inodes, total(&g))),
        None => Some("what newfs makes by default".to_string()),
    }
    .map(|new| format!("this UFS had {count} cylinder groups of {inodes} inodes, {wanted} in all, and bko-holt knows no options of DragonFly's newfs that make the same: the new one gets {new}"));
    let words = most.map_or(vec![], |(density, _)| option("-i", density).to_vec());
    (words, note)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Obj;

    /// What `newfs -N` of `DragonFly` 6.4 said, of the 35,985 lines this was
    /// compared with: 512-byte sectors, -b, -f, -a, -i (0: none), -c (0: none),
    /// then the groups' count, cylinders and inodes (0: refused).
    const NEWFS: [[u64; 9]; 34] = [
        [2097152, 16384, 2048, 7, 0, 0, 6, 89, 21632],
        [2097152, 16384, 2048, 7, 65536, 0, 5, 105, 3328],
        [2097152, 16384, 2048, 7, 2048, 0, 12, 46, 41344],
        [2097152, 16384, 2048, 1, 65536, 0, 5, 117, 3328],
        [2097152, 8192, 1024, 15, 0, 0, 24, 22, 10624],
        [2097152, 65536, 8192, 1, 0, 0, 1, 1612, 32768],
        [2097152, 65536, 8192, 7, 12000, 106, 5, 106, 17920],
        // As many inodes as fit a group, not its map, set the cylinders.
        [131072, 8192, 8192, 7, 3000, 0, 1, 63, 21888],
        [131000, 8192, 8192, 7, 3000, 0, 1, 64, 21888],
        // No whole number of cylinders, of fragments.
        [131000, 16384, 2048, 7, 2048, 22, 2, 22, 15744],
        [200001, 16384, 2048, 7, 6144, 89, 1, 89, 16512],
        [200001, 32768, 4096, 15, 8192, 0, 1, 396, 12544],
        [3000000, 65536, 8192, 1, 1024, 0, 7, 104, 168960],
        [131072, 16384, 2048, 7, 0, 0, 1, 101, 8192],
        [131072, 16384, 2048, 7, 0, 4, 8, 4, 1024],
        // The last group left out.
        [16777216, 16384, 2048, 7, 2048, 0, 91, 45, 43008],
        [16777216, 16384, 2048, 7, 0, 0, 47, 89, 22016],
        [41943040, 8192, 1024, 7, 1048576, 16, 640, 16, 64],
        [1048576000, 16384, 4096, 7, 262144, 22, 11637, 22, 256],
        // So small a -i that a bigger one can make more inodes.
        [2097152, 16384, 2048, 7, 129, 0, 8, 64, 39296],
        [2097152, 16384, 2048, 7, 150, 0, 73, 7, 42752],
        [2097152, 16384, 2048, 7, 200, 0, 85, 6, 37632],
        [131072, 16384, 2048, 7, 200, 0, 5, 7, 41984],
        [2097152, 32768, 4096, 7, 165, 9, 57, 9, 59136],
        [2097152, 65536, 8192, 7, 201, 0, 18, 28, 172_544],
        [3000000, 16384, 2048, 7, 155, 4, 183, 4, 25344],
        [41943040, 8192, 8192, 1, 240, 0, 3413, 3, 16960],
        // Refused: -c with more than fits, or too few cylinders.
        [524288, 16384, 2048, 7, 16384, 105, 0, 0, 0],
        [1048576, 16384, 2048, 7, 65536, 300, 0, 0, 0],
        [2097151, 8192, 1024, 7, 512, 89, 0, 0, 0],
        [3000000, 8192, 1024, 7, 3000, 105, 0, 0, 0],
        [16777000, 8192, 1024, 7, 50000, 1, 0, 0, 0],
        [16777000, 16384, 4096, 7, 2048, 106, 0, 0, 0],
        [1048576000, 4096, 512, 7, 1024, 300, 0, 0, 0],
    ];

    fn words(block: u64, fragment: u64, contiguous: u64) -> Vec<String> {
        format!("newfs -a {contiguous} -b {block} -f {fragment} -o time DEVICE")
            .split(' ')
            .map(String::from)
            .collect()
    }

    /// What a dump has of these groups; without the fragments of each where
    /// they are 0.
    fn content(count: u64, inodes: u64, fragments: u64) -> Value {
        let known = (fragments > 0).then_some(fragments);
        Obj::new()
            .set("cylinder_groups", count)
            .set("inodes_per_group", inodes)
            .set_some("fragments_per_group", known)
            .build()
    }

    fn value(words: &[String], flag: &str) -> Option<u64> {
        let at = words.iter().position(|w| w == flag)?;
        words[at + 1].parse().ok()
    }

    /// Newfs's groups, and the options that bring them back: from a new
    /// dump exactly, from an older one the same count and inodes.
    #[test]
    fn groups_are_as_newfs_makes_them_and_come_back() {
        for line in NEWFS {
            let [
                sectors,
                block,
                fragment,
                contiguous,
                density,
                per,
                count,
                cylinders,
                inodes,
            ] = line;
            let words = words(block, fragment, contiguous);
            let newfs = Newfs::new(&words, sectors * 512, 512).unwrap();
            let density = if density == 0 { 4 * fragment } else { density };
            let made = newfs.groups(density, (per != 0).then_some(per));
            let groups = (count > 0).then_some(Groups {
                count,
                cylinders,
                inodes,
            });
            assert_eq!(made, groups, "{line:?}");
            if groups.is_none() {
                continue;
            }
            for known in [true, false] {
                let fragments = if known {
                    cylinders * 4096 * 512 / fragment
                } else {
                    0
                };
                let source = content(count, inodes, fragments);
                let (more, note) = density_words(&words, &source, sectors * 512, 512);
                let density = value(&more, "-i").unwrap_or(4 * fragment);
                let again = newfs.groups(density, value(&more, "-c")).unwrap();
                assert_eq!(
                    (again.count, again.inodes),
                    (count, inodes),
                    "{line:?} {more:?}"
                );
                if known {
                    assert_eq!(
                        (again.cylinders, note),
                        (cylinders, None),
                        "{line:?} {more:?}"
                    );
                }
            }
        }
    }

    /// The options of the filesystems it was proved with in a `DragonFly` 6.4:
    /// dumpfs said the same of each source and of what these made.
    #[test]
    fn options_by_source() {
        const GIB: u64 = 1 << 30;
        for (bytes, sector, [block, fragment, contiguous], [count, inodes, fragments], want) in [
            // newfs's defaults: the command stays dumpfs -m's.
            (GIB, 512, [16384, 2048, 7], [6, 21632, 91136], ""),
            (GIB, 512, [16384, 2048, 7], [6, 21632, 0], ""),
            (GIB >> 4, 512, [16384, 2048, 7], [1, 8192, 103_424], ""),
            (GIB * 8, 512, [16384, 2048, 7], [47, 22016, 91136], ""),
            (GIB, 4096, [32768, 4096, 3], [2, 32768, 196_608], ""),
            // dragonfly6-uefi's /boot, with and without the size of a group.
            (GIB, 512, [16384, 2048, 7], [5, 3328, 107_520], "-i 65536"),
            (GIB, 512, [16384, 2048, 7], [5, 3328, 0], "-i 65536"),
            (GIB, 4096, [32768, 4096, 3], [2, 8192, 221_184], "-i 65536"),
            (GIB, 512, [16384, 2048, 7], [12, 41344, 0], "-i 2048"),
            (
                GIB * 8,
                512,
                [16384, 2048, 7],
                [91, 43008, 46080],
                "-i 2048",
            ),
            (GIB, 512, [8192, 1024, 15], [21, 2560, 51200], "-i 20075"),
            // A -i below 256: a bigger one can make more inodes.
            (GIB, 512, [16384, 2048, 7], [73, 42752, 7168], "-i 210"),
            (GIB, 512, [16384, 2048, 7], [85, 39680, 6144], "-i 173"),
            (GIB, 512, [16384, 2048, 7], [73, 38400, 0], "-i 250"),
            (GIB >> 4, 512, [16384, 2048, 7], [5, 41984, 7168], "-i 201"),
            (GIB, 4096, [32768, 4096, 3], [64, 50176, 4096], "-i 202"),
            (GIB, 512, [16384, 2048, 7], [85, 37632, 6144], "-i 201 -c 6"),
            // (Its last group left out: 512 cylinders make 74 of 7.)
            (GIB, 512, [32768, 4096, 3], [73, 44544, 0], "-i 193 -c 7"),
            // -c.
            (
                GIB,
                512,
                [16384, 2048, 7],
                [11, 11776, 51200],
                "-i 8192 -c 50",
            ),
            (
                GIB,
                4096,
                [32768, 4096, 3],
                [7, 9472, 40960],
                "-i 16384 -c 10",
            ),
            // (Took seconds, when it tried every size of a group in full.)
            (
                GIB << 10,
                512,
                [65536, 8192, 7],
                [17477, 29184, 0],
                "-i 2048 -c 30",
            ),
        ] {
            let source = content(count, inodes, fragments);
            let (more, note) =
                density_words(&words(block, fragment, contiguous), &source, bytes, sector);
            assert_eq!((more.join(" ").as_str(), note), (want, None), "{source:?}");
        }
    }

    #[test]
    fn says_what_cant_be_told_or_made() {
        let words = words(16384, 2048, 7);
        let of = |source: &Value| {
            let (more, note) = density_words(&words, source, 1 << 30, 512);
            (more.join(" "), note.unwrap_or_default())
        };
        // -c 50, in an older dump: 47 to 51 cylinders make 11 groups.
        let (more, note) = of(&content(11, 11776, 0));
        assert_eq!(more, "-i 8192 -c 47");
        assert!(
            note.contains("as many groups (11) with as many inodes (11776 each)"),
            "{note}"
        );
        // newfs -s 1000000, which left half of the partition unused.
        let (more, note) = of(&content(3, 20608, 92160));
        assert_eq!(more, "-i 17357");
        assert!(
            note.contains("3 cylinder groups of 20608 inodes, 61824 in all"),
            "{note}"
        );
        assert!(
            note.ends_with("gets 6 groups of 10368 inodes, 62208 in all"),
            "{note}"
        );
        // newfs -s 2000000 -i 150.
        let (more, note) = of(&content(70, 42240, 7168));
        assert_eq!(more, "-i 230");
        assert!(
            note.ends_with("gets 73 groups of 40576 inodes, 2962048 in all"),
            "{note}"
        );
        // No newfs makes so many: the most that an -i gives.
        for source in [
            content(u64::MAX, u64::MAX, u64::MAX),
            content(1, u64::MAX, 1),
        ] {
            let (more, note) = of(&source);
            assert_eq!(more, "-i 173");
            assert!(
                note.ends_with("gets 85 groups of 39680 inodes, 3372800 in all"),
                "{note}"
            );
        }
    }

    /// A UFS that newfs, with this disk's sectors, can't give as many inodes
    /// gets the most that any -i gives, not its default's 17 groups of 2912. (A
    /// `DragonFly` 6.4's newfs made these on such a disk.)
    #[test]
    fn the_most_inodes_where_as_many_cant_be() {
        let (words, bytes) = (words(4096, 4096, 31), 1_582_184 * 512);
        let (more, note) = density_words(&words, &content(97, 7360, 0), bytes, 4096);
        assert_eq!(more, ["-i", "1385"]);
        let note = note.unwrap();
        assert!(
            note.ends_with("gets 49 groups of 10944 inodes, 536256 in all"),
            "{note}"
        );
        let newfs = Newfs::new(&words, bytes, 4096).unwrap();
        let most = (LEAST_DENSITY..20000)
            .filter_map(|d| newfs.groups(d, None))
            .map(|g| g.count * g.inodes)
            .max();
        assert_eq!(most, Some(536_256));
    }

    /// Without the source's numbers, or with words dumpfs -m doesn't print,
    /// the command stays as it is.
    #[test]
    fn nothing_without_the_numbers() {
        let none = (vec![], None);
        let (good, source) = (words(16384, 2048, 7), content(5, 3328, 0));
        assert_eq!(density_words(&good, &Value::Null, 1 << 30, 512), none);
        assert_eq!(
            density_words(&good, &content(0, 3328, 0), 1 << 30, 512),
            none
        );
        assert_eq!(density_words(&good, &content(5, 0, 0), 1 << 30, 512), none);
        assert_eq!(density_words(&good, &source, 0, 512), none);
        assert_eq!(density_words(&good[3..], &source, 1 << 30, 512), none);
        for (block, fragment) in [
            (0, 0),
            (16384, 0),
            (16384, 1024),
            (12288, 2048),
            (2048, 2048),
            (131_072, 16384),
        ] {
            assert_eq!(
                density_words(&words(block, fragment, 7), &source, 1 << 30, 512),
                none
            );
        }
    }
}
