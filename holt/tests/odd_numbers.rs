//! Numbers no dump holds, in every field of the stored layouts that has a
//! number: load refuses the layout or plans around it, and never computes
//! with a product or a sum that wrapped (a debug build panics on one; a
//! release build would go on with it).

mod common;

use bko_holt::json::{self, Value};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;

thread_local! {
    /// Where this thread last panicked, and its words.
    static PANIC: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The places a panic has been shown of.
static SHOWN: std::sync::Mutex<BTreeSet<String>> = std::sync::Mutex::new(BTreeSet::new());

/// The numbers of V, each by its path and its field: the path without
/// indices and with the kind of the object it is in ("content(ext4)").
fn numbers(v: &Value, path: &mut Vec<usize>, field: &str, out: &mut Vec<(Vec<usize>, String)>) {
    match v {
        Value::Int(_) | Value::UInt(_) => out.push((path.clone(), field.to_string())),
        Value::Obj(kv) => {
            let kind = v.get_str("type").unwrap_or_default();
            for (i, (k, x)) in kv.iter().enumerate() {
                path.push(i);
                numbers(x, path, &format!("{field}({kind}).{k}"), out);
                path.pop();
            }
        }
        Value::Arr(a) => {
            for (i, x) in a.iter().enumerate() {
                path.push(i);
                numbers(x, path, field, out);
                path.pop();
            }
        }
        _ => {}
    }
}

fn at_mut<'a>(v: &'a mut Value, path: &[usize]) -> &'a mut Value {
    path.iter().fold(v, |v, &i| match v {
        Value::Obj(kv) => &mut kv[i].1,
        Value::Arr(a) => &mut a[i],
        _ => unreachable!(),
    })
}

#[test]
fn no_number_of_a_layout_wraps() {
    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let mut guests: Vec<_> = std::fs::read_dir(&corpus)
        .unwrap()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.join("src.json").is_file() && p.join("plan.txt").is_file())
        .collect();
    guests.sort();
    // Each field once, in the first stored layout that has it.
    let mut seen = BTreeSet::new();
    let mut work = Vec::new();
    for g in &guests {
        let v = json::parse(&std::fs::read_to_string(g.join("src.json")).unwrap()).unwrap();
        let mut all = Vec::new();
        numbers(&v, &mut Vec::new(), "", &mut all);
        all.retain(|(_, f)| seen.insert(f.clone()));
        if !all.is_empty() {
            work.push((g.file_name().unwrap().to_string_lossy().into_owned(), v, all));
        }
    }
    let odd = [
        Value::UInt(0),
        Value::UInt(1 << 62),
        Value::UInt(u64::MAX),
        Value::Int(i64::MIN),
    ];
    let runs: [(u64, &[&str]); 4] = [
        (100, &[]),
        (80, &["--fit-largest", "50", "--json"]),
        (130, &["--fit-largest", "50", "--json"]),
        (100, &["--only", "status", "--json"]),
    ];
    let shown = std::panic::take_hook();
    std::panic::set_hook(Box::new(|i| {
        let at = i.location().map_or_else(String::new, |l| format!("{}:{}", l.file(), l.line()));
        let why = i
            .payload()
            .downcast_ref::<&str>()
            .map(ToString::to_string)
            .or_else(|| i.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let what = format!("{at}: {why}");
        // Each place's first panic at once, with how it was come to: one that
        // can't unwind (a failed check of an unsafe function, a misaligned
        // pointer) ends the process here, and nothing below would tell it.
        // Not by eprintln: what the test harness captures is lost with it.
        if SHOWN.lock().is_ok_and(|mut s| s.insert(at)) {
            let mut err = std::io::stderr();
            let _ = writeln!(err, "panicked at {what}");
            let _ = writeln!(err, "{}", std::backtrace::Backtrace::force_capture());
        }
        PANIC.set(Some(what));
    }));
    let found: std::sync::Mutex<BTreeMap<String, BTreeSet<String>>> = std::sync::Mutex::default();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let jobs: Vec<_> = work
        .iter()
        .flat_map(|(g, v, all)| all.iter().map(move |f| (g, v, f)))
        .collect();
    std::thread::scope(|sc| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get().min(8)) {
            sc.spawn(|| loop {
                let Some((guest, v, (path, field))) =
                    jobs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                else {
                    return;
                };
                for x in &odd {
                    let mut v = (*v).clone();
                    *at_mut(&mut v, path) = x.clone();
                    let text = v.pretty();
                    for (pct, extra) in &runs {
                        let extra: Vec<String> = extra.iter().map(ToString::to_string).collect();
                        let size = |_: &str, n: u64| (u128::from(n) * u128::from(*pct) / 100) as u64 / 4096 * 4096;
                        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            common::plan_onto(&text, &size, &extra).map(|p| p.code)
                        }));
                        if r.is_err() {
                            let why = PANIC.take().unwrap_or_default();
                            found.lock().unwrap().entry(why).or_default().insert(format!(
                                "{guest} {field} = {} {}",
                                x.compact(),
                                extra.join(" ")
                            ));
                        }
                    }
                }
            });
        }
    });
    std::panic::set_hook(shown);
    let found = found.into_inner().unwrap();
    eprintln!("{} fields of {} layouts", jobs.len(), guests.len());
    let text: String = found
        .iter()
        .map(|(at, by)| format!("{at}\n    {} times, such as {}\n", by.len(), by.first().unwrap()))
        .collect();
    assert!(found.is_empty(), "{text}");
}
