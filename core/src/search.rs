use std::sync::{mpsc, Condvar, Mutex, MutexGuard, PoisonError};

use local_studio_search::{Fresh, Index};

use crate::mailbox::Mailbox;
use crate::model::ThreadSearchHit;

pub(crate) struct Ask {
    pub(crate) asked: u64,
    pub(crate) request: String,
    pub(crate) query: String,
    pub(crate) limit: u32,
}

#[derive(Default)]
pub(crate) struct Catalog {
    pub(crate) index: Index,
    pub(crate) building: bool,
}

impl Catalog {
    pub(crate) fn land(&mut self, batch: Vec<Fresh>) {
        self.index.reserve(batch.len());
        for doc in batch {
            self.index.insert(doc);
        }
        self.building = false;
    }
}

#[derive(Default)]
pub(crate) struct Shared {
    catalog: Mutex<Catalog>,
    built: Condvar,
}

impl Shared {
    pub(crate) fn lock(&self) -> MutexGuard<'_, Catalog> {
        self.catalog.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn wake(&self) {
        self.built.notify_all();
    }

    fn answer(&self, ask: &Ask) -> Vec<ThreadSearchHit> {
        let mut catalog =
            self.built.wait_while(self.lock(), |catalog| catalog.building).unwrap_or_else(PoisonError::into_inner);
        let limit = usize::try_from(ask.limit).unwrap_or(usize::MAX);
        catalog
            .index
            .search(&ask.query, limit)
            .into_iter()
            .map(|found| ThreadSearchHit {
                thread: found.thread.to_owned(),
                title: found.title.to_owned(),
                snippet: found.snippet,
                project: found.project.map(str::to_owned),
            })
            .collect()
    }
}

pub(crate) fn serve(shared: &Shared, mailbox: &Mailbox, asks: &mpsc::Receiver<Ask>) {
    while let Ok(mut ask) = asks.recv() {
        while let Ok(newer) = asks.try_recv() {
            ask = newer;
        }
        let hits = shared.answer(&ask);
        mailbox.answer_search(ask.asked, ask.request, hits);
    }
}
