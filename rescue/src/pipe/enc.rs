//! bko-rescue's messages to the GUI, one JSON object each (docs/design/
//! ui.md, "bko-rescue-gui: the pipe protocol and the skin", "The
//! handshake", "Dialogs: what bko-rescue sends" and "bko-rescue's other
//! messages").
//!
//! A message's fields have the names and the order of ui.md's tables,
//! which for a dialog are its struct's own names; ui.rs says what each can
//! hold.  The comments here give only what the protocol adds, and the
//! fields that aren't sent because only plain mode uses them.
//!
//! A field that is None is sent as `null`.  Only a button's `n` and a
//! bye's `want` are left out instead.
//!
//! json.rs does the escaping.  A `Clean` has no controls, so it needs only
//! `\"`, `\\` and `\n`.
//!
//! `rescue/tests/pipe-samples.jsonl` has an example of every message; the
//! GUI's tests read it too.

use crate::bip39;
use crate::json::{Obj, Value};
use crate::text::Clean;
use crate::ui::{self, Act, Button, Chrome, Tick, INPUT_MAX};

use super::wire::OUT_MAX;

/// The protocol's version (`bko_rescue_ui`).  A new optional field keeps
/// it; a new message type, a new answer or a changed meaning bumps it.
pub const VERSION: u64 = 1;

fn text(c: &Clean) -> Value {
    Value::from(c.as_str())
}

fn text_or_null(c: &Option<Clean>) -> Value {
    c.as_ref().map_or(Value::Null, text)
}

/// An array of each item's value.
fn list<T>(items: &[T], value: impl Fn(&T) -> Value) -> Value {
    Value::Arr(items.iter().map(value).collect())
}

fn texts(lines: &[Clean]) -> Value {
    list(lines, text)
}

/// With `keys` null the GUI makes the key line itself.  `first` is sent,
/// but the GUI has no `L`, `C` or `P`.
fn chrome(c: &Chrome) -> Value {
    Obj::new()
        .set("screen", text(&c.screen))
        .set("title", text(&c.title))
        .set("keys", text_or_null(&c.keys))
        .set("first", c.first)
        .set("banner", text(&c.banner))
        .build()
}

/// `n` is there only for `other`: the GUI's `button` answer gives it back.
fn button(b: &Button) -> Value {
    // autorewritten
    let (act, n) = match b.act {
        Act::Ok => ("ok", None),
        Act::Back => ("back", None),
        Act::Shell => ("shell", None),
        Act::Other(n) => ("other", Some(n)),
    };
    Obj::new()
        .set("label", text(&b.label))
        .set("key", b.key.map(String::from))
        .set("act", act)
        .set_some("n", n)
        .build()
}

/// What every dialog starts with; its own fields come after.
fn dialog(kind: &str, id: u64, c: &Chrome, b: &[Button]) -> Obj {
    Obj::new()
        .set("type", kind)
        .set("id", id)
        .set("chrome", chrome(c))
        .set("buttons", list(b, button))
}

/// A message as it is sent: its object on one line, and the newline.
pub fn line(o: Obj) -> String {
    let mut l = o.build().compact();
    l.push('\n');
    l
}

/// `items` is `[[tag, description]]`.  Not sent: `plain_text`,
/// `plain_items`.
pub fn menu(id: u64, d: &ui::Menu) -> Obj {
    // autorewritten
    let items = list(&d.items, |(tag, description)| {
        Value::Arr(vec![text(tag), text(description)])
    });
    dialog("menu", id, &d.chrome, &d.buttons)
        .set("text", text(&d.text))
        .set("items", items)
        .set("start", d.start)
        .set("focus_button", d.focus_button)
        .set("after", text(&d.after))
        .set("notice", text_or_null(&d.notice))
}

/// `blocked` is `[[row, why]]`.  `live` (from `Ui::radio_live`) asks the
/// GUI to send `moved` for each row the focus moves to.  Not sent:
/// `plain_items`, `empty_takes`.
pub fn radio(id: u64, d: &ui::Radio, live: bool) -> Obj {
    // autorewritten
    let blocked = list(&d.blocked, |(row, why)| {
        Value::Arr(vec![Value::from(*row), text(why)])
    });
    dialog("radio", id, &d.chrome, &d.buttons)
        .set("text", text(&d.text))
        .set("items", texts(&d.items))
        .set("chosen", d.chosen)
        .set("none", text(&d.none))
        .set("after", text(&d.after))
        .set("try_it", text_or_null(&d.try_it))
        .set("blocked", blocked)
        .set("live", live)
}

pub fn choose(id: u64, d: &ui::Choose) -> Obj {
    // autorewritten
    dialog("choose", id, &d.chrome, &d.buttons)
        .set("text", text(&d.text))
        .set("items", texts(&d.items))
        .set("chosen", d.chosen)
        .set("none", text(&d.none))
        .set("between", text(&d.between))
        .set("value", d.value.as_str())
        .set("focus_field", d.focus_field)
        .set("after", text(&d.after))
}

/// `max` is the limit the answer is held to, so never over INPUT_MAX;
/// `label` is null or `[words, cells]`.
pub fn input(id: u64, d: &ui::Input) -> Obj {
    // autorewritten
    let label = d
        .label
        .as_ref()
        .map(|(words, cells)| Value::Arr(vec![text(words), Value::from(*cells)]));
    dialog("input", id, &d.chrome, &d.buttons)
        .set("text", text(&d.text))
        .set("value", d.value.as_str())
        .set("max", d.max.min(INPUT_MAX))
        .set("label", label)
        .set("after", text(&d.after))
        .set("notice", text_or_null(&d.notice))
}

pub fn password(id: u64, d: &ui::Password) -> Obj {
    dialog("password", id, &d.chrome, &d.buttons)
        .set("text", text(&d.text))
        .set("after", text(&d.after))
}

/// With BIP39's list and numbers, so the GUI can complete a word itself.
/// Not sent: `plain`.
pub fn words(id: u64, d: &ui::Words) -> Obj {
    dialog("words", id, &d.chrome, &d.buttons)
        .set("text", text(&d.text))
        .set("after", text(&d.after))
        .set("count", bip39::COUNT)
        .set("unique", bip39::UNIQUE)
        .set("word_max", bip39::WORD_MAX)
        .set("list", bip39::list().to_vec())
}

pub fn passphrase(id: u64, d: &ui::Passphrase) -> Obj {
    dialog("passphrase", id, &d.chrome, &d.buttons)
        .set("text", text(&d.text))
        .set("labels", texts(&d.labels))
        .set("after", text(&d.after))
        .set("notice", text_or_null(&d.notice))
}

/// For `Ui::yes_no`.  `buttons` has only those after Yes and No.
pub fn question(id: u64, d: &ui::Question) -> Obj {
    dialog("question", id, &d.chrome, &d.buttons)
        .set("text", text(&d.text))
        .set("yes", text(&d.yes))
        .set("no", text(&d.no))
        .set("no_first", d.no_first)
        .set("esc_no", d.esc_no)
}

pub fn message(id: u64, d: &ui::Message) -> Obj {
    dialog("message", id, &d.chrome, &d.buttons)
        .set("text", text(&d.text))
        .set("focus", d.focus)
        .set("esc_back", d.esc_back)
}

/// `hidden` has the form of `buttons`.  The gauge itself comes in ticks
/// with this `id`.
pub fn progress(id: u64, d: &ui::Progress) -> Obj {
    dialog("progress", id, &d.chrome, &d.buttons)
        .set("text", text(&d.text))
        .set("after", text(&d.after))
        .set("hidden", list(&d.hidden, button))
}

/// `typed` is what the rows' fields start with, one string a row.  The
/// GUI gets `expect` to tick a row that matches; it is on the screen in
/// the row's `text` already.  Not sent: `plain`, and each row's `ask` and
/// `confirmed`.
pub fn review(id: u64, d: &ui::Review, typed: &[String]) -> Obj {
    // autorewritten
    let rows = list(&d.rows, |r| {
        Obj::new()
            .set("text", text(&r.text))
            .set("expect", r.expect.as_str())
            .set("width", r.width)
            .set("wrong", text(&r.wrong))
            .build()
    });
    dialog("review", id, &d.chrome, &d.buttons)
        .set("text", text(&d.text))
        .set("rows", rows)
        .set("after", text(&d.after))
        .set("blocked", text_or_null(&d.blocked))
        .set("notice", text_or_null(&d.notice))
        .set("typed", typed.to_vec())
}

pub fn cycle(id: u64, d: &ui::Cycle) -> Obj {
    // autorewritten
    let rows = list(&d.rows, |r| {
        Obj::new()
            .set("label", text(&r.label))
            .set("choices", texts(&r.choices))
            .set("start", r.start)
            .set("note", text(&r.note))
            .build()
    });
    dialog("cycle", id, &d.chrome, &d.buttons)
        .set("text", text(&d.text))
        .set("rows", rows)
        .set("after", text(&d.after))
        .set("as_was", text(&d.as_was))
        .set("changed", text(&d.changed))
        .set("cant", text(&d.cant))
}

/// The bytes a cut view keeps free for its note, which takes at most 65:
/// 43 of words, 20 of a count and two quotes.
const NOTE_ROOM: usize = 256;

/// Only a view (the log) comes near OUT_MAX.  One that would pass it keeps
/// its last lines that fit, after a note of how many were left out.  The
/// note is sent even when the chrome and the buttons leave no room for it:
/// only then is the message over OUT_MAX.
pub fn view(id: u64, d: &ui::TextView) -> Obj {
    // autorewritten
    let view_of =
        |lines: &[Clean]| dialog("view", id, &d.chrome, &d.buttons).set("lines", texts(lines));
    let size = |lines: &[Clean]| line(view_of(lines)).len();
    if size(&d.lines) <= OUT_MAX {
        return view_of(&d.lines);
    }
    let mut room = OUT_MAX.saturating_sub(size(&[]) + NOTE_ROOM);
    // The first line kept, so also how many are left out.
    let mut first = d.lines.len();
    for l in d.lines.iter().rev() {
        // Escaped and in its quotes, and the comma before it.
        let bytes = text(l).compact().len() + 1;
        if bytes > room {
            break;
        }
        room -= bytes;
        first -= 1;
    }
    let note = format!("({first} earlier lines left out: too many to send)");
    let mut lines = vec![Clean::ours(&note)];
    lines.extend_from_slice(&d.lines[first..]);
    view_of(&lines)
}

/// The first message, before any dialog.
pub fn hello(dry_run: bool, version: &str, os: &str) -> Obj {
    Obj::new()
        .set("bko_rescue_ui", VERSION)
        .set("type", "hello")
        .set("program", "bko-rescue")
        .set("version", version)
        .set("dry_run", dry_run)
        .set("os", os)
}

/// What progress dialog `id` shows now: `text` null keeps the text shown,
/// `pct` null is no bar.
pub fn tick(id: u64, new_text: Option<&Clean>, pct: Option<u8>, line: &Clean) -> Obj {
    Obj::new()
        .set("type", "tick")
        .set("id", id)
        .set("text", new_text.map(text))
        .set("pct", pct)
        .set("line", text(line))
}

/// The last tick: progress dialog `id` has ended.
pub fn tick_done(id: u64) -> Obj {
    Obj::new()
        .set("type", "tick")
        .set("id", id)
        .set("done", true)
}

/// A `Tick` as its message, for the tests: `Pipe` skips a tick that says
/// nothing new, so it calls the two above itself.  `next_ms` isn't sent.
pub fn tick_of(id: u64, t: &Tick) -> Obj {
    match t {
        Tick::At {
            text, pct, line, ..
        } => tick(id, text.as_ref(), *pct, line),
        Tick::Done => tick_done(id),
    }
}

/// An answer that a person can give, but that dialog `id` doesn't take:
/// `notice` says why, and the dialog stays.
pub fn refused(id: u64, notice: &Clean) -> Obj {
    Obj::new()
        .set("type", "refused")
        .set("id", id)
        .set("notice", text(notice))
}

/// An answer to dialog `id` (or null) that no person could have given, so
/// the GUI's own fault.  `why` says what is wrong with it, never what it
/// held: that may be a secret.
pub fn error(id: Option<u64>, why: &str) -> Obj {
    Obj::new()
        .set("type", "error")
        .set("id", id)
        .set("why", why)
}

/// The app asked for a shell.  It takes an id and an answer, as a dialog
/// does.
pub fn shell(id: u64) -> Obj {
    Obj::new().set("type", "shell").set("id", id)
}

/// The last message; `code` is the exit status.  `why` is `done`, `quit`,
/// `signal`, `faults`, or `version`, which alone has `want`: the version
/// this side speaks.
pub fn bye(why: &str, code: i32) -> Obj {
    let want = (why == "version").then_some(VERSION);
    Obj::new()
        .set("type", "bye")
        .set("why", why)
        .set("code", code)
        .set_some("want", want)
}
