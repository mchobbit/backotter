//! The targets by name: holt's 20 and rescue's 5 (docs/design/
//! ottergrind2.md §4.1).  A fuzz wrapper (`../fuzz/{holt,rescue}/
//! fuzz_targets/NAME.rs`) exists for each; inventory.tsv maps parsers to
//! these names.

use crate::finding::Verdict;
use crate::{devmut, holt, jsonmut, rescue};

/// Input, the most bytes it may come to, seed: the input mutated.
pub type Mutator = fn(&[u8], usize, u32) -> Option<Vec<u8>>;

pub struct Target {
    pub name: &'static str,
    /// `holt` or `rescue`: the fuzz crate it is in.
    pub krate: &'static str,
    pub body: fn(&[u8]) -> Verdict,
    /// libFuzzer's `-max_len` when the seeds don't say enough (json and
    /// layout: 1 MiB, §4.1).
    pub max_len: Option<usize>,
    /// Reaches a private parser through the overlay (`*` in §4.1).
    pub overlay: bool,
    /// Its structure-aware mutator (`crate::mutate`, from `fuzz_mutator!`).
    pub mutator: Option<Mutator>,
}

const fn t(name: &'static str, krate: &'static str, body: fn(&[u8]) -> Verdict) -> Target {
    Target { name, krate, body, max_len: None, overlay: false, mutator: None }
}

pub const TARGETS: &[Target] = &[
    // holt
    Target { max_len: Some(1 << 20), ..t("json", "holt", holt::bytes::json) },
    Target { overlay: true, mutator: Some(devmut::table), ..t("parttable", "holt", holt::devices::parttable) },
    Target { overlay: true, ..t("probe", "holt", holt::devices::probe) },
    t("nvlist", "holt", holt::bytes::nvlist),
    t("lvmtext", "holt", holt::bytes::lvmtext),
    t("lzma", "holt", holt::bytes::lzma),
    t("fatfs", "holt", holt::devices::fatfs),
    t("grubprefix", "holt", holt::bytes::grubprefix),
    Target { overlay: true, ..t("efi", "holt", holt::bytes::efi) },
    t("geli", "holt", holt::devices::geli),
    Target { overlay: true, mutator: Some(devmut::luks), ..t("luks", "holt", holt::devices::luks) },
    t("luksfetch", "holt", holt::docs::luksfetch),
    t("jsonin", "holt", holt::docs::jsonin),
    t("secrets", "holt", holt::docs::secrets),
    t("squashfs", "holt", holt::bytes::squashfs),
    t("grubenv", "holt", holt::bytes::grubenv),
    t("softraid", "holt", holt::bytes::softraid),
    t("atimes", "holt", holt::bytes::atimes),
    Target { overlay: true, ..t("text", "holt", holt::text::text) },
    Target { max_len: Some(1 << 20), mutator: Some(jsonmut::mutate), ..t("layout", "holt", holt::layout::layout) },
    // rescue
    t("plan_stick", "rescue", rescue::plan_stick),
    Target { overlay: true, ..t("repo_restore", "rescue", rescue::repo_restore) },
    t("time", "rescue", rescue::time),
    t("keys_term", "rescue", rescue::keys_term),
    t("text_secrets", "rescue", rescue::text_secrets),
];

/// A target by name: S1's (`TARGETS`) or S2's properties (`prop::PROPS`).
pub fn find(name: &str) -> Option<&'static Target> {
    TARGETS.iter().chain(crate::prop::PROPS).find(|t| t.name == name)
}

/// Every target, S1's then S2's.
pub fn all() -> impl Iterator<Item = &'static Target> {
    TARGETS.iter().chain(crate::prop::PROPS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn twenty_and_five() {
        assert_eq!(TARGETS.iter().filter(|t| t.krate == "holt").count(), 20);
        assert_eq!(TARGETS.iter().filter(|t| t.krate == "rescue").count(), 5);
        let mut names: Vec<_> = TARGETS.iter().map(|t| t.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), TARGETS.len());
    }
}
