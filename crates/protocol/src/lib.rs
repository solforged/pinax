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
    reanchor_anchor, reanchor_overlay,
};
pub use resolve::{
    BlockSpanView, DocView, FoldedEvents, HorizonCursor, LibraryOverview, OverlaySummary,
    PassageView, RailEvent, RailNote, RailPassage, RailView, ResolvedCard, WorkSummary,
    fold_events, resolve_doc_view, resolve_hover, resolve_library_overview, resolve_node,
    resolve_passage, resolve_rail,
};
pub use store::{LibraryStore, StoreError};
pub use validate::{Severity, ValidationIssue, ValidationReport, validate_library};
