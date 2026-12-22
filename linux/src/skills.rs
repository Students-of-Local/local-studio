use std::borrow::Cow;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use local_studio_core::{
    DistillPhase, DistillRequest, DistillState, LocalController, LocalEndpoint, ModelKey, ModelOption, OptimizeGoal,
    OptimizeOutcome, OptimizeTarget, OptimizerAvailability,
};

use crate::app::{App, Target};
use crate::format;
use crate::state::State;

pub const DISTILL: &str = "Distill Skill…";
pub const OPTIMIZE: &str = "Optimize…";
pub const CANCEL: &str = "Cancel";
pub const FORGET: &str = "Forget";
pub const NO_DISTILLS: &str = "No distilled skills.";
const GOALS: [(OptimizeGoal, &str); 4] = [
    (OptimizeGoal::SingleUserDecode, "Single-user decode speed"),
    (OptimizeGoal::ConcurrentDecode, "Decode speed with concurrent requests"),
    (OptimizeGoal::Prefill, "Prefill speed"),
    (OptimizeGoal::Startup, "Startup time and time to first token"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptimizerRun {
    pub thread: String,
    pub controller: String,
    pub port: u16,
    pub outcome: Option<OptimizeOutcome>,
}

pub const fn running(phase: &DistillPhase) -> bool {
    match phase {
        DistillPhase::Writing { .. } | DistillPhase::Trying { .. } => true,
        DistillPhase::Capable { .. }
        | DistillPhase::NotCapable { .. }
        | DistillPhase::Failed { .. }
        | DistillPhase::Cancelled => false,
    }
}

pub fn title(phase: &DistillPhase) -> Cow<'static, str> {
    match phase {
        DistillPhase::Writing { round } => Cow::Owned(format!("The teacher is writing the skill · round {round}")),
        DistillPhase::Trying { round, task, tasks } => {
            Cow::Owned(format!("The student is trying task {task} of {tasks} · round {round}"))
        }
        DistillPhase::Capable { confirmed } if confirmed.checks() == 1 => Cow::Borrowed("Capable · 1 check confirmed"),
        DistillPhase::Capable { confirmed } => Cow::Owned(format!("Capable · {} checks confirmed", confirmed.checks())),
        DistillPhase::NotCapable { .. } => Cow::Borrowed("Not capable"),
        DistillPhase::Failed { message } => Cow::Owned(format!("Failed: {message}")),
        DistillPhase::Cancelled => Cow::Borrowed("Cancelled"),
    }
}

const fn reason(availability: OptimizerAvailability) -> Option<&'static str> {
    match availability {
        OptimizerAvailability::Ready => None,
        OptimizerAvailability::NotBundled => Some("This build carries no inference-optimisation skill."),
        OptimizerAvailability::RemoteEngine => Some("The optimizer measures only engines on this machine."),
        OptimizerAvailability::NotLoaded => Some("Load a model on this engine first."),
    }
}

pub fn summary(outcome: Option<&OptimizeOutcome>) -> Cow<'static, str> {
    match outcome {
        None => Cow::Borrowed("The optimizer is measuring this engine."),
        Some(OptimizeOutcome::Measured { .. }) => Cow::Borrowed("The optimizer found a best configuration."),
        Some(OptimizeOutcome::NoResult) => Cow::Borrowed("The optimizer run ended without a best configuration."),
        Some(OptimizeOutcome::Failed { message }) => Cow::Owned(format!("The optimizer run failed: {message}")),
    }
}

fn model_name<'a>(state: &'a State, key: &'a ModelKey) -> &'a str {
    state
        .models
        .iter()
        .find(|model| model.provider == key.provider && model.id == key.model)
        .map_or(key.model.as_str(), |model| if model.name.is_empty() { &model.id } else { &model.name })
}

fn option_name(model: &ModelOption) -> &str {
    if model.name.is_empty() {
        &model.id
    } else {
        &model.name
    }
}

fn key(model: &ModelOption) -> ModelKey {
    ModelKey { provider: model.provider.clone(), model: model.id.clone() }
}

fn suffix(label: &str) -> gtk::Button {
    let button = gtk::Button::with_label(label);
    button.add_css_class("flat");
    button.set_valign(gtk::Align::Center);
    button
}

pub fn distill_button(app: &Weak<App>, model: &ModelOption) -> gtk::Button {
    let button = suffix(DISTILL);
    button.set_widget_name(&format!("distill:{}/{}", model.provider, model.id));
    button.set_sensitive(model.configured);
    button.set_tooltip_text(Some(if model.configured {
        "Have a teacher model write a skill for this model"
    } else {
        "This model is unavailable"
    }));
    let weak = Weak::clone(app);
    let student = key(model);
    button.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade() {
            distill_dialog(&app, &student);
        }
    });
    button
}

fn form(rows: &[&gtk::Widget]) -> gtk::ListBox {
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    for row in rows {
        list.append(*row);
    }
    list
}

pub fn distill_dialog(app: &Rc<App>, student: &ModelKey) {
    let state = app.state.borrow();
    let teachers: Vec<ModelKey> = state
        .models
        .iter()
        .filter(|model| model.configured && !(model.provider == student.provider && model.id == student.model))
        .map(key)
        .collect();
    let names: Vec<&str> = teachers.iter().map(|teacher| model_name(&state, teacher)).collect();
    let choices = gtk::StringList::new(&names);
    let dialog = adw::AlertDialog::new(
        Some(&format!("Distill a skill for {}", model_name(&state, student))),
        Some("The teacher writes a skill for the task. The student then tries it, and Eukhe's judge checks every try. The skill stays in Local Studio's data folder."),
    );
    drop(state);
    let task = adw::EntryRow::builder().title("Task").build();
    let teacher = adw::ComboRow::builder().title("Teacher").model(&choices).build();
    dialog.set_extra_child(Some(&form(&[task.upcast_ref(), teacher.upcast_ref()])));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("distill", "Distill");
    dialog.set_response_appearance("distill", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("distill"));
    dialog.set_close_response("cancel");
    dialog.set_response_enabled("distill", false);
    let ready = {
        let dialog = dialog.clone();
        let teachers = !teachers.is_empty();
        move |entry: &adw::EntryRow| dialog.set_response_enabled("distill", teachers && !entry.text().trim().is_empty())
    };
    task.connect_changed(ready);
    let weak = Rc::downgrade(app);
    let student = student.clone();
    dialog.connect_response(Some("distill"), move |_, _| {
        let Some(app) = weak.upgrade() else { return };
        let text = task.text().trim().to_string();
        let Some(chosen) = usize::try_from(teacher.selected()).ok().and_then(|index| teachers.get(index)) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let distill = DistillRequest { student: student.clone(), teacher: chosen.clone(), task: text };
        let request = app.ask(Target::Distill);
        app.core.run(|studio| studio.distill_skill(request, distill));
    });
    dialog.present(Some(&app.window));
}

pub fn distills_group(app: &Weak<App>, state: &State) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title("Skill Distill")
        .description("Distill Skill… on a model asks a teacher model to write a skill for a task, then labels the model Capable only if Eukhe's judge confirms every check of its try.")
        .build();
    if state.distills.is_empty() {
        group.add(&adw::ActionRow::builder().title(NO_DISTILLS).build());
    }
    let now = format::now_ms();
    for distill in &state.distills {
        group.add(&distill_row(app, state, distill, now));
    }
    group
}

fn distill_row(app: &Weak<App>, state: &State, distill: &DistillState, now: i64) -> adw::ActionRow {
    let models = format!("{} · taught by {}", model_name(state, &distill.student), model_name(state, &distill.teacher));
    let mut status = title(&distill.phase).into_owned();
    if let Some(at) = distill.judged_at {
        status.push_str(" · judged ");
        status.push_str(&format::relative(at, now));
        status.push_str(" ago");
    }
    let mut subtitle = String::new();
    if let Some(skill) = &distill.skill {
        subtitle.push_str(skill);
        subtitle.push_str(" · ");
    }
    subtitle.push_str(&models);
    subtitle.push('\n');
    subtitle.push_str(&status);
    match &distill.phase {
        DistillPhase::NotCapable { evidence } if !evidence.trim().is_empty() => {
            subtitle.push('\n');
            subtitle.push_str(evidence.trim());
        }
        DistillPhase::Capable { .. } => {
            subtitle.push('\n');
            subtitle.push_str(&distill.skill_path);
        }
        DistillPhase::Writing { .. }
        | DistillPhase::Trying { .. }
        | DistillPhase::NotCapable { .. }
        | DistillPhase::Failed { .. }
        | DistillPhase::Cancelled => {}
    }
    let row = adw::ActionRow::builder()
        .title(format::escape(&distill.task))
        .subtitle(format::escape(&subtitle))
        .subtitle_selectable(true)
        .build();
    row.set_widget_name(&format!("distill-row:{}", distill.id));
    if running(&distill.phase) {
        let cancel = suffix(CANCEL);
        let weak = Weak::clone(app);
        let id = distill.id.clone();
        cancel.connect_clicked(move |button| {
            button.set_sensitive(false);
            if let Some(app) = weak.upgrade() {
                let id = id.clone();
                app.core.run(|studio| studio.cancel_distill(id));
            }
        });
        row.add_suffix(&cancel);
    }
    let forget = suffix(FORGET);
    forget.add_css_class("destructive-action");
    let weak = Weak::clone(app);
    let (id, task) = (distill.id.clone(), distill.task.clone());
    forget.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade() {
            confirm_forget(&app, &id, &task);
        }
    });
    row.add_suffix(&forget);
    row
}

fn confirm_forget(app: &Rc<App>, id: &str, task: &str) {
    let dialog = adw::AlertDialog::new(
        Some("Forget this distilled skill?"),
        Some(&format!("{task}\n\nIts skill and label are removed from Local Studio's data folder.")),
    );
    dialog.add_response("keep", "Keep");
    dialog.add_response("forget", FORGET);
    dialog.set_response_appearance("forget", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("keep"));
    dialog.set_close_response("keep");
    let weak = Rc::downgrade(app);
    let id = id.to_string();
    dialog.connect_response(Some("forget"), move |_, _| {
        if let Some(app) = weak.upgrade() {
            let id = id.clone();
            app.core.run(|studio| studio.forget_distill(id));
        }
    });
    dialog.present(Some(&app.window));
}

pub fn optimizer_run<'a>(state: &'a State, controller: &str, port: u16) -> Option<&'a OptimizerRun> {
    state.optimizer_runs.iter().rev().find(|run| run.controller == controller && run.port == port)
}

pub fn optimize_button(
    app: &Weak<App>,
    state: &State,
    controller: &LocalController,
    endpoint: &LocalEndpoint,
) -> gtk::Button {
    let button = suffix(OPTIMIZE);
    set_optimize(&button, state, controller, endpoint);
    let weak = Weak::clone(app);
    let (target, port) = (controller.target.clone(), endpoint.port);
    button.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade() {
            optimize_dialog(&app, &target, port);
        }
    });
    button
}

#[derive(Clone, Copy)]
pub struct OptimizeLook {
    pub label: &'static str,
    pub sensitive: bool,
    pub tooltip: &'static str,
}

pub fn set_optimize(button: &gtk::Button, state: &State, controller: &LocalController, endpoint: &LocalEndpoint) {
    let look = optimize_look(state, controller, endpoint);
    button.set_label(look.label);
    button.set_sensitive(look.sensitive);
    button.set_tooltip_text(Some(look.tooltip));
}

pub fn optimize_look(state: &State, controller: &LocalController, endpoint: &LocalEndpoint) -> OptimizeLook {
    let availability = local_studio_core::optimizer_availability(
        state.optimizer_bundled,
        controller.local,
        endpoint.state,
        !endpoint.models.is_empty(),
    );
    let busy =
        state.optimize_pending.values().any(|(target, port)| *target == controller.target && *port == endpoint.port)
            || optimizer_run(state, &controller.target, endpoint.port).is_some_and(|run| run.outcome.is_none());
    OptimizeLook {
        label: if busy { "Optimizing…" } else { OPTIMIZE },
        sensitive: availability == OptimizerAvailability::Ready && !busy,
        tooltip: reason(availability).unwrap_or("Measure this engine with the inference-optimisation skill"),
    }
}

pub fn optimize_dialog(app: &Rc<App>, controller: &str, port: u16) {
    let state = app.state.borrow();
    let Some((name, model)) = state.local.as_ref().and_then(|snapshot| {
        let found = snapshot.controllers.iter().find(|candidate| candidate.target == controller)?;
        let endpoint = found.endpoints.iter().find(|endpoint| endpoint.port == port)?;
        Some((found.name.clone(), endpoint.models.first().cloned()))
    }) else {
        return;
    };
    let drivers: Vec<ModelKey> = state.models.iter().filter(|model| model.configured).map(key).collect();
    let names: Vec<&str> = std::iter::once("Default model")
        .chain(state.models.iter().filter(|model| model.configured).map(option_name))
        .collect();
    let dialog = adw::AlertDialog::new(
        Some(&format!("Optimize {} on {name}", model.as_deref().unwrap_or("the engine"))),
        Some("A thread on the driver model measures this engine with the inference-optimisation skill. It starts and stops no engine."),
    );
    let goals: Vec<&str> = GOALS.iter().map(|(_, title)| *title).collect();
    let goal = adw::ComboRow::builder().title("Goal").model(&gtk::StringList::new(&goals)).build();
    let driver = adw::ComboRow::builder().title("Driver model").model(&gtk::StringList::new(&names)).build();
    drop(state);
    dialog.set_extra_child(Some(&form(&[goal.upcast_ref(), driver.upcast_ref()])));
    dialog.add_response("cancel", "Cancel");
    dialog.add_response("optimize", "Optimize");
    dialog.set_response_appearance("optimize", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("optimize"));
    dialog.set_close_response("cancel");
    let weak = Rc::downgrade(app);
    let controller = controller.to_string();
    dialog.connect_response(Some("optimize"), move |_, _| {
        let Some(app) = weak.upgrade() else { return };
        let chosen = usize::try_from(driver.selected()).ok().and_then(|index| index.checked_sub(1));
        let target = OptimizeTarget {
            controller: controller.clone(),
            port,
            driver: chosen.and_then(|index| drivers.get(index)).cloned(),
            goal: usize::try_from(goal.selected())
                .ok()
                .and_then(|index| GOALS.get(index))
                .map_or(OptimizeGoal::SingleUserDecode, |(goal, _)| *goal),
        };
        let request = app.ask(Target::Optimize);
        app.state.borrow_mut().optimize_pending.insert(request.clone(), (controller.clone(), port));
        app.core.run(|studio| studio.optimize_inference(request, target));
        app.render(crate::app::Dirty { local: true, ..crate::app::Dirty::default() });
    });
    dialog.present(Some(&app.window));
}

pub fn optimizer_row(app: &Weak<App>, run: &OptimizerRun) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(format::escape(&summary(run.outcome.as_ref())))
        .title_lines(2)
        .title_selectable(true)
        .build();
    if matches!(run.outcome, Some(OptimizeOutcome::Failed { .. })) {
        row.add_css_class("error");
    }
    if let Some(OptimizeOutcome::Measured { best_config }) = &run.outcome {
        let copy = suffix("Copy Configuration");
        let config = best_config.clone();
        copy.connect_clicked(move |button| button.clipboard().set_text(&config));
        row.add_suffix(&copy);
    }
    let open = suffix("Open Thread");
    let weak = Weak::clone(app);
    let thread = run.thread.clone();
    open.connect_clicked(move |_| {
        if let Some(app) = weak.upgrade() {
            app.select_thread(Some(thread.clone()));
        }
    });
    row.add_suffix(&open);
    row
}
