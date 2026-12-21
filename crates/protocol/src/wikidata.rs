//! Checks that each entry's Wikidata ID belongs to the thing the entry names. Whether an ID is
//! well formed says nothing about that, and books are matched by these IDs. The caller fetches the
//! items, so nothing here touches the network.

use crate::model::{LibraryState, NodeId};
use crate::validate::ValidationReport;
use std::collections::{BTreeMap, BTreeSet};

/// What Wikidata holds under an ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WikidataItem {
    /// Deleted, or never created.
    Missing,
    Found {
        /// Differs from the ID asked for once Wikidata has merged that item into another.
        id: u64,
        /// The item's label followed by its aliases. Empty when it has none in English.
        names: Vec<String>,
        description: Option<String>,
    },
}

/// An entry keyed to Wikidata, from an overlay or a wiki page.
struct Entry<'a> {
    scope: String,
    id: u64,
    label: &'a str,
    aliases: &'a [String],
}

fn entries(library: &LibraryState) -> impl Iterator<Item = Entry<'_>> {
    let nodes = library.overlays.iter().flat_map(|(key, overlay)| {
        overlay.nodes.iter().filter_map(move |node| match node.id {
            NodeId::Wikidata(id) => Some(Entry {
                scope: format!("overlay:{key}:node:{}", node.id),
                id,
                label: &node.label,
                aliases: &node.aliases,
            }),
            _ => None,
        })
    });
    let pages = library
        .wiki_pages
        .iter()
        .filter_map(|page| match page.x_pinax_id {
            Some(NodeId::Wikidata(id)) => Some(Entry {
                scope: format!("wiki:{}", page.rel_path),
                id,
                label: &page.title,
                aliases: &page.aliases,
            }),
            _ => None,
        });
    nodes.chain(pages)
}

/// Every Wikidata ID that an entry in the library is keyed to.
pub fn wikidata_ids(library: &LibraryState) -> BTreeSet<u64> {
    entries(library).map(|entry| entry.id).collect()
}

/// Reduces a name to its letters and digits, without case or anything in parentheses, so that
/// "Sennaya Square (Hay Market)" is the name "Sennaya Square".
fn name_key(raw: &str) -> String {
    let mut depth = 0usize;
    raw.chars()
        .filter(|&c| {
            match c {
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                _ => {}
            }
            depth == 0 && c.is_alphanumeric()
        })
        .flat_map(char::to_lowercase)
        .collect()
}

/// Compares every entry with the item its ID leads to. A name in common is enough to pass, so an ID
/// for a namesake goes unnoticed. `items` must hold every ID in [`wikidata_ids`].
pub fn check_wikidata_names(
    library: &LibraryState,
    items: &BTreeMap<u64, WikidataItem>,
    report: &mut ValidationReport,
) {
    for entry in entries(library) {
        let asked = entry.id;
        let (id, names, description) = match &items[&asked] {
            WikidataItem::Missing => {
                report.error(entry.scope, format!("Wikidata has no item Q{asked}"));
                continue;
            }
            WikidataItem::Found {
                id,
                names,
                description,
            } => (*id, names, description),
        };
        if id != asked {
            report.warn(
                &entry.scope,
                format!("Wikidata has merged Q{asked} into Q{id}; use wd:Q{id}"),
            );
        }

        let theirs: BTreeSet<String> = names.iter().map(|name| name_key(name)).collect();
        let is_shared = std::iter::once(entry.label)
            .chain(entry.aliases.iter().map(String::as_str))
            .any(|name| theirs.contains(&name_key(name)));
        if is_shared {
            continue;
        }
        let label = entry.label;
        let message = match names.first() {
            Some(name) => {
                let about = description
                    .as_ref()
                    .map(|text| format!(" ({text})"))
                    .unwrap_or_default();
                format!(
                    "\"{label}\" has the ID of \"{name}\"{about}; correct the ID, or add that \
                     name as an alias if they are the same"
                )
            }
            None => format!("Wikidata has no English name for Q{id} to compare with \"{label}\""),
        };
        report.warn(entry.scope, message);
    }
}
