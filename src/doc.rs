//! A note as a list of blocks: text and images.
//!
//! On disk a note is plain markdown. A line holding only an image
//! (`![alt](path)`, or Obsidian's `![[path]]`) becomes an image block; the
//! lines between images form text blocks. Blocks are joined with `\n`, and
//! an image line keeps its text as written until the image itself changes
//! (resized), so editing a note never rewrites the images in it: an
//! Obsidian `![[foto.png]]` stays as it is.
//!
//! The editor needs somewhere to type before, between and after images, so
//! [`Doc::parse`] adds empty "implicit" text blocks where the file has none.
//! While they stay empty they are not written, which keeps the round trip
//! exact.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Text {
        uid: u64,
        text: String,
        /// Added by the editor, not present in the file. Skipped on save
        /// while empty.
        implicit: bool,
    },
    Image {
        uid: u64,
        /// As written in the markdown: relative to the notes folder.
        path: String,
        alt: String,
        /// Obsidian's size suffix in the alt text (`![alt|300](p)`):
        /// `300` or `300x200`. Kept as written so unedited notes round-trip.
        size: Option<String>,
        /// Written as Obsidian's `![[path]]`: stays so when resized.
        wiki: bool,
        /// The line as read from the file, written back as long as the
        /// image is not changed. `None` for images added in the editor.
        raw: Option<String>,
    },
}

/// The width an image block asks for, from its size suffix.
pub fn size_width(size: &Option<String>) -> Option<u32> {
    size.as_deref()?.split('x').next()?.parse().ok()
}

impl Block {
    pub fn uid(&self) -> u64 {
        match self {
            Block::Text { uid, .. } | Block::Image { uid, .. } => *uid,
        }
    }
}

/// An image to insert, with all an image block holds but its uid.
struct NewImage {
    alt: String,
    path: String,
    size: Option<String>,
    wiki: bool,
    raw: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Doc {
    pub blocks: Vec<Block>,
    next_uid: u64,
}

struct ImageLine {
    alt: String,
    path: String,
    size: Option<String>,
    wiki: bool,
}

/// `300` or `300x200`.
fn is_size(s: &str) -> bool {
    let mut parts = s.split('x');
    let ok = |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()));
    ok(parts.next()) && parts.next().is_none_or(|h| ok(Some(h))) && parts.next().is_none()
}

/// Splits Obsidian's `|300` size off an alt text.
fn split_size(alt: &str) -> (String, Option<String>) {
    match alt.rsplit_once('|') {
        Some((text, size)) if is_size(size.trim()) => (text.to_owned(), Some(size.trim().to_owned())),
        _ => (alt.to_owned(), None),
    }
}

/// `![alt](path)` or `![[path]]` alone on a line (surrounding spaces allowed).
fn parse_image_line(line: &str) -> Option<ImageLine> {
    let line = line.trim();
    if let Some(inner) = line.strip_prefix("![[").and_then(|l| l.strip_suffix("]]")) {
        // Obsidian embed, optionally `![[file.png|300]]`.
        let mut parts = inner.splitn(2, '|');
        let path = parts.next().unwrap_or("").trim();
        let size = parts.next().map(str::trim).filter(|s| is_size(s)).map(str::to_owned);
        return (!path.is_empty() && !path.contains(['[', ']'])).then(|| ImageLine {
            alt: String::new(),
            path: path.to_owned(),
            size,
            wiki: true,
        });
    }
    let rest = line.strip_prefix("![")?;
    let close = rest.find("](")?;
    let alt = &rest[..close];
    let path = rest[close + 2..].strip_suffix(')')?;
    if alt.contains(['[', ']']) || path.is_empty() || path.contains(['(', ')']) {
        return None;
    }
    // `![](path "title")`: keep only the path.
    let path = path.split(" \"").next().unwrap_or(path).trim();
    let path = path.strip_prefix('<').and_then(|p| p.strip_suffix('>')).unwrap_or(path);
    let (alt, size) = split_size(alt);
    Some(ImageLine {
        alt,
        path: path.replace("%20", " "),
        size,
        wiki: false,
    })
}

fn image_markdown(alt: &str, path: &str, size: &Option<String>, wiki: bool) -> String {
    if wiki {
        return match size {
            Some(size) => format!("![[{path}|{size}]]"),
            None => format!("![[{path}]]"),
        };
    }
    let path = if path.contains(' ') { format!("<{path}>") } else { path.to_owned() };
    match size {
        Some(size) => format!("![{alt}|{size}]({path})"),
        None => format!("![{alt}]({path})"),
    }
}

impl Doc {
    fn uid(&mut self) -> u64 {
        self.next_uid += 1;
        self.next_uid
    }

    fn text_block(&mut self, text: String, implicit: bool) -> Block {
        Block::Text {
            uid: self.uid(),
            text,
            implicit,
        }
    }

    pub fn parse(markdown: &str) -> Self {
        Self::parse_numbered_from(markdown, 0)
    }

    /// Replaces the whole note with `markdown`, with new block uids (never
    /// used before, so undo history can still name the old blocks).
    pub fn reparse(&mut self, markdown: &str) {
        *self = Self::parse_numbered_from(markdown, self.next_uid);
    }

    fn parse_numbered_from(markdown: &str, next_uid: u64) -> Self {
        let mut doc = Doc { blocks: Vec::new(), next_uid };
        let mut raw = Vec::new();
        let mut pending: Option<Vec<&str>> = None;
        let mut in_fence = false;
        for line in markdown.split('\n') {
            let fence = line.trim_start().starts_with("```");
            if !in_fence && !fence && let Some(image) = parse_image_line(line) {
                if let Some(lines) = pending.take() {
                    raw.push(Err(lines.join("\n")));
                }
                raw.push(Ok((image, line)));
                continue;
            }
            if fence {
                in_fence = !in_fence;
            }
            pending.get_or_insert_with(Vec::new).push(line);
        }
        if let Some(lines) = pending.take() {
            raw.push(Err(lines.join("\n")));
        }

        // Text before, between and after images.
        let mut previous_was_text = false;
        for item in raw {
            match item {
                Err(text) => {
                    let block = doc.text_block(text, false);
                    doc.blocks.push(block);
                    previous_was_text = true;
                }
                Ok((ImageLine { alt, path, size, wiki }, line)) => {
                    if !previous_was_text {
                        let block = doc.text_block(String::new(), true);
                        doc.blocks.push(block);
                    }
                    let uid = doc.uid();
                    let raw = Some(line.to_owned());
                    doc.blocks.push(Block::Image { uid, path, alt, size, wiki, raw });
                    previous_was_text = false;
                }
            }
        }
        if !previous_was_text {
            let block = doc.text_block(String::new(), true);
            doc.blocks.push(block);
        }
        doc
    }

    pub fn to_markdown(&self) -> String {
        let mut parts = Vec::with_capacity(self.blocks.len());
        for block in &self.blocks {
            match block {
                Block::Text { text, implicit, .. } => {
                    if !(*implicit && text.is_empty()) {
                        parts.push(text.clone());
                    }
                }
                Block::Image { raw: Some(raw), .. } => parts.push(raw.clone()),
                Block::Image { path, alt, size, wiki, raw: None, .. } => {
                    parts.push(image_markdown(alt, path, size, *wiki))
                }
            }
        }
        parts.join("\n")
    }

    pub fn index_of(&self, uid: u64) -> Option<usize> {
        self.blocks.iter().position(|b| b.uid() == uid)
    }

    /// Inserts images where the cursor is: text block `index` is split at
    /// character `at`. Returns the uid of the text block after the images,
    /// where typing continues.
    pub fn insert_images(&mut self, index: usize, at: usize, images: Vec<(String, String)>) -> u64 {
        let images = images
            .into_iter()
            .map(|(alt, path)| NewImage { alt, path, size: None, wiki: false, raw: None })
            .collect();
        self.insert_image_blocks(index, at, images)
    }

    /// Like [`Self::insert_images`], with all of each image.
    fn insert_image_blocks(&mut self, index: usize, at: usize, images: Vec<NewImage>) -> u64 {
        let (before, after) = match &self.blocks[index] {
            Block::Text { text, .. } => {
                let split = text.char_indices().nth(at).map_or(text.len(), |(b, _)| b);
                let (before, after) = text.split_at(split);
                // The newline at the split belongs to the block separator.
                let before = before.strip_suffix('\n').unwrap_or(before).to_owned();
                let after = after.strip_prefix('\n').unwrap_or(after).to_owned();
                (before, after)
            }
            Block::Image { .. } => panic!("insert_images needs a text block"),
        };
        // An empty piece is only a place to type, not a blank line.
        let before_implicit = before.is_empty();
        let first = self.text_block(before, before_implicit);
        let mut new_blocks = vec![first];
        let count = images.len();
        for (n, NewImage { alt, path, size, wiki, raw }) in images.into_iter().enumerate() {
            let uid = self.uid();
            new_blocks.push(Block::Image { uid, path, alt, size, wiki, raw });
            if n + 1 < count {
                let between = self.text_block(String::new(), true);
                new_blocks.push(between);
            }
        }
        let after_implicit = after.is_empty();
        let last = self.text_block(after, after_implicit);
        let last_uid = last.uid();
        new_blocks.push(last);
        self.blocks.splice(index..=index, new_blocks);
        last_uid
    }

    /// Removes an image block and joins the text around it. Returns the uid
    /// of the joined text block and the character where the image was.
    pub fn remove_image(&mut self, index: usize) -> Option<(u64, usize)> {
        if !matches!(self.blocks.get(index), Some(Block::Image { .. })) {
            return None;
        }
        let before = index.checked_sub(1).and_then(|i| self.blocks.get(i)).cloned();
        let (Some(Block::Text { text: before, .. }), Some(Block::Text { text: after, .. })) =
            (before, self.blocks.get(index + 1).cloned())
        else {
            self.blocks.remove(index);
            return None;
        };
        let at = before.chars().count();
        let joined = match (before.is_empty(), after.is_empty()) {
            (true, _) => after,
            (_, true) => before,
            _ => format!("{before}\n{after}"),
        };
        let at = at.min(joined.chars().count());
        let implicit = joined.is_empty();
        let block = self.text_block(joined, implicit);
        let uid = block.uid();
        self.blocks.splice(index - 1..=index + 1, [block]);
        Some((uid, at))
    }

    /// Moves the image block at `from` to character `at` of text block
    /// `target`. Returns the uid of the text block after its new place, or
    /// `None` if the image stays where it is.
    pub fn move_image(&mut self, from: usize, target: u64, at: usize) -> Option<u64> {
        let Some(Block::Image { alt, path, size, wiki, raw, .. }) = self.blocks.get(from).cloned() else {
            return None;
        };
        let (Some(Block::Text { uid: before_uid, text: before, .. }), Some(after)) =
            (from.checked_sub(1).and_then(|i| self.blocks.get(i)), self.blocks.get(from + 1))
        else {
            return None;
        };
        let (before_uid, after_uid) = (*before_uid, after.uid());
        let before_len = before.chars().count();
        let before_empty = before.is_empty();
        let in_place = (target == before_uid && at >= before_len) || (target == after_uid && at == 0);
        if in_place {
            return None;
        }

        let (joined, _) = self.remove_image(from)?;
        // The text around the old place is now one block.
        let (target, at) = if target == before_uid {
            (joined, at)
        } else if target == after_uid {
            (joined, if before_empty { at } else { before_len + 1 + at })
        } else {
            (target, at)
        };
        let index = self.index_of(target)?;
        // Moved as written: its line goes along unchanged.
        Some(self.insert_image_blocks(index, at, vec![NewImage { alt, path, size, wiki, raw }]))
    }

    /// Sets an image's width (Obsidian's `|300`); `None` = natural size.
    pub fn set_image_width(&mut self, uid: u64, width: Option<u32>) {
        if let Some(Block::Image { size, raw, .. }) = self.blocks.iter_mut().find(|b| b.uid() == uid) {
            let new = width.map(|w| w.to_string());
            if *size != new {
                *size = new;
                // Changed: written anew, in the same style (wiki or not).
                *raw = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(doc: &Doc) -> String {
        doc.blocks
            .iter()
            .map(|b| match b {
                Block::Text { text, implicit: true, .. } if text.is_empty() => "_".to_owned(),
                Block::Text { text, .. } => format!("T({text})"),
                Block::Image { path, .. } => format!("I({path})"),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn round_trip_is_exact() {
        for md in [
            "",
            "hola",
            "hola\n",
            "# Título\n\ntexto\n![](a.png)\nmás\n",
            "![](a.png)",
            "![](a.png)\n![b](b.png)",
            "![](a.png)\n\n![](b.png)\n",
            "\n![](a.png)",
            "```\n![](no-es-imagen.png)\n```",
            "![[foto.png]]\ntexto",
            "![con espacio](<mis fotos/a.png>)",
            "![foto|300](a.png)\n![|300x200](b.png)\n![a|b](c.png)",
            // Written by others: kept exactly as they are.
            "![[foto.png|300]]",
            "  ![](a.png)  \ntexto",
            "![](a.png \"título\")",
            "![](mis%20fotos/a.png)",
            "uno\r\n![](a.png)\r\ndos\r\n",
        ] {
            let doc = Doc::parse(md);
            let back = doc.to_markdown();
            assert_eq!(back, md, "round trip of {md:?} via {}", kinds(&doc));
        }
    }

    #[test]
    fn editing_text_keeps_image_lines_as_written() {
        let mut doc = Doc::parse("hola\n![[foto.png]]\n![](a.png \"t\")");
        if let Block::Text { text, .. } = &mut doc.blocks[0] {
            text.push_str(" mundo");
        }
        assert_eq!(doc.to_markdown(), "hola mundo\n![[foto.png]]\n![](a.png \"t\")");

        // Resized: written anew, in its own style.
        let uid = doc.blocks[1].uid();
        doc.set_image_width(uid, Some(300));
        assert!(doc.to_markdown().contains("\n![[foto.png|300]]\n"));

        // Moved: the line goes along as it was.
        let mut doc = Doc::parse("uno\n![[foto.png]]\ndos");
        let last = doc.blocks[2].uid();
        doc.move_image(1, last, 3).unwrap();
        assert_eq!(doc.to_markdown(), "uno\ndos\n![[foto.png]]");
    }

    #[test]
    fn text_surrounds_every_image() {
        assert_eq!(kinds(&Doc::parse("![](a.png)\n![](b.png)")), "_ I(a.png) _ I(b.png) _");
        assert_eq!(kinds(&Doc::parse("x\n![](a.png)\ny")), "T(x) I(a.png) T(y)");
        assert_eq!(kinds(&Doc::parse("```\n![](a.png)\n```")), "T(```\n![](a.png)\n```)");
        assert_eq!(kinds(&Doc::parse("ver ![](a.png) aquí")), "T(ver ![](a.png) aquí)");
    }

    #[test]
    fn insert_splits_at_cursor_and_remove_joins_back() {
        let mut doc = Doc::parse("hola\nmundo");
        let after = doc.insert_images(0, 5, vec![(String::new(), "a.png".into())]);
        assert_eq!(kinds(&doc), "T(hola) I(a.png) T(mundo)");
        assert_eq!(doc.blocks[2].uid(), after);
        assert_eq!(doc.to_markdown(), "hola\n![](a.png)\nmundo");

        let (uid, at) = doc.remove_image(1).unwrap();
        assert_eq!(doc.to_markdown(), "hola\nmundo");
        assert_eq!((doc.blocks[0].uid(), at), (uid, 4));
    }

    #[test]
    fn sizes_follow_obsidian() {
        let doc = Doc::parse("![foto|300](a.png)\n![[b.png|120x80]]\n![a|b](c.png)");
        let sizes: Vec<_> = doc
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Image { alt, size, .. } => Some((alt.clone(), size_width(size))),
                _ => None,
            })
            .collect();
        assert_eq!(
            sizes,
            vec![("foto".into(), Some(300)), ("".into(), Some(120)), ("a|b".into(), None)]
        );
        let mut doc = doc;
        let uid = doc.blocks[1].uid();
        doc.set_image_width(uid, Some(450));
        assert!(doc.to_markdown().starts_with("![foto|450](a.png)"));
    }

    #[test]
    fn move_image_keeps_text_and_size() {
        let mut doc = Doc::parse("uno\n![|200](a.png)\ndos\ntres");
        // To the start of the text after it: no change.
        let after = doc.blocks[2].uid();
        assert_eq!(doc.move_image(1, after, 0), None);

        // Into the middle of "dos\ntres", after "dos".
        assert!(doc.move_image(1, after, 3).is_some());
        assert_eq!(doc.to_markdown(), "uno\ndos\n![|200](a.png)\ntres");

        // Back to the very start.
        let image = doc.blocks.iter().position(|b| matches!(b, Block::Image { .. })).unwrap();
        let first = doc.blocks[0].uid();
        doc.move_image(image, first, 0);
        assert_eq!(doc.to_markdown(), "![|200](a.png)\nuno\ndos\ntres");
    }

    #[test]
    fn insert_at_start_and_end_leaves_empty_implicit_text() {
        let mut doc = Doc::parse("");
        doc.insert_images(0, 0, vec![(String::new(), "a.png".into()), (String::new(), "b.png".into())]);
        assert_eq!(kinds(&doc), "_ I(a.png) _ I(b.png) _");
        assert_eq!(doc.to_markdown(), "![](a.png)\n![](b.png)");
    }
}
