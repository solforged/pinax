//! The works of a library. The details that list them are always at hand; a text is read when it is
//! first opened, and kept from then on, and so is the analysis of its words.

use crate::lexicon::{TextWords, WordRow};
use crate::model::DocManifest;
use crate::works::{Version, Work, WorkError, WorkRecord};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};

/// Reads a work by id, or says why it cannot.
type ReadWork = Arc<dyn Fn(&str) -> Result<Work, String> + Send + Sync>;

/// Reads the words of a version by the ids of its work and itself, or says why it cannot.
type ReadWords = Arc<dyn Fn(&str, &str) -> Result<Vec<WordRow>, String> + Send + Sync>;

#[derive(Clone, Default)]
pub struct Works {
    shelved: BTreeMap<String, Shelved>,
    read: Option<ReadWork>,
    read_words: Option<ReadWords>,
    /// Shared by the copies of a shelf, which read the same files.
    problem: Arc<Mutex<Option<String>>>,
}

#[derive(Clone)]
struct Shelved {
    record: WorkRecord,
    /// The base version's first.
    manifests: Vec<DocManifest>,
    work: OnceLock<Work>,
    /// By version, for those that have any.
    words: BTreeMap<String, OnceLock<TextWords>>,
}

impl Works {
    /// An empty shelf whose works will be read with `read`, and their words with `read_words`.
    pub fn reading_with(
        read: impl Fn(&str) -> Result<Work, String> + Send + Sync + 'static,
        read_words: impl Fn(&str, &str) -> Result<Vec<WordRow>, String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            read: Some(Arc::new(read)),
            read_words: Some(Arc::new(read_words)),
            ..Self::default()
        }
    }

    /// Lists a work without its text.
    pub fn shelve(
        &mut self,
        record: WorkRecord,
        mut manifests: Vec<DocManifest>,
    ) -> Result<(), WorkError> {
        let Some(base) = manifests.iter().position(|m| m.edition_id == record.base) else {
            return Err(WorkError::NoBase(record.base));
        };
        manifests[..=base].rotate_right(1);
        let words = manifests
            .iter()
            .filter(|manifest| manifest.word_count.is_some())
            .map(|manifest| (manifest.edition_id.clone(), OnceLock::new()))
            .collect();
        self.shelved.insert(
            record.work_id.clone(),
            Shelved {
                record,
                manifests,
                work: OnceLock::new(),
                words,
            },
        );
        Ok(())
    }

    /// Adds a work that is already read, in place of any other with its id.
    pub fn insert(&mut self, work: Work) {
        self.shelved.insert(
            work.record.work_id.clone(),
            Shelved {
                record: work.record.clone(),
                manifests: work.versions().map(|v| v.doc.manifest.clone()).collect(),
                work: OnceLock::from(work),
                words: BTreeMap::new(),
            },
        );
    }

    pub fn len(&self) -> usize {
        self.shelved.len()
    }

    pub fn is_empty(&self) -> bool {
        self.shelved.is_empty()
    }

    pub fn contains(&self, work_id: &str) -> bool {
        self.shelved.contains_key(work_id)
    }

    /// Every work's record and the manifests of its versions, the base first. Reads no text.
    pub fn details(&self) -> impl Iterator<Item = (&WorkRecord, &[DocManifest])> {
        self.shelved
            .values()
            .map(|shelved| (&shelved.record, shelved.manifests.as_slice()))
    }

    /// Opens a work. None when the library has no such work, or when it cannot be read, which
    /// `take_problem` then explains.
    pub fn get(&self, work_id: &str) -> Option<&Work> {
        let shelved = self.shelved.get(work_id)?;
        match shelved.work.get() {
            Some(work) => Some(work),
            None => {
                let work = self.fetch(work_id)?;
                Some(shelved.work.get_or_init(|| work))
            }
        }
    }

    /// Uses a work without keeping its text, for going through many.
    pub fn with<R>(&self, work_id: &str, use_work: impl FnOnce(&Work) -> R) -> Option<R> {
        match self.shelved.get(work_id)?.work.get() {
            Some(work) => Some(use_work(work)),
            None => self.fetch(work_id).as_ref().map(use_work),
        }
    }

    fn fetch(&self, work_id: &str) -> Option<Work> {
        self.or_problem(self.read.as_ref()?(work_id))
    }

    /// The analyzed words of a version. None when it has none, or when they cannot be read, which
    /// `take_problem` then explains.
    pub fn words(&self, work_id: &str, edition_id: &str) -> Option<&TextWords> {
        let kept = self.shelved.get(work_id)?.words.get(edition_id)?;
        match kept.get() {
            Some(words) => Some(words),
            None => {
                let words = self.fetch_words(self.get(work_id)?.version(Some(edition_id))?)?;
                Some(kept.get_or_init(|| words))
            }
        }
    }

    /// Reads the words of a version without keeping them, as `words` does otherwise.
    pub fn fetch_words(&self, version: &Version) -> Option<TextWords> {
        let manifest = &version.doc.manifest;
        manifest.word_count?;
        let (work_id, edition_id) = (&manifest.work_id, &manifest.edition_id);
        let rows = self.read_words.as_ref()?(work_id, edition_id);
        self.or_problem(rows.and_then(|rows| {
            TextWords::new(rows, &version.doc)
                .map_err(|err| format!("words of {work_id}/{edition_id}: {err}"))
        }))
    }

    fn or_problem<T>(&self, read: Result<T, String>) -> Option<T> {
        read.map_err(|problem| self.problem.lock().unwrap().replace(problem)).ok()
    }

    /// Why a work the library lists could not be opened, if that has happened since last asked.
    pub fn take_problem(&self) -> Option<String> {
        self.problem.lock().unwrap().take()
    }
}

impl fmt::Debug for Works {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.shelved.keys()).finish()
    }
}
