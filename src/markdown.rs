//! Live markdown styling for the text blocks. Every character stays in the
//! text (the editor edits the raw markdown), but markup only shows, dimmed,
//! while the cursor is in what it marks up (like Obsidian's live preview);
//! elsewhere only the style it gives shows.

use crate::fonts;
use egui::Color32;
use egui::FontFamily;
use egui::FontId;
use egui::Stroke;
use egui::text::LayoutJob;
use egui::text::TextFormat;

#[derive(Clone, Copy, Debug)]
pub struct MdStyle {
    pub size: f32,
    pub text: Color32,
    pub weak: Color32,
    pub marker: Color32,
    pub accent: Color32,
    pub code_bg: Color32,
    /// Behind `==highlighted==` text.
    pub highlight: Color32,
    /// Where the text cursor is (a character index), if in this text:
    /// markup never shows, but a link's address does while the cursor is
    /// in it.
    pub cursor: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Fmt {
    size: f32,
    bold: bool,
    italic: bool,
    mono: bool,
    strike: bool,
    underline: bool,
    color: Color32,
    background: Color32,
}

impl Fmt {
    fn to_text_format(self) -> TextFormat {
        let family = if self.mono && self.bold {
            FontFamily::Name(fonts::MONO_BOLD.into())
        } else if self.mono {
            FontFamily::Monospace
        } else if self.bold {
            FontFamily::Name(fonts::BOLD.into())
        } else {
            FontFamily::Proportional
        };
        let size = if self.mono { self.size * 0.93 } else { self.size };
        TextFormat {
            font_id: FontId::new(size, family),
            color: self.color,
            background: self.background,
            italics: self.italic,
            strikethrough: if self.strike { Stroke::new(1.0, self.color) } else { Stroke::NONE },
            underline: if self.underline { Stroke::new(1.0, self.color) } else { Stroke::NONE },
            ..Default::default()
        }
    }
}

/// Hidden markup: characters `start..end` of the text, and where a cursor
/// that lands inside belongs (the edge next to the text it marks up).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Run {
    pub start: usize,
    pub end: usize,
    pub inner: usize,
}

/// What some markup does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Heading,
    Bold,
    Italic,
    Strike,
    Highlight,
    Code,
    Color,
    Link,
}

/// Something marked up: characters `start..end` of the text, markup
/// included, and the text it marks up, `content`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
    pub content: (usize, usize),
}

#[derive(Default)]
struct Found {
    runs: Vec<Run>,
    spans: Vec<Span>,
}

impl Found {
    fn shifted(self, by: usize) -> Self {
        Found {
            runs: self.runs.into_iter().map(|r| Run { start: r.start + by, end: r.end + by, inner: r.inner + by }).collect(),
            spans: self
                .spans
                .into_iter()
                .map(|s| Span { start: s.start + by, end: s.end + by, content: (s.content.0 + by, s.content.1 + by), ..s })
                .collect(),
        }
    }
}

/// The markup of a text, as the editor hides it.
pub struct Markup {
    /// Per character: whether it is hidden markup.
    pub hidden: Vec<bool>,
    pub runs: Vec<Run>,
    pub spans: Vec<Span>,
}

impl Markup {
    /// `cursor`: as for [`MdStyle::cursor`].
    pub fn of(text: &str, cursor: Option<usize>) -> Self {
        let style = MdStyle {
            size: 14.0,
            text: Color32::WHITE,
            weak: Color32::WHITE,
            marker: Color32::WHITE,
            accent: Color32::WHITE,
            code_bg: Color32::WHITE,
            highlight: Color32::WHITE,
            cursor,
        };
        let (_, found) = build(text, &style);
        let mut hidden = vec![false; text.chars().count()];
        for r in &found.runs {
            hidden[r.start..r.end].iter_mut().for_each(|h| *h = true);
        }
        Markup { hidden, runs: found.runs, spans: found.spans }
    }

    pub fn is_hidden(&self, i: usize) -> bool {
        self.hidden.get(i).copied().unwrap_or(false)
    }
}

pub fn layout_job(text: &str, style: &MdStyle) -> LayoutJob {
    build(text, style).0
}

/// Where a cursor at `at` goes instead, if it fell inside markup that was
/// hidden (with `style`'s cursor): there it would split the markup.
pub fn snap(text: &str, style: &MdStyle, at: usize) -> Option<usize> {
    let (_, found) = build(text, style);
    found.runs.iter().find(|r| at > r.start && at < r.end).map(|r| r.inner)
}

fn build(text: &str, style: &MdStyle) -> (LayoutJob, Found) {
    let mut found = Found::default();
    let base = Fmt {
        size: style.size,
        bold: false,
        italic: false,
        mono: false,
        strike: false,
        underline: false,
        color: style.text,
        background: Color32::TRANSPARENT,
    };
    let mut job = LayoutJob::default();
    let mut in_fence = false;
    let mut lines = text.split('\n').peekable();
    let mut line_start = 0;
    while let Some(line) = lines.next() {
        let chars: Vec<char> = line.chars().collect();
        let mut chars = chars;
        let mut fmts = vec![base; chars.len()];
        // The cursor, relative to this line, if it is on it.
        let cursor = style.cursor.and_then(|c| c.checked_sub(line_start)).filter(|&c| c <= chars.len());
        let line_style = MdStyle { cursor, ..*style };
        let mut line = Found::default();
        if let Some(at) = style_line(&chars, &mut fmts, base, &line_style, &mut in_fence, &mut line) {
            // A list's `-` shows as a bullet (one char for one: the cursor
            // positions stay the same).
            chars[at] = '•';
        }
        let line = line.shifted(line_start);
        found.runs.extend(line.runs);
        found.spans.extend(line.spans);
        line_start += chars.len() + 1;
        push_runs(&mut job, &chars, &fmts);
        if lines.peek().is_some() {
            job.append("\n", 0.0, base.to_text_format());
        }
    }
    (job, found)
}

/// Appends the characters, one section per run of equal formatting.
fn push_runs(job: &mut LayoutJob, chars: &[char], fmts: &[Fmt]) {
    let mut start = 0;
    while start < chars.len() {
        let mut end = start + 1;
        while end < chars.len() && fmts[end] == fmts[start] {
            end += 1;
        }
        let run: String = chars[start..end].iter().collect();
        job.append(&run, 0.0, fmts[start].to_text_format());
        start = end;
    }
}

/// Styles a line; returns where its list bullet (`-`, `*` or `+`) is, if
/// it has one.
fn style_line(
    chars: &[char],
    fmts: &mut [Fmt],
    base: Fmt,
    style: &MdStyle,
    in_fence: &mut bool,
    found: &mut Found,
) -> Option<usize> {
    let line: String = chars.iter().collect();
    let trimmed = line.trim_start();
    let indent = chars.len() - trimmed.chars().count();
    let marker = |f: &mut Fmt| f.color = style.marker;

    if trimmed.starts_with("```") {
        *in_fence = !*in_fence;
        for f in fmts.iter_mut() {
            f.mono = true;
            marker(f);
        }
        return None;
    }
    if *in_fence {
        for f in fmts.iter_mut() {
            f.mono = true;
            f.background = style.code_bg;
        }
        return None;
    }

    // Horizontal rule.
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() >= 3 && ["-", "*", "_"].iter().any(|m| compact.chars().all(|c| c.to_string() == *m)) {
        fmts.iter_mut().for_each(marker);
        return None;
    }

    // Heading: `#`..`######` and a space.
    let hashes = trimmed.chars().take_while(|&c| c == '#').count();
    if (1..=6).contains(&hashes) && trimmed.chars().nth(hashes) == Some(' ') {
        let size = base.size * [1.6, 1.4, 1.22, 1.1, 1.0, 1.0][hashes - 1];
        for f in fmts.iter_mut() {
            f.size = size;
            f.bold = true;
        }
        markup(fmts, Kind::Heading, 0..indent + hashes + 1, (0, chars.len()), false, style, found);
        let heading = Fmt { size, bold: true, ..base };
        inline(chars, indent + hashes + 1, chars.len(), heading, fmts, style, found);
        return None;
    }

    let mut start = indent;
    let mut body = base;

    // Quote.
    if trimmed.starts_with('>') {
        let width = if trimmed.starts_with("> ") { 2 } else { 1 };
        for f in &mut fmts[start..start + width] {
            marker(f);
        }
        start += width;
        body.color = style.weak;
        body.italic = true;
    }

    // List item: `-`, `*`, `+` or `1.` / `1)` and a space; then maybe a task box.
    let rest: String = chars[start..].iter().collect();
    let bullet = if rest.starts_with("- ") || rest.starts_with("* ") || rest.starts_with("+ ") {
        Some(2)
    } else {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        let after: String = rest.chars().skip(digits).take(2).collect();
        (digits > 0 && (after == ". " || after == ") ")).then_some(digits + 2)
    };
    let dot = (bullet == Some(2)).then_some(start);
    if let Some(width) = bullet {
        for f in &mut fmts[start..start + width] {
            f.color = style.accent;
        }
        start += width;
        let rest: String = chars[start..].iter().collect();
        let task = ["[ ] ", "[x] ", "[X] "].iter().find(|b| rest.starts_with(**b));
        if let Some(task) = task {
            for f in &mut fmts[start..start + 4] {
                f.color = style.accent;
                f.mono = true;
            }
            start += 4;
            if task != &"[ ] " {
                body.strike = true;
                body.color = style.weak;
            }
        }
    }

    for f in &mut fmts[start..] {
        *f = Fmt { size: f.size, ..body };
    }
    inline(chars, start, chars.len(), body, fmts, style, found);
    dot
}

const SPAN_CLOSE: [char; 7] = ['<', '/', 's', 'p', 'a', 'n', '>'];

/// `<span style="color:VALUE">` at `at`: where it ends and the color.
fn color_span_open(chars: &[char], at: usize, to: usize) -> Option<(usize, Color32)> {
    const OPEN: &str = "<span style=\"color:";
    let rest: String = chars[at..to].iter().take(48).collect();
    let after = rest.strip_prefix(OPEN)?;
    let end = after.find("\">")?;
    let color = css_color(after[..end].trim().trim_end_matches(';'))?;
    let len = OPEN.chars().count() + after[..end].chars().count() + 2;
    Some((at + len, color))
}

/// A CSS color: `#rgb`, `#rrggbb` or a few common names (shown in the
/// note palette's tone, so they read well on the dark theme).
fn css_color(value: &str) -> Option<Color32> {
    if let Some(color) = crate::format::parse_hex(value) {
        return Some(color);
    }
    let name = match value.to_ascii_lowercase().as_str() {
        "red" => "Rojo",
        "orange" => "Naranja",
        "yellow" => "Amarillo",
        "green" => "Verde",
        "blue" => "Azul",
        "purple" | "violet" => "Morado",
        "gray" | "grey" => "Gris",
        _ => return None,
    };
    crate::format::TEXT_COLORS
        .iter()
        .find(|(n, _)| *n == name)
        .and_then(|(_, hex)| crate::format::parse_hex(hex))
}

/// Position of `pat` in `chars[from..to]`.
fn find(chars: &[char], from: usize, to: usize, pat: &[char]) -> Option<usize> {
    (from..to.saturating_sub(pat.len() - 1)).find(|&i| chars[i..i + pat.len()] == *pat)
}

/// Font size of hidden markup: small enough that even a long link or color
/// tag takes no visible room.
const HIDDEN_SIZE: f32 = 0.05;

/// Styles markup characters: dimmed while the cursor is in `span` (the
/// marked-up text, its markup included), next to invisible otherwise.
#[allow(clippy::too_many_arguments)]
fn markup(
    fmts: &mut [Fmt],
    kind: Kind,
    at: impl IntoIterator<Item = usize>,
    span: (usize, usize),
    editing: bool,
    style: &MdStyle,
    found: &mut Found,
) {
    let at: Vec<usize> = at.into_iter().collect();
    if !editing {
        let content: Vec<usize> = (span.0..span.1).filter(|k| !at.contains(k)).collect();
        let content = match (content.first(), content.last()) {
            (Some(&first), Some(&last)) => (first, last + 1),
            _ => (span.1, span.1),
        };
        found.spans.push(Span { kind, start: span.0, end: span.1, content });
        // Consecutive characters make one run; its inner edge is the side
        // of the marked-up text.
        let mut k = 0;
        while k < at.len() {
            let start = at[k];
            while k + 1 < at.len() && at[k + 1] == at[k] + 1 {
                k += 1;
            }
            let end = at[k] + 1;
            let inner = if start == span.0 { end } else { start };
            found.runs.push(Run { start, end, inner });
            k += 1;
        }
    }
    for k in at {
        let f = &mut fmts[k];
        f.strike = false;
        f.underline = false;
        f.italic = false;
        f.background = Color32::TRANSPARENT;
        if editing {
            f.color = style.marker;
        } else {
            f.color = Color32::TRANSPARENT;
            f.size = HIDDEN_SIZE;
        }
    }
}

/// A run of `*`, `_`, `~` or `=`: what may open or close a style
/// (CommonMark's delimiter runs). `lo..hi` is what is still unmatched: a
/// closer gives its markers from the start, an opener from the end.
struct Delim {
    c: char,
    len: usize,
    lo: usize,
    hi: usize,
    can_open: bool,
    can_close: bool,
    alive: bool,
}

/// Whitespace and punctuation as CommonMark's flanking rules see them: the
/// edges of the line count as whitespace.
fn flanking(chars: &[char], start: usize, end: usize) -> (bool, bool) {
    let before = start.checked_sub(1).map(|i| chars[i]);
    let after = chars.get(end).copied();
    let space = |c: Option<char>| c.is_none_or(char::is_whitespace);
    let punct = |c: Option<char>| c.is_some_and(|c| !c.is_alphanumeric() && !c.is_whitespace());
    let left = !space(after) && (!punct(after) || space(before) || punct(before));
    let right = !space(before) && (!punct(before) || space(after) || punct(after));
    (left, right)
}

/// Inline markup inside `chars[from..to]`: code, colored spans and links
/// first (what's inside code is literal), then bold, italics,
/// strikethrough and highlight, paired the way CommonMark (and so
/// Obsidian) pairs them: `***a** b*` is "a" bold inside an italic.
fn inline(chars: &[char], from: usize, to: usize, base: Fmt, fmts: &mut [Fmt], style: &MdStyle, found: &mut Found) {
    let mut delims: Vec<Delim> = Vec::new();
    let mut i = from;
    while i < to {
        let c = chars[i];

        // `code`
        if c == '`'
            && let Some(end) = find(chars, i + 1, to, &['`'])
        {
            // Highlighted code keeps the highlight.
            let background = if base.background == Color32::TRANSPARENT { style.code_bg } else { base.background };
            for f in &mut fmts[i + 1..end] {
                *f = Fmt { mono: true, background, ..base };
            }
            markup(fmts, Kind::Code, [i, end], (i, end + 1), false, style, found);
            i = end + 1;
            continue;
        }

        // <span style="color:#hex">colored</span>
        if c == '<'
            && let Some((open_end, color)) = color_span_open(chars, i, to)
            && let Some(close) = find(chars, open_end, to, &SPAN_CLOSE)
        {
            let end = close + SPAN_CLOSE.len();
            let inner = Fmt { color, ..base };
            for f in &mut fmts[open_end..close] {
                *f = Fmt { size: f.size, ..inner };
            }
            inline(chars, open_end, close, inner, fmts, style, found);
            markup(fmts, Kind::Color, (i..open_end).chain(close..end), (i, end), false, style, found);
            i = end;
            continue;
        }

        // [text](url)
        if c == '['
            && let Some(close) = find(chars, i + 1, to, &[']', '('])
            && let Some(end) = find(chars, close + 2, to, &[')'])
        {
            let text = Fmt { color: style.accent, underline: true, ..base };
            for f in &mut fmts[i + 1..close] {
                *f = Fmt { size: f.size, ..text };
            }
            inline(chars, i + 1, close, text, fmts, style, found);
            // The address shows, dimmed, while the cursor is in it: it's
            // typed there (the link button leaves the cursor in it).
            if style.cursor.is_some_and(|c| c > close + 1 && c <= end) {
                markup(fmts, Kind::Link, [i], (i, close), false, style, found);
                markup(fmts, Kind::Link, close..=end, (close, end + 1), true, style, found);
            } else {
                markup(fmts, Kind::Link, std::iter::once(i).chain(close..=end), (i, end + 1), false, style, found);
            }
            i = end + 1;
            continue;
        }

        if matches!(c, '*' | '_' | '~' | '=') {
            let len = chars[i..to].iter().take_while(|&&x| x == c).count();
            let (left, right) = flanking(chars, i, i + len);
            let (can_open, can_close) = if c == '_' {
                // Not inside words: snake_case stays as it is.
                let before = i.checked_sub(1).map(|k| chars[k]);
                let after = chars.get(i + len).copied();
                let punct = |c: Option<char>| c.is_some_and(|c| !c.is_alphanumeric() && !c.is_whitespace());
                (left && (!right || punct(before)), right && (!left || punct(after)))
            } else {
                (left, right)
            };
            delims.push(Delim { c, len, lo: i, hi: i + len, can_open, can_close, alive: true });
            i += len;
            continue;
        }
        i += 1;
    }

    // Pair closers with the nearest opener before them.
    struct Match {
        c: char,
        n: usize,
        open: (usize, usize),
        close: (usize, usize),
    }
    let mut matches: Vec<Match> = Vec::new();
    let mut ci = 0;
    while ci < delims.len() {
        let closer = &delims[ci];
        if !closer.alive || !closer.can_close || closer.lo == closer.hi {
            ci += 1;
            continue;
        }
        let opener = (0..ci).rev().find(|&oi| {
            let o = &delims[oi];
            if !o.alive || !o.can_open || o.c != closer.c || o.lo == o.hi {
                return false;
            }
            match o.c {
                // `~~` and `==` pair as pairs.
                '~' | '=' => o.hi - o.lo == 2 && closer.hi - closer.lo == 2,
                // The rule of 3: `*a**` doesn't pair `*` with `**`.
                _ => {
                    let both = o.can_close || closer.can_open;
                    !(both && (o.len + closer.len).is_multiple_of(3) && !(o.len.is_multiple_of(3) && closer.len.is_multiple_of(3)))
                }
            }
        });
        let Some(oi) = opener else {
            ci += 1;
            continue;
        };
        let c = delims[ci].c;
        let n = if matches!(c, '*' | '_') && (delims[oi].hi - delims[oi].lo < 2 || delims[ci].hi - delims[ci].lo < 2) {
            1
        } else {
            2
        };
        let open = (delims[oi].hi - n, delims[oi].hi);
        delims[oi].hi -= n;
        let close = (delims[ci].lo, delims[ci].lo + n);
        delims[ci].lo += n;
        // What's between them can no longer pair across.
        for d in &mut delims[oi + 1..ci] {
            d.alive = false;
        }
        matches.push(Match { c, n, open, close });
    }

    // Styles first, then the markup (it may be inside another style).
    for m in &matches {
        for f in &mut fmts[m.open.1..m.close.0] {
            match (m.c, m.n) {
                ('~', _) => f.strike = true,
                ('=', _) => f.background = style.highlight,
                (_, 2) => f.bold = true,
                _ => f.italic = true,
            }
        }
    }
    for m in &matches {
        let kind = match (m.c, m.n) {
            ('~', _) => Kind::Strike,
            ('=', _) => Kind::Highlight,
            (_, 2) => Kind::Bold,
            _ => Kind::Italic,
        };
        markup(fmts, kind, (m.open.0..m.open.1).chain(m.close.0..m.close.1), (m.open.0, m.close.1), false, style, found);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style() -> MdStyle {
        MdStyle {
            size: 14.0,
            text: Color32::WHITE,
            weak: Color32::GRAY,
            marker: Color32::DARK_GRAY,
            accent: Color32::RED,
            code_bg: Color32::BLACK,
            highlight: Color32::YELLOW,
            cursor: None,
        }
    }

    /// Text of the sections whose format matches `pred`, joined with `|`.
    fn sections(md: &str, pred: impl Fn(&TextFormat) -> bool) -> String {
        let job = layout_job(md, &style());
        job.sections
            .iter()
            .filter(|s| pred(&s.format))
            .map(|s| &job.text[s.byte_range.start.0..s.byte_range.end.0])
            .collect::<Vec<_>>()
            .join("|")
    }

    #[test]
    fn keeps_every_character() {
        for md in [
            "",
            "# Título\ntexto **negrita** y *cursiva* `código`\n- [x] hecho\n> cita",
            "snake_case_name y __bold__ ~~tachado~~ [enlace](http://x.y)",
            "```\nfn main() {}\n```\nñandú — ¿qué?",
            "**sin cerrar y *tampoco",
        ] {
            // Only a list's dash changes, one char for one.
            assert_eq!(layout_job(md, &style()).text, md.replace("\n- ", "\n• "));
        }
    }

    #[test]
    fn styles_the_wrapped_text_and_hides_markers() {
        let md = "texto **negrita** y *cursiva* `cod` [link](u)";
        let bold = |f: &TextFormat| f.font_id.family == FontFamily::Name(fonts::BOLD.into());
        assert_eq!(sections(md, bold), "negrita");
        assert_eq!(sections(md, |f| f.italics), "cursiva");
        assert_eq!(sections(md, |f| f.font_id.family == FontFamily::Monospace), "cod");
        assert_eq!(sections(md, |f| f.underline != Stroke::NONE), "link");
        // The markup is hidden, with the cursor anywhere.
        let hidden = |f: &TextFormat| f.color == Color32::TRANSPARENT && f.font_id.size < 2.0;
        assert_eq!(sections(md, hidden), "**|**|*|*|`|`|[|](u)");
        for cursor in [None, Some(9), Some(17)] {
            let job = layout_job(md, &MdStyle { cursor, ..style() });
            assert!(job.sections.iter().all(|s| s.format.color != Color32::DARK_GRAY), "{cursor:?}");
        }
    }

    #[test]
    fn a_link_address_shows_while_the_cursor_is_in_it() {
        let md = "ver [esto](http://x.y) y";
        let dim = |cursor| {
            let job = layout_job(md, &MdStyle { cursor, ..style() });
            job.sections
                .iter()
                .filter(|s| s.format.color == Color32::DARK_GRAY)
                .map(|s| job.text[s.byte_range.start.0..s.byte_range.end.0].to_owned())
                .collect::<String>()
        };
        let address = md.find("http").unwrap();
        assert_eq!(dim(Some(address + 3)), "](http://x.y)");
        // Right after `(` (where the link button leaves it) and before `)`.
        assert_eq!(dim(Some(address)), "](http://x.y)");
        assert_eq!(dim(Some(md.find(')').unwrap())), "](http://x.y)");
        // In the text, after the link, or nowhere: hidden.
        assert_eq!(dim(Some(md.find("sto").unwrap())), "");
        assert_eq!(dim(Some(md.find(") y").unwrap() + 1)), "");
        assert_eq!(dim(None), "");
    }

    #[test]
    fn colors_and_highlights() {
        let md = "a <span style=\"color:#ff0000\">rojo **y negrita**</span> ==ojo== b";
        assert_eq!(layout_job(md, &style()).text, md);
        let red = Color32::from_rgb(255, 0, 0);
        assert_eq!(sections(md, |f| f.color == red), "rojo |y negrita");
        assert_eq!(sections(md, |f| f.background == Color32::YELLOW), "ojo");
        let span = "a\nb <span style=\"color:red\">x</span>";
        let tags = |cursor| {
            let job = layout_job(span, &MdStyle { cursor, ..style() });
            job.sections
                .iter()
                .filter(|s| s.format.font_id.size < 14.0)
                .map(|s| (job.text[s.byte_range.start.0..s.byte_range.end.0].to_owned(), s.format.font_id.size > 2.0))
                .collect::<Vec<_>>()
        };
        let open = "<span style=\"color:red\">".to_owned();
        let close = "</span>".to_owned();
        // Hidden, wherever the cursor is.
        for cursor in [None, Some(1), Some(2 + 2 + 3)] {
            assert_eq!(tags(cursor), vec![(open.clone(), false), (close.clone(), false)]);
        }
        // Not a color span: left alone.
        assert_eq!(sections("<b>x</b>", |f| f.font_id.size < 14.0), "");
    }

    #[test]
    fn a_cursor_inside_hidden_markup_goes_next_to_the_text() {
        let md = "a **b** <span style=\"color:red\">c</span> [d](url)";
        let hidden = style();
        // Between the closing stars: before them, still bold.
        assert_eq!(snap(md, &hidden, 6), Some(5));
        // Between the opening stars: after them.
        assert_eq!(snap(md, &hidden, 3), Some(4));
        // In the color tags and the url.
        let open = md.find("<span").unwrap();
        let text = md.find("c<").unwrap();
        assert_eq!(snap(md, &hidden, open + 5), Some(text));
        assert_eq!(snap(md, &hidden, text + 3), Some(text + 1));
        let url = md.find("url").unwrap();
        assert_eq!(snap(md, &hidden, url + 1), Some(md.find("](").unwrap()));
        // Edges and plain text stay.
        assert_eq!(snap(md, &hidden, 2), None);
        assert_eq!(snap(md, &hidden, 0), None);
        // A shown address (the cursor was in it): the click is where it looks.
        let shown = MdStyle { cursor: Some(url), ..style() };
        assert_eq!(snap(md, &shown, url + 1), None);
    }

    /// The visible text of each section, with its styles: B(old), I(talic),
    /// S(trike), H(ighlight).
    fn styled(md: &str) -> String {
        let job = layout_job(md, &style());
        job.sections
            .iter()
            .filter(|s| s.format.color != Color32::TRANSPARENT)
            .map(|s| {
                let f = &s.format;
                let mut tags = String::new();
                if f.font_id.family == FontFamily::Name(fonts::BOLD.into()) {
                    tags.push('B');
                }
                if f.italics {
                    tags.push('I');
                }
                if f.strikethrough != Stroke::NONE {
                    tags.push('S');
                }
                if f.background == Color32::YELLOW {
                    tags.push('H');
                }
                format!("{}[{tags}]", &job.text[s.byte_range.start.0..s.byte_range.end.0])
            })
            .collect::<Vec<_>>()
            .join("")
    }

    #[test]
    fn nested_styles_pair_like_commonmark() {
        // An italic line with a bold word, an italic one and a struck one.
        assert_eq!(
            styled("- [ ] ***Hola** *Como* ~~estas?~~*"),
            "• [][ ] []Hola[BI] [I]Como[I] [I]estas?[IS]"
        );
        assert_eq!(styled("***x***"), "x[BI]");
        assert_eq!(styled("*a **b** c*"), "a [I]b[BI] c[I]");
        assert_eq!(styled("**a *b* c**"), "a [B]b[BI] c[B]");
        assert_eq!(styled("==**a** b=="), "a[BH] b[H]");
        // Unpaired markup stays as text.
        assert_eq!(styled("2 * 3 = 6 y 2*3"), "2 * 3 = 6 y 2*3[]");
        assert_eq!(styled("**sin cerrar"), "**sin cerrar[]");
    }

    #[test]
    fn list_dashes_show_as_bullets() {
        let shown = |md: &str| layout_job(md, &style()).text;
        assert_eq!(shown("- uno\n  * dos\n+ tres"), "• uno\n  • dos\n• tres");
        assert_eq!(shown("- [ ] tarea\n> - cita"), "• [ ] tarea\n> • cita");
        // Not a list: a rule, a dash in the text, a numbered item.
        assert_eq!(shown("---\na - b\n1. x"), "---\na - b\n1. x");
    }

    #[test]
    fn snake_case_is_not_italic() {
        assert_eq!(sections("mi_variable_larga", |f| f.italics), "");
    }

    #[test]
    fn headings_are_bigger_and_tasks_struck() {
        let big = sections("# Hola\nnormal", |f| f.font_id.size > 14.0);
        assert_eq!(big, "Hola");
        // Even with the cursor on its line, the `# ` doesn't show.
        let job = layout_job("# Hola\nnormal", &MdStyle { cursor: Some(4), ..style() });
        assert_eq!(&job.text[job.sections[0].byte_range.start.0..job.sections[0].byte_range.end.0], "# ");
        assert_eq!(job.sections[0].format.color, Color32::TRANSPARENT);
        assert_eq!(sections("- [x] listo", |f| f.strikethrough != Stroke::NONE), "listo");
    }
}
