pub mod align;
mod paragraphs;
pub mod epub;
pub mod glossa;
mod notes;
pub mod numbers;
pub mod quotes;
pub mod replace;
mod sections;

pub use align::{AlignError, align};
pub use epub::{
    EpubIngestOptions, ImportReport, IngestError, IngestResult, LeftOut, LeftOutReason,
    ingest_epub, ingest_epub_file, sanitize_slug, write_ingested, write_overlay,
};
pub use glossa::{GlossaError, GlossaVersion, Recipe, import_glossa, read_recipe};
pub use numbers::{NumberError, Numbering, place_by_numbers};
pub use quotes::find_quotes;
pub use replace::{keep_ids, shared_text};
