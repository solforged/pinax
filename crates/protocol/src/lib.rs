pub mod details;
pub mod interop;
pub mod links;
pub mod matches;
pub mod model;
pub mod places;
pub mod reanchor;
pub mod resolve;
pub mod store;
pub mod validate;
pub mod wikidata;
pub mod works;

pub use details::{
    Corrections, DetailChanges, DetailError, DetailField, DetailValue, check_changes,
};
pub use interop::{
    MnemeCard, MnemeCardKind, MnemeDeck, MnemeRating, MnemeReviewEvent, OkfPage, OkfSource,
    parse_okf_page, render_promoted_okf_page,
};
pub use links::{InlineLink, LinkParseError, ParsedLink, extract_links};
pub use matches::{NameMatch, link_confirmed_names, names_to_check};
pub use model::*;
pub use places::{
    AddressKey, ParallelRow, Place, PlaceError, PlaceRow, Places, PlacesInfo, Position,
    parallel_rows,
};
pub use reanchor::{
    MatchStrategy, ReanchorCandidate, ReanchorEntry, ReanchorOutcome, ReanchorReport,
    UnplacedAnchor, place_anchors, reanchor_anchor, reanchor_overlay,
};
pub use resolve::{
    BlockSpanView, DocView, FoldedEvents, HorizonCursor, InlineMarkView, LibraryOverview,
    OverlaySummary, PassageView, RailEvent, RailNote, RailPassage, RailView, ReadMark,
    ReadingPosition, ResolvedCard, SearchHitBlock, SearchResults, SharedEntries, VersionSummary,
    WorkLinks, WorkSummary, fold_events, resolve_codex, resolve_doc_view,
    resolve_doc_view_section, resolve_hover, resolve_library_overview, resolve_node,
    resolve_passage, resolve_rail, resolve_reading_position, resolve_work_links, search_work,
};
pub use store::{LibraryStore, StoreError};
pub use validate::{Severity, ValidationIssue, ValidationReport, validate_library};
pub use wikidata::{WikidataItem, check_wikidata_names, wikidata_ids};
pub use works::{
    Contributor, ContributorRole, Version, Work, WorkError, WorkRecord,
};
