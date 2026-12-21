pub mod interop;
pub mod links;
pub mod model;
pub mod reanchor;
pub mod resolve;
pub mod store;
pub mod validate;

pub use interop::{
    MnemeCard, MnemeCardKind, MnemeDeck, MnemeRating, MnemeReviewEvent, OkfPage, OkfSource,
    parse_okf_page, render_promoted_okf_page,
};
pub use links::{InlineLink, LinkParseError, ParsedLink, extract_links};
pub use model::*;
pub use reanchor::{
    MatchStrategy, ReanchorCandidate, ReanchorEntry, ReanchorOutcome, ReanchorReport,
    UnplacedAnchor, place_anchors, reanchor_anchor, reanchor_overlay,
};
pub use resolve::{
    BlockSpanView, DocView, FoldedEvents, HorizonCursor, InlineMarkView, LibraryOverview,
    OverlaySummary, PassageView, RailEvent, RailNote, RailPassage, RailView, ReadMark,
    ReadingPosition, ResolvedCard, SearchHitBlock, SearchResults, WorkSummary, fold_events,
    resolve_codex, resolve_doc_view, resolve_doc_view_section, resolve_hover,
    resolve_library_overview, resolve_node, resolve_passage, resolve_rail,
    resolve_reading_position, search_work,
};
pub use store::{LibraryStore, StoreError};
pub use validate::{Severity, ValidationIssue, ValidationReport, validate_library};
