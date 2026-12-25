//! A whole genuine backup, where there is one: `BKO_MONDO_MEDIA` names its
//! media's directories, with colons between.
//!
//! `cargo test --release --test real_media -- --ignored --nocapture`

use bko_mondo::check;
use bko_mondo::codec::{TOOL_DIRS, Tools};
use bko_mondo::media::Media;
use bko_mondo::progress::Progress;
use bko_mondo::report::Code;
use std::path::{Path, PathBuf};

#[test]
#[ignore = "needs a real backup in BKO_MONDO_MEDIA"]
fn a_real_backup_reads_whole() {
    let dirs = std::env::var("BKO_MONDO_MEDIA").expect("BKO_MONDO_MEDIA isn't set");
    let dirs: Vec<PathBuf> = dirs.split(':').map(PathBuf::from).collect();
    let tools = Tools::find(&TOOL_DIRS.map(Path::new));
    let media = Media::open(&dirs, &tools).unwrap();
    println!("{:?}, serial {:?}", media.records, media.serial);
    let r = check::run(
        &media,
        &tools,
        &mut Progress::new("check", media.total()),
        None,
    );
    println!("{:?}", r.counts);
    for i in r.incomplete_list().items() {
        println!("incomplete: {i:?}");
    }
    for i in r.note_list().items() {
        println!("note: {i:?}");
    }
    assert_eq!(r.counts.sets, media.sets.len() as u64);
    // What Mondo couldn't back up is no fault of the reader's.
    let damage = |c: Code| !matches!(c, Code::NotInSet | Code::NewlineName);
    let damaged = r.incomplete_list().items().iter().any(|i| damage(i.code));
    assert!(!damaged);
}
