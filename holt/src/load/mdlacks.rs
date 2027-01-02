//! Which members an md array lacks after a restore, whether it runs without
//! them, and what status's close row and close say of each (layload.md,
//! "close").
//!
//! An array runs or not by its places (`raid_disks` of them) that a member
//! has.  A spare or a write journal has none, and two members have the same
//! one where `mdadm --replace` ran when the dump was made.

use super::commands::num;
use super::open::{can_miss, mdadm_uuid};
use crate::json::Value;
use crate::probe::md::MAX_DISKS;
use std::collections::BTreeSet;

type Places = BTreeSet<u64>;

/// A member that isn't there: its node here, and what is said of it, if
/// anything.
pub(crate) type Missing = (String, Option<String>);

/// What decides on which of its places an array runs.
struct Needs<'a> {
    level: &'a str,
    /// How many places it has.
    all: u64,
    /// Of RAID 10: how many places a near copy spans, and how many copies
    /// there are of everything.  None where the layout can't be read.
    copies: Option<(u64, u64)>,
    /// The places that had a member when the dump was made.
    had: Places,
}

/// The near copies and all copies of a RAID 10 of ALL places, from md's
/// number for its LAYOUT: near in the low byte, far in the next, and a bit
/// for far copies an offset away.  None for what md wouldn't run or mdadm
/// doesn't make.
fn raid10_copies(layout: u64, all: u64) -> Option<(u64, u64)> {
    let (near, far) = (layout & 0xff, (layout >> 8) & 0xff);
    let copies = near * far;
    let is_known = layout < 0x2_0000 && (2..=all).contains(&copies) && all <= MAX_DISKS.into();
    is_known.then_some((near, copies))
}

impl Needs<'_> {
    /// Whether the array runs on the places LEFT.
    fn runs_on(&self, left: &Places) -> bool {
        if self.level != "raid10" {
            let empty = self.all.saturating_sub(left.len() as u64);
            return empty <= can_miss(self.level, usize::try_from(self.all).unwrap_or(0)) as u64;
        }
        let Some((near, copies)) = self.copies else {
            // Not known which places hold the same: one of those it had.
            let lost = self.had.difference(left).count();
            return lost <= can_miss(self.level, self.had.len());
        };
        // The kernel's own rule (raid10.c, `_enough`): each run of COPIES
        // places holds all copies of something, and one of them must be left.
        let mut first = 0;
        loop {
            if !(0..copies).any(|i| left.contains(&((first + i) % self.all))) {
                return false;
            }
            first = (first + near) % self.all;
            if first == 0 {
                return true;
            }
        }
    }

    /// What the next failure of a disk does to the array on the places LEFT.
    fn next_failure(&self, left: &Places) -> &'static str {
        let is_fatal = |place: &&u64| {
            let mut others = left.clone();
            others.remove(*place);
            !self.runs_on(&others)
        };
        let fatal = left.iter().filter(is_fatal).count();
        let is_sure = self.level != "raid10" || self.copies.is_some();
        if fatal == 0 {
            "but is less protected if a disk fails"
        } else if fatal == left.len() && is_sure {
            "but if one more of its disks fails, all that is on it is lost"
        } else {
            "but if one more of its disks fails, all that is on it may be lost: that depends on which disk"
        }
    }
}

/// The members of the md array A that aren't there, where it can run without
/// them.  BLANK has the devices of the layout that lack what the source's
/// had, each with its node; `left_out` those that load didn't put in an array
/// (`Built::md_left_out`); `in_place` the members that are there, each with the
/// place that its own superblock gives it.  None where too few places are
/// left.  A place that was empty at the dump counts for that, but isn't named.
pub(crate) fn runs_without(
    a: &Value,
    left_out: &[String],
    blank: &[(String, String)],
    in_place: &[(String, usize)],
) -> Option<Vec<Missing>> {
    let md = a.get("md").unwrap_or(&Value::Null);
    let level = md.get_str("level").unwrap_or_default();
    let raid_disks = num(md, "raid_disks");
    let device = |m: &Value| m.get_str("device").unwrap_or_default().to_string();
    let slot = |m: &Value| m.get_str("slot").unwrap_or_default().to_string();
    // (What has no place is a spare or the journal: commands/md.rs, `md_members`.)
    let place = |m: &Value| {
        let n = slot(m).parse::<u64>().ok()?;
        raid_disks.is_none_or(|all| n < all).then_some(n)
    };
    let members = md.arr_at(&["members"]).iter();
    let members: Vec<&Value> = members.filter(|m| !left_out.contains(&device(m))).collect();
    let node_of_gone = |m: &Value| {
        let dev = device(m);
        let (_, node) = blank.iter().find(|(d, _)| *d == dev)?;
        Some(node.as_str())
    };
    let gone: Vec<(&Value, &str)> = (members.iter())
        .filter_map(|m| Some((*m, node_of_gone(m)?)))
        .collect();
    if gone.is_empty() {
        return Some(vec![]);
    }
    // (A level that can't do without one has no spare or journal either.)
    if can_miss(level, 2) == 0 {
        return None;
    }

    let had: Places = members.iter().filter_map(|m| place(m)).collect();
    let there = || members.iter().filter(|m| node_of_gone(m).is_none());
    let own: Places = there().filter_map(|m| place(m)).collect();
    let is_journal = |m: &Value| {
        let state = m.get_str("state").unwrap_or_default();
        place(m).is_none()
            && (slot(m) == "journal" || state.split(',').any(|x| x.trim() == "journal"))
    };
    // Each spare that is there, with the place that md has put it in since, if any.
    let spares = there().filter(|m| place(m).is_none() && !is_journal(m));
    let spares: Vec<Option<u64>> = (spares)
        .map(|m| {
            let (_, now) = in_place.iter().find(|(d, _)| *d == device(m))?;
            Some(*now as u64).filter(|n| raid_disks.is_some_and(|all| *n < all))
        })
        .collect();
    let left: Places = { own.iter().copied() }
        .chain(spares.iter().flatten().copied())
        .collect();
    let all = raid_disks.unwrap_or(had.len() as u64);
    let needs = Needs {
        level,
        all,
        copies: num(md, "layout").and_then(|l| raid10_copies(l, all)),
        had,
    };
    let runs = if needs.had.is_empty() {
        // The dump couldn't read any place.
        gone.len() <= can_miss(level, members.len())
    } else {
        needs.had.is_subset(&left) || needs.runs_on(&left)
    };
    if !runs {
        return None;
    }

    let journal = gone.iter().find(|(m, _)| is_journal(m));
    let array = Array {
        journal_gone: journal.map(|(_, node)| *node),
        spares: spares.iter().filter(|now| now.is_none()).count(),
        ..Array::of(a)
    };
    let missing = gone.iter().enumerate().map(|(i, (m, node))| {
        let (was, rest) = if let Some(n) = place(m) {
            // Another member that the dump has in its place is there, or is
            // the one that load made the array with (the last of them).
            if own.contains(&n) || gone[i + 1..].iter().any(|(x, _)| place(x) == Some(n)) {
                return ((*node).to_string(), None);
            }
            let rest = if left.contains(&n) {
                array.without_a_spare_used(node)
            } else {
                array.without_a_place(node, &needs, &left)
            };
            ("a member of it", rest)
        } else if is_journal(m) {
            ("its write journal", array.without_the_journal(node))
        } else {
            ("a spare of it", array.without_a_spare(node))
        };
        let said = format!(
            "{node} is missing from the md array {}: {} was {was} when the dump was made, but {node} doesn't show as one now. {rest}",
            array.known_by(),
            device(m)
        );
        ((*node).to_string(), Some(said))
    });
    Some(missing.collect())
}

/// An md array as the words name it.
struct Array<'a> {
    /// The kernel's name for it at the dump: another array may have it on the
    /// restored system.
    name: &'a str,
    level: &'a str,
    /// "host:name"; one of metadata 0.90 has none.
    full_name: Option<&'a str>,
    /// As mdadm prints it.
    uuid: Option<String>,
    /// The node that had its write journal, where that is missing too.
    journal_gone: Option<&'a str>,
    /// How many of its spares are there, and in no place yet.
    spares: usize,
}

impl<'a> Array<'a> {
    fn of(a: &'a Value) -> Self {
        Self {
            name: a.get_str("name").unwrap_or_default(),
            level: a.str_at(&["md", "level"]).unwrap_or_default(),
            full_name: a.str_at(&["md", "name"]),
            uuid: a.str_at(&["md", "uuid"]).and_then(mdadm_uuid),
            journal_gone: None,
            spares: 0,
        }
    }

    /// Its name, and what of it stays the same.
    fn known_by(&self) -> String {
        let uuid = self.uuid.as_ref().map(|u| format!("UUID {u}"));
        let same = self.full_name.map(str::to_string).into_iter().chain(uuid);
        let same: Vec<String> = same.collect();
        if same.is_empty() {
            self.name.to_string()
        } else {
            format!("{} ({})", self.name, same.join(", "))
        }
    }

    /// How to give it the device that NODE is here.  The shell follows the
    /// by-id link: mdadm 4.4 refuses a name that is long or has a ':'.  Without its
    /// write journal the array doesn't run, or only read-only, and takes no member.
    fn add(&self, node: &str) -> String {
        let (array, which) = match &self.uuid {
            Some(u) => (
                format!("\"$(readlink -f /dev/disk/by-id/md-uuid-{u})\""),
                String::new(),
            ),
            None => (
                "/dev/mdN".to_string(),
                format!(
                    "the array's own name there for /dev/mdN (it may not be {}) and ",
                    self.name
                ),
            ),
        };
        let first = { self.journal_gone }.map_or(String::new(), |journal| {
            format!("first give the array a journal again, as said of {journal}: without one it takes no other device. Then ")
        });
        format!(
            "{first}run mdadm {array} --add DEVICE on the restored system, with {which}the name that {node} has there for DEVICE; that overwrites what is on it"
        )
    }

    fn without_a_place(&self, node: &str, needs: &Needs<'_>, left: &Places) -> String {
        let had = needs.had.len() as u64;
        let as_dumped = if had < needs.all {
            format!(" (it had {had} when the dump was made)")
        } else {
            String::new()
        };
        // (md does so once the array runs and can be written to.)
        let when = match self.journal_gone {
            Some(_) => "once the array has a journal again",
            None => "as soon as the array runs on the restored system",
        };
        let by_spare = match self.spares {
            0 => String::new(),
            1 => {
                format!("A spare of it is still there, and takes an empty place by itself {when}. ")
            }
            n => format!(
                "{n} spares of it are still there, and take the empty places by themselves {when}. "
            ),
        };
        format!(
            "{} ({}) can run without it, with {} of its {} devices{as_dumped}, {}. {by_spare}To put it back, {}",
            self.name,
            self.level,
            left.len(),
            needs.all,
            needs.next_failure(left),
            self.add(node)
        )
    }

    fn without_a_spare(&self, node: &str) -> String {
        format!(
            "{} ({}) can run without it, but has one spare fewer if a disk fails. To put it back, {}",
            self.name,
            self.level,
            self.add(node)
        )
    }

    /// Without a member whose place a spare has now.
    fn without_a_spare_used(&self, node: &str) -> String {
        format!(
            "A spare has taken its place, so {} ({}) has one spare fewer if a disk fails. To give it a spare again, {}",
            self.name,
            self.level,
            self.add(node)
        )
    }

    /// (By /dev/mdN: an array that isn't started has no by-id link, and
    /// mdadm --assemble takes none.)
    fn without_the_journal(&self, node: &str) -> String {
        let (members, which) = match &self.uuid {
            Some(u) => (
                format!("--uuid={u}"),
                "the one for which mdadm --detail shows that UUID",
            ),
            None => (
                "MEMBERS".to_string(),
                "and for MEMBERS the names of its other members",
            ),
        };
        format!(
            "{} ({}) may not start by itself without it, or only read-only. To give it a journal again, run on the restored system: (1) mdadm --stop /dev/mdN (2) mdadm --assemble --force /dev/mdN {members} (3) mdadm /dev/mdN --add-journal DEVICE. If the array already runs there, read-only, run only (3). If that system doesn't start, run them on the rescue system, then restart. For /dev/mdN take the array's name there, from /proc/mdstat, {which}; if it isn't in that list, leave (1) out and take a name that is free. For DEVICE take the name that {node} has there; (3) overwrites what is on it",
            self.name, self.level
        )
    }
}

#[cfg(test)]
mod tests;
