//! Answers the reader's requests from a library, whatever carries them: `pinax serve` takes them
//! from a socket, and the app from its own window.

mod add;
mod lookup;
mod replace;
mod router;
mod wikidata;

pub use router::ApiResponse;
pub use wikidata::fetch_items;

use lookup::{Question, look_up};
use pinax_protocol::{LibraryState, LibraryStore, StoreError};
use router::{answer_api, questions_in};

/// A library that is open for reading.
pub struct Api {
    store: LibraryStore,
    library: LibraryState,
    host: String,
}

/// What came of a request.
pub enum Reply {
    Ready(ApiResponse),
    /// Has yet to ask Wikidata, which takes a while and no longer needs the library.
    LookUp(LookUp),
}

pub struct LookUp(Vec<Question>);

impl Api {
    /// `host` is this device's name in the event logs, the same as the store's.
    pub fn open(store: LibraryStore, host: String) -> Result<Self, StoreError> {
        let library = store.load_placed()?;
        Ok(Self { store, library, host })
    }

    pub fn library(&self) -> &LibraryState {
        &self.library
    }

    /// Answers a request for `target`, a path under `/api/v1/` with its query.
    pub fn answer(&mut self, method: &str, target: &str, body: &[u8]) -> Reply {
        if (method, target) == ("POST", "/api/v1/wikidata") {
            return match questions_in(&self.library, body) {
                Ok(questions) => Reply::LookUp(LookUp(questions)),
                Err(refusal) => Reply::Ready(refusal),
            };
        }
        let Self { store, library, host } = self;
        Reply::Ready(answer_api(library, store, host, method, target, body))
    }
}

impl LookUp {
    pub fn finish(self) -> ApiResponse {
        match look_up(&self.0) {
            Ok(candidates) => ApiResponse::json(200, &candidates),
            Err(problem) => ApiResponse::error(502, problem),
        }
    }
}
