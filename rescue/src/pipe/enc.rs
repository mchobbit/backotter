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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{Choose, Cycle, CycleRow, Input, Menu, Message, Passphrase, Password};
    use crate::ui::{Progress, Question, Radio, Review, SerialRow, TextView, Words};

    fn o(s: &str) -> Clean {
        Clean::ours(s)
    }

    fn c() -> Chrome {
        Chrome::ours("S", "T")
    }

    /// `text` with what most dialogs share written out: CHROME (`c()`'s),
    /// and the buttons OK, BACK and CLOSE.
    fn full(text: &str) -> String {
        let chrome = r#"{"screen":"S","title":"T","keys":null,"first":false,"banner":""}"#;
        text.replace("CHROME", &format!(r#""chrome":{chrome}"#))
            .replace("OK", r#"{"label":"OK","key":null,"act":"ok"}"#)
            .replace("BACK", r#"{"label":"Back","key":null,"act":"back"}"#)
            .replace("CLOSE", r#"{"label":"Close","key":null,"act":"ok"}"#)
    }

    /// Each message is sent as its line of `lines` and a newline.
    fn check(messages: Vec<Obj>, lines: &str) {
        let lines: Vec<&str> = lines.trim().lines().collect();
        assert_eq!(messages.len(), lines.len());
        for (message, want) in messages.into_iter().zip(lines) {
            assert_eq!(line(message), full(want.trim()) + "\n");
        }
    }

    #[test]
    fn the_chrome_and_the_buttons() {
        let mut m = Message::new(c().first(), o("a \"b\" \\ é\nc"));
        m.chrome.keys = Some(o("Enter: go on"));
        m.chrome.banner = o("DRY RUN");
        let quote = Button::new("Quote", Some('"'), Act::Back);
        m.buttons = vec![Button::shell(), Button::other("Log", None, 0), quote];
        check(
            vec![message(u64::MAX, &m)],
            r#"{"type":"message","id":18446744073709551615,"chrome":{"screen":"S","title":"T","keys":"Enter: go on","first":true,"banner":"DRY RUN"},"buttons":[{"label":"Shell","key":"s","act":"shell"},{"label":"Log","key":null,"act":"other","n":0},{"label":"Quote","key":"\"","act":"back"}],"text":"a \"b\" \\ é\nc","focus":0,"esc_back":false}"#,
        );
    }

    /// Dialogs as `new` makes them, and with every field set: what isn't
    /// there is sent too, as null, "" or [].
    #[test]
    fn dialogs_bare_and_with_every_field() {
        let items = vec![(o("a\nb"), o("d")), (o("e"), o("f"))];
        let mut actions = Menu::new(c(), o("t"), items);
        (actions.start, actions.focus_button) = (1, Some(3));
        (actions.after, actions.notice) = (o("aft"), Some(o("not")));
        let mut pick = Radio::new(c(), o("t"), vec![o("a"), o("b")], Some(1));
        (pick.none, pick.after, pick.try_it) = (o("no"), o("aft"), Some(o("try")));
        pick.blocked = vec![(0, o("why")), (7, o("too"))];
        let mut either = Choose::new(c(), o("t"), vec![o("a"), o("b")], Some(1));
        (either.none, either.between, either.after) = (o("no"), o("btw"), o("aft"));
        (either.value, either.focus_field) = (r#"C:\"x""#.to_string(), true);
        let mut wide = Input::new(c(), o("t"));
        wide.max = 257;
        let mut field = Input::new(c(), o("t"));
        (field.value, field.max, field.after) = ("vé\t".to_string(), 255, o("aft"));
        (field.label, field.notice) = (Some((o("lab"), 5)), Some(o("not")));
        let mut secret = Password::new(c(), o("t"));
        secret.after = o("aft");
        let mut secrets = Passphrase::new(c(), o("t"), vec![o("a"), o("b")]);
        (secrets.after, secrets.notice) = (o("aft"), Some(o("not")));
        let mut ask = Question::new(c(), o("t"));
        (ask.yes, ask.no, ask.no_first) = (o("Y"), o("N"), true);
        (ask.esc_no, ask.buttons) = (true, vec![Button::back()]);
        let mut say = Message::new(c(), o("t"));
        (say.focus, say.esc_back) = (2, true);
        let mut gauge = Progress::new(c(), o("t"));
        (gauge.after, gauge.buttons) = (o("aft"), vec![Button::ok()]);
        gauge.hidden = vec![Button::other("Log", Some('l'), 7)];

        check(
            vec![
                menu(1, &Menu::new(c(), o("t"), vec![])),
                menu(2, &actions),
                radio(3, &Radio::new(c(), o("t"), vec![], None), false),
                radio(4, &pick, true),
                choose(5, &Choose::new(c(), o("t"), vec![], None)),
                choose(6, &either),
                input(7, &wide),
                input(8, &field),
                password(9, &secret),
                passphrase(10, &Passphrase::new(c(), o("t"), vec![])),
                passphrase(11, &secrets),
                question(12, &Question::new(c(), o("t"))),
                question(13, &ask),
                message(14, &say),
                progress(15, &gauge),
            ],
            r#"
            {"type":"menu","id":1,CHROME,"buttons":[OK,BACK],"text":"t","items":[],"start":0,"focus_button":null,"after":"","notice":null}
            {"type":"menu","id":2,CHROME,"buttons":[OK,BACK],"text":"t","items":[["a\nb","d"],["e","f"]],"start":1,"focus_button":3,"after":"aft","notice":"not"}
            {"type":"radio","id":3,CHROME,"buttons":[OK,BACK],"text":"t","items":[],"chosen":null,"none":"Pick one first: move to it with the arrows.","after":"","try_it":null,"blocked":[],"live":false}
            {"type":"radio","id":4,CHROME,"buttons":[OK,BACK],"text":"t","items":["a","b"],"chosen":1,"none":"no","after":"aft","try_it":"try","blocked":[[0,"why"],[7,"too"]],"live":true}
            {"type":"choose","id":5,CHROME,"buttons":[OK,BACK],"text":"t","items":[],"chosen":null,"none":"Pick one first: move to it with the arrows.","between":"","value":"","focus_field":false,"after":""}
            {"type":"choose","id":6,CHROME,"buttons":[OK,BACK],"text":"t","items":["a","b"],"chosen":1,"none":"no","between":"btw","value":"C:\\\"x\"","focus_field":true,"after":"aft"}
            {"type":"input","id":7,CHROME,"buttons":[OK,BACK],"text":"t","value":"","max":256,"label":null,"after":"","notice":null}
            {"type":"input","id":8,CHROME,"buttons":[OK,BACK],"text":"t","value":"vé\t","max":255,"label":["lab",5],"after":"aft","notice":"not"}
            {"type":"password","id":9,CHROME,"buttons":[OK,BACK],"text":"t","after":"aft"}
            {"type":"passphrase","id":10,CHROME,"buttons":[OK,BACK],"text":"t","labels":[],"after":"","notice":null}
            {"type":"passphrase","id":11,CHROME,"buttons":[OK,BACK],"text":"t","labels":["a","b"],"after":"aft","notice":"not"}
            {"type":"question","id":12,CHROME,"buttons":[],"text":"t","yes":"Yes","no":"No","no_first":false,"esc_no":false}
            {"type":"question","id":13,CHROME,"buttons":[BACK],"text":"t","yes":"Y","no":"N","no_first":true,"esc_no":true}
            {"type":"message","id":14,CHROME,"buttons":[OK],"text":"t","focus":2,"esc_back":true}
            {"type":"progress","id":15,CHROME,"buttons":[OK],"text":"t","after":"aft","hidden":[{"label":"Log","key":"l","act":"other","n":7}]}
            "#,
        );
    }

    #[test]
    fn review_and_cycle() {
        let disk = SerialRow {
            text: o("sda"),
            expect: "F3A9C1".to_string(),
            width: 8,
            ask: o("plain"),
            wrong: o("bad"),
            confirmed: o("plain"),
        };
        let other_disk = SerialRow {
            text: o("sdb"),
            expect: "77".to_string(),
            ..disk.clone()
        };
        let mut disks = Review {
            chrome: c(),
            text: o("t"),
            rows: vec![disk, other_disk],
            after: o("aft"),
            blocked: Some(o("blk")),
            notice: None,
            plain: o("plain"),
            buttons: vec![Button::back()],
        };
        let blocked = review(1, &disks, &["f3".to_string(), "\"".to_string()]);
        (disks.rows, disks.blocked, disks.notice) = (vec![], None, Some(o("not")));
        let types = CycleRow {
            label: o("lab"),
            choices: vec![o("ext4"), o("xfs")],
            start: 1,
            note: o("not"),
        };
        let no_types = CycleRow {
            label: o("two"),
            choices: vec![],
            start: 0,
            note: o(""),
        };
        let filesystems = Cycle {
            chrome: c(),
            text: o("t"),
            rows: vec![types, no_types],
            after: o("aft"),
            as_was: o("was"),
            changed: o("chg"),
            cant: o("cnt"),
            buttons: vec![Button::ok()],
        };
        check(
            vec![blocked, review(2, &disks, &[]), cycle(3, &filesystems)],
            r#"
            {"type":"review","id":1,CHROME,"buttons":[BACK],"text":"t","rows":[{"text":"sda","expect":"F3A9C1","width":8,"wrong":"bad"},{"text":"sdb","expect":"77","width":8,"wrong":"bad"}],"after":"aft","blocked":"blk","notice":null,"typed":["f3","\""]}
            {"type":"review","id":2,CHROME,"buttons":[BACK],"text":"t","rows":[],"after":"aft","blocked":null,"notice":"not","typed":[]}
            {"type":"cycle","id":3,CHROME,"buttons":[OK],"text":"t","rows":[{"label":"lab","choices":["ext4","xfs"],"start":1,"note":"not"},{"label":"two","choices":[],"start":0,"note":""}],"after":"aft","as_was":"was","changed":"chg","cant":"cnt"}
            "#,
        );
    }

    #[test]
    fn words_come_with_the_whole_list() {
        let mut d = Words::new(c(), o("t"), o("plain"));
        d.after = o("aft");
        let text = line(words(1, &d));
        let start = r#"{"type":"words","id":1,CHROME,"buttons":[OK,BACK],"text":"t","after":"aft","count":12,"unique":4,"word_max":8,"list":["abandon","ability","#;
        let list = text.strip_prefix(&full(start)).expect(&text);
        assert!(list.ends_with(",\"zone\",\"zoo\"]}\n"), "{list}");
        assert_eq!(list.split(',').count(), 2046);
    }

    #[test]
    fn what_is_no_dialog() {
        let at = Tick::At {
            text: Some(o("t")),
            pct: Some(0),
            line: o("l"),
            next_ms: 9,
        };
        check(
            vec![
                hello(false, "1.2", "illumos"),
                hello(true, "", ""),
                tick(1, None, None, &o("")),
                tick_of(2, &at),
                tick_of(3, &Tick::Done),
                refused(4, &o("no")),
                error(Some(0), "too long"),
                error(None, "not json"),
                shell(5),
                bye("signal", 143),
                bye("version", 3),
            ],
            r#"
            {"bko_rescue_ui":1,"type":"hello","program":"bko-rescue","version":"1.2","dry_run":false,"os":"illumos"}
            {"bko_rescue_ui":1,"type":"hello","program":"bko-rescue","version":"","dry_run":true,"os":""}
            {"type":"tick","id":1,"text":null,"pct":null,"line":""}
            {"type":"tick","id":2,"text":"t","pct":0,"line":"l"}
            {"type":"tick","id":3,"done":true}
            {"type":"refused","id":4,"notice":"no"}
            {"type":"error","id":0,"why":"too long"}
            {"type":"error","id":null,"why":"not json"}
            {"type":"shell","id":5}
            {"type":"bye","why":"signal","code":143}
            {"type":"bye","why":"version","code":3,"want":1}
            "#,
        );
    }

    /// Checks that a view of `lines` is sent with the lines `kept`, written
    /// as JSON.  Returns the message's length.
    fn view_keeps(title: &str, lines: &[&str], kept: &[&str]) -> usize {
        let lines = lines.iter().map(|l| o(l)).collect();
        let got = line(view(1, &TextView::new(Chrome::ours("S", title), lines)));
        let start = full(r#"{"type":"view","id":1,CHROME,"buttons":[CLOSE],"lines":["#);
        let start = start.replace(r#""T""#, &format!(r#""{title}""#));
        let want = start + &kept.join(",") + "]}\n";
        // Not assert_eq: it would print both.
        assert!(got == want, "{} bytes, not {}", got.len(), want.len());
        got.len()
    }

    #[test]
    fn a_view_is_cut_past_out_max() {
        assert_eq!(OUT_MAX, 4 * 1024 * 1024);
        let keeps = |lines: &[&str], kept: &[&str]| view_keeps("T", lines, kept);
        let left = |n| format!(r#""({n} earlier lines left out: too many to send)""#);
        let quoted = |s: &str| format!(r#""{s}""#);
        let x = "x".repeat(OUT_MAX);
        // What the lines can take, their quotes and commas counted: all of
        // them, and those kept after a cut.
        let all = OUT_MAX - keeps(&[], &[]);
        let cut = all - 256;

        // One line: whole at the limit, or not at all.
        let fits = &x[..all - 2];
        assert_eq!(keeps(&[fits], &[&quoted(fits)]), OUT_MAX);
        keeps(&[&x[..all - 1]], &[&left(1)]);

        // A newline takes two bytes, the comma between lines one.
        let fits = &x[..all - 7];
        assert_eq!(keeps(&[fits, "\n"], &[&quoted(fits), r#""\n""#]), OUT_MAX);
        keeps(&[&x[..all - 6], "\n"], &[&left(1), r#""\n""#]);

        // After a cut: the last lines, up to the first that doesn't fit,
        // though the ones before it would.
        let (some, fits) = (&x[..300], &x[..cut - 8]);
        keeps(&[some, fits, "\\"], &[&left(1), &quoted(fits), r#""\\""#]);
        keeps(&["a", some, &x[..cut - 7], "\\"], &[&left(3), r#""\\""#]);
        // Bytes count, not characters.
        keeps(&[some, fits, "é"], &[&left(1), &quoted(fits), r#""é""#]);
        keeps(&["a", some, &x[..cut - 7], "é"], &[&left(3), r#""é""#]);

        // Even where the title alone is too much, the note is sent.
        assert!(view_keeps(&x, &["a"], &[&left(1)]) > OUT_MAX);
    }
}
