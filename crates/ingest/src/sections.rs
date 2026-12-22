//! Names the sections of a book after their headings, so that `chapter-1-3` is Part 1, Chapter 3
//! whatever the file it came in is called.

use pinax_protocol::fold_text;
use std::collections::{BTreeMap, BTreeSet};

/// Words that a numbered heading starts with, and what a section under it is called.
const DIVISIONS: &[(&str, &str)] = &[
    ("volume", "volume"),
    ("book", "book"),
    ("part", "part"),
    ("chapter", "chapter"),
    ("ch", "chapter"),
    ("section", "section"),
    ("appendix", "appendix"),
    ("lecture", "lecture"),
    ("letter", "letter"),
    ("canto", "canto"),
    ("act", "act"),
    ("scene", "scene"),
    ("band", "volume"),
    ("buch", "book"),
    ("teil", "part"),
    ("theil", "part"),
    ("kapitel", "chapter"),
    ("abschnitt", "section"),
    ("tome", "volume"),
    ("livre", "book"),
    ("partie", "part"),
    ("chapitre", "chapter"),
    ("том", "volume"),
    ("книга", "book"),
    ("часть", "part"),
    ("глава", "chapter"),
];

/// Letters in the longest ID made from a title.
const LONGEST: usize = 48;

/// What a section's ID is made from.
pub(crate) struct Heading<'a> {
    pub text: &'a str,
    /// How deep the contents list it, if they do.
    pub level: Option<u8>,
    /// Name of its file, for a heading that no ID can be made from.
    pub file: &'a str,
}

/// "Chapter 3" is `("chapter", 3)`.
type Division = (&'static str, u32);

/// A section that those after it may lie in.
struct Open {
    level: u8,
    division: Option<Division>,
    at: usize,
}

/// Where a numbered section lies.
struct Placed {
    division: Division,
    /// Numbers of the divisions around it, outermost first.
    around: Vec<u32>,
    /// The section right around it, if that has a name and no number.
    named: Option<usize>,
}

/// Gives each section an ID of its own: `chapter-3`, `chapter-1-3` where the chapters of each part
/// are counted from one, `epilogue-2` for the second in the epilogue, or else its title.
pub(crate) fn section_ids(headings: &[Heading]) -> Vec<String> {
    let is_listed = headings.iter().any(|heading| heading.level.is_some());
    let mut open: Vec<Open> = Vec::new();
    let mut placed: Vec<Option<Placed>> = Vec::new();
    for (at, heading) in headings.iter().enumerate() {
        let division = division(heading.text);
        let level = heading.level.or((!is_listed).then_some(1));
        if let Some(level) = level {
            // Contents without any nesting still have chapters come after their part.
            open.retain(|other| {
                other.level < level || (other.level == level && other.division.is_some())
            });
        }
        let is_sibling = |other: &Open| {
            let kind = |division: Option<Division>| division.map(|(kind, _)| kind);
            division.is_some()
                && kind(other.division) == kind(division)
                && level.is_none_or(|level| other.level == level)
        };
        let end = open.iter().position(is_sibling).unwrap_or(open.len());
        let around = &open[..end];
        placed.push(division.map(|division| Placed {
            division,
            around: around.iter().filter_map(|other| Some(other.division?.1)).collect(),
            named: around.last().filter(|other| other.division.is_none()).map(|other| other.at),
        }));
        if let Some(level) = level {
            open.truncate(end);
            open.push(Open { level, division, at });
        }
    }

    let mut anywhere: BTreeMap<Division, usize> = BTreeMap::new();
    let mut outside_named: BTreeMap<Division, usize> = BTreeMap::new();
    for place in placed.iter().flatten() {
        *anywhere.entry(place.division).or_default() += 1;
        if place.named.is_none() {
            *outside_named.entry(place.division).or_default() += 1;
        }
    }
    // Where some number of a division is found twice, so that it says too little by itself.
    let restarted: BTreeSet<(Option<usize>, &str)> = placed
        .iter()
        .flatten()
        .filter(|place| {
            let times = if place.named.is_some() { &anywhere } else { &outside_named };
            times[&place.division] > 1
        })
        .map(|place| (place.named, place.division.0))
        .collect();

    let mut ids: Vec<String> = Vec::with_capacity(headings.len());
    let mut used = BTreeSet::new();
    for (heading, place) in headings.iter().zip(&placed) {
        let id = match place {
            Some(Placed { division: (kind, number), around, named }) => match named {
                _ if !restarted.contains(&(*named, *kind)) => format!("{kind}-{number}"),
                Some(section) => format!("{}-{number}", ids[*section]),
                None => {
                    let outer: String = around.iter().map(|outer| format!("-{outer}")).collect();
                    format!("{kind}{outer}-{number}")
                }
            },
            None => title_id(heading.text).unwrap_or_else(|| match heading.file {
                "" => format!("section-{}", ids.len() + 1),
                file => file.to_owned(),
            }),
        };
        ids.push(make_unique_id(&id, &mut used));
    }
    ids
}

fn make_unique_id(base: &str, used: &mut BTreeSet<String>) -> String {
    let numbered = (2..).map(|count| format!("{base}-{count}"));
    let mut candidates = std::iter::once(base.to_owned()).chain(numbered);
    candidates
        .find(|id| used.insert(id.clone()))
        .expect("there is always another number")
}

/// The first words of a title as an ID, unless it is in letters that an ID cannot have.
fn title_id(title: &str) -> Option<String> {
    let title = fold_text(title).replace('\'', "");
    if title.chars().any(|c| c.is_alphabetic() && !c.is_ascii()) {
        return None;
    }
    let mut id = String::new();
    for word in title.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty()) {
        if !id.is_empty() {
            if id.len() + word.len() >= LONGEST {
                break;
            }
            id.push('-');
        }
        id.push_str(word);
    }
    (!id.is_empty()).then_some(id)
}

fn division(heading: &str) -> Option<Division> {
    let mut words = words(heading);
    let first = words.next()?;
    if let Some((_, kind)) = DIVISIONS.iter().find(|(word, _)| *word == first) {
        return Some((kind, number(&words.next()?)?));
    }
    // A number and nothing else is a chapter's, unless it is a year.
    let number = number(&first).filter(|number| *number < 1000)?;
    words.next().is_none().then_some(("chapter", number))
}

/// Reads "BOOK XII.", "Book 12" or "Book Twelve" as 12, with whatever title follows on.
pub(crate) fn division_number(heading: &str, level: &str) -> Option<u32> {
    let mut words = words(heading);
    if words.next()? != level.to_lowercase() {
        return None;
    }
    number(&words.next()?)
}

fn words(heading: &str) -> impl Iterator<Item = String> {
    heading
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .map(|word| word.trim_matches('-'))
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

fn number(word: &str) -> Option<u32> {
    word.parse().ok().or_else(|| roman(word)).or_else(|| spelled(word))
}

pub(crate) fn roman(text: &str) -> Option<u32> {
    let values: Vec<u32> = text
        .chars()
        .map(|c| match c {
            'i' => Some(1),
            'v' => Some(5),
            'x' => Some(10),
            'l' => Some(50),
            'c' => Some(100),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let mut total = 0;
    for (i, &value) in values.iter().enumerate() {
        if values.get(i + 1).is_some_and(|&next| next > value) {
            total -= i64::from(value);
        } else {
            total += i64::from(value);
        }
    }
    u32::try_from(total).ok().filter(|n| *n > 0)
}

fn spelled(text: &str) -> Option<u32> {
    const ONES: [&str; 19] = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
        "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 4] = ["twenty", "thirty", "forty", "fifty"];
    let small = |word: &str| ONES.iter().position(|w| *w == word).map(|i| i as u32 + 1);
    let (first, rest) = text.split_once('-').unwrap_or((text, ""));
    match TENS.iter().position(|w| *w == first) {
        Some(tens) if rest.is_empty() => Some(20 + 10 * tens as u32),
        Some(tens) => Some(20 + 10 * tens as u32 + small(rest)?),
        None => small(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// IDs of sections given as level, heading; level 0 is for one that the contents do not list.
    fn ids(headings: &[(u8, &str)]) -> Vec<String> {
        let headings: Vec<_> = headings
            .iter()
            .map(|(level, text)| Heading {
                text,
                level: Some(*level).filter(|level| *level > 0),
                file: "split_004",
            })
            .collect();
        section_ids(&headings)
    }

    #[test]
    fn chapters_counted_from_one_in_each_part_carry_its_number() {
        let expected = [
            "translators-preface",
            "part-1",
            "chapter-1-1",
            "chapter-1-2",
            "part-2",
            "chapter-2-1",
            "epilogue",
        ];
        let nested = [
            (1, "Translator’s Preface"),
            (1, "Part I: The Axe"),
            (2, "I"),
            (2, "II"),
            (1, "PART TWO"),
            (2, "Chapter 1. A Visit"),
            (1, "Epilogue"),
        ];
        assert_eq!(ids(&nested), expected);
        // The same where the contents are one flat list, or list nothing.
        assert_eq!(ids(&nested.map(|(_, text)| (1, text))), expected);
        assert_eq!(ids(&nested.map(|(_, text)| (0, text))), expected);
        // Chapters inside a section without a number go by its name.
        let more = [&nested[..], &[(2, "I"), (2, "II")]].concat();
        assert_eq!(ids(&more)[7..], ["epilogue-1", "epilogue-2"]);
    }

    #[test]
    fn chapters_counted_through_the_book_have_only_their_own_number() {
        let book = [
            (1, "Part 1"),
            (2, "Chapter 1: Gods and craftsmen"),
            (0, "Notes to the page"),
            (2, "Chapter 2"),
            (1, "The Russian Road"),
            (2, "Глава III. Письма"),
            (1, "Epilogue"),
            (2, "I"),
        ];
        assert_eq!(
            ids(&book),
            [
                "part-1",
                "chapter-1",
                "notes-to-the-page",
                "chapter-2",
                "the-russian-road",
                "chapter-3",
                "epilogue",
                "epilogue-1",
            ]
        );
    }

    #[test]
    fn a_title_becomes_an_id_only_when_it_can_be_read_as_one() {
        let titled = |title| ids(&[(1, title)]).remove(0);
        assert_eq!(titled("Préface à l’édition de 1872"), "preface-a-ledition-de-1872");
        assert_eq!(titled("[ 12 ]"), "chapter-12");
        assert_eq!(titled("BOOK TWENTY-FOUR"), "book-24");
        assert_eq!(titled("BOOK THE FIRST"), "book-the-first");
        assert_eq!(titled("1. The Commodity"), "1-the-commodity");
        assert_eq!(titled("1844"), "1844");
        assert_eq!(titled("Part of the way"), "part-of-the-way");
        assert_eq!(titled("Письмо 3"), "split_004");
        assert_eq!(titled(""), "split_004");
        assert_eq!(ids(&[(1, "Notes"), (1, "Notes")]), ["notes", "notes-2"]);
        let long = titled("The Fetishism of the Commodity and the Secret Thereof, Once More");
        assert_eq!(long, "the-fetishism-of-the-commodity-and-the-secret");
    }
}
