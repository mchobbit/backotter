//! The menu and the radio list: rows in their own frame (66 columns of
//! text), scrolling with the focus, with `^ more above` and `v more
//! below` as the first or last row only when there is more that way.
//!
//! In the radio list the choice follows the focus: the focused row is
//! the one marked `(*)`, so the row seen is always the row chosen
//! (rescue-screens.md, "Conventions").  Space does nothing.  A menu's
//! row with the focus is the one Enter picks; when the focus is on the
//! buttons it stays in bold.
//!
//! An item may take several rows (a newline in it): the Disks screens'
//! old disks and candidates.  It scrolls whole, and the focus marks all
//! its rows; a radio list's `(*)` is on its first, the rest indented.

use crate::screen::{Canvas, DIALOG};
use crate::term::keys::Key;
use crate::text::Clean;

use super::{NOTE, TEXT_COL};

/// The list's frame: column 6 (from 1), 70 wide; text at column 8, 66.
pub const FRAME_COL: u16 = TEXT_COL + 1;
pub const FRAME_W: u16 = 70;
pub const ROW_COL: u16 = FRAME_COL + 2;
pub const ROW_W: u16 = 66;

/// Which of `n` items show in `h` rows with `sel` selected, `top` the
/// first shown before: (first, how many, "^ more above", "v more below").
/// The markers take a row each, only when there is more that way.  At the
/// list's end "how many" is the room there is, which may be more than the
/// items left.
pub fn list_window(n: usize, h: usize, sel: usize, top: usize) -> (usize, usize, bool, bool) {
    // autorewritten
    if n <= h {
        return (0, n, false, false);
    }
    // Room for both markers and an item between them.
    let h = h.max(3);
    let mut top = top.min(sel);
    loop {
        let above = top > 0;
        let room = h - usize::from(above);
        let below = top + room < n;
        let count = room - usize::from(below);
        if sel < top + count {
            return (top, count, above, below);
        }
        top += 1;
    }
}

/// `list_window` for items of HS rows each: which items show in `h` rows
/// with `sel` selected, `top` the first shown before.  The selected one
/// always does.  An item never shows in part, unless it alone is taller
/// than the window.  At the list's end it counts only the items there are.
pub fn items_window(hs: &[usize], h: usize, sel: usize, top: usize) -> (usize, usize, bool, bool) {
    // autorewritten
    let n = hs.len();
    if hs.iter().sum::<usize>() <= h {
        return (0, n, false, false);
    }
    // Room for both markers and a row of the selected item.
    let h = h.max(3);
    let mut first = top.min(sel);
    loop {
        let above = first > 0;
        let room = h - usize::from(above);
        // `end` is the first item past the ones shown.
        let (mut end, mut used) = (first, 0);
        while end < n && used + hs[end] <= room {
            used += hs[end];
            end += 1;
        }
        // More below: with no row free for its marker, the last items make one.
        while used == room && end < n {
            end -= 1;
            used -= hs[end];
        }
        // An item that doesn't fit even alone is passed over on the way to
        // `sel`, and `sel` itself is shown cut.
        let end = end.max(first + 1);
        if sel < end {
            return (first, end - first, above, end < n);
        }
        first += 1;
    }
}

/// The rows a window needs to show any one of items of HS rows whole,
/// with the markers around it: all the items' rows, when that is fewer.
pub fn items_need(hs: &[usize]) -> usize {
    let with_markers = |(i, h)| usize::from(i > 0) + h + usize::from(i + 1 < hs.len());
    let one = hs.iter().enumerate().map(with_markers).max().unwrap_or(0);
    one.min(hs.iter().sum())
}

pub struct List {
    /// Each item's rows.
    rows: Vec<Vec<Clean>>,
    pub radio: bool,
    /// The row with the focus; None in a radio list with nothing chosen.
    pub cur: Option<usize>,
    top: usize,
    /// Rows shown, set by the dialog's layout.
    pub window: u16,
}

impl List {
    /// Tags lined up, two spaces after the widest.
    pub fn menu(items: &[(Clean, Clean)], start: usize) -> List {
        // autoreviewed: original kept
        let w = items.iter().map(|(t, _)| t.width()).max().unwrap_or(0);
        let rows = items
            .iter()
            .map(|(t, d)| {
                if d.is_empty() {
                    t.lines()
                } else {
                    vec![t.join(&" ".repeat(w - t.width() + 2), d)]
                }
            })
            .collect();
        let cur = (!items.is_empty()).then(|| start.min(items.len() - 1));
        List {
            rows,
            radio: false,
            cur,
            top: 0,
            window: 1,
        }
    }

    pub fn radio(items: &[Clean], chosen: Option<usize>) -> List {
        let cur = chosen.filter(|&c| c < items.len());
        List {
            rows: items.iter().map(Clean::lines).collect(),
            radio: true,
            cur,
            top: 0,
            window: 1,
        }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Rows all the items take.
    pub fn lines_len(&self) -> usize {
        self.rows.iter().map(Vec::len).sum()
    }

    fn heights(&self) -> Vec<usize> {
        self.rows.iter().map(Vec::len).collect()
    }

    /// Rows that show any one item whole (`items_need`).
    pub fn need(&self) -> usize {
        items_need(&self.heights())
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The first item shown: it changes only when the list scrolls.
    pub fn top(&self) -> usize {
        self.top
    }

    /// Up and Down; true when the focus moved.  With nothing chosen
    /// either arrow lands on the first item.
    pub fn key(&mut self, k: Key) -> bool {
        // autorewritten
        let Some(last) = self.rows.len().checked_sub(1) else {
            return false;
        };
        let next = match (k, self.cur) {
            (Key::Up | Key::Down, None) => 0,
            (Key::Up, Some(cur)) => cur.saturating_sub(1),
            (Key::Down, Some(cur)) => (cur + 1).min(last),
            _ => return false,
        };
        let moved = self.cur != Some(next);
        self.cur = Some(next);
        // At either end too: the layout may have changed the window.
        self.top = items_window(&self.heights(), usize::from(self.window), next, self.top).0;
        moved
    }

    /// The frame at `row`, the rows inside it.
    pub fn draw(&self, c: &mut Canvas, row: u16, focused: bool) {
        // autorewritten
        c.frame(row, FRAME_COL, self.window + 2, FRAME_W, DIALOG);
        let sel = self.cur.unwrap_or(self.top);
        let (first, count, above, below) =
            items_window(&self.heights(), usize::from(self.window), sel, self.top);
        let start = row + 1;
        let end = start + self.window - u16::from(below);
        if above {
            c.text_in(start, ROW_COL, ROW_W, &Clean::ours("^ more above"), DIALOG);
        }
        // The rows left for the items, between the markers.
        let mut free = start + u16::from(above)..end;
        for (i, item) in self.rows.iter().enumerate().skip(first).take(count) {
            let here = self.cur == Some(i);
            let attr = match (here, focused) {
                (true, true) => DIALOG.focus(),
                (true, false) if !self.radio => NOTE,
                _ => DIALOG,
            };
            // An item taller than the window is cut where the free rows end.
            for (k, (line, r)) in item.iter().zip(&mut free).enumerate() {
                let mark = match (self.radio, k, here) {
                    (false, _, _) => "",
                    (true, 0, true) => "(*) ",
                    (true, 0, false) => "( ) ",
                    (true, _, _) => "    ",
                };
                c.text_in(r, ROW_COL, ROW_W, &Clean::ours(mark).join("", line), attr);
                if here && focused && k == 0 {
                    c.cursor = Some((r, ROW_COL));
                }
            }
        }
        if below {
            c.text_in(end, ROW_COL, ROW_W, &Clean::ours("v more below"), DIALOG);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term::out::Lines;

    fn o(s: &str) -> Clean {
        Clean::ours(s)
    }

    fn menu(items: &[(&str, &str)], start: usize) -> List {
        let items: Vec<_> = items.iter().map(|(t, d)| (o(t), o(d))).collect();
        List::menu(&items, start)
    }

    fn radio(items: &[&str], chosen: Option<usize>, window: u16) -> List {
        let items: Vec<_> = items.iter().map(|t| o(t)).collect();
        let mut l = List::radio(&items, chosen);
        l.window = window;
        l
    }

    /// A menu of r0 to r9 in four rows.
    fn ten(start: usize) -> List {
        let tags: Vec<String> = (0..10).map(|i| format!("r{i}")).collect();
        let items: Vec<_> = tags.iter().map(|t| (t.as_str(), "")).collect();
        let mut l = menu(&items, start);
        l.window = 4;
        l
    }

    /// The cursor as another part left it: a list without it doesn't touch it.
    const ELSEWHERE: Option<(u16, u16)> = Some((0, 0));

    /// The list drawn from the second row on.
    fn drawn(l: &List, focused: bool) -> Canvas {
        let mut c = Canvas::new(8, 80, DIALOG);
        c.cursor = ELSEWHERE;
        l.draw(&mut c, 1, focused);
        c
    }

    /// The screen's rows, less the blanks at their ends.
    fn screen(c: &Canvas) -> Vec<String> {
        let dump = c.dump(Lines::Ascii, true);
        dump.lines().take(8).map(|r| r.trim_end().into()).collect()
    }

    /// The screen with these rows in the list's frame, as `drawn` has it.
    fn framed(rows: &[&str]) -> Vec<String> {
        let border = format!("     +{}+", "-".repeat(68));
        let mut s = vec![String::new(), border.clone()];
        s.extend(rows.iter().map(|r| format!("     | {r:66} |")));
        s.push(border);
        s.resize(8, String::new());
        s
    }

    #[test]
    fn list_window_scrolls_with_markers() {
        // autorewritten
        assert_eq!(list_window(5, 3, 0, 0), (0, 2, false, true));
        assert_eq!(list_window(5, 3, 2, 0), (2, 1, true, true));
        assert_eq!(list_window(5, 3, 4, 3), (3, 2, true, false));
        assert_eq!(list_window(3, 3, 2, 0), (0, 3, false, false));
        assert_eq!(list_window(5, 3, 0, 4), (0, 2, false, true), "back up");
        // It counts the rows there are, past the last item too.
        assert_eq!(list_window(5, 3, 4, 4), (4, 2, true, false));
        assert_eq!(list_window(2, 1, 0, 0), (0, 3, false, false));
        assert_eq!(list_window(5, 3, 9, 0), (8, 2, true, false));
    }

    #[test]
    fn items_window_is_list_window_for_rows_of_one() {
        // autorewritten
        for n in 0..12 {
            for h in 1..8 {
                for sel in 0..n {
                    for top in 0..n {
                        // list_window may count rows past the last item.
                        let (f, c, a, b) = list_window(n, h, sel, top);
                        assert_eq!(
                            items_window(&vec![1; n], h, sel, top),
                            (f, c.min(n - f), a, b),
                            "n {n} h {h} sel {sel} top {top}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn items_window_by_example() {
        // autorewritten
        // Items of three rows: whole ones only, the marker's row kept.
        assert_eq!(items_window(&[3, 3, 3], 7, 0, 0), (0, 2, false, true));
        assert_eq!(items_window(&[3, 3, 3], 7, 2, 0), (1, 2, true, false));
        assert_eq!(items_window(&[3, 3, 3], 9, 2, 0), (0, 3, false, false));
        // As tall as the window, with no row left for the marker: cut.
        assert_eq!(items_window(&[3, 3], 3, 0, 0), (0, 1, false, true));
        // Past the last item, and items of no rows: no panic.
        assert_eq!(items_window(&[1; 5], 3, 9, 0), (9, 1, true, false));
        assert_eq!(items_window(&[0, 0, 0, 9], 3, 0, 0), (0, 3, false, true));
        assert_eq!(items_window(&[1, 2, 0, 9], 3, 0, 0), (0, 1, false, true));
    }

    #[test]
    fn items_need_by_example() {
        // autorewritten
        for (hs, need) in [
            (&[][..], 0),
            (&[4], 4),
            (&[1, 1], 2),
            (&[5, 1], 6),
            (&[1, 1, 1, 1], 3),
            (&[2, 1, 4, 1, 2], 6),
            (&[2, 1, 1, 4], 5),
            (&[0, 5, 0], 5),
        ] {
            assert_eq!(items_need(hs), need, "{hs:?}");
        }
    }

    /// Every item height 1-4, list length, window 1-12, selection and top:
    /// the selected item is in the window, whole when it fits at all and
    /// alone when it doesn't; the list scrolls no further than that takes,
    /// shows as many items as fit, and the markers say which way there is
    /// more.
    #[test]
    fn the_selected_item_always_shows() {
        // autorewritten
        for n in 1..=5usize {
            for code in 0..4usize.pow(n as u32) {
                let hs: Vec<usize> = (0..n as u32)
                    .map(|i| code / 4usize.pow(i) % 4 + 1)
                    .collect();
                // The rows items f to e take, with their markers.
                let taken = |f: usize, e: usize| {
                    hs[f..e].iter().sum::<usize>() + usize::from(f > 0) + usize::from(e < n)
                };
                for h in 1..=12usize {
                    // The layout gives a list 3 rows, or all it has.
                    let rows = h.max(3);
                    assert_eq!(
                        items_need(&hs) <= rows,
                        (0..n).all(|i| taken(i, i + 1) <= rows),
                        "items_need: {hs:?} window {h}"
                    );
                    for sel in 0..n {
                        for top in 0..n {
                            let first = (top.min(sel)..sel)
                                .find(|&f| taken(f, sel + 1) <= rows)
                                .unwrap_or(sel);
                            let end = (sel + 1..=n)
                                .rfind(|&e| taken(first, e) <= rows)
                                .unwrap_or(sel + 1);
                            let want = if taken(0, n) <= h {
                                (0, n, false, false)
                            } else {
                                (first, end - first, first > 0, end < n)
                            };
                            assert_eq!(
                                items_window(&hs, h, sel, top),
                                want,
                                "{hs:?} window {h} sel {sel} top {top}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// The list of disks to erase, where the lines under it leave it 3 or 4
    /// rows and each disk takes 2 or 3: the one chosen is on the screen,
    /// with the focus, all the way down and up again.
    #[test]
    fn the_chosen_of_tall_items_is_drawn() {
        // autorewritten
        let check = |l: &List, want: usize| {
            assert_eq!(l.cur, Some(want));
            let c = drawn(l, true);
            let s = screen(&c);
            let mark = format!("(*) disk{want}");
            let row = s.iter().position(|r| r.contains(&mark));
            assert!(row.is_some(), "{mark} in {} rows: {s:#?}", l.window);
            assert_eq!(c.cursor.map(|(r, _)| usize::from(r)), row, "{s:#?}");
        };
        for lines in ["\n  blank", "\n  blank\n  fits"] {
            for window in [3, 4] {
                let disks: Vec<Clean> = (0..4).map(|i| o(&format!("disk{i}{lines}"))).collect();
                let mut l = List::radio(&disks, Some(0));
                l.window = window;
                for want in 0..4 {
                    check(&l, want);
                    l.key(Key::Down);
                }
                for want in (0..4).rev() {
                    check(&l, want);
                    l.key(Key::Up);
                }
            }
        }
    }

    #[test]
    fn an_item_of_several_rows_is_drawn_whole() {
        // autorewritten
        let l = radio(&["disk a\n  blank", "disk b\n  has data"], Some(1), 4);
        let c = drawn(&l, true);
        let rows = ["( ) disk a", "      blank", "(*) disk b", "      has data"];
        assert_eq!(screen(&c), framed(&rows));
        assert_eq!(c.cursor, Some((4, 7)), "on the chosen item's first row");
        assert_eq!((l.len(), l.lines_len(), l.need()), (2, 4, 3));
        // A menu has no mark to indent for.
        let mut l = menu(&[("a\n  b", ""), ("c", "")], 0);
        l.window = 3;
        assert_eq!(screen(&drawn(&l, true)), framed(&["a", "  b", "c"]));
    }

    #[test]
    fn what_does_not_fit_is_cut() {
        // Rows, where the item alone is taller than the window.
        let l = radio(&["a", "b\nb2\nb3", "c"], Some(1), 4);
        let rows = ["^ more above", "(*) b", "    b2", "v more below"];
        assert_eq!(screen(&drawn(&l, true)), framed(&rows));
        // Text, the mark counted in its 66 cells.
        let l = radio(&[&"x".repeat(63)], None, 1);
        let row = format!("( ) {}>", "x".repeat(61));
        assert_eq!(screen(&drawn(&l, true)), framed(&[&row]));
    }

    /// Rows for the markers alone: no item is seen, so none has the cursor.
    #[test]
    fn a_window_of_markers_leaves_the_cursor_alone() {
        // autorewritten
        for (window, rows) in [
            (1, &["v more below"][..]),
            (2, &["^ more above", "v more below"]),
        ] {
            let mut l = ten(5);
            l.window = window;
            let c = drawn(&l, true);
            assert_eq!(screen(&c), framed(rows));
            assert_eq!(c.cursor, ELSEWHERE);
        }
    }

    /// All the rows of the item with the focus stand out, 66 cells each,
    /// and nothing else does.
    #[test]
    fn colours_of_the_item_with_the_focus() {
        // autorewritten
        let items = ["a", "b\nb2", "c", "d"];
        let radio = radio(&items, Some(1), 5);
        let mut menu = menu(&items.map(|t| (t, "")), 1);
        menu.window = 5;
        for (l, focused, want) in [
            (&menu, true, DIALOG.focus()),
            (&menu, false, NOTE),
            (&radio, true, DIALOG.focus()),
            (&radio, false, DIALOG),
        ] {
            let c = drawn(l, focused);
            for row in 0..8 {
                for col in 0..80 {
                    // The frame is row 1, item a row 2.
                    let here = (3..5).contains(&row) && (7..73).contains(&col);
                    assert_eq!(
                        c.get(row, col).map(|x| x.attr),
                        Some(if here { want } else { DIALOG }),
                        "radio {} focused {focused}: {row}, {col}",
                        l.radio
                    );
                }
            }
            assert_eq!(c.cursor, if focused { Some((3, 7)) } else { ELSEWHERE });
        }
    }

    #[test]
    fn menu_tags_line_up() {
        // autorewritten
        let rows = |l: &List| -> Vec<Vec<String>> {
            let texts = |item: &Vec<Clean>| item.iter().map(|r| r.as_str().into()).collect();
            l.rows.iter().map(texts).collect()
        };
        let l = menu(&[("a", "first"), ("longer", "second"), ("x", "")], 9);
        assert_eq!(rows(&l), [["a       first"], ["longer  second"], ["x"]]);
        assert_eq!(l.cur, Some(2), "start is kept inside the list");
        // Every line of a tag counts in its width, and only a tag with no
        // description is split.
        let l = menu(&[("a", "first"), ("one\ntwo", ""), ("b\nc", "d")], 1);
        let want = [&["a        first"][..], &["one", "two"], &["b\nc      d"]];
        assert_eq!(rows(&l), want);
        assert_eq!(l.cur, Some(1));
    }

    #[test]
    fn the_radio_choice_follows_the_focus() {
        // autorewritten
        let mut l = radio(&["a", "b", "c"], None, 3);
        assert_eq!(l.cur, None);
        assert!(!l.key(Key::Space), "Space does nothing");
        assert_eq!(l.cur, None);
        assert!(l.key(Key::Up));
        assert_eq!(l.cur, Some(0), "an arrow lands on the first row");
        assert!(!l.key(Key::Up), "stops at the first");
        assert!(l.key(Key::Down) && l.key(Key::Down));
        assert!(!l.key(Key::Down), "stops at the last");
        assert_eq!(l.cur, Some(2));
        let c = drawn(&l, true);
        assert_eq!(screen(&c), framed(&["( ) a", "( ) b", "(*) c"]));
        assert_eq!(c.cursor, Some((4, 7)));
        // Out of range: nothing chosen.
        assert_eq!(radio(&["a"], Some(1), 1).cur, None);
    }

    #[test]
    fn an_empty_list_takes_no_key() {
        // autorewritten
        for mut l in [menu(&[], 3), radio(&[], Some(0), 1)] {
            assert!(l.is_empty());
            assert_eq!((l.len(), l.need(), l.cur), (0, 0, None));
            assert!(!l.key(Key::Down) && !l.key(Key::Up));
            assert_eq!(l.cur, None);
            let c = drawn(&l, true);
            assert_eq!(screen(&c), framed(&[""]));
            assert_eq!(c.cursor, ELSEWHERE);
        }
    }

    #[test]
    fn scrolling_keeps_the_focus_in_view() {
        // autorewritten
        let mut l = ten(0);
        let mut tops = |k| -> Vec<usize> {
            let step = |_| {
                assert!(l.key(k));
                l.top()
            };
            (1..10).map(step).collect()
        };
        assert_eq!(tops(Key::Down), [0, 0, 2, 3, 4, 5, 6, 7, 7]);
        assert_eq!(tops(Key::Up), [7, 7, 6, 5, 4, 3, 2, 1, 0]);

        // Not focused: the menu's row is bold, the cursor not parked.
        let l = ten(9);
        let c = drawn(&l, false);
        assert_eq!(screen(&c), framed(&["^ more above", "r7", "r8", "r9"]));
        assert_eq!(c.get(5, ROW_COL).map(|x| x.attr), Some(NOTE));
        assert_eq!(c.cursor, ELSEWHERE);
        assert_eq!(l.top(), 0, "drawing doesn't scroll the list itself");
    }

    #[test]
    fn with_no_focus_the_list_stays_where_it_was_scrolled() {
        let mut l = ten(4);
        l.key(Key::Down);
        l.cur = None;
        let c = drawn(&l, true);
        let rows = ["^ more above", "r4", "r5", "v more below"];
        assert_eq!(screen(&c), framed(&rows));
        assert_eq!(c.cursor, ELSEWHERE);
    }

    /// An arrow at the end moves nothing, but fits the list to a window
    /// that has grown; other keys leave it.
    #[test]
    fn an_arrow_at_the_end_still_scrolls() {
        let mut l = ten(9);
        l.key(Key::Down);
        assert_eq!(l.top(), 7);
        l.window = 10;
        assert!(!l.key(Key::Space));
        assert_eq!(l.top(), 7);
        assert!(!l.key(Key::Down));
        assert_eq!((l.cur, l.top()), (Some(9), 0));
    }
}
