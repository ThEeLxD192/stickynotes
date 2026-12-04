//! Editing text whose markup is hidden: the markup (`**`, `==`, a link's
//! address…) is in the file but never shows, so the cursor skips over it,
//! and deleting never leaves half of it behind.

use crate::markdown::Markup;

/// An edit the text field made, put right so it keeps the markup whole:
/// the new text and where the cursor goes, or `None` if it was fine.
///
/// - Deleting only hidden markup (Backspace right after `**bold**`)
///   deletes the visible character next to it instead.
/// - A deletion keeps the markup it crosses (`**bo|ld**` to past the
///   end), unless it takes all the text it marks up: then the markup goes
///   too, so no empty `****` stays behind.
pub fn fix_edit(before: &str, after: &str, cursor_before: Option<usize>) -> Option<(String, usize)> {
    let b: Vec<char> = before.chars().collect();
    let a: Vec<char> = after.chars().collect();
    let prefix = b.iter().zip(&a).take_while(|(x, y)| x == y).count();
    let max_suffix = b.len().min(a.len()) - prefix;
    let suffix = b.iter().rev().zip(a.iter().rev()).take(max_suffix).take_while(|(x, y)| x == y).count();
    let removed = prefix..b.len() - suffix;
    let inserted: Vec<char> = a[prefix..a.len() - suffix].to_vec();
    if removed.is_empty() {
        return None;
    }
    let markup = Markup::of(before, cursor_before);
    let mut delete: Vec<bool> = (0..b.len()).map(|i| removed.contains(&i) && !markup.is_hidden(i)).collect();
    // Where the cursor ends up, in `before`'s positions.
    let mut cursor = removed.start;

    if inserted.is_empty() && !delete.iter().any(|&d| d) {
        // Only hidden markup went: delete the visible character beyond it,
        // backwards for Backspace (the cursor was after it), else forwards.
        let backwards = cursor_before == Some(removed.end);
        let target = if backwards {
            (0..removed.start).rev().find(|&i| !markup.is_hidden(i))
        } else {
            (removed.end..b.len()).find(|&i| !markup.is_hidden(i))
        };
        match target {
            Some(i) => {
                delete[i] = true;
                // Backspace: where the letter was; Delete: where it stood.
                cursor = if backwards { i } else { cursor_before.unwrap_or(removed.start) };
            }
            // Nothing visible to delete there: nothing happens.
            None => return Some((before.to_owned(), cursor_before.unwrap_or(removed.start).min(b.len()))),
        }
    }
    if inserted.is_empty() {
        // Marked-up text all gone: its markup too.
        for span in &markup.spans {
            let (cs, ce) = span.content;
            if cs < ce && (cs..ce).all(|i| delete[i]) {
                delete[span.start..span.end].iter_mut().for_each(|d| *d = true);
            }
        }
    }
    let same = (0..b.len()).all(|i| delete[i] == removed.contains(&i));
    if same {
        return None;
    }
    let mut text = String::new();
    let mut new_cursor = 0;
    for (i, &c) in b.iter().enumerate() {
        if i == cursor {
            text.extend(&inserted);
            new_cursor = text.chars().count();
        }
        if !delete[i] {
            text.push(c);
        }
    }
    if cursor >= b.len() {
        text.extend(&inserted);
        new_cursor = text.chars().count();
    }
    Some((text, new_cursor))
}

/// Where a cursor that moved from `from` to `to` (the text unchanged)
/// should be instead, if the move crossed only hidden markup (it would
/// look like the cursor didn't move) or stopped inside it.
pub fn fix_cursor(text: &str, from: usize, to: usize) -> Option<usize> {
    if from == to {
        return None;
    }
    let markup = Markup::of(text, Some(from));
    let len = markup.hidden.len();
    let hidden = |i: usize| markup.is_hidden(i);
    let fixed = if to > from {
        if (from..to).all(hidden) {
            // Past the hidden characters, and one visible one.
            let mut q = to;
            while q < len && hidden(q) {
                q += 1;
            }
            if q < len { q + 1 } else { q }
        } else {
            out_of_run(&markup, to, true)
        }
    } else if (to..from).all(hidden) {
        let mut q = to;
        while q > 0 && hidden(q - 1) {
            q -= 1;
        }
        q.saturating_sub(1)
    } else {
        out_of_run(&markup, to, false)
    };
    (fixed != to).then_some(fixed)
}

/// `at`, or the edge of the hidden run it is inside of, in the direction
/// of the move.
fn out_of_run(markup: &Markup, at: usize, forward: bool) -> usize {
    match markup.runs.iter().find(|r| at > r.start && at < r.end) {
        Some(r) if forward => r.end,
        Some(r) => r.start,
        None => at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `edit` with the cursor marked `|` before and after.
    fn edit(before: &str, after: &str) -> Option<String> {
        let cursor = before.chars().position(|c| c == '|');
        let before = before.replace('|', "");
        fix_edit(&before, after, cursor).map(|(text, at)| {
            let mut chars: Vec<char> = text.chars().collect();
            chars.insert(at, '|');
            chars.into_iter().collect()
        })
    }

    #[test]
    fn backspace_after_hidden_markup_deletes_the_letter() {
        // The field deleted the last `*`; the `o` goes instead.
        assert_eq!(edit("hola **mundo**| fin", "hola **mundo* fin").as_deref(), Some("hola **mund|** fin"));
        // Delete before the opening markup: the `m` goes.
        assert_eq!(edit("hola |**mundo** fin", "hola *mundo** fin").as_deref(), Some("hola |**undo** fin"));
        // The last letter: the markup goes with it.
        assert_eq!(edit("a **b**| c", "a **b* c").as_deref(), Some("a | c"));
        // A plain letter: nothing to fix.
        assert_eq!(edit("hola **mundo** fin|", "hola **mundo** fi"), None);
    }

    #[test]
    fn deleting_a_selection_keeps_or_drops_whole_markup() {
        // "mundo" selected as it shows (the stars are outside the selection
        // or inside it): all of it, so the stars go too.
        assert_eq!(edit("hola **mundo** fin", "hola **** fin").as_deref(), Some("hola | fin"));
        assert_eq!(edit("hola **mundo** fin", "hola  fin"), None);
        // Half of it, past its end: the closing stars stay.
        assert_eq!(edit("hola **mundo** fin", "hola **mun fin").as_deref(), Some("hola **mun|** fin"));
        // Typing over it keeps the format.
        assert_eq!(edit("hola **mundo** fin", "hola **x** fin"), None);
    }

    #[test]
    fn arrows_skip_hidden_markup() {
        let text = "hola **mundo** fin";
        // Right from after "mundo": over the stars and the space.
        assert_eq!(fix_cursor(text, 12, 13), Some(15));
        // Left from before "fin": over the space? No: the space shows.
        assert_eq!(fix_cursor(text, 15, 14), None);
        // Left from right after the stars: over them and the "o".
        assert_eq!(fix_cursor(text, 14, 13), Some(11));
        // A plain move.
        assert_eq!(fix_cursor(text, 8, 9), None);
        // Landing inside the stars (a word jump): out, the way it went.
        assert_eq!(fix_cursor(text, 0, 6), Some(7));
        assert_eq!(fix_cursor(text, 18, 13), Some(12));
    }
}
