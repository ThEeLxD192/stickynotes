//! Formatting: buttons and shortcuts that write the markdown for you.
//!
//! Each format is a toggle on the selection (or, with no selection, on the
//! word under the cursor): bold on bold text takes it off. Line formats
//! (headings, lists, tasks, quotes) apply to every line the selection
//! touches. Colors use the inline HTML Obsidian understands,
//! `<span style="color:#hex">text</span>`, and highlights its `==text==`.

use crate::markdown::Kind;
use crate::markdown::Markup;
use crate::theme::Colors;
use egui::Color32;
use egui::RichText;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Bold,
    Italic,
    Strike,
    Code,
    Highlight,
    /// A text color (`#rrggbb`), or `None` to take it off.
    Color(Option<&'static str>),
    /// `1..=3` for a heading, `0` for normal text.
    Heading(u8),
    Bullet,
    Numbered,
    Task,
    /// Checks or unchecks a task (makes the line a task if it isn't one).
    ToggleDone,
    Quote,
    Link,
}

/// Text colors offered, readable on the dark theme.
pub const TEXT_COLORS: [(&str, &str); 7] = [
    ("Rojo", "#f38ba8"),
    ("Naranja", "#fab387"),
    ("Amarillo", "#f9e2af"),
    ("Verde", "#a6e3a1"),
    ("Azul", "#89b4fa"),
    ("Morado", "#cba6f7"),
    ("Gris", "#9399b2"),
];

/// A text block after formatting, and the selection in it (in characters).
#[derive(Debug, PartialEq, Eq)]
pub struct Edit {
    pub text: String,
    pub anchor: usize,
    pub at: usize,
}

/// Applies `format` to `text` with the selection from `anchor` to `at`
/// (character indices, in either order).
pub fn apply(text: &str, anchor: usize, at: usize, format: Format) -> Edit {
    let mut chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    let (s, e) = (anchor.min(at).min(len), anchor.max(at).min(len));
    // With no selection, inline formats take the word under the cursor;
    // the cursor stays where it was in it (as far from the word's end).
    let mut word_gap = (s == e).then(|| word_at(&chars, s)).filter(|(ws, we)| ws != we).map(|(_, we)| we - s);
    let (mut s, mut e) = (s, e);
    match format {
        // Inside `code` markup is literal: style the code span from outside.
        Format::Bold | Format::Italic | Format::Strike | Format::Highlight | Format::Color(_) | Format::Link => {
            if let Some((cs, ce)) = code_span_around(&chars, s, e) {
                if s == e {
                    word_gap = Some(ce - s);
                }
                (s, e) = (cs, ce);
            }
        }
        // In code already: take that code off, whole.
        Format::Code if code_span_around(&chars, s, e).is_some() => {
            let (cs, ce) = code_span_around(&chars, s, e).unwrap_or_default();
            chars.remove(ce - 1);
            chars.remove(cs);
            let shift = |p: usize| if p > cs { p - 1 } else { p };
            return Edit { text: chars.into_iter().collect(), anchor: shift(anchor.min(len)), at: shift(at.min(len)) };
        }
        // And the other way round: code goes inside the other markers.
        Format::Code if s != e => (s, e) = inside_markers(&chars, s, e),
        _ => {}
    }
    let (ns, ne) = match format {
        Format::Bold => wrap_lines(&mut chars, s, e, '*', 2, Some(Kind::Bold)),
        Format::Italic => wrap_lines(&mut chars, s, e, '*', 1, Some(Kind::Italic)),
        Format::Strike => wrap_lines(&mut chars, s, e, '~', 2, Some(Kind::Strike)),
        Format::Code => wrap_lines(&mut chars, s, e, '`', 1, None),
        Format::Highlight => wrap_lines(&mut chars, s, e, '=', 2, Some(Kind::Highlight)),
        Format::Color(color) => set_color(&mut chars, s, e, color),
        Format::Link => link(&mut chars, s, e),
        Format::Heading(_)
        | Format::Bullet
        | Format::Numbered
        | Format::Task
        | Format::ToggleDone
        | Format::Quote => line_format(&mut chars, s, e, format),
    };
    let (s, e) = (ns, ne);
    // Keep the direction: a cursor stays a cursor.
    let (anchor, at) = if let Some(gap) = word_gap.filter(|_| s != e) {
        (e - gap, e - gap)
    } else if anchor <= at {
        (s, e)
    } else {
        (e, s)
    };
    let text: String = chars.into_iter().collect();
    // Never leave the cursor splitting hidden markup (`=|=`, `*|*`): the
    // next edit there would break it. (Other spots inside markup are
    // meant: `[|](url)` to type a link's text.)
    let (anchor, at) = if anchor == at {
        let chars: Vec<char> = text.chars().collect();
        let markup = Markup::of(&text, None);
        let splits = at > 0
            && at < chars.len()
            && chars[at - 1] == chars[at]
            && markup.is_hidden(at - 1)
            && markup.is_hidden(at);
        let at = match markup.runs.iter().find(|r| splits && at > r.start && at < r.end) {
            Some(r) => r.inner,
            None => at,
        };
        (at, at)
    } else {
        (anchor, at)
    };
    Edit { text, anchor, at }
}

/// The `code` span (backticks included) that holds `s..e`, on its line.
fn code_span_around(chars: &[char], s: usize, e: usize) -> Option<(usize, usize)> {
    let (ls, le) = lines(chars).into_iter().find(|&(ls, le)| ls <= s && s <= le)?;
    let ticks: Vec<usize> = (ls..le).filter(|&i| chars[i] == '`').collect();
    ticks.as_chunks::<2>().0.iter().map(|&[o, c]| (o, c)).find(|&(o, c)| o < s && e <= c).map(|(o, c)| (o, c + 1))
}

/// `s..e` without the inline markers at both of its ends (`**x**` → `x`),
/// when they match.
fn inside_markers(chars: &[char], s: usize, e: usize) -> (usize, usize) {
    let (mut s, mut e) = (s, e);
    while e > s + 1 && matches!(chars[s], '*' | '~' | '=' | '_') && chars[e - 1] == chars[s] {
        s += 1;
        e -= 1;
    }
    (s, e)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '\'' || c == '’'
}

/// The word around `at`, or an empty range if there is none.
fn word_at(chars: &[char], at: usize) -> (usize, usize) {
    let mut s = at;
    while s > 0 && is_word(chars[s - 1]) {
        s -= 1;
    }
    let mut e = at;
    while e < chars.len() && is_word(chars[e]) {
        e += 1;
    }
    (s, e)
}

fn insert(chars: &mut Vec<char>, at: usize, text: &str) {
    chars.splice(at..at, text.chars());
}

/// How many `c` in a row end at `at`, and start at `at`.
fn runs(chars: &[char], at: usize, c: char) -> (usize, usize) {
    let before = chars[..at].iter().rev().take_while(|&&x| x == c).count();
    let after = chars[at..].iter().take_while(|&&x| x == c).count();
    (before, after)
}

/// `k` markers on each side can be taken off runs of `before` and `after`.
/// A single `*` (italics) must not take one star off `**bold**`: it needs
/// odd runs (`*x*`, `***x***`).
fn unwraps(before: usize, after: usize, k: usize) -> bool {
    if k == 1 { before % 2 == 1 && after % 2 == 1 } else { before >= k && after >= k }
}

/// Line starts in `chars`, and the end of each line.
fn lines(chars: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, &c) in chars.iter().enumerate() {
        if c == '\n' {
            out.push((start, i));
            start = i + 1;
        }
    }
    out.push((start, chars.len()));
    out
}

/// Toggles an inline marker (`c` repeated `k` times) on the selection; on
/// each line separately when it spans several (markdown doesn't carry
/// inline styles across lines).
/// `kind`: what the markers do, to find where the text already has it
/// (as the text shows, whatever markup is around); `None` for code, which
/// looks at the markers next to the text only.
fn wrap_lines(chars: &mut Vec<char>, s: usize, e: usize, c: char, k: usize, kind: Option<Kind>) -> (usize, usize) {
    let wrap = |chars: &mut Vec<char>, s: usize, e: usize| match kind {
        Some(kind) => toggle(chars, s, e, c, k, kind),
        None => wrap(chars, s, e, c, k),
    };
    let touched: Vec<_> = lines(chars).into_iter().filter(|&(ls, le)| le >= s && ls <= e).collect();
    if touched.len() <= 1 {
        return wrap(chars, s, e);
    }
    // Characters added (or, taking a style off, removed) in all.
    let mut added: isize = 0;
    // From the last line up, so earlier positions stay valid.
    for &(ls, le) in touched.iter().rev() {
        let from = s.max(ls).max(ls + line_prefix(&chars[ls..le]));
        let to = e.min(le);
        if chars[from.min(to)..to].iter().any(|c| !c.is_whitespace()) {
            let before = chars.len() as isize;
            wrap(chars, from, to);
            added += chars.len() as isize - before;
        }
    }
    (s, e.saturating_add_signed(added).min(chars.len()))
}

/// Toggles a style (`c` repeated `k` times) on `s..e`, or on the word at
/// the cursor: off if the text is in that style already (its markers come
/// off, wherever they are: a color tag may sit between them and the
/// text), else on (the same style inside it comes off first: one level).
fn toggle(chars: &mut Vec<char>, s: usize, e: usize, c: char, k: usize, kind: Kind) -> (usize, usize) {
    let (mut s, mut e) = (s, e);
    if s == e {
        let (ws, we) = word_at(chars, s);
        if ws == we {
            // No word: an empty pair to type in, or out of one.
            return wrap(chars, s, e, c, k);
        }
        (s, e) = (ws, we);
    }
    let text: String = chars.iter().collect();
    let spans: Vec<_> = Markup::of(&text, None).spans.into_iter().filter(|sp| sp.kind == kind).collect();
    let mut markers: Vec<usize> = Vec::new();
    let mut add = |sp: &crate::markdown::Span| markers.extend((sp.start..sp.content.0).chain(sp.content.1..sp.end));
    // In it (the innermost): off.
    let around = spans.iter().filter(|sp| sp.start <= s && e <= sp.end).min_by_key(|sp| sp.end - sp.start);
    let off = around.is_some();
    if let Some(sp) = around {
        (s, e) = (s.max(sp.content.0), e.min(sp.content.1));
        add(sp);
    } else {
        for sp in spans.iter().filter(|sp| s <= sp.start && sp.end <= e) {
            add(sp);
        }
    }
    markers.sort_unstable();
    let map = |p: usize| p - markers.iter().filter(|&&m| m < p).count();
    for &m in markers.iter().rev() {
        chars.remove(m);
    }
    let (s, e) = (map(s), map(e));
    if off {
        return (s, e);
    }
    // Markdown wants the markers against the text: `**x** `, not `**x **`.
    let (mut s, mut e) = (s, e);
    while s < e && chars[s].is_whitespace() {
        s += 1;
    }
    while e > s && chars[e - 1].is_whitespace() {
        e -= 1;
    }
    let marker: String = std::iter::repeat_n(c, k).collect();
    insert(chars, e, &marker);
    insert(chars, s, &marker);
    (s + k, e + k)
}

fn wrap(chars: &mut Vec<char>, s: usize, e: usize, c: char, k: usize) -> (usize, usize) {
    let marker: String = std::iter::repeat_n(c, k).collect();
    let (mut s, mut e) = (s, e);
    if s == e {
        let (before, after) = runs(chars, s, c);
        if unwraps(before, after, k) && before >= k && after >= k {
            // The cursor sits in an empty pair (`**|**`): take it off.
            chars.drain(s..s + k);
            chars.drain(s - k..s);
            return (s - k, s - k);
        }
        let (ws, we) = word_at(chars, s);
        if ws == we {
            insert(chars, s, &marker);
            insert(chars, s, &marker);
            return (s + k, s + k);
        }
        (s, e) = (ws, we);
    }
    // The selection holds the markers too (`**x**` selected).
    let inner_before = chars[s..e].iter().take_while(|&&x| x == c).count();
    let inner_after = chars[s..e].iter().rev().take_while(|&&x| x == c).count();
    if e - s > 2 * k && unwraps(inner_before, inner_after, k) && inner_before >= k && inner_after >= k {
        chars.drain(e - k..e);
        chars.drain(s..s + k);
        return (s, e - 2 * k);
    }
    // The markers are right outside it.
    let (before, _) = runs(chars, s, c);
    let (_, after) = runs(chars, e, c);
    if unwraps(before, after, k) && before >= k && after >= k {
        chars.drain(e..e + k);
        chars.drain(s - k..s);
        return (s - k, e - k);
    }
    // Markdown wants the markers against the text: `**x** `, not `**x **`.
    while s < e && chars[s].is_whitespace() {
        s += 1;
    }
    while e > s && chars[e - 1].is_whitespace() {
        e -= 1;
    }
    insert(chars, e, &marker);
    insert(chars, s, &marker);
    (s + k, e + k)
}

const COLOR_OPEN: &str = "<span style=\"color:";
const COLOR_CLOSE: &str = "</span>";

/// Length of a `<span style="color:…">` that ends right at `at`.
fn color_open_before(chars: &[char], at: usize) -> Option<usize> {
    let lt = chars[..at].iter().rposition(|&c| c == '<')?;
    let tag: String = chars[lt..at].iter().collect();
    (tag.starts_with(COLOR_OPEN) && tag.ends_with("\">") && !tag[1..].contains('<')).then_some(at - lt)
}

fn set_color(chars: &mut Vec<char>, s: usize, e: usize, color: Option<&str>) -> (usize, usize) {
    let (mut s, mut e) = (s, e);
    if s == e {
        let (ws, we) = word_at(chars, s);
        if ws == we {
            // Inside an empty colored span, or nothing to color.
            return match (color, color_open_before(chars, s)) {
                (Some(color), None) => {
                    let open = format!("{COLOR_OPEN}{color}\">");
                    insert(chars, s, COLOR_CLOSE);
                    insert(chars, s, &open);
                    let at = s + open.chars().count();
                    (at, at)
                }
                _ => (s, e),
            };
        }
        (s, e) = (ws, we);
    }
    // A color it has already (on all of it) is replaced, not nested; so
    // are colors inside it. Found as the text shows: bold or other markup
    // may sit between the color's tags and the text.
    let text: String = chars.iter().collect();
    let markup = Markup::of(&text, None);
    let spans: Vec<_> = markup.spans.iter().filter(|sp| sp.kind == Kind::Color).copied().collect();
    let mut tags: Vec<usize> = Vec::new();
    // What shows of its text is all in `s..e`.
    let (ts, te) = (s, e);
    let covered = |sp: &crate::markdown::Span| {
        let shown: Vec<usize> = (sp.content.0..sp.content.1).filter(|&i| !markup.is_hidden(i)).collect();
        !shown.is_empty() && shown.iter().all(|&i| ts <= i && i < te)
    };
    let around = spans.iter().filter(|sp| covered(sp)).max_by_key(|sp| sp.end - sp.start);
    if let Some(sp) = around {
        (s, e) = (sp.start, sp.end);
    }
    for sp in spans.iter().filter(|sp| ts <= sp.start && sp.end <= te || covered(sp)) {
        tags.extend((sp.start..sp.content.0).chain(sp.content.1..sp.end));
    }
    if let Some(sp) = around {
        (s, e) = (sp.content.0, sp.content.1);
    }
    tags.sort_unstable();
    let map = |p: usize| p - tags.iter().filter(|&&t| t < p).count();
    for &t in tags.iter().rev() {
        chars.remove(t);
    }
    // Where the text asked for ends up: the colored span may be wider
    // (`==text==` inside it), but the cursor goes by the text.
    let (ts, te) = (map(ts), map(te));
    (s, e) = (map(s), map(e));
    let Some(color) = color else { return (ts, te) };
    let open = format!("{COLOR_OPEN}{color}\">");
    insert(chars, e, COLOR_CLOSE);
    insert(chars, s, &open);
    let n = open.chars().count();
    (ts + n, te + n)
}

/// The link `[text](address)` around `s..e`, on its line: where its `[`,
/// `](` and `)` are.
fn link_around(chars: &[char], s: usize, e: usize) -> Option<(usize, usize, usize)> {
    let (ls, le) = lines(chars).into_iter().find(|&(ls, le)| ls <= s && s <= le)?;
    let mut i = ls;
    while i < le {
        if chars[i] == '['
            && let Some(close) = (i + 1..le.saturating_sub(1)).find(|&k| chars[k] == ']' && chars[k + 1] == '(')
            && let Some(end) = (close + 2..le).find(|&k| chars[k] == ')')
        {
            if i <= s && e <= end + 1 {
                return Some((i, close, end));
            }
            i = end + 1;
            continue;
        }
        i += 1;
    }
    None
}

fn link(chars: &mut Vec<char>, s: usize, e: usize) -> (usize, usize) {
    // In a link already: take it off, the text stays (selected).
    if let Some((open, close, end)) = link_around(chars, s, e) {
        chars.drain(close..=end);
        chars.remove(open);
        return (open, close - 1);
    }
    // The word under the cursor, as for the other formats.
    let (s, e) = if s == e { word_at(chars, s) } else { (s, e) };
    let selected: String = chars[s..e].iter().collect();
    let is_url = selected.starts_with("http://") || selected.starts_with("https://");
    if is_url {
        // `[|](url)`: type the text.
        insert(chars, e, ")");
        insert(chars, s, "[](");
        (s + 1, s + 1)
    } else {
        // `[text](|)`: type the address.
        insert(chars, e, "]()");
        insert(chars, s, "[");
        (e + 3, e + 3)
    }
}

/// What a line starts with, after its indentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListKind {
    None,
    Bullet,
    Numbered,
    Task { done: bool },
}

/// The list marker at the start of `rest`: its kind and length.
fn list_marker(rest: &[char]) -> (ListKind, usize) {
    let s: String = rest.iter().take(8).collect();
    for bullet in ["- ", "* ", "+ "] {
        if let Some(after) = s.strip_prefix(bullet) {
            if after.starts_with("[ ] ") {
                return (ListKind::Task { done: false }, 6);
            }
            if after.starts_with("[x] ") || after.starts_with("[X] ") {
                return (ListKind::Task { done: true }, 6);
            }
            return (ListKind::Bullet, 2);
        }
    }
    let digits = rest.iter().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && matches!(rest.get(digits), Some('.' | ')')) && rest.get(digits + 1) == Some(&' ') {
        return (ListKind::Numbered, digits + 2);
    }
    (ListKind::None, 0)
}

/// `#`s and a space at the start of `rest`: the level and the length.
fn heading_marker(rest: &[char]) -> (u8, usize) {
    let hashes = rest.iter().take_while(|&&c| c == '#').count();
    if (1..=6).contains(&hashes) && rest.get(hashes) == Some(&' ') { (hashes as u8, hashes + 1) } else { (0, 0) }
}

/// Characters of a line's markup before its text: indentation, quote,
/// heading and list markers (inline formats go after them).
fn line_prefix(line: &[char]) -> usize {
    let mut i = line.iter().take_while(|c| **c == ' ' || **c == '\t').count();
    if line.get(i) == Some(&'>') {
        i += if line.get(i + 1) == Some(&' ') { 2 } else { 1 };
    }
    let (_, h) = heading_marker(&line[i..]);
    i += h;
    let (_, l) = list_marker(&line[i..]);
    i + l
}

fn line_format(chars: &mut Vec<char>, s: usize, e: usize, format: Format) -> (usize, usize) {
    let all = lines(chars);
    let touched: Vec<usize> = (0..all.len()).filter(|&i| all[i].1 >= s && all[i].0 <= e).collect();
    let several = touched.len() > 1;
    // One change per line: at column `at`, `old` characters become `new`.
    let mut changes: Vec<(usize, usize, String)> = Vec::new();
    let mut number = 1;
    for &i in &touched {
        let (ls, le) = all[i];
        let line = &chars[ls..le];
        if several && line.iter().all(|c| c.is_whitespace()) {
            continue;
        }
        let indent = line.iter().take_while(|c| **c == ' ' || **c == '\t').count();
        let rest = &line[indent..];
        let change = match format {
            Format::Heading(level) => {
                let (current, len) = heading_marker(rest);
                let new = if level == 0 || current == level {
                    String::new()
                } else {
                    format!("{} ", "#".repeat(level as usize))
                };
                (indent, len, new)
            }
            Format::Quote => {
                let len = if rest.starts_with(&['>', ' ']) {
                    2
                } else if rest.first() == Some(&'>') {
                    1
                } else {
                    0
                };
                (indent, len, if len > 0 { String::new() } else { "> ".to_owned() })
            }
            _ => {
                let (kind, len) = list_marker(rest);
                let new = match (format, kind) {
                    (Format::Bullet, ListKind::Bullet) => String::new(),
                    (Format::Bullet, _) => "- ".to_owned(),
                    (Format::Numbered, ListKind::Numbered) => String::new(),
                    (Format::Numbered, _) => {
                        number += 1;
                        format!("{}. ", number - 1)
                    }
                    (Format::Task, ListKind::Task { .. }) => String::new(),
                    (Format::Task, _) => "- [ ] ".to_owned(),
                    (Format::ToggleDone, ListKind::Task { done: false }) => "- [x] ".to_owned(),
                    (Format::ToggleDone, _) => "- [ ] ".to_owned(),
                    _ => continue,
                };
                (indent, len, new)
            }
        };
        changes.push((ls + change.0, change.1, change.2));
    }
    // Apply from the end, and move the selection's ends along.
    let map = |p: usize, changes: &[(usize, usize, String)]| {
        let mut out = p as isize;
        for (at, old, new) in changes {
            let new_len = new.chars().count();
            if p >= at + old {
                out += new_len as isize - *old as isize;
            } else if p >= *at {
                // Inside the old marker: right after the new one.
                out = (out - (p - at) as isize) + new_len as isize;
            }
        }
        out.max(0) as usize
    };
    let (ns, ne) = (map(s, &changes), map(e, &changes));
    for (at, old, new) in changes.iter().rev() {
        chars.splice(*at..at + old, new.chars());
    }
    (ns, ne)
}

/// What a button in the format bar asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarAction {
    Format(Format),
    Undo,
    Redo,
}

/// A small flat button in the bar.
fn tool(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>, tip: &str, enabled: bool) -> bool {
    let button = egui::Button::new(text).frame(false).min_size(egui::vec2(26.0, 24.0));
    ui.add_enabled(enabled, button).on_hover_text(tip).clicked()
}

/// A button of the format bar, in the order they show.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Item {
    Undo,
    Redo,
    Separator,
    Bold,
    Italic,
    Strike,
    Highlight,
    Color,
    Code,
    Headings,
    Bullet,
    Numbered,
    Task,
    Quote,
    Link,
}

const ITEMS: [Item; 16] = [
    Item::Undo,
    Item::Redo,
    Item::Separator,
    Item::Bold,
    Item::Italic,
    Item::Strike,
    Item::Highlight,
    Item::Color,
    Item::Code,
    Item::Separator,
    Item::Headings,
    Item::Bullet,
    Item::Numbered,
    Item::Task,
    Item::Quote,
    Item::Link,
];

/// Width of a bar button and of a separator, with the spacing after them.
const BUTTON_STEP: f32 = 26.0 + 2.0;
const SEPARATOR_STEP: f32 = 9.0 + 2.0;

fn step(item: Item) -> f32 {
    if item == Item::Separator { SEPARATOR_STEP } else { BUTTON_STEP }
}

/// How many of `items` fit in `width`; the rest go in a "more" menu, which
/// takes a button's room itself.
fn fitting(items: &[Item], width: f32) -> usize {
    if items.iter().map(|i| step(*i)).sum::<f32>() <= width + 0.5 {
        return items.len();
    }
    let room = width - BUTTON_STEP;
    let mut used = 0.0;
    let mut n = 0;
    for item in items {
        used += step(*item);
        if used > room + 0.5 {
            break;
        }
        n += 1;
    }
    // A separator never ends the bar.
    while n > 0 && items[n - 1] == Item::Separator {
        n -= 1;
    }
    n
}

/// The format bar: undo, inline styles, color, headings, lists, link. What
/// doesn't fit in the width it has goes in a "⋯" menu. `compact` leaves out
/// undo and redo (for notes on the desktop, where the header is short).
pub fn bar(ui: &mut egui::Ui, colors: &Colors, compact: bool, can_undo: bool, can_redo: bool) -> Option<BarAction> {
    let items: Vec<Item> = if compact { ITEMS[3..].to_vec() } else { ITEMS.to_vec() };
    ui.spacing_mut().item_spacing.x = 2.0;
    let shown = fitting(&items, ui.available_width());
    let mut action = None;
    for item in &items[..shown] {
        if let Some(a) = bar_item(ui, colors, *item, can_undo, can_redo) {
            action = Some(a);
        }
    }
    let rest: Vec<Item> = items[shown..].iter().copied().filter(|i| *i != Item::Separator).collect();
    if !rest.is_empty() {
        crate::icons::menu(ui, crate::icons::Icon::More, "Más formato", |ui| {
            ui.set_min_width(190.0);
            for item in rest {
                if let Some(a) = menu_item(ui, colors, item, can_undo, can_redo) {
                    action = Some(a);
                    ui.close();
                }
            }
        });
    }
    action
}

/// One button of the bar.
fn bar_item(ui: &mut egui::Ui, colors: &Colors, item: Item, can_undo: bool, can_redo: bool) -> Option<BarAction> {
    use crate::icons;
    use crate::icons::Icon;
    let text = colors.text;
    let mut set = None;
    let clicked = match item {
        Item::Undo => return icons::button(ui, Icon::Undo, "Deshacer (Ctrl+Z)", can_undo).clicked().then_some(BarAction::Undo),
        Item::Redo => return icons::button(ui, Icon::Redo, "Rehacer (Ctrl+Shift+Z)", can_redo).clicked().then_some(BarAction::Redo),
        Item::Separator => {
            separator(ui, colors);
            false
        }
        Item::Bold => tool(ui, RichText::new("B").strong().color(text), "Negrita (Ctrl+B)", true),
        Item::Italic => tool(ui, RichText::new("I").italics().color(text), "Cursiva (Ctrl+I)", true),
        Item::Strike => tool(ui, RichText::new("S").strikethrough().color(text), "Tachado (Ctrl+Shift+X)", true),
        Item::Highlight => {
            let marker = RichText::new("H").color(text).background_color(colors.accent.gamma_multiply(0.35));
            tool(ui, marker, "Resaltar (Ctrl+Shift+H)", true)
        }
        Item::Color => {
            // An "A" over a strip of the colors.
            let menu = icons::text_menu(ui, RichText::new("A").color(text), "Color del texto", |ui| {
                ui.set_min_width(150.0);
                for (name, hex) in TEXT_COLORS {
                    if swatch_row(ui, parse_hex(hex).unwrap_or(text), name) {
                        set = Some(Format::Color(Some(hex)));
                        ui.close();
                    }
                }
                ui.separator();
                if ui.button("Sin color").clicked() {
                    set = Some(Format::Color(None));
                    ui.close();
                }
            });
            let strip = egui::Rect::from_center_size(menu.rect.center_bottom() - egui::vec2(0.0, 5.0), egui::vec2(12.0, 3.0));
            let third = strip.width() / 3.0;
            for (i, hex) in ["#f38ba8", "#f9e2af", "#89b4fa"].iter().enumerate() {
                let x = strip.left() + third * i as f32;
                let part = egui::Rect::from_min_max(egui::pos2(x, strip.top()), egui::pos2(x + third, strip.bottom()));
                ui.painter().rect_filled(part, 0.0, parse_hex(hex).unwrap_or(text));
            }
            false
        }
        Item::Code => tool(ui, RichText::new("</>").monospace().color(text), "Código (Ctrl+E)", true),
        Item::Headings => {
            icons::text_menu(ui, RichText::new("T").strong().color(text), "Títulos", |ui| {
                ui.set_min_width(170.0);
                for (level, name, shortcut) in HEADINGS {
                    let size = match level {
                        1 => 19.0,
                        2 => 17.0,
                        3 => 15.5,
                        _ => 14.0,
                    };
                    let label = RichText::new(name).size(size);
                    let label = if level > 0 { label.strong() } else { label };
                    if ui.add(egui::Button::new(label).shortcut_text(shortcut)).clicked() {
                        set = Some(Format::Heading(level));
                        ui.close();
                    }
                }
            });
            false
        }
        Item::Bullet => icons::button(ui, Icon::List, "Lista (Ctrl+Shift+L)", true).clicked(),
        Item::Numbered => tool(ui, RichText::new("1.").color(text), "Lista numerada (Ctrl+Shift+O)", true),
        Item::Task => icons::button(ui, Icon::Task, "Tarea (Ctrl+Shift+T)\nCtrl+Enter la marca hecha", true).clicked(),
        Item::Quote => icons::button(ui, Icon::Quote, "Cita (Ctrl+Shift+Q)", true).clicked(),
        Item::Link => icons::button(ui, Icon::Link, "Enlace (Ctrl+K)", true).clicked(),
    };
    if clicked {
        set = plain_format(item);
    }
    set.map(BarAction::Format)
}

const HEADINGS: [(u8, &str, &str); 4] =
    [(1, "Título 1", "Ctrl+1"), (2, "Título 2", "Ctrl+2"), (3, "Título 3", "Ctrl+3"), (0, "Texto normal", "Ctrl+0")];

/// The format of a button that applies one directly.
fn plain_format(item: Item) -> Option<Format> {
    Some(match item {
        Item::Bold => Format::Bold,
        Item::Italic => Format::Italic,
        Item::Strike => Format::Strike,
        Item::Highlight => Format::Highlight,
        Item::Code => Format::Code,
        Item::Bullet => Format::Bullet,
        Item::Numbered => Format::Numbered,
        Item::Task => Format::Task,
        Item::Quote => Format::Quote,
        Item::Link => Format::Link,
        _ => return None,
    })
}

/// One entry of the "more" menu: a row with its name and shortcut. Color
/// and headings show their choices in place (no menu inside the menu).
fn menu_item(ui: &mut egui::Ui, colors: &Colors, item: Item, can_undo: bool, can_redo: bool) -> Option<BarAction> {
    let row = |ui: &mut egui::Ui, name: &str, shortcut: &str, enabled: bool| {
        ui.add_enabled(enabled, egui::Button::new(name).shortcut_text(shortcut)).clicked()
    };
    match item {
        Item::Undo => row(ui, "Deshacer", "Ctrl+Z", can_undo).then_some(BarAction::Undo),
        Item::Redo => row(ui, "Rehacer", "Ctrl+Shift+Z", can_redo).then_some(BarAction::Redo),
        Item::Separator => None,
        Item::Color => {
            let mut set = None;
            ui.label(RichText::new("Color del texto").small().color(colors.text_weak));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (name, hex) in TEXT_COLORS {
                    let color = parse_hex(hex).unwrap_or(colors.text);
                    let (rect, response) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
                    let radius = if response.hovered() { 8.0 } else { 6.5 };
                    ui.painter().circle_filled(rect.center(), radius, color);
                    if response.on_hover_text(name).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        set = Some(Format::Color(Some(hex)));
                    }
                }
                if ui.small_button("Sin color").clicked() {
                    set = Some(Format::Color(None));
                }
            });
            ui.separator();
            set.map(BarAction::Format)
        }
        Item::Headings => {
            let mut set = None;
            ui.label(RichText::new("Títulos").small().color(colors.text_weak));
            ui.horizontal(|ui| {
                for (level, name, shortcut) in HEADINGS {
                    let short = if level == 0 { "Normal".to_owned() } else { format!("T{level}") };
                    if ui.button(short).on_hover_text(format!("{name} ({shortcut})")).clicked() {
                        set = Some(Format::Heading(level));
                    }
                }
            });
            ui.separator();
            set.map(BarAction::Format)
        }
        _ => {
            let (name, shortcut) = match item {
                Item::Bold => ("Negrita", "Ctrl+B"),
                Item::Italic => ("Cursiva", "Ctrl+I"),
                Item::Strike => ("Tachado", "Ctrl+Shift+X"),
                Item::Highlight => ("Resaltar", "Ctrl+Shift+H"),
                Item::Code => ("Código", "Ctrl+E"),
                Item::Bullet => ("Lista", "Ctrl+Shift+L"),
                Item::Numbered => ("Lista numerada", "Ctrl+Shift+O"),
                Item::Task => ("Tarea", "Ctrl+Shift+T"),
                Item::Quote => ("Cita", "Ctrl+Shift+Q"),
                Item::Link => ("Enlace", "Ctrl+K"),
                _ => return None,
            };
            row(ui, name, shortcut, true).then(|| plain_format(item)).flatten().map(BarAction::Format)
        }
    }
}

/// A menu row with a color dot and a name; true when clicked.
fn swatch_row(ui: &mut egui::Ui, color: Color32, name: &str) -> bool {
    let size = egui::vec2(ui.available_width().max(140.0), 24.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, 4.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    ui.painter().circle_filled(egui::pos2(rect.left() + 14.0, rect.center().y), 5.5, color);
    ui.painter().text(
        egui::pos2(rect.left() + 28.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        name,
        egui::FontId::proportional(14.0),
        color,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

fn separator(ui: &mut egui::Ui, colors: &Colors) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(9.0, 18.0), egui::Sense::hover());
    ui.painter().vline(rect.center().x, rect.y_range(), egui::Stroke::new(1.0, colors.outline));
}

/// The format a key press asks for, consuming it.
pub fn shortcut(ctx: &egui::Context) -> Option<Format> {
    use egui::Key;
    use egui::Modifiers;
    let cs = Modifiers::COMMAND | Modifiers::SHIFT;
    ctx.input_mut(|i| {
        // With Shift first: Ctrl patterns also match Ctrl+Shift.
        let shifted = [
            (Key::X, Format::Strike),
            (Key::H, Format::Highlight),
            (Key::L, Format::Bullet),
            (Key::O, Format::Numbered),
            (Key::T, Format::Task),
            (Key::Q, Format::Quote),
        ];
        for (key, format) in shifted {
            if i.consume_key(cs, key) {
                return Some(format);
            }
        }
        let plain = [
            (Key::B, Format::Bold),
            (Key::I, Format::Italic),
            (Key::E, Format::Code),
            (Key::K, Format::Link),
            (Key::Enter, Format::ToggleDone),
            (Key::Num1, Format::Heading(1)),
            (Key::Num2, Format::Heading(2)),
            (Key::Num3, Format::Heading(3)),
            (Key::Num0, Format::Heading(0)),
        ];
        plain.into_iter().find(|(key, _)| i.consume_key(Modifiers::COMMAND, *key)).map(|(_, f)| f)
    })
}

/// `#rgb` or `#rrggbb`.
pub fn parse_hex(value: &str) -> Option<Color32> {
    let v = value.trim().strip_prefix('#')?;
    let digit = |i: usize, len: usize| u8::from_str_radix(v.get(i..i + len)?, 16).ok();
    match v.len() {
        6 => Some(Color32::from_rgb(digit(0, 2)?, digit(2, 2)?, digit(4, 2)?)),
        3 => Some(Color32::from_rgb(digit(0, 1)? * 17, digit(1, 1)? * 17, digit(2, 1)? * 17)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Any two inline formats, one after the other, on a selected word or
    /// with the cursor in it: the word shows both, and no markup shows.
    #[test]
    fn inline_formats_combine() {
        use crate::markdown::MdStyle;
        use crate::markdown::layout_job;
        use egui::FontFamily;
        let style = MdStyle {
            size: 14.0,
            text: Color32::WHITE,
            weak: Color32::GRAY,
            marker: Color32::DARK_GRAY,
            accent: Color32::LIGHT_BLUE,
            code_bg: Color32::BLACK,
            highlight: Color32::YELLOW,
            cursor: None,
        };
        let red = Color32::from_rgb(255, 0, 0);
        let all = [Format::Bold, Format::Italic, Format::Strike, Format::Highlight, Format::Code, Format::Color(Some("#ff0000"))];
        let has = |f: &egui::text::TextFormat, format: Format| {
            let family = &f.font_id.family;
            let bold = *family == FontFamily::Name(crate::fonts::BOLD.into())
                || *family == FontFamily::Name(crate::fonts::MONO_BOLD.into());
            let mono = *family == FontFamily::Monospace || *family == FontFamily::Name(crate::fonts::MONO_BOLD.into());
            match format {
                Format::Bold => bold,
                Format::Italic => f.italics,
                Format::Strike => f.strikethrough != egui::Stroke::NONE,
                Format::Highlight => f.background == Color32::YELLOW,
                Format::Code => mono,
                Format::Color(_) => f.color == red,
                _ => unreachable!(),
            }
        };
        for a in all {
            for b in all.into_iter().filter(|b| *b != a) {
                for (anchor, at) in [(5, 10), (7, 7)] {
                    let first = apply("hola mundo fin", anchor, at, a);
                    let both = apply(&first.text, first.anchor, first.at, b);
                    let job = layout_job(&both.text, &style);
                    let shown: Vec<_> = job.sections.iter().filter(|s| s.format.color != Color32::TRANSPARENT).collect();
                    let visible: String = shown.iter().map(|s| &job.text[s.byte_range.start.0..s.byte_range.end.0]).collect();
                    assert_eq!(visible, "hola mundo fin", "{a:?} + {b:?}: {:?}", both.text);
                    let word = shown.iter().find(|s| job.text[s.byte_range.start.0..s.byte_range.end.0].contains("mundo")).unwrap();
                    assert!(has(&word.format, a) && has(&word.format, b), "{a:?} + {b:?}: {:?}", both.text);
                }
            }
        }
    }

    #[test]
    fn code_takes_other_markers_outside_and_comes_off_whole() {
        // A format in code goes around the code (inside it, it'd be literal).
        assert_eq!(run("a `co|de` b", Format::Bold), "a **`co|de`** b");
        assert_eq!(run("a `[code]` b", Format::Highlight), "a ==[`code`]== b");
        // Code on formatted text goes inside the markers.
        assert_eq!(run("a [**x**] b", Format::Code), "a **`[x]`** b");
        // Code in code: off, all of it, whatever is in it.
        assert_eq!(run("> `==*Es|to*==`", Format::Code), "> ==*Es|to*==");
    }

    /// Pressing any inline button twice, with other formats in between,
    /// takes off what it put: no markup piles up.
    #[test]
    fn styles_toggle_through_other_markup() {
        let color = Format::Color(Some("#fab387"));
        let press = |text: &str, at: usize, format: Format| {
            let e = apply(text, at, at, format);
            (e.text, e.at)
        };
        let inline = [Format::Bold, Format::Italic, Format::Strike, Format::Highlight, color];
        // A color comes off with "Sin color" (the same color again keeps it).
        let off = |f: Format| if matches!(f, Format::Color(_)) { Format::Color(None) } else { f };
        for a in inline {
            for b in inline.into_iter().filter(|b| *b != a) {
                // `a`, `b`, `a` off: only `b` stays; `b` off: plain.
                let (t, at) = press("Hola", 2, a);
                let (t, at) = press(&t, at, b);
                let (t, at) = press(&t, at, off(a));
                let (only_b, _) = press("Hola", 2, b);
                assert_eq!(t, only_b, "{a:?} {b:?}");
                let (t, _) = press(&t, at, off(b));
                assert_eq!(t, "Hola", "{a:?} {b:?}");
                // The same color twice: one span.
                let (t, at) = press("Hola", 2, a);
                let (t, at) = press(&t, at, b);
                let (t, _) = press(&t, at, b);
                if matches!(b, Format::Color(_)) {
                    assert_eq!(t.matches("<span").count(), 1, "{a:?} {b:?} {b:?}: {t}");
                }
            }
        }
    }

    #[test]
    fn the_link_button_toggles() {
        // `apply` with the cursor at the `|` (no selection markers: links
        // have brackets of their own).
        let link = |marked: &str| {
            let at = marked.find('|').unwrap();
            let e = apply(&marked.replace('|', ""), at, at, Format::Link);
            let mut chars: Vec<char> = e.text.chars().collect();
            chars.insert(e.at, '|');
            chars.into_iter().collect::<String>()
        };
        // On the word under the cursor; the cursor goes to type the address.
        assert_eq!(link("di Ho|la ya"), "di [Hola](|) ya");
        // Again, from the address or from the text: the link comes off.
        assert_eq!(link("di [Hola](|) ya"), "di Hola| ya");
        assert_eq!(link("di [Ho|la](http://x) ya"), "di Ho|la ya");
        // Twice in a row gets back to the start.
        assert_eq!(link(&link("di Ho|la ya")), "di Hola| ya");
    }

    #[test]
    fn the_bar_keeps_what_fits_and_never_ends_in_a_separator() {
        let compact = &ITEMS[3..];
        let all: f32 = compact.iter().map(|i| step(*i)).sum();
        assert_eq!(fitting(compact, all), compact.len());
        // B I S H A | ...: room for five buttons and the "more" one.
        assert_eq!(fitting(compact, 6.0 * BUTTON_STEP), 5);
        assert_eq!(&compact[..fitting(compact, 6.0 * BUTTON_STEP + SEPARATOR_STEP)], &compact[..5]);
        assert_eq!(fitting(compact, 10.0), 0);
        // Undo, redo and the separator: the separator goes.
        assert_eq!(fitting(&ITEMS, 3.0 * BUTTON_STEP + SEPARATOR_STEP), 2);
    }

    /// Applies `format` to a text with the selection marked by `[` and `]`,
    /// or the cursor by `|`; returns the result marked the same way.
    fn run(marked: &str, format: Format) -> String {
        let (text, anchor, at) = unmark(marked);
        let edit = apply(&text, anchor, at, format);
        mark(&edit)
    }

    fn unmark(marked: &str) -> (String, usize, usize) {
        let mut text = String::new();
        let (mut a, mut b) = (None, None);
        for c in marked.chars() {
            match c {
                '[' if a.is_none() && !marked.contains('|') => a = Some(text.chars().count()),
                ']' if a.is_some() && b.is_none() && !marked.contains('|') => b = Some(text.chars().count()),
                '|' => {
                    a = Some(text.chars().count());
                    b = a;
                }
                _ => text.push(c),
            }
        }
        (text, a.unwrap(), b.unwrap())
    }

    fn mark(edit: &Edit) -> String {
        let mut out = String::new();
        for (i, c) in edit.text.chars().chain(std::iter::once('\0')).enumerate() {
            if edit.anchor == edit.at && i == edit.at {
                out.push('|');
            } else if i == edit.anchor.min(edit.at) && edit.anchor != edit.at {
                out.push('[');
            } else if i == edit.anchor.max(edit.at) && edit.anchor != edit.at {
                out.push(']');
            }
            if c != '\0' {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn bold_toggles_on_the_selection_and_the_word() {
        assert_eq!(run("hola [mundo] feliz", Format::Bold), "hola **[mundo]** feliz");
        assert_eq!(run("hola **[mundo]** feliz", Format::Bold), "hola [mundo] feliz");
        assert_eq!(run("hola [**mundo**] feliz", Format::Bold), "hola [mundo] feliz");
        assert_eq!(run("hola mu|ndo", Format::Bold), "hola **mu|ndo**");
        assert_eq!(run("hola |", Format::Bold), "hola **|**");
        assert_eq!(run("hola **|**", Format::Bold), "hola |");
        // Spaces stay outside the markers.
        assert_eq!(run("[hola ]mundo", Format::Bold), "**[hola]** mundo");
    }

    #[test]
    fn italics_and_bold_nest() {
        assert_eq!(run("**[x]**", Format::Italic), "***[x]***");
        assert_eq!(run("***[x]***", Format::Italic), "**[x]**");
        assert_eq!(run("***[x]***", Format::Bold), "*[x]*");
        assert_eq!(run("*[x]*", Format::Italic), "[x]");
    }

    #[test]
    fn inline_formats_go_line_by_line() {
        assert_eq!(run("[- uno\n- dos]", Format::Bold), "[- **uno**\n- **dos**]");
        assert_eq!(run("[uno\n\ndos]", Format::Strike), "[~~uno~~\n\n~~dos~~]");
        // Off again, on every line: the selection shrinks with the text.
        assert_eq!(run("[- **uno**\n- **dos**]", Format::Bold), "[- uno\n- dos]");
    }

    #[test]
    fn colors_wrap_replace_and_come_off() {
        let red = Format::Color(Some("#f38ba8"));
        let blue = Format::Color(Some("#89b4fa"));
        assert_eq!(run("un [dato]", red), "un <span style=\"color:#f38ba8\">[dato]</span>");
        assert_eq!(
            run("un <span style=\"color:#f38ba8\">[dato]</span>", blue),
            "un <span style=\"color:#89b4fa\">[dato]</span>"
        );
        assert_eq!(run("un <span style=\"color:#f38ba8\">da|to</span>", Format::Color(None)), "un da|to");
        assert_eq!(run("un [<span style=\"color:#f38ba8\">dato</span>]", Format::Color(None)), "un [dato]");
    }

    #[test]
    fn line_formats_toggle_and_keep_the_cursor_in_place() {
        assert_eq!(run("hola|", Format::Heading(1)), "# hola|");
        assert_eq!(run("# hola|", Format::Heading(1)), "hola|");
        assert_eq!(run("# hola|", Format::Heading(2)), "## hola|");
        assert_eq!(run("## ho|la", Format::Heading(0)), "ho|la");
        assert_eq!(run("|", Format::Bullet), "- |");
        assert_eq!(run("[uno\ndos]", Format::Numbered), "1. [uno\n2. dos]");
        assert_eq!(run("- [uno\n- dos]", Format::Task), "- [ ] [uno\n- [ ] dos]");
        assert_eq!(run("- [ ] compra|r", Format::ToggleDone), "- [x] compra|r");
        assert_eq!(run("- [x] compra|r", Format::ToggleDone), "- [ ] compra|r");
        assert_eq!(run("- [ ] |hecho", Format::Task), "|hecho");
        assert_eq!(run("  cita|", Format::Quote), "  > cita|");
        assert_eq!(run("arriba\n[uno\n\ndos]\nabajo", Format::Quote), "arriba\n> [uno\n\n> dos]\nabajo");
    }

    #[test]
    fn links_put_the_cursor_where_to_type() {
        assert_eq!(run("ver [docs]", Format::Link), "ver [docs](|)");
        assert_eq!(run("[https://x.y]", Format::Link), "[|](https://x.y)");
    }
}

