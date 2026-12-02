//! A note as a list of blocks: text and images.
//!
//! On disk a note is plain markdown. A line holding only an image
//! (`![alt](path)`, or Obsidian's `![[path]]`) becomes an image block; the
//! lines between images form text blocks. Blocks are joined with `\n`, so an
//! unedited note is written back byte for byte.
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
    },
}

impl Block {
    pub fn uid(&self) -> u64 {
        match self {
            Block::Text { uid, .. } | Block::Image { uid, .. } => *uid,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Doc {
    pub blocks: Vec<Block>,
    next_uid: u64,
}

/// `![alt](path)` or `![[path]]` alone on a line (surrounding spaces allowed).
fn parse_image_line(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if let Some(inner) = line.strip_prefix("![[").and_then(|l| l.strip_suffix("]]")) {
        // Obsidian embed, optionally `![[file.png|300]]`.
        let path = inner.split('|').next().unwrap_or("").trim();
        return (!path.is_empty() && !path.contains(['[', ']']))
            .then(|| (String::new(), path.to_owned()));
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
    Some((alt.to_owned(), path.replace("%20", " ")))
}

fn image_markdown(alt: &str, path: &str) -> String {
    let path = if path.contains(' ') { format!("<{path}>") } else { path.to_owned() };
    format!("![{alt}]({path})")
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
        let mut doc = Doc::default();
        let mut raw = Vec::new();
        let mut pending: Option<Vec<&str>> = None;
        let mut in_fence = false;
        for line in markdown.split('\n') {
            let fence = line.trim_start().starts_with("```");
            if !in_fence && !fence && let Some((alt, path)) = parse_image_line(line) {
                if let Some(lines) = pending.take() {
                    raw.push(Err(lines.join("\n")));
                }
                raw.push(Ok((alt, path)));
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
                Ok((alt, path)) => {
                    if !previous_was_text {
                        let block = doc.text_block(String::new(), true);
                        doc.blocks.push(block);
                    }
                    let uid = doc.uid();
                    doc.blocks.push(Block::Image { uid, path, alt });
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
                Block::Image { path, alt, .. } => parts.push(image_markdown(alt, path)),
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
        for (n, (alt, path)) in images.into_iter().enumerate() {
            let uid = self.uid();
            new_blocks.push(Block::Image { uid, path, alt });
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
        ] {
            let doc = Doc::parse(md);
            let back = doc.to_markdown();
            let expected = md.replace("![[foto.png]]", "![](foto.png)");
            assert_eq!(back, expected, "round trip of {md:?} via {}", kinds(&doc));
        }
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
    fn insert_at_start_and_end_leaves_empty_implicit_text() {
        let mut doc = Doc::parse("");
        doc.insert_images(0, 0, vec![(String::new(), "a.png".into()), (String::new(), "b.png".into())]);
        assert_eq!(kinds(&doc), "_ I(a.png) _ I(b.png) _");
        assert_eq!(doc.to_markdown(), "![](a.png)\n![](b.png)");
    }
}
