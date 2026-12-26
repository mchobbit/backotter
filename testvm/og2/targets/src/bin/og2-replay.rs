//! og2-replay: OtterGrind2's targets without libFuzzer, on stable
//! (docs/design/ottergrind2.md §5.4: `og2 replay` runs it over every
//! regression fixture).
//!
//!   og2-replay list                    the targets: name crate max_len overlay mutator
//!   og2-replay run TARGET FILE...      each FILE through TARGET's body
//!   og2-replay replay DIR              DIR/TARGET/*.bin (holt/tests/fixtures/og2)
//!   og2-replay seeds TARGET DIR        TARGET's seeds into DIR
//!   og2-replay sig [LOG]               a crash's or finding's SIG, as JSON (LOG or stdin)
//!   og2-replay inventory [--draft]     inventory.tsv's check (--draft: rows to add)
//!   og2-replay mutate TARGET FILE SEED TARGET's mutator once, to stdout
//!   og2-replay prop cases NAME SEED COUNT [DIR]
//!                                      S2's host-check cases (bytes, quote,
//!                                      time, tables: images into DIR), JSONL
//!   og2-replay prop probe FILE         P7: probe_all over FILE, as JSON
//!   og2-replay prop search TARGET SEED COUNT [LEN]
//!                                      a property over COUNT seeded inputs:
//!                                      the first finding's input in hex
//!
//! Exit: 0 every input passed (sig: one parsed), 1 a finding, a crash
//! caught in replay, or a check failed, 2 bad arguments; a panic in `run`
//! is the process's own (101), as under libFuzzer it is a crash.

use og2_targets::{inventory, known, registry, seeds, sig};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn usage() -> ExitCode {
    eprintln!("{}", USAGE.trim());
    ExitCode::from(2)
}

const USAGE: &str = "
usage: og2-replay list
       og2-replay run TARGET FILE...
       og2-replay replay DIR
       og2-replay seeds TARGET DIR
       og2-replay sig [LOG]
       og2-replay inventory [--draft]
       og2-replay mutate TARGET FILE SEED
       og2-replay prop cases NAME SEED COUNT [DIR]
       og2-replay prop probe FILE
       og2-replay prop search TARGET SEED COUNT [LEN]
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.as_slice() {
        ["list"] => {
            for t in registry::all() {
                println!("{}\t{}\t{}\t{}\t{}", t.name, t.krate, t.max_len.map_or("-".into(), |m| m.to_string()), t.overlay, t.mutator.is_some());
            }
            ExitCode::SUCCESS
        }
        ["run", target, files @ ..] if !files.is_empty() => {
            if registry::find(target).is_none() {
                eprintln!("og2-replay: no target {target}");
                return ExitCode::from(2);
            }
            let mut failed = false;
            for f in files {
                let Ok(data) = std::fs::read(f) else {
                    eprintln!("og2-replay: {f}: unreadable");
                    return ExitCode::from(2);
                };
                match og2_targets::run(target, &data) {
                    Ok(()) => println!("PASS {target} {f}"),
                    Err(e) => {
                        println!("FINDING {target} {f}");
                        eprintln!("{e}");
                        failed = true;
                    }
                }
            }
            report_known();
            if failed { ExitCode::from(1) } else { ExitCode::SUCCESS }
        }
        ["replay", dir] => replay(Path::new(dir)),
        ["prop", rest @ ..] => prop(rest),
        ["seeds", target, dir] => {
            if registry::find(target).is_none() {
                eprintln!("og2-replay: no target {target}");
                return ExitCode::from(2);
            }
            let dir = PathBuf::from(dir);
            if std::fs::create_dir_all(&dir).is_err() {
                eprintln!("og2-replay: can't make {}", dir.display());
                return ExitCode::from(1);
            }
            let s = seeds::seeds(target, &og2_targets::repo_root());
            for (name, b) in &s {
                let n: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect();
                let file = dir.join(format!("{n}-{}", &og2_targets::util::sha256_hex(b)[..8]));
                if std::fs::write(&file, b).is_err() {
                    eprintln!("og2-replay: can't write {}", file.display());
                    return ExitCode::from(1);
                }
            }
            println!("{} seeds for {target} in {}", s.len(), dir.display());
            ExitCode::SUCCESS
        }
        ["sig"] | ["sig", _] => {
            let mut log = String::new();
            let ok = match a.get(1) {
                Some(f) => std::fs::read(f).map(|b| log = String::from_utf8_lossy(&b).into_owned()).is_ok(),
                None => std::io::stdin().read_to_string(&mut log).is_ok(),
            };
            if !ok {
                return ExitCode::from(2);
            }
            match sig::parse(&log) {
                Some(p) => {
                    println!("{}", p.json(p.known_panic(known::rows())));
                    ExitCode::SUCCESS
                }
                None => {
                    eprintln!("og2-replay sig: no crash or finding in the log");
                    ExitCode::from(1)
                }
            }
        }
        ["inventory"] | ["inventory", "--draft"] => {
            let root = og2_targets::repo_root();
            let rows = match std::fs::read_to_string(inventory::path()).map_err(|e| e.to_string()).and_then(|t| inventory::parse(&t)) {
                Ok(r) => r,
                Err(e) if a.len() == 2 => {
                    eprintln!("og2-replay: {e}; drafting from nothing");
                    Vec::new()
                }
                Err(e) => {
                    eprintln!("og2-replay: {}: {e}", inventory::path().display());
                    return ExitCode::from(1);
                }
            };
            if a.len() == 2 {
                let have: std::collections::BTreeSet<_> = rows.iter().map(|r| (r.file.clone(), r.func.clone())).collect();
                for (f, func) in inventory::grep(&root) {
                    if !have.contains(&(f.clone(), func.clone())) {
                        println!("{f}\t{func}\t?\t");
                    }
                }
                return ExitCode::SUCCESS;
            }
            let names: Vec<&str> = registry::TARGETS.iter().map(|t| t.name).collect();
            let bad = inventory::check(&root, &rows, &names);
            for b in &bad {
                println!("{b}");
            }
            if bad.is_empty() {
                println!("inventory.tsv: {} rows, every parser the grep finds mapped", rows.len());
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        ["mutate", target, file, seed] => {
            let (Ok(b), Ok(s)) = (std::fs::read(file), seed.parse::<u32>()) else { return usage() };
            match og2_targets::mutate(target, &b, 1 << 20, s) {
                Some(m) => {
                    let ok = std::io::stdout().write_all(&m).is_ok();
                    if ok { ExitCode::SUCCESS } else { ExitCode::from(1) }
                }
                None => ExitCode::from(1),
            }
        }
        _ => usage(),
    }
}

fn report_known() {
    for (i, n) in known::hits() {
        if let Some(r) = known::rows().get(i) {
            eprintln!("known panic {}x: {} ({})", n, r.place(), r.message);
        }
    }
}

/// Every DIR/TARGET/*.bin, each under catch_unwind: a finding or a crash
/// fails the run, the rest go on.
fn replay(dir: &Path) -> ExitCode {
    let Ok(rd) = std::fs::read_dir(dir) else {
        eprintln!("og2-replay: {}: no such dir", dir.display());
        return ExitCode::from(2);
    };
    let mut tdirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    tdirs.sort();
    let (mut n, mut bad) = (0, 0);
    for td in tdirs {
        let target = td.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if registry::find(&target).is_none() {
            eprintln!("og2-replay: {}: no target {target}", td.display());
            bad += 1;
            continue;
        }
        let mut files: Vec<PathBuf> = std::fs::read_dir(&td).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "bin")).collect();
        files.sort();
        for f in files {
            n += 1;
            let Ok(data) = std::fs::read(&f) else {
                bad += 1;
                continue;
            };
            let r = std::panic::catch_unwind(|| og2_targets::run(&target, &data));
            match r {
                Ok(Ok(())) => println!("PASS {target} {}", f.display()),
                Ok(Err(e)) => {
                    println!("FINDING {target} {}: {e}", f.display());
                    bad += 1;
                }
                Err(_) => {
                    println!("CRASH {target} {}", f.display());
                    bad += 1;
                }
            }
        }
    }
    report_known();
    println!("og2-replay: {n} inputs, {bad} failed");
    if bad == 0 { ExitCode::SUCCESS } else { ExitCode::from(1) }
}

/// `og2-replay prop ...` (S2, docs/design/ottergrind2.md §4.2).
fn prop(a: &[&str]) -> ExitCode {
    use og2_targets::prop;
    let num = |s: &str| s.parse::<u64>().ok();
    match a {
        ["cases", name, seed, count, dir @ ..] if dir.len() <= 1 => {
            let (Some(seed), Some(count)) = (num(seed), num(count)) else { return usage() };
            let d = dir.first().map(PathBuf::from);
            if let Some(d) = &d {
                if std::fs::create_dir_all(d).is_err() {
                    eprintln!("og2-replay: can't make {}", d.display());
                    return ExitCode::from(1);
                }
            }
            match prop::cases(name, seed, usize::try_from(count).unwrap_or(0), d.as_deref()) {
                Ok(v) => {
                    for l in v {
                        println!("{l}");
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("og2-replay: {e}");
                    ExitCode::from(2)
                }
            }
        }
        ["probe", file] => match prop::probe_json(Path::new(file)) {
            Ok(j) => {
                println!("{j}");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("og2-replay: {e}");
                ExitCode::from(1)
            }
        },
        ["search", target, seed, count, len @ ..] if len.len() <= 1 => {
            let (Some(seed), Some(count)) = (num(seed), num(count)) else { return usage() };
            let len = len.first().and_then(|l| num(l)).unwrap_or(512);
            if registry::find(target).is_none() {
                eprintln!("og2-replay: no target {target}");
                return ExitCode::from(2);
            }
            match prop::search(target, seed, usize::try_from(count).unwrap_or(0), usize::try_from(len).unwrap_or(512)) {
                Some((data, f)) => {
                    println!("FINDING {target} {}", prop::hex(&data));
                    eprintln!("{f}");
                    ExitCode::from(1)
                }
                None => {
                    println!("PASS {target} {count} inputs");
                    ExitCode::SUCCESS
                }
            }
        }
        _ => usage(),
    }
}
