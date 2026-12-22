//! Looks works and people up on Wikidata, for the reader to choose what to take from there.
//! Wikidata answers only ten requests a minute from a program that does not say whose it is, so
//! works looked up together share all requests but the searches.

use crate::wikidata::{Claim, Client, Entity, Value, parse_qid};
use pinax_protocol::{
    Corrections, DetailField, DetailValue, LibraryState, NodeId, Said, WorkRecord, fold_text,
};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

/// Whatever has an author or is called a literary work, but no edition, translation or paper.
const ONLY_WORKS: &str = "haswbstatement:P50|P31=Q7725634 -haswbstatement:P629 -haswbstatement:P31=Q13442814";
const ONLY_PEOPLE: &str = "haswbstatement:P31=Q5";
const MAX_CANDIDATES: &str = "8";
/// `mul` holds the names that are spelled alike in many languages.
const ENGLISH: Option<&str> = Some("en|mul");

const AUTHOR: &str = "P50";
const LANGUAGE: &str = "P407";
const PUBLISHED: &str = "P577";
const BEGUN: &str = "P571";
const TITLE: &str = "P1476";
const BORN: &str = "P569";
const DIED: &str = "P570";
const CIRCUMSTANCES: &str = "P1480";
const CIRCA: u64 = 5727902;

/// The items of the languages a reader can choose from, and of dialects works are said to be in.
#[rustfmt::skip]
const LANGUAGES: [(u64, &str); 57] = [
    (42365, "ang"), (13955, "ar"), (7918, "bg"), (7026, "ca"), (9056, "cs"), (33251, "cu"),
    (9309, "cy"), (9035, "da"), (188, "de"), (9129, "el"), (36510, "el"), (1860, "en"),
    (7976, "en"), (7979, "en"), (1321, "es"), (9072, "et"), (8752, "eu"), (9168, "fa"),
    (1412, "fi"), (150, "fr"), (9142, "ga"), (35722, "got"), (35497, "grc"), (107358, "grc"),
    (856067, "grc"), (990062, "grc"), (9288, "he"), (1568, "hi"), (6654, "hr"), (9067, "hu"),
    (8785, "hy"), (181059, "hy"), (294, "is"), (652, "it"), (5287, "ja"), (8108, "ka"),
    (9176, "ko"), (397, "la"), (9083, "lt"), (9078, "lv"), (7411, "nl"), (9043, "no"),
    (809, "pl"), (5146, "pt"), (7913, "ro"), (7737, "ru"), (11059, "sa"), (9058, "sk"),
    (9063, "sl"), (8748, "sq"), (9299, "sr"), (9027, "sv"), (33538, "syc"), (256, "tr"),
    (8798, "uk"), (9199, "vi"), (7850, "zh"),
];

#[derive(Deserialize)]
pub struct WorkToFind {
    pub work_id: String,
    /// Words, or the number of an item, to look for in place of the work's own title.
    pub search: Option<String>,
}

/// What to look up, taken from the library so that waiting for an answer does not hold it.
#[derive(Debug, PartialEq, Eq)]
pub struct Question {
    /// As it is shown, with the reader's corrections.
    record: WorkRecord,
    wanted: Wanted,
}

#[derive(Debug, PartialEq, Eq)]
enum Wanted {
    Item(u64),
    /// Searches to try until one finds something.
    Words(Vec<String>),
}

#[derive(Deserialize)]
pub struct PersonToFind {
    pub name: String,
    /// The codex entry they have.
    pub entry: Option<NodeId>,
    /// Words, or the number of an item, to look for in place of the name.
    pub search: Option<String>,
}

/// Someone who may be the person looked for.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct FoundPerson {
    /// Such as `Q9061`.
    pub id: String,
    pub label: String,
    pub description: Option<String>,
    /// When they lived, as `TimeSpan::of_life` reads it.
    pub lived: Option<String>,
    /// Whether this is likely the person: the very item asked for, or the only one of that name.
    pub fits: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Candidate {
    /// Such as `Q165318`.
    pub id: String,
    pub label: String,
    pub description: Option<String>,
    /// Whether this is the work: it has the same authors, or is the very item asked for.
    pub fits: bool,
    pub findings: Vec<Finding>,
}

/// What an item says of one detail.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub field: DetailField,
    /// Whether that is what the work has already.
    pub agrees: bool,
    /// Empty when the item does not say.
    pub options: Vec<Said>,
}

impl Question {
    /// None when the library has no such work.
    pub fn new(library: &LibraryState, asked: &WorkToFind) -> Option<Self> {
        let mut works = library.works.details();
        let (record, _) = works.find(|(record, _)| record.work_id == asked.work_id)?;
        let corrections = Corrections::new(&library.events);
        let record = corrections.work(record);
        let wanted = Wanted::typed(asked.search.as_deref()).unwrap_or_else(|| match record.wikidata {
            Some(NodeId::Wikidata(id)) => Wanted::Item(id),
            _ => Wanted::Words(searches(&record)),
        });
        Some(Self { record, wanted })
    }
}

impl Wanted {
    /// What the reader typed to look for, if anything.
    fn typed(search: Option<&str>) -> Option<Self> {
        let text = search.map(str::trim).filter(|text| !text.is_empty())?;
        Some(match item_in(text) {
            Some(id) => Self::Item(id),
            None => Self::Words(vec![plain_words(text)]),
        })
    }

    /// The items that may be meant, among `only` those of a kind, the best match first.
    fn find(&self, wikidata: &Client, only: &str) -> Result<Vec<u64>, String> {
        let searches = match self {
            Self::Item(id) => return Ok(vec![*id]),
            Self::Words(searches) => searches,
        };
        for words in searches {
            let found = wikidata.search(&format!("{words} {only}"), MAX_CANDIDATES)?;
            if !found.is_empty() {
                return Ok(found);
            }
        }
        Ok(Vec::new())
    }
}

/// The number in `Q165318` or in the address of an item's page.
fn item_in(text: &str) -> Option<u64> {
    parse_qid(&text.rsplit('/').next()?.to_uppercase()).ok()
}

/// Leaves only words, since a search gives signs and capitals such as `AND` a meaning.
fn plain_words(text: &str) -> String {
    let words = text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join(" ").to_lowercase()
}

fn searches(record: &WorkRecord) -> Vec<String> {
    // Files add to a title what no catalogue has, such as "vol. 1" or "or, The Whale".
    let short = record.title.split([':', ';', ',', '(']).next().unwrap_or_default();
    let authors = record.authors.join(" ");
    let mut searches = vec![
        plain_words(&format!("{} {authors}", record.title)),
        plain_words(&format!("{short} {authors}")),
        plain_words(short),
    ];
    searches.dedup();
    searches
}

/// Finds the items that each work may be, the likeliest first.
pub fn look_up(questions: &[Question]) -> Result<Vec<Vec<Candidate>>, String> {
    let wikidata = Client::new();
    let found = questions
        .iter()
        .map(|question| question.wanted.find(&wikidata, ONLY_WORKS))
        .collect::<Result<Vec<_>, _>>()?;
    let ids: BTreeSet<u64> = found.iter().flatten().copied().collect();
    // The label in the work's own language is its original title, so all of them are wanted.
    let works = wikidata.entities(&Vec::from_iter(ids), "labels|descriptions|claims", None)?;
    let authors: BTreeSet<u64> = works.iter().flat_map(|work| items(work, AUTHOR)).collect();
    let names = wikidata
        .entities(&Vec::from_iter(authors), "labels|aliases", ENGLISH)?
        .iter()
        .map(|person| (person.asked, person.names()))
        .collect();

    let works: BTreeMap<u64, &Entity> = works.iter().map(|work| (work.asked, work)).collect();
    let candidates_for = |(question, ids): (&Question, &Vec<u64>)| {
        let found = ids.iter().filter_map(|id| works.get(id));
        let mut candidates: Vec<Candidate> =
            found.map(|work| compare(question, work, &names)).collect();
        candidates.sort_by_key(|candidate| Reverse(candidate.fits));
        candidates
    };
    Ok(questions.iter().zip(&found).map(candidates_for).collect())
}

/// Finds the items that someone may be, the likeliest first.
pub fn look_up_person(asked: &PersonToFind) -> Result<Vec<FoundPerson>, String> {
    let wanted = Wanted::typed(asked.search.as_deref()).unwrap_or_else(|| match asked.entry {
        Some(NodeId::Wikidata(id)) => Wanted::Item(id),
        _ => Wanted::Words(vec![plain_words(&asked.name)]),
    });
    let wikidata = Client::new();
    let ids = wanted.find(&wikidata, ONLY_PEOPLE)?;
    let people = wikidata.entities(&ids, "labels|aliases|descriptions|claims", ENGLISH)?;
    Ok(tell_apart(asked, &wanted, &people))
}

fn tell_apart(asked: &PersonToFind, wanted: &Wanted, people: &[Entity]) -> Vec<FoundPerson> {
    let is_named = |person: &Entity| {
        person.names().iter().any(|name| key(name) == key(&asked.name))
    };
    let namesakes = people.iter().filter(|person| is_named(person)).count();
    let mut found: Vec<FoundPerson> = people
        .iter()
        .map(|person| FoundPerson {
            id: person.id.clone(),
            label: person.names().into_iter().next().unwrap_or_else(|| person.id.clone()),
            description: person.description(),
            lived: lifetime(person),
            fits: matches!(wanted, Wanted::Item(_)) || (namesakes == 1 && is_named(person)),
        })
        .collect();
    found.sort_by_key(|person| Reverse(person.fits));
    found
}

/// When someone lived, with what the two dates share said once. Nothing without a birth, since a
/// lifetime starts there.
fn lifetime(person: &Entity) -> Option<String> {
    let date = |property| {
        best(person, property).find_map(date_in).map(|date| {
            (date.year, if date.is_rough { format!("c. {}", date.text) } else { date.text })
        })
    };
    let (born, mut from) = date(BORN)?;
    let Some((died, mut to)) = date(DIED) else {
        return Some(format!("born {from}"));
    };
    if from == to {
        return Some(from);
    }
    if born < 0 && died < 0 {
        from = from.trim_end_matches(" BC").to_owned();
    } else if born > 0 {
        from = from.trim_end_matches(" AD").to_owned();
        to = to.replacen("AD ", "", usize::from(from.contains("AD ")));
    }
    Some(format!("{from}–{to}"))
}

fn language_of(work: &Entity) -> Option<&str> {
    let tag_of = |item| LANGUAGES.iter().find(|(id, _)| *id == item).map(|(_, tag)| *tag);
    if let Some(tag) = items(work, LANGUAGE).find_map(tag_of) {
        return Some(tag);
    }
    match titles(work).collect::<Vec<_>>().as_slice() {
        // These stand for several languages, or for one nobody determined.
        [title] if !["mul", "und"].contains(&title.language) => Some(base_tag(title.language)),
        _ => None,
    }
}

/// The statements to go by: the preferred ones, or else all that were not withdrawn.
fn best<'a>(entity: &'a Entity, property: &str) -> impl Iterator<Item = &'a Claim> {
    let claims = entity.claims.get(property).map_or(&[][..], Vec::as_slice);
    let has_preferred = claims.iter().any(|claim| claim.rank == "preferred");
    let rank = if has_preferred { "preferred" } else { "normal" };
    claims.iter().filter(move |claim| claim.rank == rank)
}

fn items(entity: &Entity, property: &str) -> impl Iterator<Item = u64> {
    best(entity, property).filter_map(|claim| match claim.value()? {
        Value::Item { id } => parse_qid(id).ok(),
        _ => None,
    })
}

struct Title<'a> {
    text: &'a str,
    language: &'a str,
}

fn titles(work: &Entity) -> impl Iterator<Item = Title<'_>> {
    best(work, TITLE).filter_map(|claim| match claim.value()? {
        Value::InLanguage { text, language } => Some(Title { text, language }),
        _ => None,
    })
}

fn base_tag(tag: &str) -> &str {
    tag.split('-').next().unwrap_or(tag)
}

/// Reduces a title or name to what two spellings of it share.
fn key(text: &str) -> String {
    let words = plain_words(&fold_text(text));
    ["the ", "an ", "a "]
        .iter()
        .find_map(|article| words.strip_prefix(article))
        .unwrap_or(&words)
        .to_owned()
}

/// Sets an item beside the work. `names` has each person's label followed by their other names.
fn compare(question: &Question, work: &Entity, names: &BTreeMap<u64, Vec<String>>) -> Candidate {
    let record = &question.record;
    let label = work.names().into_iter().next();
    let says = |field, agrees, options: Vec<Said>| Finding { field, agrees, options };
    let one = |value: Option<DetailValue>| -> Vec<Said> {
        value.into_iter().map(|value| Said { value, note: None }).collect()
    };

    let title = says(
        DetailField::Title,
        label.as_deref().is_some_and(|label| key(label) == key(&record.title)),
        one(label.clone().map(DetailValue::Text)),
    );

    let tag = language_of(work);
    let original = tag.and_then(|tag| original_title(work, tag));
    // For a work in English that would be its title over again.
    let original = original.filter(|original| label.as_deref() != Some(original));
    let original_title = says(
        DetailField::OriginalTitle,
        match (&original, &record.original_title) {
            (Some(said), Some(shown)) => key(said) == key(shown),
            _ => false,
        },
        one(original.map(DetailValue::Text)),
    );

    let people: Vec<&[String]> = items(work, AUTHOR)
        .filter_map(|id| names.get(&id))
        .map(Vec::as_slice)
        .filter(|names| !names.is_empty())
        .collect();
    let are_the_authors = !people.is_empty()
        && people.len() == record.authors.len()
        && record.authors.iter().all(|author| {
            people.iter().any(|names| names.iter().any(|name| key(name) == key(author)))
        });
    let names: Vec<String> = people.iter().map(|names| names[0].clone()).collect();
    let authors = says(
        DetailField::Authors,
        are_the_authors,
        one((!names.is_empty()).then_some(DetailValue::Names(names))),
    );

    let options = dates(work);
    let agreed = options.iter().position(|choice| {
        matches!((&choice.value, &record.written), (DetailValue::Text(said), Some(shown)) if said == shown)
    });
    let written = match agreed {
        Some(at) => says(DetailField::Written, true, options.into_iter().skip(at).take(1).collect()),
        None => says(DetailField::Written, false, options),
    };

    let language = says(
        DetailField::Language,
        match (tag, &record.language) {
            (Some(said), Some(shown)) => base_tag(said).eq_ignore_ascii_case(base_tag(shown)),
            _ => false,
        },
        one(tag.map(|tag| DetailValue::Text(tag.to_owned()))),
    );

    Candidate {
        id: work.id.clone(),
        label: label.unwrap_or_else(|| work.id.clone()),
        description: work.description(),
        fits: are_the_authors || matches!(question.wanted, Wanted::Item(_)),
        findings: vec![title, original_title, authors, written, language],
    }
}

/// The label comes first, since a title may be stated in the spelling it was first printed in.
fn original_title(work: &Entity, tag: &str) -> Option<String> {
    let label = work.labels.get(tag).map(|label| label.value.clone());
    label.or_else(|| {
        titles(work)
            .find(|title| base_tag(title.language) == tag)
            .map(|title| title.text.to_owned())
    })
}

struct Date {
    year: i32,
    /// The year in words, or its decade or century.
    text: String,
    is_rough: bool,
}

fn date_in(claim: &Claim) -> Option<Date> {
    let Value::Time { time, precision } = claim.value()? else {
        return None;
    };
    let year = year_of(time)?;
    let is_rough = claim.qualified_by(CIRCUMSTANCES, CIRCA);
    Some(Date { year, text: date_text(year, *precision)?, is_rough })
}

/// When a work came out and when it was begun, the better answer to "when was it written" first.
fn dates(work: &Entity) -> Vec<Said> {
    let earliest = |property| {
        let date = best(work, property).filter_map(date_in).min_by_key(|date| date.year)?;
        Some((date.year, if date.is_rough { format!("about {}", date.text) } else { date.text }))
    };
    let mut dates = Vec::new();
    if let Some((year, text)) = earliest(PUBLISHED) {
        dates.push((year, text, "first published"));
    }
    if let Some((year, text)) = earliest(BEGUN) {
        let of_old = dates.first().is_some_and(|(published, ..)| year < published - 100);
        if dates.iter().all(|(_, published, _)| *published != text) {
            // An ancient work was first published when it was first printed.
            dates.insert(if of_old { 0 } else { dates.len() }, (year, text, "written"));
        }
    }
    dates
        .into_iter()
        .map(|(_, text, note)| Said { value: DetailValue::Text(text), note: Some(note.to_owned()) })
        .collect()
}

/// Wikidata writes a time as `+1866-00-00T00:00:00Z`, and 399 BC as `-0399`.
fn year_of(time: &str) -> Option<i32> {
    let (sign, rest) = time.split_at_checked(1)?;
    let year: i32 = rest.split('-').next()?.parse().ok()?;
    (year != 0).then_some(if sign == "-" { -year } else { year })
}

/// Says a year only as exactly as it is known: 9 is a year, 8 its decade, 7 its century.
fn date_text(year: i32, precision: u8) -> Option<String> {
    let count = year.unsigned_abs();
    let era = |is_early| match (year < 0, is_early) {
        (true, _) => " BC",
        (false, true) => " AD",
        (false, false) => "",
    };
    match precision {
        9.. if (1..1000).contains(&year) => Some(format!("AD {year}")),
        9.. => Some(format!("{count}{}", era(false))),
        8 => Some(format!("{}s{}", count / 10 * 10, era(count < 1000))),
        7 => {
            let century = count.div_ceil(100);
            Some(format!("{century}{} century{}", ordinal_end(century), era(century <= 10)))
        }
        _ => None,
    }
}

fn ordinal_end(number: u32) -> &'static str {
    match (number % 10, number % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinax_protocol::TimeSpan;
    use serde_json::{Value as Json, json};

    fn record(title: &str, author: &str, more: Json) -> WorkRecord {
        let mut record = json!({
            "schema": 1, "work_id": "a-work", "title": title, "authors": [author], "base": "one",
        });
        record.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        serde_json::from_value(record).unwrap()
    }

    fn entity(json: Json) -> Entity {
        serde_json::from_value(json).unwrap()
    }

    fn claim(rank: &str, value: Json) -> Json {
        json!({ "rank": rank, "mainsnak": { "snaktype": "value", "datavalue": { "value": value } } })
    }

    fn year(time: &str, precision: u8) -> Json {
        claim("normal", json!({ "time": time, "precision": precision, "timezone": 0 }))
    }

    fn names() -> BTreeMap<u64, Vec<String>> {
        BTreeMap::from([(991, vec!["Fyodor Dostoyevsky".into(), "Fyodor Dostoevsky".into()])])
    }

    fn crime_and_punishment() -> Entity {
        entity(json!({
            "id": "Q165318",
            "labels": {
                "en": { "language": "en", "value": "Crime and Punishment" },
                "ru": { "language": "ru", "value": "Преступление и наказание" },
            },
            "descriptions": { "en": { "language": "en", "value": "1866 novel" } },
            "claims": {
                "P50": [claim("normal", json!({ "entity-type": "item", "id": "Q991" }))],
                "P407": [claim("normal", json!({ "entity-type": "item", "id": "Q7737" }))],
                "P577": [year("+1866-00-00T00:00:00Z", 9)],
                "P571": [year("+1865-00-00T00:00:00Z", 9)],
                "P1476": [claim("normal", json!({ "text": "Преступленіе и наказаніе", "language": "ru-petr1708" }))],
            },
        }))
    }

    fn text(text: &str) -> DetailValue {
        DetailValue::Text(text.into())
    }

    #[test]
    fn an_item_is_compared_with_what_the_work_has() {
        let question = Question {
            record: record("The Crime and Punishment", "Fyodor Dostoevsky", json!({ "written": "1867" })),
            wanted: Wanted::Words(Vec::new()),
        };
        let found = compare(&question, &crime_and_punishment(), &names());
        assert!(found.fits, "another spelling of the author's name is still his");
        let said: Vec<_> = found
            .findings
            .iter()
            .map(|finding| {
                let values: Vec<_> = finding.options.iter().map(|choice| &choice.value).collect();
                (finding.agrees, values)
            })
            .collect();
        assert_eq!(
            said,
            [
                (true, vec![&text("Crime and Punishment")]),
                (false, vec![&text("Преступление и наказание")]),
                (true, vec![&DetailValue::Names(vec!["Fyodor Dostoyevsky".into()])]),
                (false, vec![&text("1866"), &text("1865")]),
                (false, vec![&text("ru")]),
            ]
        );

        // Without a label in that language, the title as it was printed has to do.
        let mut unlabeled = crime_and_punishment();
        unlabeled.labels.remove("ru");
        let found = compare(&question, &unlabeled, &names());
        assert_eq!(found.findings[1].options[0].value, text("Преступленіе и наказаніе"));

        let question = Question {
            record: record("Crime and Punishment", "Someone Else", json!({ "written": "1865" })),
            wanted: Wanted::Words(Vec::new()),
        };
        let found = compare(&question, &crime_and_punishment(), &names());
        assert!(!found.fits);
        let written = &found.findings[3];
        assert_eq!((written.agrees, written.options.len()), (true, 1));
    }

    #[test]
    fn dates_are_as_exact_as_wikidata_knows_them() {
        let said = |time, precision| date_text(year_of(time).unwrap(), precision);
        assert_eq!(said("+1851-10-18T00:00:00Z", 11).unwrap(), "1851");
        assert_eq!(said("+0070-00-00T00:00:00Z", 9).unwrap(), "AD 70");
        assert_eq!(said("-0399-00-00T00:00:00Z", 9).unwrap(), "399 BC");
        assert_eq!(said("+1860-00-00T00:00:00Z", 8).unwrap(), "1860s");
        assert_eq!(said("-0800-00-00T00:00:00Z", 7).unwrap(), "8th century BC");
        assert_eq!(said("-0701-00-00T00:00:00Z", 7).unwrap(), "8th century BC");
        assert_eq!(said("+0150-00-00T00:00:00Z", 7).unwrap(), "2nd century AD");
        assert_eq!(said("+1201-00-00T00:00:00Z", 7).unwrap(), "13th century");
        assert_eq!(said("-2000-00-00T00:00:00Z", 6), None);
        assert_eq!(year_of("+0000-00-00T00:00:00Z"), None);

        let about = |time: &str| {
            let mut claim = year(time, 9);
            claim["qualifiers"] = json!({ "P1480": [
                { "snaktype": "value", "datavalue": { "value": { "id": "Q5727902" } } },
            ] });
            claim
        };
        // Printed long after it was written.
        let ancient = entity(json!({ "id": "Q1", "claims": {
            "P577": [year("+1559-00-00T00:00:00Z", 9), year("+1558-00-00T00:00:00Z", 9)],
            "P571": [about("+0170-00-00T00:00:00Z")],
        } }));
        let said = |value, note: &str| Said { value: text(value), note: Some(note.to_owned()) };
        assert_eq!(
            dates(&ancient),
            [said("about AD 170", "written"), said("1558", "first published")]
        );
    }

    #[test]
    fn a_lifetime_reads_the_way_the_reader_would_write_it() {
        let lived = |born: Option<Json>, died: Option<Json>| {
            let claims = [("P569", born), ("P570", died)].map(|(property, claim)| {
                (property.to_owned(), Json::from_iter(claim))
            });
            let person = entity(json!({ "id": "Q1", "claims": Json::from_iter(claims) }));
            let lived = lifetime(&person)?;
            let span = TimeSpan::of_life(&lived).unwrap();
            assert_eq!(span.display, lived);
            Some((lived, span.start.year, span.end.map(|end| end.year)))
        };
        let row = |lived: &str, born, died| Some((lived.to_owned(), born, died));
        let about = |time: &str| {
            let mut claim = year(time, 9);
            claim["qualifiers"] = json!({ "P1480": [
                { "snaktype": "value", "datavalue": { "value": { "id": "Q5727902" } } },
            ] });
            claim
        };
        let on = |time: &str| Some(year(&format!("{time}T00:00:00Z"), 11));
        let within = |time: &str, precision| Some(year(&format!("{time}-00-00T00:00:00Z"), precision));
        assert_eq!(lived(on("+1818-05-05"), on("+1883-03-14")), row("1818–1883", 1818, Some(1883)));
        assert_eq!(lived(on("+1950-12-03"), None), row("born 1950", 1950, None));
        assert_eq!(lived(None, on("+1650-01-01")), None);
        assert_eq!(
            lived(Some(about("-0341-00-00T00:00:00Z")), within("-0270", 9)),
            row("c. 341–270 BC", -341, Some(-270))
        );
        assert_eq!(lived(within("-0004", 9), within("+0065", 9)), row("4 BC–AD 65", -4, Some(65)));
        assert_eq!(lived(within("+0046", 9), within("+0119", 9)), row("AD 46–119", 46, Some(119)));
        assert_eq!(
            lived(within("-0900", 7), within("-0800", 7)),
            row("9th century–8th century BC", -900, Some(-701))
        );
        assert_eq!(
            lived(within("-0500", 7), within("-0500", 7)),
            row("5th century BC", -500, Some(-401))
        );
    }

    #[test]
    fn only_someone_with_no_namesake_is_taken_for_the_one_looked_for() {
        let person = |id: &str, name: &str| {
            entity(json!({ "id": id, "labels": { "en": { "value": name } } }))
        };
        let asked = PersonToFind { name: "Karl Marx".into(), entry: None, search: None };
        let words = Wanted::Words(Vec::new());
        let fits = |wanted: &Wanted, people: &[Entity]| -> Vec<(String, bool)> {
            let found = tell_apart(&asked, wanted, people).into_iter();
            found.map(|person| (person.id, person.fits)).collect()
        };
        let row = |id: &str, fits| (id.to_owned(), fits);
        let (other, marx) = (person("Q1", "Karl Marx Hof"), person("Q9061", "Karl Marx"));
        assert_eq!(fits(&words, &[other, marx]), [row("Q9061", true), row("Q1", false)]);
        let namesakes = [person("Q9061", "Karl Marx"), person("Q2", "Karl Marx")];
        assert_eq!(fits(&words, &namesakes), [row("Q9061", false), row("Q2", false)]);
        assert_eq!(fits(&Wanted::Item(1), &[person("Q1", "Moor")]), [row("Q1", true)]);
    }

    #[test]
    fn a_language_that_is_not_listed_leaves_the_title_to_tell_it() {
        let mark = entity(json!({ "id": "Q107388", "claims": {
            "P407": [claim("normal", json!({ "id": "Q1" }))],
            "P1476": [
                claim("normal", json!({ "text": "Evangelio de Marcos", "language": "es" })),
                claim("preferred", json!({ "text": "Εὐαγγέλιον κατὰ Μᾶρκον", "language": "grc" })),
            ],
        } }));
        assert_eq!(language_of(&mark), Some("grc"));
        assert_eq!(original_title(&mark, "grc").unwrap(), "Εὐαγγέλιον κατὰ Μᾶρκον");
    }

    #[test]
    fn a_search_leaves_out_what_only_a_file_would_say() {
        let volume = record("Main Currents of Marxism, vol. 1", "Leszek Kołakowski", json!({}));
        assert_eq!(
            searches(&volume),
            [
                "main currents of marxism vol 1 leszek kołakowski",
                "main currents of marxism leszek kołakowski",
                "main currents of marxism",
            ]
        );
        assert_eq!(item_in("https://www.wikidata.org/wiki/Q8275"), Some(8275));
        assert_eq!(item_in("q8275"), Some(8275));
        assert_eq!(item_in("Quo Vadis"), None);
    }
}
