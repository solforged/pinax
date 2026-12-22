//! Which codex entry a name means. Authors, holders of perspectives, and wiki pages are all told by
//! name, under the same rule: case and accents make no difference, and a name that several entries
//! go by means none of them.

use crate::interop::OkfPage;
use crate::model::{LibraryState, Node, NodeId, NodeKind};
use crate::search::fold_text;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What the entries of a library are called.
pub(crate) struct Names {
    entries: BTreeMap<NodeId, Known>,
    by_name: HashMap<String, BTreeSet<NodeId>>,
}

struct Known {
    kind: NodeKind,
    names: BTreeSet<String>,
}

/// Whether an entry is of someone who lived, one or several. A character in a book never did.
pub(crate) fn is_of_people(id: &NodeId, kind: NodeKind) -> bool {
    matches!(kind, NodeKind::Person | NodeKind::Group) && !matches!(id, NodeId::WorkScoped { .. })
}

/// What a name leads to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Called<'a> {
    Nothing,
    One(&'a NodeId),
    Several(Vec<&'a NodeId>),
}

impl<'a> Called<'a> {
    pub(crate) fn one(self) -> Option<&'a NodeId> {
        match self {
            Self::One(id) => Some(id),
            Self::Nothing | Self::Several(_) => None,
        }
    }
}

impl Names {
    /// Gathers them from the overlays and the wiki. The footnotes of a version are not entries.
    pub(crate) fn of(library: &LibraryState) -> Self {
        let mut layers: BTreeMap<&NodeId, Vec<&Node>> = BTreeMap::new();
        for node in library.overlays.values().flat_map(|overlay| &overlay.nodes) {
            if node.kind != NodeKind::Passage {
                layers.entry(&node.id).or_default().push(node);
            }
        }
        for id in library.wiki_pages.iter().filter_map(|page| page.x_pinax_id.as_ref()) {
            layers.entry(id).or_default();
        }

        let mut names = Self { entries: BTreeMap::new(), by_name: HashMap::new() };
        let pages = WikiPages::of(library);
        for (id, nodes) in layers {
            let trusted = nodes.iter().min_by_key(|node| Reverse((node.provenance, node.status)));
            let page = pages.about(id, trusted.copied());
            let kind = trusted.map(|node| node.kind).or(page.and_then(|page| page.kind));
            let in_codex = nodes.iter().flat_map(|node| node.aliases.iter().chain([&node.label]));
            let in_wiki = page.into_iter().flat_map(names_of);
            names.add(id, kind.unwrap_or(NodeKind::Thing), in_codex.chain(in_wiki));
        }
        names
    }

    /// Adds an entry, or more names of one that is there.
    pub(crate) fn add<'a>(
        &mut self,
        id: &NodeId,
        kind: NodeKind,
        called: impl Iterator<Item = &'a String>,
    ) {
        // The entry "Alienation (Entfremdung)" also goes by its id, `local:alienation`.
        let slug = match id {
            NodeId::Local(slug) => Some(slug.replace('-', " ")),
            NodeId::Wikidata(_) | NodeId::WorkScoped { .. } => None,
        };
        let known = self
            .entries
            .entry(id.clone())
            .or_insert_with(|| Known { kind, names: BTreeSet::new() });
        for name in called.map(|name| fold_text(name.trim())).chain(slug) {
            self.by_name.entry(name.clone()).or_default().insert(id.clone());
            known.names.insert(name);
        }
    }

    pub(crate) fn has(&self, id: &NodeId) -> bool {
        self.entries.contains_key(id)
    }

    /// The entry of that name.
    pub(crate) fn find(&self, name: &str) -> Called<'_> {
        self.find_among(name, |_, _| true)
    }

    /// The author of that name.
    pub(crate) fn find_author(&self, name: &str) -> Called<'_> {
        self.find_among(name, is_of_people)
    }

    fn find_among(&self, name: &str, is_meant: fn(&NodeId, NodeKind) -> bool) -> Called<'_> {
        let found = self.by_name.get(&fold_text(name.trim()));
        let is_meant = |id: &&NodeId| self.entries.get(id).is_some_and(|known| is_meant(id, known.kind));
        let ids: Vec<&NodeId> = found.into_iter().flatten().filter(is_meant).collect();
        match ids.as_slice() {
            [] => Called::Nothing,
            [id] => Called::One(id),
            _ => Called::Several(ids),
        }
    }

    /// Whether an entry goes by a name that `is_sought`, given in the form that `fold_text` makes.
    pub(crate) fn goes_by(&self, id: &NodeId, is_sought: impl Fn(&str) -> bool) -> bool {
        self.entries.get(id).is_some_and(|known| known.names.iter().any(|name| is_sought(name)))
    }
}

/// The pages of the wiki, by the entry or the names they are for.
pub(crate) struct WikiPages<'a> {
    by_id: HashMap<&'a NodeId, &'a OkfPage>,
    /// Those that do not say which entry they are for. None for a name that several have.
    by_name: HashMap<String, Option<&'a OkfPage>>,
}

impl<'a> WikiPages<'a> {
    pub(crate) fn of(library: &'a LibraryState) -> Self {
        let mut pages = Self { by_id: HashMap::new(), by_name: HashMap::new() };
        for page in &library.wiki_pages {
            if let Some(id) = &page.x_pinax_id {
                pages.by_id.entry(id).or_insert(page);
                continue;
            }
            for name in names_of(page) {
                let known = pages.by_name.entry(fold_text(name)).or_insert(Some(page));
                known.take_if(|known| !std::ptr::eq(*known, page));
            }
        }
        pages
    }

    /// The page about an entry: the one that has its ID, or else the only one by its names.
    pub(crate) fn about(&self, id: &NodeId, node: Option<&Node>) -> Option<&'a OkfPage> {
        if let Some(page) = self.by_id.get(id) {
            return Some(page);
        }
        let node = node?;
        let called = node.aliases.iter().chain([&node.label]);
        let mut found = called.filter_map(|name| self.by_name.get(&fold_text(name)));
        let page = (*found.next()?)?;
        found.all(|other| other.is_some_and(|other| std::ptr::eq(other, page))).then_some(page)
    }
}

fn names_of(page: &OkfPage) -> impl Iterator<Item = &String> {
    page.aliases.iter().chain([&page.title])
}
