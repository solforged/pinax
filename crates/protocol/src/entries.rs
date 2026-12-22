//! What the reader changes about whole entries: what they are called, and whether they are there at
//! all. Overlays stay as they are, and the changes are made to what was read from them.

use crate::model::{EntryChange, EntryNames, LibraryState, NodeId, NodeKind, UserEvent};
use crate::names::WikiPages;
use crate::resolve::{fold_events, node_layers};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use thiserror::Error;

/// An entry the reader has removed, for them to put back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovedEntry {
    pub node_id: NodeId,
    pub kind: NodeKind,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum EntryChangeError {
    #[error("no such entry")]
    Unknown,
    #[error("an entry needs a name")]
    Nameless,
    #[error("its name comes from your wiki, so change it in {0}")]
    InWiki(String),
    #[error("it has a perspective in '{0}', which would have to go first")]
    HasPerspective(String),
}

fn is_edit(event: &&UserEvent) -> bool {
    matches!(event, UserEvent::EditEntry { .. })
}

/// Calls entries what the reader calls them, and keeps the codex's own names aside. Calling this
/// again names entries added since.
pub(crate) fn name_entries(library: &mut LibraryState) {
    let named = fold_events(library.events.iter().filter(is_edit)).entry_names;
    for (id, names) in named {
        let Some(own) = names_in_codex(library, &id) else {
            continue;
        };
        library.names_in_codex.entry(id.clone()).or_insert(own);
        let nodes = library.overlays.values_mut().flat_map(|overlay| &mut overlay.nodes);
        for node in nodes.filter(|node| node.id == id && node.kind != NodeKind::Passage) {
            node.label.clone_from(&names.label);
            node.aliases.clone_from(&names.aliases);
        }
    }
}

/// What the overlays call an entry. Notes that came with an edition have no names to change.
fn names_in_codex(library: &LibraryState, id: &NodeId) -> Option<EntryNames> {
    let layers = node_layers(library, id);
    let (node, _) = layers.first().filter(|(node, _)| node.kind != NodeKind::Passage)?;
    let aliases: BTreeSet<&String> = layers.iter().flat_map(|(node, _)| &node.aliases).collect();
    Some(EntryNames {
        label: node.label.clone(),
        aliases: aliases.into_iter().cloned().collect(),
    })
}

/// Leaves out the entries the reader has removed, with every link to them. One that has a
/// perspective stays, since whoever wrote that means the entry to be there.
pub(crate) fn leave_out_removed(library: &mut LibraryState) {
    let mut removed = fold_events(library.events.iter().filter(is_edit)).removed_entries;
    removed.retain(|id| perspective_of(library, id).is_none());
    library.removed_entries = removed
        .iter()
        .filter_map(|id| {
            let layers = node_layers(library, id);
            let (node, _) = layers.first().filter(|(node, _)| node.kind != NodeKind::Passage)?;
            Some(RemovedEntry { node_id: id.clone(), kind: node.kind, label: node.label.clone() })
        })
        .collect();
    let removed: BTreeSet<&NodeId> = library.removed_entries.iter().map(|gone| &gone.node_id).collect();
    if removed.is_empty() {
        return;
    }
    for overlay in library.overlays.values_mut() {
        overlay.nodes.retain(|node| !removed.contains(&node.id));
        overlay.anchors.retain(|span| !removed.contains(&span.target));
        overlay.edges.retain(|edge| !removed.contains(&edge.from) && !removed.contains(&edge.to));
    }
}

/// The overlay with a perspective on an entry, or one that it holds.
fn perspective_of<'a>(library: &'a LibraryState, id: &NodeId) -> Option<&'a str> {
    let mut overlays = library.overlays.values();
    let found = overlays.find(|overlay| {
        let mut perspectives = overlay.perspectives.iter();
        perspectives.any(|perspective| perspective.holder == *id || perspective.subject == *id)
    });
    found.map(|overlay| overlay.manifest.overlay_id.as_str())
}

/// Checks that a change to an entry can be made, and gives it as it is to be saved.
pub fn read_entry_change(
    library: &LibraryState,
    id: &NodeId,
    change: EntryChange,
) -> Result<EntryChange, EntryChangeError> {
    if change == EntryChange::Restored {
        let is_removed = library.removed_entries.iter().any(|gone| gone.node_id == *id);
        return if is_removed { Ok(change) } else { Err(EntryChangeError::Unknown) };
    }
    let now = names_in_codex(library, id).ok_or(EntryChangeError::Unknown)?;
    let EntryChange::Named { names } = change else {
        return match perspective_of(library, id) {
            Some(overlay) => Err(EntryChangeError::HasPerspective(overlay.to_owned())),
            None => Ok(change),
        };
    };
    let node = node_layers(library, id).first().map(|(node, _)| *node);
    if let Some(page) = WikiPages::of(library).about(id, node) {
        return Err(EntryChangeError::InWiki(page.rel_path.clone()));
    }
    let Some(names) = names else {
        return Ok(EntryChange::Named { names });
    };
    let label = names.label.trim().to_owned();
    if label.is_empty() {
        return Err(EntryChangeError::Nameless);
    }
    let mut aliases: Vec<String> = Vec::new();
    for alias in names.aliases.iter().map(|alias| alias.trim()) {
        if !alias.is_empty() && alias != label && !aliases.iter().any(|known| known == alias) {
            aliases.push(alias.to_owned());
        }
    }
    let names = EntryNames { label, aliases };
    let own = library.names_in_codex.get(id).unwrap_or(&now);
    Ok(EntryChange::Named { names: (names != *own).then_some(names) })
}
