pub mod align;
mod paragraphs;
pub mod epub;
pub mod glossa;
pub mod quotes;

pub use align::{AlignError, align};
pub use epub::{
    EpubIngestOptions, ImportReport, IngestError, IngestResult, LeftOut, LeftOutReason,
    ingest_epub, ingest_epub_file, sanitize_slug, write_ingested,
};
pub use glossa::{GlossaError, GlossaVersion, Recipe, import_glossa, read_recipe};
pub use quotes::{FoundQuote, find_quotes};
