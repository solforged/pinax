//! Notes that came with a version: an overlay with an entry for each, tied to the point of the
//! text it is about.

use pinax_protocol::{
    Node, OverlayBundle, OverlayKind, OverlayManifest, Provenance, ReviewStatus, SCHEMA_VERSION,
    SpanAnchor,
};
use quick_xml::escape::unescape;
use std::collections::BTreeMap;
use std::ops::Range;

/// The overlay of a version's notes; none when nothing in the text leads to one.
pub(crate) fn overlay_of_notes(
    work_id: &str,
    edition_id: &str,
    provenance: Provenance,
    nodes: Vec<Node>,
    anchors: Vec<SpanAnchor>,
) -> Option<OverlayBundle> {
    if anchors.is_empty() {
        return None;
    }
    Some(OverlayBundle {
        manifest: OverlayManifest {
            schema: SCHEMA_VERSION,
            overlay_id: format!("{work_id}-{edition_id}-notes"),
            kind: OverlayKind::Editorial,
            target_works: vec![work_id.to_owned()],
            provenance,
            status: status_of(provenance),
            compiler: None,
        },
        nodes,
        edges: Vec::new(),
        anchors,
        quotes: Vec::new(),
        perspectives: Vec::new(),
        bodies: BTreeMap::new(),
    })
}

/// Notes printed with a text are done; those a model wrote for it wait for a reader.
pub(crate) fn status_of(provenance: Provenance) -> ReviewStatus {
    match provenance {
        Provenance::Generated => ReviewStatus::Draft,
        Provenance::Grounded | Provenance::Curated => ReviewStatus::Stable,
    }
}

/// Where a note belongs in its block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NotePlace {
    /// The printed mark, or the last word when the text prints none.
    pub at: Range<usize>,
    pub is_printed: bool,
}

/// Finds the place of each note in the text of its block. A printed mark is that of the first
/// note left whose key ends in the same number or stars, and other notes close the block. None
/// when there is no text to tie one to.
pub(crate) fn place_notes(text: &str, keys: &[String]) -> Option<Vec<NotePlace>> {
    let mut places: Vec<Option<NotePlace>> = vec![None; keys.len()];
    for (at, printed) in printed_marks(text) {
        let is_its = |i: &usize| places[*i].is_none() && number_of(&keys[*i]) == printed;
        if let Some(i) = (0..keys.len()).find(is_its) {
            places[i] = Some(NotePlace { at, is_printed: true });
        }
    }
    let end = text.trim_end().len();
    let start = text[..end]
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(at, c)| at + c.len_utf8());
    places
        .into_iter()
        .map(|place| {
            place.or_else(|| (start < end).then_some(NotePlace { at: start..end, is_printed: false }))
        })
        .collect()
}

/// The number or stars that end a note's key.
fn number_of(key: &str) -> &str {
    let stem = key.trim_end_matches(|c: char| c.is_ascii_digit());
    let stem = if stem.len() == key.len() { key.trim_end_matches('*') } else { stem };
    &key[stem.len()..]
}

/// Marks as books print them, `¹²`, `[12]` or `**`, with what they say.
fn printed_marks(text: &str) -> Vec<(Range<usize>, String)> {
    const SUPERIOR: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];
    let superior = |c: char| SUPERIOR.iter().position(|s| *s == c).map(|n| n.to_string());
    let mut marks = Vec::new();
    let mut at = 0;
    while let Some(c) = text[at..].chars().next() {
        let rest = &text[at..];
        let (length, says) = if superior(c).is_some() {
            let digits: Vec<(usize, String)> =
                rest.chars().map_while(|c| Some((c.len_utf8(), superior(c)?))).collect();
            let length = digits.iter().map(|(length, _)| length).sum();
            (length, digits.into_iter().map(|(_, digit)| digit).collect())
        } else if c == '*' {
            let stars = rest.bytes().take_while(|b| *b == b'*').count().min(3);
            (stars, "*".repeat(stars))
        } else if let Some((number, _)) = rest.strip_prefix('[').and_then(|r| r.split_once(']'))
            && !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit())
        {
            (number.len() + 2, number.to_owned())
        } else {
            at += c.len_utf8();
            continue;
        };
        marks.push((at..at + length, says));
        at += length;
    }
    marks
}

/// Writes the HTML of Glossa's notes as the CommonMark of an entry: paragraphs, emphasis, line
/// breaks, and tables as in a `table` block. Fails with what it cannot write.
pub(crate) fn note_markdown(html: &str) -> Result<String, String> {
    let mut out = NoteText::default();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        out.write(&rest[..at])?;
        let end = rest[at..].find('>').ok_or_else(|| rest[at..].to_owned())? + at;
        let tag = &rest[at + 1..end];
        rest = &rest[end + 1..];
        let (is_end, tag) = match tag.strip_prefix('/') {
            Some(tag) => (true, tag),
            None => (false, tag.trim_end_matches('/')),
        };
        match tag.split_whitespace().next().unwrap_or_default() {
            "p" | "section" | "div" => out.end_block()?,
            "br" if out.row.is_some() => out.line.push(' '),
            "br" => out.line.push_str("\\\n"),
            "i" | "em" if is_end => out.end_emphasis("*")?,
            "b" | "strong" if is_end => out.end_emphasis("**")?,
            "i" | "em" => out.open.push(("*", out.line.len())),
            "b" | "strong" => out.open.push(("**", out.line.len())),
            // What language words are in, and links into Glossa, say nothing here.
            "span" | "a" | "tbody" | "thead" => {}
            "table" => {
                out.end_block()?;
                if is_end {
                    out.blocks.push(std::mem::take(&mut out.rows).join("\n"));
                }
            }
            "tr" if is_end => {
                let cells = out.row.take().ok_or("</tr>")?;
                out.rows.push(cells.join("\t"));
            }
            "tr" => out.row = Some(Vec::new()),
            "td" | "th" => {
                let cell = std::mem::take(&mut out.line).trim().to_owned();
                if is_end {
                    out.row.as_mut().ok_or("</td>")?.push(cell);
                }
            }
            _ => return Err(format!("<{tag}>")),
        }
    }
    out.write(rest)?;
    out.end_block()?;
    out.blocks.retain(|block| !block.is_empty());
    Ok(out.blocks.join("\n\n"))
}

#[derive(Default)]
struct NoteText {
    blocks: Vec<String>,
    line: String,
    /// Marks of emphasis not ended yet, and where each began.
    open: Vec<(&'static str, usize)>,
    rows: Vec<String>,
    /// Cells of the open row of a table.
    row: Option<Vec<String>>,
}

impl NoteText {
    fn write(&mut self, html: &str) -> Result<(), String> {
        let text = unescape(html).map_err(|err| err.to_string())?;
        for c in text.chars() {
            match c {
                '\\' | '*' | '_' | '`' | '[' | ']' | '<' => self.line.extend(['\\', c]),
                '\n' | '\t' | '\r' => self.line.push(' '),
                _ => self.line.push(c),
            }
        }
        Ok(())
    }

    /// Marks go around the words alone, and only once where emphasis is in emphasis.
    fn end_emphasis(&mut self, mark: &'static str) -> Result<(), String> {
        let at = match self.open.pop() {
            Some((opened, at)) if opened == mark => at,
            _ => return Err(format!("emphasis that is not closed: {}", self.line)),
        };
        let inner = self.line.split_off(at);
        let words = inner.trim();
        if words.is_empty() || !self.open.is_empty() {
            self.line.push_str(&inner);
            return Ok(());
        }
        let start = inner.len() - inner.trim_start().len();
        let (before, after) = (&inner[..start], &inner[start + words.len()..]);
        self.line.push_str(&format!("{before}{mark}{words}{mark}{after}"));
        Ok(())
    }

    fn end_block(&mut self) -> Result<(), String> {
        // A paragraph in a cell is part of it.
        if self.row.is_some() {
            return Ok(());
        }
        if !self.open.is_empty() {
            return Err(format!("emphasis that is not closed: {}", self.line));
        }
        let line = std::mem::take(&mut self.line);
        self.blocks.push(line.trim().to_owned());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_goes_to_its_printed_mark_or_closes_the_block() {
        let text = "Rohde¹ says so.[12] In I² too,¹⁰ and there** it ends.";
        let keys = ["3-12", "3-1", "n-**", "3-10", "reader-4"].map(str::to_owned);
        let places = place_notes(text, &keys).unwrap();
        let found: Vec<_> = places.iter().map(|p| (&text[p.at.clone()], p.is_printed)).collect();
        // Nothing has the number 2, so the volume's stays part of the text.
        assert_eq!(
            found,
            [("[12]", true), ("¹", true), ("**", true), ("¹⁰", true), ("ends.", false)]
        );
        // Of two notes with one number, the first mark is the first one's.
        let places = place_notes("a¹ b¹", &["x-1".to_owned(), "y-1".to_owned()]).unwrap();
        assert!(places[0].at.start < places[1].at.start);

        let one = ["n-1".to_owned()];
        assert_eq!(place_notes("Word \n", &one).unwrap()[0].at, 0..4);
        assert_eq!(place_notes(" ", &one), None);
        assert_eq!(place_notes("", &[]), Some(vec![]));
    }

    #[test]
    fn a_note_keeps_its_paragraphs_emphasis_and_tables() {
        let html = r#"<section lang="de"><p lang="en"><b>Note 1 · German</b></p><p>S. <i> Od. </i>5 &amp; [sic] *</p></section><p>one<br>two <b>a <i>b</i></b></p>"#;
        assert_eq!(
            note_markdown(html).unwrap(),
            "**Note 1 · German**\n\nS.  *Od.* 5 & \\[sic\\] \\*\n\none\\\ntwo **a b**"
        );
        let table = "<p>Kings:</p><table><tr><th colspan=\"2\">Egypt</th></tr><tr><td><p>Teos</p></td><td>361<br>BC</td></tr></table>";
        assert_eq!(note_markdown(table).unwrap(), "Kings:\n\nEgypt\nTeos\t361 BC");
        assert_eq!(note_markdown("<img src=x>").unwrap_err(), "<img src=x>");
        assert!(note_markdown("<p><i>open</p>").is_err());
    }
}
