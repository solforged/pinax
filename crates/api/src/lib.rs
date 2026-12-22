//! Answers the reader's requests from a library, whatever carries them: `pinax serve` takes them
//! from a socket, and the app from its own window.

mod add;
mod lookup;
mod replace;
mod router;
mod wikidata;

pub use router::ApiResponse;
pub use wikidata::fetch_items;

use lookup::{PersonToFind, Question, look_up, look_up_person};
use pinax_protocol::{LibraryState, LibraryStore, StoreError};
use router::{answer_api, questions_in, read_json};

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

pub struct LookUp(Asked);

enum Asked {
    Works(Vec<Question>),
    Person(PersonToFind),
}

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
        let asked = match (method, target) {
            ("POST", "/api/v1/wikidata") => {
                Some(questions_in(&self.library, body).map(Asked::Works))
            }
            ("POST", "/api/v1/wikidata/person") => Some(read_json(body).map(Asked::Person)),
            _ => None,
        };
        match asked {
            Some(Ok(asked)) => return Reply::LookUp(LookUp(asked)),
            Some(Err(refusal)) => return Reply::Ready(refusal),
            None => {}
        }
        let Self { store, library, host } = self;
        Reply::Ready(answer_api(library, store, host, method, target, body))
    }
}

impl LookUp {
    pub fn finish(self) -> ApiResponse {
        let found = match self.0 {
            Asked::Works(questions) => {
                look_up(&questions).map(|found| ApiResponse::json(200, &found))
            }
            Asked::Person(person) => {
                look_up_person(&person).map(|found| ApiResponse::json(200, &found))
            }
        };
        found.unwrap_or_else(|problem| ApiResponse::error(502, problem))
    }
}
