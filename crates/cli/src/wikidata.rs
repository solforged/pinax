//! Asks Wikidata for items, by ID for `pinax validate --wikidata` and by words for a lookup.

use pinax_protocol::WikidataItem;
use serde::Deserialize;
use serde::de::{DeserializeOwned, IgnoredAny};
use std::collections::{BTreeMap, BTreeSet};
use std::thread;
use std::time::Duration;

const API: &str = "https://www.wikidata.org/w/api.php";
/// The most IDs the API accepts in one request.
const BATCH: usize = 50;
/// How many seconds to wait for one answer in all, when Wikidata has been asked too much.
const PATIENCE: u64 = 120;
/// English first, then the label Wikidata uses for names spelled alike in many languages.
const LANGUAGES: [&str; 2] = ["en", "mul"];

#[derive(Deserialize)]
pub struct Text {
    pub value: String,
}

#[derive(Deserialize)]
pub struct Entity {
    /// The item's own ID, such as `Q656`.
    pub id: String,
    /// The number it was asked for by, which another item may since have taken over.
    #[serde(skip)]
    pub asked: u64,
    missing: Option<IgnoredAny>,
    #[serde(default)]
    pub labels: BTreeMap<String, Text>,
    #[serde(default)]
    aliases: BTreeMap<String, Vec<Text>>,
    #[serde(default)]
    descriptions: BTreeMap<String, Text>,
    /// Statements by property.
    #[serde(default)]
    pub claims: BTreeMap<String, Vec<Claim>>,
}

#[derive(Deserialize)]
pub struct Claim {
    pub rank: String,
    mainsnak: Snak,
    #[serde(default)]
    qualifiers: BTreeMap<String, Vec<Snak>>,
}

#[derive(Deserialize)]
struct Snak {
    /// Missing when the value is known not to exist, or not known.
    datavalue: Option<DataValue>,
}

#[derive(Deserialize)]
struct DataValue {
    value: Value,
}

#[derive(Deserialize)]
#[serde(untagged)]
pub enum Value {
    Item { id: String },
    InLanguage { text: String, language: String },
    Time { time: String, precision: u8 },
    Other(IgnoredAny),
}

impl Claim {
    pub fn value(&self) -> Option<&Value> {
        self.mainsnak.datavalue.as_ref().map(|data| &data.value)
    }

    pub fn qualified_by(&self, property: &str, item: u64) -> bool {
        let snaks = self.qualifiers.get(property).map_or(&[][..], Vec::as_slice);
        snaks.iter().filter_map(|snak| snak.datavalue.as_ref()).any(|data| {
            matches!(&data.value, Value::Item { id } if parse_qid(id) == Ok(item))
        })
    }
}

#[derive(Deserialize)]
struct ApiError {
    info: String,
    /// The offending ID, when the request failed because of one.
    id: Option<String>,
}

#[derive(Deserialize)]
struct Reply {
    error: Option<ApiError>,
    /// Keyed by the ID asked for, even where the item has since been merged into another.
    #[serde(default)]
    entities: BTreeMap<String, Entity>,
}

#[derive(Deserialize)]
struct SearchReply {
    error: Option<ApiError>,
    query: Option<SearchHits>,
}

#[derive(Deserialize)]
struct SearchHits {
    search: Vec<SearchHit>,
}

#[derive(Deserialize)]
struct SearchHit {
    title: String,
}

pub fn parse_qid(raw: &str) -> Result<u64, String> {
    raw.strip_prefix('Q')
        .and_then(|digits| digits.parse().ok())
        .ok_or_else(|| format!("unexpected item ID '{raw}' in the reply"))
}

impl Entity {
    /// Its label followed by its aliases, as far as it has them in English.
    pub fn names(&self) -> Vec<String> {
        let labels = LANGUAGES.iter().filter_map(|lang| self.labels.get(*lang));
        let aliases = LANGUAGES
            .iter()
            .filter_map(|lang| self.aliases.get(*lang))
            .flatten();
        labels.chain(aliases).map(|text| text.value.clone()).collect()
    }

    pub fn description(&self) -> Option<String> {
        self.descriptions.get("en").map(|text| text.value.clone())
    }

    fn to_item(&self) -> Result<WikidataItem, String> {
        if self.missing.is_some() {
            return Ok(WikidataItem::Missing);
        }
        Ok(WikidataItem::Found {
            id: parse_qid(&self.id)?,
            names: self.names(),
            description: self.description(),
        })
    }
}

/// Moves what `reply` settles from `asked` to `items`. An ID beyond the range Wikidata has reached
/// fails the whole request, so that settles just the one and leaves the rest to ask again.
fn settle(
    reply: Reply,
    asked: &mut BTreeSet<u64>,
    items: &mut BTreeMap<u64, WikidataItem>,
) -> Result<(), String> {
    if let Some(error) = reply.error {
        let Some(id) = error.id.as_deref().map(parse_qid).transpose()? else {
            return Err(error.info);
        };
        if !asked.remove(&id) {
            return Err(error.info);
        }
        items.insert(id, WikidataItem::Missing);
        return Ok(());
    }
    for (key, entity) in reply.entities {
        let id = parse_qid(&key)?;
        if asked.remove(&id) {
            items.insert(id, entity.to_item()?);
        }
    }
    match asked.first() {
        Some(id) => Err(format!("the reply left out Q{id}")),
        None => Ok(()),
    }
}

fn join_ids(ids: impl IntoIterator<Item = u64>) -> String {
    let ids: Vec<String> = ids.into_iter().map(|id| format!("Q{id}")).collect();
    ids.join("|")
}

pub struct Client(ureq::Agent);

impl Client {
    pub fn new() -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .user_agent(concat!(
                "pinax/",
                env!("CARGO_PKG_VERSION"),
                " (personal library)"
            ))
            .build();
        Self(agent.into())
    }

    /// Asks until there is an answer: Wikidata turns away a program that asks too often, and says
    /// for how long.
    fn get<T: DeserializeOwned>(&self, params: &[(&str, &str)]) -> Result<T, String> {
        let mut waited = 0;
        let response = loop {
            let response = self
                .0
                .get(API)
                .query("format", "json")
                .query_pairs(params.iter().copied())
                .call()
                .map_err(|err| format!("Wikidata can’t be reached: {err}"))?;
            if response.status() != 429 {
                break response;
            }
            let wait = response.headers().get("Retry-After");
            let wait = wait.and_then(|wait| wait.to_str().ok()?.parse().ok()).unwrap_or(60);
            let wait = u64::max(wait, 1);
            if waited + wait > PATIENCE {
                return Err(format!(
                    "Wikidata answers only so many questions a minute; try again in {wait} seconds"
                ));
            }
            thread::sleep(Duration::from_secs(wait));
            waited += wait;
        };
        let status = response.status();
        if !status.is_success() {
            return Err(format!("Wikidata answered with status {status}"));
        }
        serde_json::from_reader(response.into_body().into_reader())
            .map_err(|err| format!("unreadable reply from Wikidata: {err}"))
    }

    /// Finds items by a full-text search, which may also ask for statements, the best match first.
    pub fn search(&self, words: &str, limit: &str) -> Result<Vec<u64>, String> {
        let reply: SearchReply = self.get(&[
            ("action", "query"),
            ("list", "search"),
            ("srprop", ""),
            ("srlimit", limit),
            ("srsearch", words),
        ])?;
        if let Some(error) = reply.error {
            return Err(error.info);
        }
        let hits = reply.query.map_or(Vec::new(), |found| found.search);
        hits.iter().map(|hit| parse_qid(&hit.title)).collect()
    }

    /// Fetches parts of items with texts in some languages or in all.
    /// Leaves out the items Wikidata does not have.
    pub fn entities(
        &self,
        ids: &[u64],
        parts: &str,
        languages: Option<&str>,
    ) -> Result<Vec<Entity>, String> {
        let mut entities = Vec::new();
        for batch in ids.chunks(BATCH) {
            let mut batch = batch.to_vec();
            while !batch.is_empty() {
                let ids = join_ids(batch.iter().copied());
                let mut params =
                    vec![("action", "wbgetentities"), ("props", parts), ("ids", &ids)];
                params.extend(languages.map(|languages| ("languages", languages)));
                let mut reply: Reply = self.get(&params)?;
                if let Some(error) = reply.error {
                    // It names an ID that was never given to anything, and answers for no other.
                    let unknown = error.id.as_deref().and_then(|id| parse_qid(id).ok());
                    let Some(at) = batch.iter().position(|id| Some(*id) == unknown) else {
                        return Err(error.info);
                    };
                    batch.remove(at);
                    continue;
                }
                entities.extend(batch.drain(..).filter_map(|id| {
                    let entity = reply.entities.remove(&format!("Q{id}"))?;
                    entity.missing.is_none().then_some(Entity { asked: id, ..entity })
                }));
            }
        }
        Ok(entities)
    }
}

/// Fetches every item in `ids`; the result has an entry for each of them.
pub fn fetch_items(ids: &BTreeSet<u64>) -> Result<BTreeMap<u64, WikidataItem>, String> {
    let client = Client::new();
    let mut items = BTreeMap::new();
    let all: Vec<u64> = ids.iter().copied().collect();
    for batch in all.chunks(BATCH) {
        let mut asked: BTreeSet<u64> = batch.iter().copied().collect();
        while !asked.is_empty() {
            let reply = client.get(&[
                ("action", "wbgetentities"),
                ("props", "labels|aliases|descriptions"),
                ("languages", &LANGUAGES.join("|")),
                ("ids", &join_ids(asked.iter().copied())),
            ])?;
            settle(reply, &mut asked, &mut items)?;
        }
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_settle_merged_deleted_and_unknown_ids() {
        let mut asked = BTreeSet::from([656, 117536288, 142853296, 99999999999]);
        let mut items = BTreeMap::new();

        let unknown = r#"{"error": {"code": "no-such-entity", "info": "Could not find an entity with the ID \"Q99999999999\".", "id": "Q99999999999"}}"#;
        settle(
            serde_json::from_str(unknown).unwrap(),
            &mut asked,
            &mut items,
        )
        .unwrap();
        assert_eq!(items[&99999999999], WikidataItem::Missing);
        assert_eq!(asked, BTreeSet::from([656, 117536288, 142853296]));

        let rest = r#"{"entities": {
            "Q656": {"type": "item", "id": "Q656",
                "labels": {"en": {"language": "en", "value": "Saint Petersburg"}},
                "descriptions": {"en": {"language": "en", "value": "city in Russia"}},
                "aliases": {"en": [{"language": "en", "value": "Leningrad"}]}},
            "Q117536288": {"type": "item", "id": "Q84416524", "labels": {}, "descriptions": {}, "aliases": {},
                "redirects": {"from": "Q117536288", "to": "Q84416524"}},
            "Q142853296": {"id": "Q142853296", "missing": ""}
        }, "success": 1}"#;
        settle(serde_json::from_str(rest).unwrap(), &mut asked, &mut items).unwrap();
        assert!(asked.is_empty());
        assert_eq!(
            items[&656],
            WikidataItem::Found {
                id: 656,
                names: vec!["Saint Petersburg".into(), "Leningrad".into()],
                description: Some("city in Russia".into()),
            }
        );
        assert!(matches!(
            items[&117536288],
            WikidataItem::Found { id: 84416524, .. }
        ));
        assert_eq!(items[&142853296], WikidataItem::Missing);
    }
}
