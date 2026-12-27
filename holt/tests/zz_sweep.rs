//! Not for the repository: every number of the corpus' storage sections made huge or 0; panics listed.
mod common;
use bko_holt::json::{self, Value};
use std::collections::{BTreeMap, BTreeSet};
fn walk(v: &Value, key: String, path: &mut Vec<String>, out: &mut Vec<(String, Vec<String>)>) {
    match v {
        Value::Obj(kv) => {
            let ty = v.get("type").and_then(Value::as_str).unwrap_or("");
            for (k, x) in kv {
                path.push(k.clone());
                walk(x, format!("{key}/{ty}.{k}"), path, out);
                path.pop();
            }
        }
        Value::Arr(a) => for (i, x) in a.iter().enumerate() {
            path.push(i.to_string());
            walk(x, format!("{key}[]"), path, out);
            path.pop();
        },
        Value::UInt(_) | Value::Int(_) => out.push((key, path.clone())),
        _ => {}
    }
}
fn set(v: &mut Value, p: &[String], x: u64) {
    let Some((h, t)) = p.split_first() else { *v = Value::from(x); return };
    match v {
        Value::Obj(kv) => set(&mut kv.iter_mut().find(|(k, _)| k == h).unwrap().1, t, x),
        Value::Arr(a) => set(&mut a[h.parse::<usize>().unwrap()], t, x),
        _ => unreachable!(),
    }
}
#[test]
fn sweep() {
    thread_local!(static LOC: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) });
    std::panic::set_hook(Box::new(|i| LOC.with(|l| *l.borrow_mut() = format!("{} {}", i.location().unwrap(), i.payload().downcast_ref::<String>().cloned().or_else(|| i.payload().downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default()))));
    let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let mut dirs: Vec<_> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path().join("src.json")).filter(|p| p.exists()).collect();
    dirs.sort();
    let mut seen = BTreeSet::new();
    let mut work = Vec::new();
    let mut bad: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let (mut runs, mut codes) = (0u64, BTreeMap::new());
    for f in dirs {
        let v = json::parse(&std::fs::read_to_string(&f).unwrap()).unwrap();
        let mut nums = Vec::new();
        walk(v.get("storage").unwrap(), String::new(), &mut vec!["storage".into()], &mut nums);
        for (key, path) in nums {
            if seen.insert(key.clone()) { work.push((f.clone(), key, path)); }
        }
    }
    let n = work.len();
    let work = std::sync::Mutex::new(work);
    let (bad, runs, codes) = (std::sync::Mutex::new(&mut bad), std::sync::Mutex::new(&mut runs), std::sync::Mutex::new(&mut codes));
    std::thread::scope(|sc| for _ in 0..6 { sc.spawn(|| loop {
        let Some((f, key, path)) = work.lock().unwrap().pop() else { return };
        let v = json::parse(&std::fs::read_to_string(&f).unwrap()).unwrap();
        for x in [u64::MAX, u64::MAX / 2, 1 << 55, 1 << 52, 0] {
            let mut w = v.clone();
            set(&mut w, &path, x);
            let text = w.compact();
            for (how, grow, less, extra) in [("same", 0u64, 0u64, vec![]), ("bigger", 1u64 << 30, 0, vec!["--json".to_string()]), ("smaller", 0, 1u64 << 28, vec!["--json".to_string()])] {
                **runs.lock().unwrap() += 1;
                let r = std::panic::catch_unwind(|| common::plan_onto(&text, &|_, s| s.saturating_add(grow).saturating_sub(less), &extra).map(|p| p.code));
                match r {
                    Ok(Ok(c)) => *codes.lock().unwrap().entry(c).or_insert(0u64) += 1,
                    Ok(Err(_)) => *codes.lock().unwrap().entry(255).or_insert(0) += 1,
                    Err(_) => {
                        let l = LOC.with(|l| l.borrow().clone());
                        let w = format!("{key}={x} {how} {}", f.parent().unwrap().file_name().unwrap().to_string_lossy());
                        let mut b = bad.lock().unwrap();
                        if !b.contains_key(&l) { eprintln!("SWEEP-NEW {l} {w}"); }
                        b.entry(l).or_default().insert(w);
                    }
                }
            }
        }
    }); });
    let _ = n;
    let bad = bad.into_inner().unwrap();
    let (runs, codes) = (runs.into_inner().unwrap(), codes.into_inner().unwrap());
    eprintln!("SWEEP {} keys {runs} runs, exits {codes:?}, {} panic places", seen.len(), bad.len());
    for (l, w) in bad.iter() { eprintln!("SWEEP {l}: {} e.g. {:?}", w.len(), w.iter().take(4).collect::<Vec<_>>()); }
}
