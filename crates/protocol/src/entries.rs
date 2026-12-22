//! What the reader changes about whole entries: what they are called, when a person lived, and
//! whether they are there at all. Overlays stay as they are, and the changes are made to what was
//! read from them.

use crate::authors::is_met;
use crate::interop::slugify;
use crate::model::{
    EntryChange, EntryNames, LibraryState, LifetimeError, Node, NodeId, NodeKind, OverlayBundle,
    OverlayKind, OverlayManifest, Provenance, ReviewStatus, SCHEMA_VERSION, TimeSpan, UserEvent,
};
use crate::names::{Called, Names, WikiPages, is_of_people};
use crate::resolve::{fold_events, node_layers};
use crate::search::fold_text;
use crate::sheets::new_node;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

/// Holds the entries the reader has begun. Stored overlays cannot take this name, since `:` is not
/// valid in an ID.
pub(crate) const ADDED_OVERLAY: &str = "events:edit-entry";

/// An entry the reader has removed, for them to put back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemovedEntry {
    pub node_id: NodeId,
    pub kind: NodeKind,
    pub label: String,
}

/// Tells that a lifetime is what the reader says.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnLifetime {
    /// What the codex says in its place, if anything.
    pub in_codex: Option<TimeSpan>,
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
    #[error("only a person has a lifetime")]
    NotAPerson,
    #[error("your codex already has someone by that name")]
    Taken,
    #[error(transparent)]
    Lifetime(#[from] LifetimeError),
}

fn is_edit(event: &&UserEvent) -> bool {
    matches!(event, UserEvent::EditEntry { .. })
}

/// Adds the people the reader has begun an entry for, and gives entries the names and lifetimes
/// that the reader does, keeping the codex's own aside. Calling this again does so for entries
/// added since.
pub(crate) fn edit_entries(library: &mut LibraryState) {
    let edits = fold_events(library.events.iter().filter(is_edit));

    // One that the codex has by now speaks for itself.
    let is_missing = |(id, _): &(&NodeId, &String)| node_layers(library, id).is_empty();
    // Anything else said of them comes before a blank entry.
    let begin = |(id, name): (&NodeId, &String)| {
        new_node(id, NodeKind::Person, name, Provenance::Generated)
    };
    let begun: Vec<Node> = edits.added_people.iter().filter(is_missing).map(begin).collect();
    if !begun.is_empty() {
        let overlay = library.overlays.entry(ADDED_OVERLAY.to_owned());
        overlay.or_insert_with(|| empty_overlay(ADDED_OVERLAY)).nodes.extend(begun);
    }

    for (id, lived) in &edits.lifetimes {
        // Another version of Pinax may have read what this one cannot.
        let Ok(lifetime) = TimeSpan::of_life(lived) else {
            continue;
        };
        let layers = node_layers(library, id);
        if layers.is_empty() {
            continue;
        }
        let own = layers.iter().find_map(|(node, _)| node.time_span.clone());
        library.lifetimes_in_codex.entry(id.clone()).or_insert(own);
        let nodes = library.overlays.values_mut().flat_map(|overlay| &mut overlay.nodes);
        for node in nodes.filter(|node| node.id == *id) {
            node.time_span = Some(lifetime.clone());
        }
    }

    for (id, names) in edits.entry_names {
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

fn empty_overlay(overlay_id: &str) -> OverlayBundle {
    OverlayBundle {
        manifest: OverlayManifest {
            schema: SCHEMA_VERSION,
            overlay_id: overlay_id.to_owned(),
            kind: OverlayKind::Codex,
            target_works: Vec::new(),
            provenance: Provenance::Generated,
            status: ReviewStatus::Draft,
            compiler: None,
        },
        nodes: Vec::new(),
        edges: Vec::new(),
        anchors: Vec::new(),
        quotes: Vec::new(),
        perspectives: Vec::new(),
        bodies: BTreeMap::new(),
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
    let node = node_layers(library, id).first().map(|(node, _)| *node);
    let names = match change {
        EntryChange::Named { names } => names,
        EntryChange::Lived { lived } => {
            if !node.is_some_and(|node| is_of_people(id, node.kind)) {
                return Err(EntryChangeError::NotAPerson);
            }
            let lived = read_lifetime(lived.as_deref())?;
            let own = match library.lifetimes_in_codex.get(id) {
                Some(own) => own.as_ref(),
                None => node.and_then(|node| node.time_span.as_ref()),
            };
            let is_own = own.map(|own| &own.display) == lived.as_ref();
            return Ok(EntryChange::Lived { lived: lived.filter(|_| !is_own) });
        }
        EntryChange::Added { .. } => return Err(EntryChangeError::Taken),
        EntryChange::Removed | EntryChange::Restored => {
            return match perspective_of(library, id) {
                Some(overlay) => Err(EntryChangeError::HasPerspective(overlay.to_owned())),
                None => Ok(change),
            };
        }
    };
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

/// Tidies when someone lived as it is to be saved. Nothing when it was left blank.
fn read_lifetime(lived: Option<&str>) -> Result<Option<String>, LifetimeError> {
    let lived = lived.map(str::trim).filter(|lived| !lived.is_empty());
    Ok(lived.map(TimeSpan::of_life).transpose()?.map(|lifetime| lifetime.display))
}

/// Begins an entry for an author who has none, with their Wikidata `item` if the reader has found
/// it. When that is in the codex already, the entry there takes the name as another of its own.
/// Gives the entry and the change to it, as it is to be saved.
pub fn read_new_person(
    library: &LibraryState,
    name: &str,
    item: Option<NodeId>,
    lived: Option<&str>,
) -> Result<(NodeId, EntryChange), EntryChangeError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(EntryChangeError::Nameless);
    }
    let names = Names::of(library);
    if names.find_author(name) != Called::Nothing {
        return Err(EntryChangeError::Taken);
    }
    let added = EntryChange::Added { name: name.to_owned(), lived: read_lifetime(lived)? };
    let Some(id) = item else {
        return Ok((free_id(library, &names, name), added));
    };
    if !matches!(id, NodeId::Wikidata(_)) {
        return Err(EntryChangeError::Unknown);
    }
    let layers = node_layers(library, &id);
    let Some((node, _)) = layers.first() else {
        return Ok((id, added));
    };
    if !is_of_people(&id, node.kind) {
        return Err(EntryChangeError::NotAPerson);
    }
    if !is_met(library, &id) {
        return Err(EntryChangeError::Taken);
    }
    let mut names = names_in_codex(library, &id).ok_or(EntryChangeError::Unknown)?;
    names.aliases.push(name.to_owned());
    let named = read_entry_change(library, &id, EntryChange::Named { names: Some(names) })?;
    Ok((id, named))
}

/// Makes an id of a name, such as `local:derek-sayer`. A name without a letter from A to Z gives
/// `local:person`.
fn free_id(library: &LibraryState, names: &Names, name: &str) -> NodeId {
    let slug = match slugify(&fold_text(name)) {
        slug if slug.is_empty() => "person".to_owned(),
        slug => slug,
    };
    let is_free = |id: &NodeId| {
        // Whoever was removed comes back under the id they had.
        let mut removed = library.removed_entries.iter();
        !names.has(id) && removed.all(|gone| gone.node_id != *id || gone.label == name)
    };
    let more = (2..).map(|n| format!("{slug}-{n}"));
    let mut ids = std::iter::once(slug.clone()).chain(more).map(NodeId::Local);
    ids.find(is_free).expect("there is always another number")
}
