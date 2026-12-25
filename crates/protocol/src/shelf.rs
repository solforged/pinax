//! The works of a library. The details that list them are always at hand; a text is read when it is
//! first opened, and kept from then on.

use crate::model::DocManifest;
use crate::works::{Work, WorkError, WorkRecord};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};

/// Reads a work by id, or says why it cannot.
type ReadWork = Arc<dyn Fn(&str) -> Result<Work, String> + Send + Sync>;

#[derive(Clone, Default)]
pub struct Works {
    shelved: BTreeMap<String, Shelved>,
    read: Option<ReadWork>,
    /// Shared by the copies of a shelf, which read the same files.
    problem: Arc<Mutex<Option<String>>>,
}

#[derive(Clone)]
struct Shelved {
    record: WorkRecord,
    /// The base version's first.
    manifests: Vec<DocManifest>,
    work: OnceLock<Work>,
}

impl Works {
    /// An empty shelf whose works will be read with `read`.
    pub fn reading_with(
        read: impl Fn(&str) -> Result<Work, String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            read: Some(Arc::new(read)),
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
        self.shelved.insert(
            record.work_id.clone(),
            Shelved {
                record,
                manifests,
                work: OnceLock::new(),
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
        match self.read.as_ref()?(work_id) {
            Ok(work) => Some(work),
            Err(problem) => {
                self.problem.lock().unwrap().replace(problem);
                None
            }
        }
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
