use crate::authors::others_who_wrote;
use crate::details::Corrections;
use crate::entries::ADDED_OVERLAY;
use crate::links::{InlineLink, extract_links};
use crate::model::{
    CanonicalDoc, HorizonFacet, LibraryState, NodeId, SCHEMA_VERSION, SourceRef, is_valid_id,
};
use crate::names::Names;
use crate::reanchor::safe_slice;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationIssue {
    pub severity: Severity,
    pub scope: String,
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationReport {
    pub issues: Vec<ValidationIssue>,
}

impl ValidationReport {
    pub fn errors(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == Severity::Error)
            .count()
    }

    pub fn warnings(&self) -> usize {
        self.issues
            .iter()
            .filter(|i| i.severity == Severity::Warning)
            .count()
    }

    pub fn is_ok(&self) -> bool {
        self.errors() == 0
    }

    pub(crate) fn error(&mut self, scope: impl Into<String>, message: impl Into<String>) {
        self.issues.push(ValidationIssue {
            severity: Severity::Error,
            scope: scope.into(),
            message: message.into(),
        });
    }

    pub(crate) fn warn(&mut self, scope: impl Into<String>, message: impl Into<String>) {
        self.issues.push(ValidationIssue {
            severity: Severity::Warning,
            scope: scope.into(),
            message: message.into(),
        });
    }
}

fn validate_doc(doc: &CanonicalDoc, report: &mut ValidationReport) {
    let scope = format!("doc:{}/{}", doc.work_id(), doc.manifest.edition_id);
    if doc.manifest.schema != SCHEMA_VERSION {
        report.error(
            &scope,
            format!(
                "unsupported schema version {} (expected {SCHEMA_VERSION})",
                doc.manifest.schema
            ),
        );
    }

    let mut seen_blocks = BTreeSet::new();
    for block in &doc.blocks {
        if !is_valid_id(&block.id) {
            report.error(&scope, format!("invalid block id '{}'", block.id));
        }
        if !seen_blocks.insert(block.id.as_str()) {
            report.error(&scope, format!("duplicate block id '{}'", block.id));
        }
        for mark in &block.inline_marks {
            if safe_slice(&block.text, mark.start, mark.end).is_none() {
                report.error(
                    &scope,
                    format!(
                        "inline mark [{}..{}] out of UTF-8 bounds in block '{}'",
                        mark.start, mark.end, block.id
                    ),
                );
            }
        }
    }
}

/// Runs all deterministic v1 protocol and anti-slop invariants across a loaded library.
pub fn validate_library(library: &LibraryState) -> ValidationReport {
    let mut report = ValidationReport::default();

    // 1. Validate canonical documents.
    for (record, _) in library.works.details() {
        let read = library.works.with(&record.work_id, |work| {
            for version in work.versions() {
                validate_doc(&version.doc, &mut report);
                let manifest = &version.doc.manifest;
                if manifest.word_count.is_some() && library.works.fetch_words(version).is_none() {
                    let scope = format!("doc:{}/{}", manifest.work_id, manifest.edition_id);
                    report.error(scope, library.works.take_problem().unwrap_or_default());
                }
            }
        });
        if read.is_none() {
            let problem = library.works.take_problem().unwrap_or_default();
            report.error(format!("doc:{}", record.work_id), problem);
        }
    }

    for language in library.lexicons.languages() {
        if let Err(problem) = library.lexicons.get(language) {
            report.error(format!("lexicon:{language}"), problem);
        }
    }

    let names = Names::of(library);
    let corrections = Corrections::new(&library.events);

    // Collect known canonical NodeIds across overlays and wiki pages for cross-reference checks.
    let mut known_nodes: BTreeSet<NodeId> = BTreeSet::new();
    for overlay in library.overlays.values() {
        for node in &overlay.nodes {
            known_nodes.insert(node.id.clone());
        }
    }
    for page in &library.wiki_pages {
        if let Some(ref id) = page.x_pinax_id {
            known_nodes.insert(id.clone());
        }
    }

    let known_wiki: BTreeSet<&str> = library
        .wiki_pages
        .iter()
        .map(|p| p.rel_path.as_str())
        .collect();

    for problem in &library.sheet_problems {
        report.error(format!("{}:{}", problem.path, problem.line), &problem.message);
    }
    for unread in &library.unread_events {
        let scope = format!("{}:{}", unread.path, unread.line);
        if unread.is_damaged {
            report.error(scope, &unread.message);
        } else {
            report.warn(scope, format!("not known to this version of Pinax: {}", unread.message));
        }
    }

    // 2. Validate overlays. The entries the reader has begun are in one that is not stored.
    for (key, overlay) in library.overlays.iter().filter(|(key, _)| *key != ADDED_OVERLAY) {
        let scope = format!("overlay:{key}");
        if overlay.manifest.schema != SCHEMA_VERSION {
            report.error(
                &scope,
                format!(
                    "unsupported overlay schema version {} (expected {SCHEMA_VERSION})",
                    overlay.manifest.schema
                ),
            );
        }
        if !is_valid_id(&overlay.manifest.overlay_id) {
            report.error(
                &scope,
                format!("invalid overlay_id '{}'", overlay.manifest.overlay_id),
            );
        }

        let mut seen_nodes = BTreeSet::new();
        for node in &overlay.nodes {
            if !seen_nodes.insert(node.id.clone()) {
                report.error(
                    &scope,
                    format!("duplicate node '{}' inside overlay", node.id),
                );
            }
            if let Some(ref ts) = node.time_span
                && let Some(end) = ts.end
                && end < ts.start
            {
                report.error(
                    &scope,
                    format!(
                        "node '{}' has time_span end ({end}) before start ({})",
                        node.id, ts.start
                    ),
                );
            }
            if let Some(ref bf) = node.body_file
                && !overlay.bodies.contains_key(bf)
            {
                report.error(
                    &scope,
                    format!("node '{}' references missing body_file '{bf}'", node.id),
                );
            }

            // Validate protocol links in summary, body, and horizons.
            validate_markdown_links(
                &node.summary,
                &format!("{scope}:node:{}", node.id),
                library,
                &known_nodes,
                &known_wiki,
                &mut report,
            );
            if let Some(ref bf) = node.body_file
                && let Some(body) = overlay.bodies.get(bf)
            {
                validate_markdown_links(
                    body,
                    &format!("{scope}:node:{}:body", node.id),
                    library,
                    &known_nodes,
                    &known_wiki,
                    &mut report,
                );
            }

            // Validate reading-order horizon ordering and zero spoiler leaks.
            validate_node_horizons(
                &scope,
                node,
                library,
                &known_nodes,
                &known_wiki,
                &mut report,
            );
        }

        // Validate edges.
        for edge in &overlay.edges {
            if !known_nodes.contains(&edge.from) {
                report.error(&scope, format!("edge references unknown node '{}'", edge.from));
            }
            if !known_nodes.contains(&edge.to) {
                report.error(&scope, format!("edge references unknown node '{}'", edge.to));
            }
        }

        // Validate quotations.
        for quote in &overlay.quotes {
            let scope = format!("{scope}:quote:{}:{}", quote.anchor.doc_id, quote.address);
            validate_anchor(&scope, &quote.anchor, library, &mut report);
            match library.works.get(&quote.work_id) {
                None => report.warn(
                    &scope,
                    format!("quoted work '{}' is not loaded in library", quote.work_id),
                ),
                Some(work) if work.address(&quote.address).is_none() => report.error(
                    &scope,
                    format!("'{}' has no address '{}'", quote.work_id, quote.address),
                ),
                Some(_) => {}
            }
        }

        // Validate perspectives.
        let mut seen_perspective_ids = BTreeSet::new();
        for perspective in &overlay.perspectives {
            let scope = format!("{scope}:perspective:{}", perspective.id);
            if !seen_perspective_ids.insert(perspective.id.as_str()) {
                report.error(&scope, "duplicate perspective id");
            }
            for (part, id) in [
                ("holder", &perspective.holder),
                ("subject", &perspective.subject),
            ] {
                if !known_nodes.contains(id) {
                    report.error(&scope, format!("{part} is unknown node '{id}'"));
                }
            }
            if perspective.source.is_none() && perspective.says.is_empty() {
                report.warn(&scope, "does not say where the holder says so");
            }
            for key in perspective.criteria.keys().filter(|key| !is_valid_id(key)) {
                report.error(&scope, format!("invalid criterion '{key}'"));
            }
            let body = perspective.body_file.as_ref().and_then(|path| {
                let body = overlay.bodies.get(path);
                if body.is_none() {
                    report.error(&scope, format!("missing body_file '{path}'"));
                }
                body
            });
            let texts = std::iter::once(&perspective.gist)
                .chain(&perspective.source)
                .chain(perspective.criteria.values())
                .chain(perspective.says.iter().filter_map(|words| words.via.as_ref()))
                .chain(perspective.evidence.iter().filter_map(|piece| piece.cited.as_ref()))
                .chain(body);
            for text in texts {
                validate_markdown_links(
                    text,
                    &scope,
                    library,
                    &known_nodes,
                    &known_wiki,
                    &mut report,
                );
            }
            let says = perspective.says.iter().map(|words| &words.anchor);
            let evidence = perspective.evidence.iter().map(|piece| &piece.anchor);
            for anchor in says.chain(evidence) {
                validate_anchor(&scope, anchor, library, &mut report);
            }
            for words in perspective.says.iter().filter(|words| words.via.is_none()) {
                let anchor = &words.anchor;
                let holder = &perspective.holder;
                let others = others_who_wrote(library, &names, &corrections, anchor, holder);
                if !others.is_empty() {
                    report.warn(
                        &scope,
                        format!(
                            "gives the words of {} in `{}#{}` as the holder's own; if they are, say in `via` how they got there",
                            others.join(", "),
                            anchor.doc_id,
                            anchor.block_id
                        ),
                    );
                }
            }
        }

        // Validate span anchors.
        let mut seen_anchor_ids = BTreeSet::new();
        for span in &overlay.anchors {
            if !seen_anchor_ids.insert(span.id.as_str()) {
                report.error(&scope, format!("duplicate anchor id '{}'", span.id));
            }
            if !known_nodes.contains(&span.target) {
                report.error(
                    &scope,
                    format!(
                        "anchor '{}' targets unknown node '{}'",
                        span.id, span.target
                    ),
                );
            }
            validate_anchor(
                &format!("{scope}:anchor:{}", span.id),
                &span.anchor,
                library,
                &mut report,
            );
        }
    }

    report
}

fn validate_anchor(
    scope: &str,
    anchor: &crate::model::DualKeyAnchor,
    library: &LibraryState,
    report: &mut ValidationReport,
) {
    let Some(work) = library.works.get(&anchor.doc_id) else {
        report.warn(
            scope,
            format!("target doc '{}' is not loaded in library", anchor.doc_id),
        );
        return;
    };
    let doc = &work.version_or_base(&anchor.edition_id).doc;
    let Some(block) = doc.block_by_id(&anchor.block_id) else {
        report.error(
            scope,
            format!(
                "block '{}' not found in doc '{}'",
                anchor.block_id, anchor.doc_id
            ),
        );
        return;
    };
    let Some(actual) = safe_slice(&block.text, anchor.start, anchor.end) else {
        report.error(
            scope,
            format!(
                "byte range [{}..{}] invalid for UTF-8 block '{}' (len {})",
                anchor.start,
                anchor.end,
                block.id,
                block.text.len()
            ),
        );
        return;
    };
    if actual != anchor.quote.exact {
        report.error(
            scope,
            format!(
                "quote mismatch at {}[{}..{}]: expected '{}', found '{}'",
                block.id, anchor.start, anchor.end, anchor.quote.exact, actual
            ),
        );
    }
}

fn validate_markdown_links(
    markdown: &str,
    scope: &str,
    library: &LibraryState,
    known_nodes: &BTreeSet<NodeId>,
    known_wiki: &BTreeSet<&str>,
    report: &mut ValidationReport,
) {
    let parsed = match extract_links(markdown) {
        Ok(links) => links,
        Err(errs) => {
            for err in errs {
                report.error(scope, err.to_string());
            }
            return;
        }
    };
    for pl in parsed {
        match pl.link {
            InlineLink::Node { node_id } => {
                if !known_nodes.contains(&node_id) {
                    report.error(
                        scope,
                        format!("broken inline node link '{}' ({})", pl.raw_uri, pl.surface),
                    );
                }
            }
            InlineLink::Passage { work_id, locator } => {
                if let Some(work) = library.works.get(&work_id) {
                    if !work.versions().any(|v| work.locate(v, &locator).is_some()) {
                        report.error(
                            scope,
                            format!(
                                "broken passage link '{}': locator '{}' not found in '{}'",
                                pl.raw_uri, locator, work_id
                            ),
                        );
                    }
                } else {
                    report.warn(
                        scope,
                        format!(
                            "passage link '{}' targets unloaded work '{}'",
                            pl.raw_uri, work_id
                        ),
                    );
                }
            }
            InlineLink::Wiki { rel_path } => {
                if !known_wiki.is_empty() && !known_wiki.contains(rel_path.as_str()) {
                    report.error(
                        scope,
                        format!("broken wiki link '{}': page not found in wiki", pl.raw_uri),
                    );
                }
            }
        }
    }
}

fn validate_node_horizons(
    scope: &str,
    node: &crate::model::Node,
    library: &LibraryState,
    known_nodes: &BTreeSet<NodeId>,
    known_wiki: &BTreeSet<&str>,
    report: &mut ValidationReport,
) {
    let mut prev_ords: BTreeMap<&str, u32> = BTreeMap::new();
    for (idx, facet) in node.horizons.iter().enumerate() {
        let f_scope = format!("{scope}:node:{}:horizon[{idx}]", node.id);
        validate_markdown_links(
            facet.summary(),
            &f_scope,
            library,
            known_nodes,
            known_wiki,
            report,
        );
        if let Some(body) = facet.body() {
            validate_markdown_links(body, &f_scope, library, known_nodes, known_wiki, report);
        }

        if let HorizonFacet::ReadingOrder {
            work_id,
            reveal_at,
            sources,
            ..
        } = facet
        {
            if let NodeId::WorkScoped { work, .. } = &node.id
                && work != work_id
            {
                report.error(
                    &f_scope,
                    format!(
                        "reading_order horizon gates work '{work_id}', but the node is scoped to '{work}'"
                    ),
                );
                continue;
            }
            let Some(work) = library.works.get(work_id) else {
                report.warn(
                    &f_scope,
                    format!("reading_order horizon targets unloaded work '{work_id}'"),
                );
                continue;
            };
            let base = work.base();
            let Some((reveal_start, reveal_end)) = work.locate(base, reveal_at) else {
                report.error(
                    &f_scope,
                    format!(
                        "reveal_at marker '{reveal_at}' not found in the base version of work '{work_id}'"
                    ),
                );
                continue;
            };
            if let Some(prev) = prev_ords.insert(work_id, reveal_start)
                && reveal_start <= prev
            {
                report.error(
                    &f_scope,
                    format!(
                        "reading_order horizon '{}' (ord {reveal_start}) is not strictly after previous horizon (ord {prev})",
                        reveal_at
                    ),
                );
            }

            // Spoiler leak check: facet citations must not point past the horizon's upper bound.
            for src in sources {
                if let SourceRef::Passage { doc_id, block_id } = src
                    && doc_id == work_id
                    && let Some(blk) = base.block(block_id)
                    && blk.ord > reveal_end
                {
                    report.error(
                        &f_scope,
                        format!(
                            "spoiler leak: facet revealed at '{reveal_at}' (max ord {reveal_end}) cites later block '{block_id}' (ord {})",
                            blk.ord
                        ),
                    );
                }
            }
        }
    }
}
