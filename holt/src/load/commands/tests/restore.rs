//! Tests of commands/restore.rs.

use super::{built_from, corpus, json, text};
use crate::load::commands::cmd::Cmd;
use crate::load::commands::restore::with_repo_env;
use crate::load::jsonout::cmd_event;
use crate::load::layout::sample;
use crate::load::{Stage, shell_quote};

/// Addresses that --repo is given, however their password is typed, and how
/// they are shown.
const ADDRESSES: [(&str, &str); 5] = [
    (
        "rest:https://zelda:my Tr1f@0rce w1sdom@hyrule:8000/castle",
        "rest:https://zelda:REDACTED@hyrule:8000/castle",
    ),
    (
        "rest:https://zelda:Tr1f/0rce - it's w1sdom@hyrule/castle",
        "rest:https://zelda:REDACTED@hyrule/castle",
    ),
    (
        "rest:https://zelda:Tr1f@0rce w1sdom/7@hyrule/castle",
        "rest:https://zelda:REDACTED@hyrule/castle",
    ),
    (
        "rest:zelda:Tr1f@0rce w1sdom@hyrule:8000/castle",
        "rest:zelda:REDACTED@hyrule:8000/castle",
    ),
    (
        "rclone::smb,host=hyrule,pass=Tr1f@0rce w1sdom:castle",
        "rclone::smb,host=hyrule,pass=REDACTED",
    ),
];

/// The password in --repo's address is in no line nor event of the restore
/// stage, a command or a script (third review of QA 30: `# snapshot latest of
/// ...` had a part of it): hidden by itself, not looked for in the line.  The
/// archiver is given it as it is.
#[test]
fn no_step_shows_the_repositorys_password() {
    // autorewritten
    // The restore alone, in the msdosfs wrapper, and with a shared
    // snapshot's script: how many steps have the address.
    for (dump, steps) in [
        (json(&sample::bios_mbr()), 1),
        (corpus("freebsd15"), 1),
        (corpus("tumbleweed"), 2),
    ] {
        for (repo, shown) in ADDRESSES {
            let b = built_from(&dump, &["--repo", repo]);
            let stage = b.stage(Stage::Restore);
            let archivers = stage.iter().filter(|c| c.archiver);
            let quoted = shell_quote(repo);
            let is_given = |c: &&Cmd| c.argv.iter().any(|a| a == repo || a.contains(&quoted));
            assert_eq!(archivers.clone().filter(is_given).count(), steps, "{repo}");

            let events = archivers.map(|c| cmd_event("restore", 1, 1, c, false, None).compact());
            let said = text(stage) + &events.collect::<Vec<_>>().join("\n");
            for word in ["Tr1f", "0rce", "w1sdom"] {
                assert_lacks!(said, word, "{repo}");
            }
            assert_has!(said, format!("# snapshot latest of {shown}, with "));
            assert_has!(said, format!(" --repository {} ", shell_quote(shown)));
            assert_has!(said, format!("\"--repository\",\"{shown}\""));
        }
    }
}

/// Nor in a script that a step writes to a file.
#[test]
fn no_script_written_shows_the_repositorys_password() {
    // autorewritten
    for (repo, shown) in ADDRESSES {
        let step = |repo| {
            let script = format!("restic-bko -r {} check\n", shell_quote(repo));
            Cmd::write_file("/run/bko-holt/a.sh", script)
        };
        let known = with_repo_env(vec![step(repo)], &[], repo);
        assert_eq!(known[0].shell(), step(shown).shell());
        assert_eq!(known[0].stdin, step(repo).stdin);
    }
}
