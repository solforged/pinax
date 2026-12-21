//! Looks up Wikidata items by ID, for `pinax validate --wikidata`.

use pinax_protocol::WikidataItem;
use serde::Deserialize;
use serde::de::IgnoredAny;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

const API: &str = "https://www.wikidata.org/w/api.php";
/// The most IDs the API accepts in one request.
const BATCH: usize = 50;
/// English first, then the label Wikidata uses for names spelled alike in many languages.
const LANGUAGES: [&str; 2] = ["en", "mul"];

#[derive(Deserialize)]
struct Text {
    value: String,
}

#[derive(Deserialize)]
struct Entity {
    id: String,
    missing: Option<IgnoredAny>,
    #[serde(default)]
    labels: BTreeMap<String, Text>,
    #[serde(default)]
    aliases: BTreeMap<String, Vec<Text>>,
    #[serde(default)]
    descriptions: BTreeMap<String, Text>,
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

fn parse_qid(raw: &str) -> Result<u64, String> {
    raw.strip_prefix('Q')
        .and_then(|digits| digits.parse().ok())
        .ok_or_else(|| format!("unexpected item ID '{raw}' in the reply"))
}

impl Entity {
    fn into_item(mut self) -> Result<WikidataItem, String> {
        if self.missing.is_some() {
            return Ok(WikidataItem::Missing);
        }
        let labels = LANGUAGES
            .iter()
            .filter_map(|lang| self.labels.remove(*lang));
        let aliases = LANGUAGES
            .iter()
            .filter_map(|lang| self.aliases.remove(*lang))
            .flatten();
        Ok(WikidataItem::Found {
            id: parse_qid(&self.id)?,
            names: labels.chain(aliases).map(|text| text.value).collect(),
            description: self.descriptions.remove("en").map(|text| text.value),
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
            items.insert(id, entity.into_item()?);
        }
    }
    match asked.first() {
        Some(id) => Err(format!("the reply left out Q{id}")),
        None => Ok(()),
    }
}

/// Fetches every item in `ids`; the result has an entry for each of them.
pub fn fetch_items(ids: &BTreeSet<u64>) -> Result<BTreeMap<u64, WikidataItem>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        .user_agent(concat!(
            "pinax/",
            env!("CARGO_PKG_VERSION"),
            " (personal library name check)"
        ))
        .build()
        .into();

    let mut items = BTreeMap::new();
    let all: Vec<u64> = ids.iter().copied().collect();
    for batch in all.chunks(BATCH) {
        let mut asked: BTreeSet<u64> = batch.iter().copied().collect();
        while !asked.is_empty() {
            let wanted: Vec<String> = asked.iter().map(|id| format!("Q{id}")).collect();
            let response = agent
                .get(API)
                .query("action", "wbgetentities")
                .query("format", "json")
                .query("props", "labels|aliases|descriptions")
                .query("languages", LANGUAGES.join("|"))
                .query("ids", wanted.join("|"))
                .call()
                .map_err(|err| err.to_string())?;
            let reply = serde_json::from_reader(response.into_body().into_reader())
                .map_err(|err| format!("unreadable reply: {err}"))?;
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
