use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use local_studio_core::{Subagent, SwarmAgent, SwarmAgentStatus, SwarmPhase, SwarmPhaseState, SwarmRun, SwarmState};

use crate::app::App;
use crate::format;
use crate::icons;

pub struct Swarms {
    pub root: gtk::Box,
    open: Rc<RefCell<HashSet<(String, u32)>>>,
}

pub fn holds(runs: &[SwarmRun], child: &str) -> bool {
    runs.iter().flat_map(|run| &run.agents).any(|agent| agent.child.as_deref() == Some(child))
}

pub fn started(known: Option<&Vec<SwarmRun>>, runs: &[SwarmRun]) -> bool {
    let seen = |id: &str| known.is_some_and(|known| known.iter().any(|old| old.id == id));
    runs.iter().any(|run| run.state == SwarmState::Running && !seen(&run.id))
}

const fn run_label(state: &SwarmState) -> (&'static str, &'static str) {
    match state {
        SwarmState::Running => ("Working", "status-working"),
        SwarmState::Done => ("Done", "status-done"),
        SwarmState::Failed { .. } => ("Incomplete", "status-failed"),
        SwarmState::Cancelled => ("Stopped", "dim-label"),
    }
}

const fn agent_label(status: SwarmAgentStatus) -> (&'static str, &'static str) {
    match status {
        SwarmAgentStatus::Queued => ("Waiting", "dim-label"),
        SwarmAgentStatus::Running => ("Working", "status-working"),
        SwarmAgentStatus::Done => ("Done", "status-done"),
        SwarmAgentStatus::Reused => ("Reused", "status-done"),
        SwarmAgentStatus::Failed => ("Failed", "status-failed"),
        SwarmAgentStatus::Cancelled => ("Stopped", "dim-label"),
    }
}

fn pill((text, class): (&str, &str)) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("ls-pill");
    label.add_css_class(class);
    label.set_valign(gtk::Align::Center);
    label
}

fn wrapped(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class(class);
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_xalign(0.0);
    label
}

fn counted(run: &SwarmRun) -> String {
    let ended = run
        .agents
        .iter()
        .filter(|agent| !matches!(agent.status, SwarmAgentStatus::Queued | SwarmAgentStatus::Running))
        .count();
    format!("{ended} of {} agents finished", run.agents.len())
}

impl Swarms {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 16);
        root.set_margin_top(10);
        root.set_margin_start(10);
        root.set_margin_end(10);
        root.set_visible(false);
        Self { root, open: Rc::default() }
    }

    pub fn render(&self, app: &Rc<App>, thread: Option<&String>, runs: &[SwarmRun], agents: &[Subagent]) {
        crate::picker::clear(&self.root);
        self.root.set_visible(!runs.is_empty());
        for run in runs {
            self.root.append(&self.run(app, thread, run, agents));
        }
    }

    fn run(&self, app: &Rc<App>, thread: Option<&String>, run: &SwarmRun, agents: &[Subagent]) -> gtk::Box {
        let card = gtk::Box::new(gtk::Orientation::Vertical, 8);
        card.set_widget_name(&format!("swarm:{}", run.id));
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let titles = gtk::Box::new(gtk::Orientation::Vertical, 2);
        titles.set_hexpand(true);
        titles.append(&wrapped(&run.description, "heading"));
        titles.append(&wrapped(&counted(run), "ls-meta"));
        head.append(&titles);
        head.append(&pill(run_label(&run.state)));
        if run.state == SwarmState::Running {
            let stop = icons::flat(icons::STOP, "Stop Swarm");
            stop.set_valign(gtk::Align::Center);
            let (weak, thread, id) = (Rc::downgrade(app), thread.cloned(), run.id.clone());
            stop.connect_clicked(move |button| {
                let (Some(app), Some(thread)) = (weak.upgrade(), thread.clone()) else { return };
                button.set_sensitive(false);
                let id = id.clone();
                app.core.run(|studio| studio.cancel_swarm(thread, id));
            });
            head.append(&stop);
        }
        card.append(&head);
        if let SwarmState::Failed { error } = &run.state {
            card.append(&wrapped(error, "status-failed"));
        }
        for phase in &run.phases {
            self.phase(&card, run, Some(phase), agents);
        }
        self.phase(&card, run, None, agents);
        if let Some(last) = run.log.last() {
            card.append(&wrapped(last, "ls-meta"));
        }
        card
    }

    fn phase(&self, card: &gtk::Box, run: &SwarmRun, phase: Option<&SwarmPhase>, agents: &[Subagent]) {
        let known = |title: &String| run.phases.iter().any(|phase| phase.title == *title);
        let mut members = run
            .agents
            .iter()
            .filter(|agent| match phase {
                Some(phase) => agent.phase.as_ref() == Some(&phase.title),
                None => !agent.phase.as_ref().is_some_and(known),
            })
            .peekable();
        if let Some(phase) = phase {
            let title = wrapped(&phase.title, "ls-meta");
            if phase.state == SwarmPhaseState::Active {
                title.add_css_class("status-working");
            }
            card.append(&title);
        }
        if members.peek().is_none() {
            return;
        }
        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        for member in members {
            let live = agents.iter().find(|agent| member.child.as_deref() == Some(agent.id.as_str()));
            list.append(&self.member(&run.id, member, live));
        }
        card.append(&list);
    }

    fn member(&self, run: &str, member: &SwarmAgent, live: Option<&Subagent>) -> adw::ExpanderRow {
        let elapsed = live.and_then(|agent| agent.duration_ms).map(format::duration);
        let tokens = live.filter(|agent| agent.tokens > 0).map(|agent| format::tokens(agent.tokens));
        let tool = live.filter(|agent| agent.running).and_then(|agent| agent.current_tool.as_deref());
        let subtitle = [
            member.model.clone(),
            elapsed,
            tokens.map(|tokens| format!("{tokens} tokens")),
            tool.map(|tool| format!("running {tool}")),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let row = adw::ExpanderRow::builder()
            .title(format::escape(&member.label))
            .subtitle(format::escape(&subtitle))
            .build();
        row.set_widget_name(&format!("swarm-agent:{run}:{}", member.ordinal));
        row.add_prefix(&icons::image(icons::AGENT));
        row.add_suffix(&pill(agent_label(member.status)));
        let said = live
            .and_then(|agent| agent.answer.as_deref())
            .or(member.note.as_deref())
            .or_else(|| live.and_then(|agent| agent.note.as_deref()));
        let text = wrapped(said.unwrap_or("No output yet.").trim(), "ls-mono");
        text.set_selectable(true);
        text.set_margin_start(12);
        text.set_margin_end(12);
        text.set_margin_top(8);
        text.set_margin_bottom(8);
        row.add_row(&text);
        let key = (run.to_string(), member.ordinal);
        row.set_expanded(self.open.borrow().contains(&key));
        let open = Rc::clone(&self.open);
        row.connect_expanded_notify(move |row| {
            if row.is_expanded() {
                open.borrow_mut().insert(key.clone());
            } else {
                open.borrow_mut().remove(&key);
            }
        });
        row
    }
}

pub fn sample(running: bool) -> SwarmRun {
    let agent = |ordinal, label: &str, phase: &str, status, model: &str, note: Option<&str>| SwarmAgent {
        ordinal,
        label: label.to_string(),
        phase: Some(phase.to_string()),
        status,
        child: None,
        model: Some(model.to_string()),
        note: note.map(str::to_string),
    };
    let (worker, lead) = ("local/qwen3-4b", "anthropic/claude-sonnet-4-5");
    let phase = |title: &str, state| SwarmPhase { title: title.to_string(), state };
    let last = if running { SwarmAgentStatus::Running } else { SwarmAgentStatus::Failed };
    let mut agents = vec![
        agent(1, "heartbeat", "Work", SwarmAgentStatus::Done, worker, Some("Retry once when the heartbeat stops.")),
        agent(2, "receipts", "Work", last, worker, (!running).then_some("The model refused the request.")),
        agent(
            3,
            "challenger",
            "Challenge",
            SwarmAgentStatus::Done,
            worker,
            Some("A timeout only shows that the reply is missing. The upload may have succeeded."),
        ),
    ];
    if running {
        agents.push(agent(4, "inspector", "Check", SwarmAgentStatus::Queued, lead, None));
    }
    SwarmRun {
        id: "1".to_string(),
        name: "swarm".to_string(),
        description: "Can we retry a CI job after the runner disconnects?".to_string(),
        state: if running {
            SwarmState::Running
        } else {
            SwarmState::Failed { error: "One or more workflow stages failed".to_string() }
        },
        phases: vec![
            phase("Work", if running { SwarmPhaseState::Active } else { SwarmPhaseState::Done }),
            phase("Challenge", SwarmPhaseState::Done),
            phase("Check", SwarmPhaseState::Pending),
        ],
        agents,
        log: Vec::new(),
    }
}
