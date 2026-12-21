//! bko-rescue's messages to the GUI, one JSON object each (docs/design/
//! ui.md, "bko-rescue-gui: the pipe protocol and the skin", "Dialogs:
//! what bko-rescue sends" and "bko-rescue's other messages").  Every
//! dialog has `type`, `id`, `chrome` and `buttons`, then its struct's
//! fields by their names; plain mode's fields are never sent.  json.rs
//! writes them: a `Clean` has no controls, so its only escapes are `\"`,
//! `\\` and `\n`.

use crate::bip39;
use crate::json::{Obj, Value};
use crate::text::Clean;
use crate::ui::{self, Act, Button, Chrome, Tick, INPUT_MAX};

use super::wire::OUT_MAX;

/// The protocol's version (`bko_rescue_ui`).
pub const VERSION: u64 = 1;

fn s(c: &Clean) -> Value {
    Value::Str(c.as_str().to_string())
}

fn opt(c: &Option<Clean>) -> Value {
    c.as_ref().map_or(Value::Null, s)
}

fn strs(v: &[Clean]) -> Value {
    Value::Arr(v.iter().map(s).collect())
}

fn chrome(c: &Chrome) -> Value {
    Obj::new()
        .set("screen", s(&c.screen))
        .set("title", s(&c.title))
        .set("keys", opt(&c.keys))
        .set("first", c.first)
        .set("banner", s(&c.banner))
        .build()
}

fn act(a: Act) -> &'static str {
    match a {
        Act::Ok => "ok",
        Act::Back => "back",
        Act::Shell => "shell",
        Act::Other(_) => "other",
    }
}

fn buttons(b: &[Button]) -> Value {
    Value::Arr(
        b.iter()
            .map(|b| {
                let mut o = Obj::new().set("label", s(&b.label)).set("key", b.key.map(|k| k.to_string())).set("act", act(b.act));
                if let Act::Other(n) = b.act {
                    o.put("n", n);
                }
                o.build()
            })
            .collect(),
    )
}

fn dialog(kind: &str, id: u64, c: &Chrome, b: &[Button]) -> Obj {
    Obj::new().set("type", kind).set("id", id).set("chrome", chrome(c)).set("buttons", buttons(b))
}

/// One line: the object and its newline.
pub fn line(o: Obj) -> String {
    let mut l = o.build().compact();
    l.push('\n');
    l
}

pub fn hello(dry_run: bool, version: &str, os: &str) -> Obj {
    Obj::new()
        .set("bko_rescue_ui", VERSION)
        .set("type", "hello")
        .set("program", "bko-rescue")
        .set("version", version)
        .set("dry_run", dry_run)
        .set("os", os)
}

pub fn menu(id: u64, d: &ui::Menu) -> Obj {
    let items: Vec<Value> = d.items.iter().map(|(t, x)| Value::Arr(vec![s(t), s(x)])).collect();
    dialog("menu", id, &d.chrome, &d.buttons)
        .set("text", s(&d.text))
        .set("items", Value::Arr(items))
        .set("start", d.start)
        .set("focus_button", d.focus_button)
        .set("after", s(&d.after))
        .set("notice", opt(&d.notice))
}

pub fn radio(id: u64, d: &ui::Radio, live: bool) -> Obj {
    let blocked: Vec<Value> = d.blocked.iter().map(|(i, why)| Value::Arr(vec![Value::from(*i), s(why)])).collect();
    dialog("radio", id, &d.chrome, &d.buttons)
        .set("text", s(&d.text))
        .set("items", strs(&d.items))
        .set("chosen", d.chosen)
        .set("none", s(&d.none))
        .set("after", s(&d.after))
        .set("try_it", opt(&d.try_it))
        .set("blocked", Value::Arr(blocked))
        .set("live", live)
}

pub fn choose(id: u64, d: &ui::Choose) -> Obj {
    dialog("choose", id, &d.chrome, &d.buttons)
        .set("text", s(&d.text))
        .set("items", strs(&d.items))
        .set("chosen", d.chosen)
        .set("none", s(&d.none))
        .set("between", s(&d.between))
        .set("value", d.value.as_str())
        .set("focus_field", d.focus_field)
        .set("after", s(&d.after))
}

pub fn input(id: u64, d: &ui::Input) -> Obj {
    let label = d.label.as_ref().map_or(Value::Null, |(w, n)| Value::Arr(vec![s(w), Value::from(*n)]));
    dialog("input", id, &d.chrome, &d.buttons)
        .set("text", s(&d.text))
        .set("value", d.value.as_str())
        .set("max", d.max.min(INPUT_MAX))
        .set("label", label)
        .set("after", s(&d.after))
        .set("notice", opt(&d.notice))
}

pub fn password(id: u64, d: &ui::Password) -> Obj {
    dialog("password", id, &d.chrome, &d.buttons).set("text", s(&d.text)).set("after", s(&d.after))
}

pub fn words(id: u64, d: &ui::Words) -> Obj {
    dialog("words", id, &d.chrome, &d.buttons)
        .set("text", s(&d.text))
        .set("after", s(&d.after))
        .set("count", bip39::COUNT)
        .set("unique", bip39::UNIQUE)
        .set("word_max", bip39::WORD_MAX)
        .set("list", Value::Arr(bip39::list().iter().map(|w| Value::from(*w)).collect()))
}

pub fn passphrase(id: u64, d: &ui::Passphrase) -> Obj {
    dialog("passphrase", id, &d.chrome, &d.buttons)
        .set("text", s(&d.text))
        .set("labels", strs(&d.labels))
        .set("after", s(&d.after))
        .set("notice", opt(&d.notice))
}

pub fn question(id: u64, d: &ui::Question) -> Obj {
    dialog("question", id, &d.chrome, &d.buttons)
        .set("text", s(&d.text))
        .set("yes", s(&d.yes))
        .set("no", s(&d.no))
        .set("no_first", d.no_first)
        .set("esc_no", d.esc_no)
}

pub fn message(id: u64, d: &ui::Message) -> Obj {
    dialog("message", id, &d.chrome, &d.buttons).set("text", s(&d.text)).set("focus", d.focus).set("esc_back", d.esc_back)
}

/// A view's lines; when the line would pass OUT_MAX, its last lines that
/// fit, after a first line saying how many were left out.
pub fn view(id: u64, d: &ui::TextView) -> Obj {
    let all = dialog("view", id, &d.chrome, &d.buttons).set("lines", strs(&d.lines));
    if line(all.clone()).len() <= OUT_MAX {
        return all;
    }
    // Room for the note line and the rest of the object, generously.
    let base = line(dialog("view", id, &d.chrome, &d.buttons).set("lines", Value::Arr(Vec::new()))).len() + 256;
    let mut room = OUT_MAX.saturating_sub(base);
    let mut keep = 0;
    for l in d.lines.iter().rev() {
        let mut e = String::new();
        crate::json::escape(l.as_str(), &mut e);
        let n = e.len() + 1;
        if n > room {
            break;
        }
        room -= n;
        keep += 1;
    }
    let left = d.lines.len() - keep;
    let mut lines = vec![Clean::ours(&format!("({left} earlier lines left out: too many to send)"))];
    lines.extend(d.lines[left..].iter().cloned());
    dialog("view", id, &d.chrome, &d.buttons).set("lines", strs(&lines))
}

pub fn progress(id: u64, d: &ui::Progress) -> Obj {
    dialog("progress", id, &d.chrome, &d.buttons).set("text", s(&d.text)).set("after", s(&d.after)).set("hidden", buttons(&d.hidden))
}

pub fn review(id: u64, d: &ui::Review, typed: &[String]) -> Obj {
    let rows: Vec<Value> = d
        .rows
        .iter()
        .map(|r| Obj::new().set("text", s(&r.text)).set("expect", r.expect.as_str()).set("width", r.width).set("wrong", s(&r.wrong)).build())
        .collect();
    dialog("review", id, &d.chrome, &d.buttons)
        .set("text", s(&d.text))
        .set("rows", Value::Arr(rows))
        .set("after", s(&d.after))
        .set("blocked", opt(&d.blocked))
        .set("notice", opt(&d.notice))
        .set("typed", Value::Arr(typed.iter().map(Value::from).collect()))
}

pub fn cycle(id: u64, d: &ui::Cycle) -> Obj {
    let rows: Vec<Value> = d
        .rows
        .iter()
        .map(|r| Obj::new().set("label", s(&r.label)).set("choices", strs(&r.choices)).set("start", r.start).set("note", s(&r.note)).build())
        .collect();
    dialog("cycle", id, &d.chrome, &d.buttons)
        .set("text", s(&d.text))
        .set("rows", Value::Arr(rows))
        .set("after", s(&d.after))
        .set("as_was", s(&d.as_was))
        .set("changed", s(&d.changed))
        .set("cant", s(&d.cant))
}

/// A tick: `text` None keeps the shown text.
pub fn tick(id: u64, text: Option<&Clean>, pct: Option<u8>, line: &Clean) -> Obj {
    Obj::new()
        .set("type", "tick")
        .set("id", id)
        .set("text", text.map_or(Value::Null, s))
        .set("pct", pct)
        .set("line", s(line))
}

pub fn tick_done(id: u64) -> Obj {
    Obj::new().set("type", "tick").set("id", id).set("done", true)
}

/// A `Tick::At` as a tick, for the golden.
pub fn tick_of(id: u64, t: &Tick) -> Obj {
    match t {
        Tick::At { text, pct, line, .. } => tick(id, text.as_ref(), *pct, line),
        Tick::Done => tick_done(id),
    }
}

pub fn refused(id: u64, notice: &Clean) -> Obj {
    Obj::new().set("type", "refused").set("id", id).set("notice", s(notice))
}

pub fn error(id: Option<u64>, why: &str) -> Obj {
    Obj::new().set("type", "error").set("id", id).set("why", why)
}

pub fn shell(id: u64) -> Obj {
    Obj::new().set("type", "shell").set("id", id)
}

pub fn bye(why: &str, code: i32) -> Obj {
    let o = Obj::new().set("type", "bye").set("why", why).set("code", code);
    if why == "version" {
        o.set("want", VERSION)
    } else {
        o
    }
}
