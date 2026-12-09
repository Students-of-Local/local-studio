#![no_std]

#[cfg_attr(not(anneal), derive(Clone, Copy, Default))]
pub enum Phase {
    #[cfg_attr(not(anneal), default)]
    Idle,
    Sent,
    Open,
}

#[cfg_attr(not(anneal), derive(Clone, Copy))]
pub enum Seen {
    Sent,
    SentWhileBusy,
    Started,
    Ended,
    SnapshotBusy,
    SnapshotDelivered,
    SnapshotWaiting,
    SnapshotNeverStarted,
    RosterRunning,
    RosterIdle,
    RowGone,
    HandedOverRunning,
    HandedOverIdle,
    Dropped,
}

#[cfg_attr(not(anneal), derive(Clone, Copy))]
pub enum Report {
    Nothing,
    Finished,
    NeverStarted,
}

#[must_use]
pub fn owed(phase: Phase) -> bool {
    match phase {
        Phase::Idle => false,
        Phase::Sent | Phase::Open => true,
    }
}

#[must_use]
pub fn becomes(phase: Phase, seen: Seen, to: Phase) -> bool {
    match seen {
        Seen::Sent => is_sent(to),
        Seen::SentWhileBusy => is_open(to),
        Seen::Started | Seen::SnapshotBusy | Seen::RosterRunning => match phase {
            Phase::Sent => is_sent(to),
            Phase::Idle | Phase::Open => is_open(to),
        },
        Seen::SnapshotWaiting => match phase {
            Phase::Sent => is_sent(to),
            Phase::Idle | Phase::Open => is_idle(to),
        },
        Seen::HandedOverRunning => match phase {
            Phase::Idle => is_idle(to),
            Phase::Sent | Phase::Open => is_open(to),
        },
        Seen::Ended
        | Seen::SnapshotDelivered
        | Seen::SnapshotNeverStarted
        | Seen::RosterIdle
        | Seen::RowGone
        | Seen::HandedOverIdle
        | Seen::Dropped => is_idle(to),
    }
}

#[must_use]
pub fn reports(phase: Phase, seen: Seen, report: Report) -> bool {
    match seen {
        Seen::Sent
        | Seen::SentWhileBusy
        | Seen::Started
        | Seen::SnapshotBusy
        | Seen::RosterRunning
        | Seen::RowGone
        | Seen::HandedOverRunning
        | Seen::HandedOverIdle
        | Seen::Dropped => is_nothing(report),
        Seen::Ended | Seen::SnapshotDelivered | Seen::RosterIdle => match phase {
            Phase::Idle => is_nothing(report),
            Phase::Sent | Phase::Open => is_finished(report),
        },
        Seen::SnapshotWaiting => match phase {
            Phase::Idle | Phase::Sent => is_nothing(report),
            Phase::Open => is_finished(report),
        },
        Seen::SnapshotNeverStarted => match phase {
            Phase::Idle => is_nothing(report),
            Phase::Sent => is_never_started(report),
            Phase::Open => is_finished(report),
        },
    }
}

fn is_idle(phase: Phase) -> bool {
    matches!(phase, Phase::Idle)
}

fn is_sent(phase: Phase) -> bool {
    matches!(phase, Phase::Sent)
}

fn is_open(phase: Phase) -> bool {
    matches!(phase, Phase::Open)
}

fn is_nothing(report: Report) -> bool {
    matches!(report, Report::Nothing)
}

fn is_finished(report: Report) -> bool {
    matches!(report, Report::Finished)
}

fn is_never_started(report: Report) -> bool {
    matches!(report, Report::NeverStarted)
}

#[must_use]
#[allow(clippy::cast_lossless, clippy::cast_possible_truncation)]
pub fn counted(count: u32) -> u32 {
    let wide = count as u64 + 1;
    (wide - (wide >> 32)) as u32
}

#[must_use]
#[allow(clippy::cast_lossless)]
pub fn clears(best: u64, total: u64) -> bool {
    2 * (best as u128) > total as u128
}

#[cfg(not(anneal))]
#[derive(Clone, Copy, Default)]
pub struct Run(Phase);

#[cfg(not(anneal))]
impl Run {
    #[must_use]
    pub fn phase(self) -> Phase {
        self.0
    }

    #[must_use]
    pub fn owed(self) -> bool {
        owed(self.0)
    }

    pub fn step(&mut self, seen: Seen) -> Report {
        let was = self.0;
        self.0 =
            [Phase::Idle, Phase::Sent, Phase::Open].into_iter().find(|&to| becomes(was, seen, to)).unwrap_or_default();
        [Report::Nothing, Report::Finished, Report::NeverStarted]
            .into_iter()
            .find(|&what| reports(was, seen, what))
            .unwrap_or(Report::Nothing)
    }
}
