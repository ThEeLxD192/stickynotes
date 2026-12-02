//! Live markdown styling for the text blocks. Every character stays in the
//! text (the editor edits the raw markdown); markup characters are dimmed
//! and the text they wrap gets its style.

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
        let family = if self.mono {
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

pub fn layout_job(text: &str, style: &MdStyle) -> LayoutJob {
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
    while let Some(line) = lines.next() {
        let chars: Vec<char> = line.chars().collect();
        let mut fmts = vec![base; chars.len()];
        style_line(&chars, &mut fmts, base, style, &mut in_fence);
        push_runs(&mut job, &chars, &fmts);
        if lines.peek().is_some() {
            job.append("\n", 0.0, base.to_text_format());
        }
    }
    job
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

fn style_line(chars: &[char], fmts: &mut [Fmt], base: Fmt, style: &MdStyle, in_fence: &mut bool) {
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
        return;
    }
    if *in_fence {
        for f in fmts.iter_mut() {
            f.mono = true;
            f.background = style.code_bg;
        }
        return;
    }

    // Horizontal rule.
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() >= 3 && ["-", "*", "_"].iter().any(|m| compact.chars().all(|c| c.to_string() == *m)) {
        fmts.iter_mut().for_each(marker);
        return;
    }

    // Heading: `#`..`######` and a space.
    let hashes = trimmed.chars().take_while(|&c| c == '#').count();
    if (1..=6).contains(&hashes) && trimmed.chars().nth(hashes) == Some(' ') {
        let size = base.size * [1.6, 1.4, 1.22, 1.1, 1.0, 1.0][hashes - 1];
        for f in fmts.iter_mut() {
            f.size = size;
            f.bold = true;
        }
        for f in &mut fmts[..indent + hashes + 1] {
            marker(f);
        }
        let heading = Fmt { size, bold: true, ..base };
        inline(chars, indent + hashes + 1, chars.len(), heading, fmts, style);
        return;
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
    inline(chars, start, chars.len(), body, fmts, style);
}

/// Position of `pat` in `chars[from..to]`.
fn find(chars: &[char], from: usize, to: usize, pat: &[char]) -> Option<usize> {
    (from..to.saturating_sub(pat.len() - 1)).find(|&i| chars[i..i + pat.len()] == *pat)
}

/// Inline markup inside `chars[from..to]`: code, bold, strikethrough,
/// italics and links.
fn inline(chars: &[char], from: usize, to: usize, base: Fmt, fmts: &mut [Fmt], style: &MdStyle) {
    let mut i = from;
    while i < to {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        let prev_alnum = i > 0 && chars[i - 1].is_alphanumeric();

        // `code`
        if c == '`' {
            if let Some(end) = find(chars, i + 1, to, &['`']) {
                fmts[i].color = style.marker;
                fmts[end].color = style.marker;
                for f in &mut fmts[i + 1..end] {
                    *f = Fmt { mono: true, background: style.code_bg, ..base };
                }
                i = end + 1;
                continue;
            }
        }

        // **bold**, __bold__ and ~~strike~~
        let pair = match (c, next) {
            ('*', Some('*')) => Some((['*', '*'], false)),
            ('_', Some('_')) if !prev_alnum => Some((['_', '_'], false)),
            ('~', Some('~')) => Some((['~', '~'], true)),
            _ => None,
        };
        if let Some((pat, strike)) = pair {
            if let Some(end) = find(chars, i + 2, to, &pat).filter(|&e| e > i + 2) {
                let inner = if strike { Fmt { strike: true, ..base } } else { Fmt { bold: true, ..base } };
                for k in (i..i + 2).chain(end..end + 2) {
                    fmts[k].color = style.marker;
                }
                for f in &mut fmts[i + 2..end] {
                    *f = Fmt { size: f.size, ..inner };
                }
                inline(chars, i + 2, end, inner, fmts, style);
                i = end + 2;
                continue;
            }
        }

        // *italic* and _italic_ (not inside words for `_`)
        if (c == '*' || (c == '_' && !prev_alnum)) && next.is_some_and(|n| !n.is_whitespace() && n != c) {
            if let Some(end) = find(chars, i + 1, to, &[c]).filter(|&e| {
                !chars[e - 1].is_whitespace()
                    && (c != '_' || !chars.get(e + 1).is_some_and(|n| n.is_alphanumeric()))
            }) {
                let inner = Fmt { italic: true, ..base };
                fmts[i].color = style.marker;
                fmts[end].color = style.marker;
                for f in &mut fmts[i + 1..end] {
                    f.italic = true;
                }
                inline(chars, i + 1, end, inner, fmts, style);
                i = end + 1;
                continue;
            }
        }

        // [text](url)
        if c == '[' {
            if let Some(close) = find(chars, i + 1, to, &[']', '(']) {
                if let Some(end) = find(chars, close + 2, to, &[')']) {
                    for f in &mut fmts[i + 1..close] {
                        f.color = style.accent;
                        f.underline = true;
                    }
                    for k in std::iter::once(i).chain(close..=end) {
                        fmts[k].color = style.marker;
                    }
                    i = end + 1;
                    continue;
                }
            }
        }

        i += 1;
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
            assert_eq!(layout_job(md, &style()).text, md);
        }
    }

    #[test]
    fn styles_the_wrapped_text_and_dims_markers() {
        let md = "texto **negrita** y *cursiva* `cod` [link](u)";
        let bold = |f: &TextFormat| f.font_id.family == FontFamily::Name(fonts::BOLD.into());
        assert_eq!(sections(md, bold), "negrita");
        assert_eq!(sections(md, |f| f.italics), "cursiva");
        assert_eq!(sections(md, |f| f.font_id.family == FontFamily::Monospace), "cod");
        assert_eq!(sections(md, |f| f.underline != Stroke::NONE), "link");
        assert_eq!(sections(md, |f| f.color == Color32::DARK_GRAY), "**|**|*|*|`|`|[|](u)");
    }

    #[test]
    fn snake_case_is_not_italic() {
        assert_eq!(sections("mi_variable_larga", |f| f.italics), "");
    }

    #[test]
    fn headings_are_bigger_and_tasks_struck() {
        let big = sections("# Hola\nnormal", |f| f.font_id.size > 14.0);
        assert_eq!(big, "# |Hola");
        assert_eq!(sections("- [x] listo", |f| f.strikethrough != Stroke::NONE), "listo");
    }
}
