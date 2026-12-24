use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::model::{NoticeLevel, Suggestion, ThreadRow, ThreadSearchHit, Update};
use crate::studio::Waker;
use crate::workspace::model::TerminalFrame;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ViewerId(u32);

impl ViewerId {
    pub(crate) const GUI: Self = Self(0);

    pub(crate) fn request(self, id: &str) -> String {
        if self == Self::GUI {
            id.to_owned()
        } else {
            format!("@{}/{id}", self.0)
        }
    }

    pub(crate) fn asker(request: &str) -> (Self, &str) {
        request
            .strip_prefix('@')
            .and_then(|rest| rest.split_once('/'))
            .and_then(|(viewer, id)| Some((Self(viewer.parse().ok()?), id)))
            .unwrap_or((Self::GUI, request))
    }
}

struct Viewer {
    updates: Vec<Update>,
    asked: u64,
    focus: Option<String>,
    waker: Arc<dyn Waker>,
}

impl Viewer {
    fn new(waker: Arc<dyn Waker>) -> Self {
        Self { updates: Vec::new(), asked: 0, focus: None, waker }
    }
}

struct Viewers {
    open: BTreeMap<ViewerId, Viewer>,
    last: u32,
}

pub(crate) struct Mailbox {
    viewers: Mutex<Viewers>,
}

enum Audience<'a> {
    Everyone,
    Gui,
    Watching(&'a str),
    GuiAndWatching(&'a str),
    Asker(&'a str),
}

fn audience(update: &Update) -> Audience<'_> {
    match update {
        Update::Connection { .. }
        | Update::Projects { .. }
        | Update::Threads { .. }
        | Update::Models { .. }
        | Update::DaemonDefault { .. }
        | Update::GitStatus { .. }
        | Update::Notification { .. }
        | Update::Notice { .. } => Audience::Everyone,
        Update::Thread { thread, .. } | Update::Transcript { thread, .. } => Audience::Watching(thread),
        Update::Queue { thread, .. }
        | Update::Subagents { thread, .. }
        | Update::Swarms { thread, .. }
        | Update::ComputerUse { thread, .. } => Audience::GuiAndWatching(thread),
        Update::ThreadStarted { draft: request, .. }
        | Update::WorktreeSetup { thread: request, .. }
        | Update::Suggestion { composer: request, .. }
        | Update::ArchivedThreads { request, .. }
        | Update::ThreadSearch { request, .. }
        | Update::Commands { request, .. }
        | Update::Skills { request, .. }
        | Update::MessageImage { request, .. }
        | Update::Branches { request, .. }
        | Update::Diff { request, .. }
        | Update::TurnUndone { request, .. }
        | Update::TurnDiff { request, .. }
        | Update::Files { request, .. }
        | Update::FileContent { request, .. }
        | Update::SearchResults { request, .. }
        | Update::PullRequests { request, .. }
        | Update::PullRequestDetail { request, .. }
        | Update::Devices { request, .. }
        | Update::TerminalOpened { request, .. }
        | Update::TerminalText { request, .. }
        | Update::Usage { request, .. }
        | Update::Local { request, .. }
        | Update::ProviderModels { request, .. }
        | Update::Sent { request, .. }
        | Update::RemotePairing { request, .. }
        | Update::RequestDone { request, .. }
        | Update::RequestFailed { request, .. } => Audience::Asker(request),
        Update::ComposerText { .. }
        | Update::ComputerBar { .. }
        | Update::ComputerSwitch { .. }
        | Update::BrowserUse { .. }
        | Update::LssUse { .. }
        | Update::TerminalFrame { .. }
        | Update::TerminalExited { .. }
        | Update::LocalDashboard { .. }
        | Update::Providers { .. }
        | Update::Settings { .. }
        | Update::Keybindings { .. }
        | Update::ProjectScripts { .. }
        | Update::ProjectSettings { .. }
        | Update::Daemon { .. }
        | Update::Kernel { .. }
        | Update::Distills { .. }
        | Update::Optimizer { .. }
        | Update::Optimization { .. }
        | Update::Release { .. }
        | Update::Remote { .. } => Audience::Gui,
    }
}

impl Viewers {
    fn reached(&self, update: &Update) -> Vec<ViewerId> {
        let watching = |thread: &str, viewer: &Viewer| viewer.focus.as_deref() == Some(thread);
        match audience(update) {
            Audience::Everyone => self.open.keys().copied().collect(),
            Audience::Gui => vec![ViewerId::GUI],
            Audience::Watching(thread) => {
                self.open.iter().filter(|(_, viewer)| watching(thread, viewer)).map(|(id, _)| *id).collect()
            }
            Audience::GuiAndWatching(thread) => self
                .open
                .iter()
                .filter(|(id, viewer)| **id == ViewerId::GUI || watching(thread, viewer))
                .map(|(id, _)| *id)
                .collect(),
            Audience::Asker(request) => vec![ViewerId::asker(request).0],
        }
    }

    fn queue(&mut self, id: ViewerId, updates: impl IntoIterator<Item = Update>, wake: &mut Vec<Arc<dyn Waker>>) {
        let Some(viewer) = self.open.get_mut(&id) else { return };
        let was_empty = viewer.updates.is_empty();
        for update in updates {
            if matches!(update, Update::Threads { .. }) {
                viewer.updates.retain(|queued| !matches!(queued, Update::Threads { .. }));
            }
            viewer.updates.push(update);
        }
        if was_empty && !viewer.updates.is_empty() {
            wake.push(Arc::clone(&viewer.waker));
        }
    }
}

impl Mailbox {
    pub(crate) fn new(waker: Arc<dyn Waker>) -> Self {
        let open = BTreeMap::from([(ViewerId::GUI, Viewer::new(waker))]);
        Self { viewers: Mutex::new(Viewers { open, last: 0 }) }
    }

    fn lock(&self) -> MutexGuard<'_, Viewers> {
        self.viewers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut Viewers, &mut Vec<Arc<dyn Waker>>)) {
        let mut wake = Vec::new();
        change(&mut self.lock(), &mut wake);
        for waker in wake {
            waker.wake();
        }
    }

    pub(crate) fn join(&self, waker: Arc<dyn Waker>) -> ViewerId {
        let mut viewers = self.lock();
        viewers.last += 1;
        let id = ViewerId(viewers.last);
        viewers.open.insert(id, Viewer::new(waker));
        id
    }

    pub(crate) fn leave(&self, viewer: ViewerId) -> Option<String> {
        self.lock().open.remove(&viewer).and_then(|viewer| viewer.focus)
    }

    pub(crate) fn focus(&self, viewer: ViewerId, thread: Option<String>) -> Option<String> {
        self.lock().open.get_mut(&viewer).and_then(|viewer| std::mem::replace(&mut viewer.focus, thread))
    }

    pub(crate) fn focused(&self, viewer: ViewerId) -> Option<String> {
        self.lock().open.get(&viewer).and_then(|viewer| viewer.focus.clone())
    }

    pub(crate) fn watched(&self, thread: &str) -> bool {
        self.lock().open.values().any(|viewer| viewer.focus.as_deref() == Some(thread))
    }

    pub(crate) fn all_watched(&self) -> Vec<String> {
        let mut threads: Vec<String> = self.lock().open.values().filter_map(|viewer| viewer.focus.clone()).collect();
        threads.sort_unstable();
        threads.dedup();
        threads
    }

    pub(crate) fn unfocus(&self, thread: &str) {
        for viewer in self.lock().open.values_mut() {
            viewer.focus.take_if(|focus| focus == thread);
        }
    }

    pub(crate) fn push(&self, update: Update) {
        self.push_all(vec![update]);
    }

    pub(crate) fn push_all(&self, batch: Vec<Update>) {
        self.change(|viewers, wake| {
            for update in batch {
                let mut reached = viewers.reached(&update);
                let last = reached.pop();
                for id in reached {
                    viewers.queue(id, [update.clone()], wake);
                }
                if let Some(id) = last {
                    viewers.queue(id, [update], wake);
                }
            }
        });
    }

    pub(crate) fn push_to(&self, viewer: ViewerId, batch: Vec<Update>) {
        self.change(|viewers, wake| viewers.queue(viewer, batch, wake));
    }

    pub(crate) fn notice(&self, level: NoticeLevel, text: impl Into<String>) {
        self.push(Update::Notice { level, text: text.into() });
    }

    pub(crate) fn answer<T>(
        &self,
        request: String,
        result: Result<T, String>,
        reply: impl FnOnce(String, T) -> Update,
    ) {
        self.push(match result {
            Ok(value) => reply(request, value),
            Err(message) => Update::RequestFailed { request, message },
        });
    }

    pub(crate) fn push_threads(&self, threads: Vec<ThreadRow>) {
        self.push(Update::Threads { threads });
    }

    pub(crate) fn push_frame(&self, terminal: &str, frame: TerminalFrame) {
        self.change(|viewers, wake| {
            let pending = viewers.open.get_mut(&ViewerId::GUI).and_then(|viewer| {
                viewer.updates.iter_mut().rev().find_map(|update| match update {
                    Update::TerminalFrame { terminal: id, frame } if id == terminal => Some(frame),
                    _ => None,
                })
            });
            if let Some(pending) = pending {
                merge_frame(pending, frame);
            } else {
                let update = Update::TerminalFrame { terminal: terminal.to_owned(), frame };
                viewers.queue(ViewerId::GUI, [update], wake);
            }
        });
    }

    pub(crate) fn ask_search(&self, request: &str) -> u64 {
        let mut viewers = self.lock();
        let Some(viewer) = viewers.open.get_mut(&ViewerId::asker(request).0) else { return 0 };
        viewer.asked += 1;
        viewer.updates.retain(|update| !matches!(update, Update::ThreadSearch { .. }));
        viewer.asked
    }

    pub(crate) fn answer_search(&self, asked: u64, request: String, hits: Vec<ThreadSearchHit>) {
        self.change(|viewers, wake| {
            let id = ViewerId::asker(&request).0;
            if viewers.open.get(&id).is_some_and(|viewer| viewer.asked == asked) {
                viewers.queue(id, [Update::ThreadSearch { request, hits }], wake);
            }
        });
    }

    pub(crate) fn push_suggestion(&self, composer: String, suggestion: Option<Suggestion>) {
        self.change(|viewers, wake| {
            let viewer = ViewerId::asker(&composer).0;
            if let Some(viewer) = viewers.open.get_mut(&viewer) {
                viewer
                    .updates
                    .retain(|update| !matches!(update, Update::Suggestion { composer: id, .. } if *id == composer));
            }
            viewers.queue(viewer, [Update::Suggestion { composer, suggestion }], wake);
        });
    }

    pub(crate) fn drain(&self, viewer: ViewerId) -> Vec<Update> {
        self.lock().open.get_mut(&viewer).map(|viewer| std::mem::take(&mut viewer.updates)).unwrap_or_default()
    }
}

fn merge_frame(pending: &mut TerminalFrame, mut next: TerminalFrame) {
    let title = next.title.take().or_else(|| pending.title.take());
    let bell = pending.bell || next.bell;
    if next.full || next.cols != pending.cols || next.rows != pending.rows {
        *pending = next;
    } else {
        for row in next.dirty {
            match pending.dirty.iter_mut().find(|existing| existing.index == row.index) {
                Some(existing) => *existing = row,
                None => pending.dirty.push(row),
            }
        }
        pending.cursor = next.cursor;
        pending.scrollback_len = next.scrollback_len;
        pending.viewport_offset = next.viewport_offset;
        pending.has_selection = next.has_selection;
        pending.mouse_tracking = next.mouse_tracking;
    }
    pending.title = title;
    pending.bell = bell;
}
