use std::rc::Rc;

use adw::prelude::*;

use local_studio_core::{
    DistillPhase, DistillState, LocalEngine, ModelKey, ProviderApi, ProviderCredential, ProviderKind, ProviderModel,
    ProviderStatus, Update,
};

use crate::app::App;
use crate::fixtures::{conversation, provider, providers};

pub const SCENES: [&str; 4] =
    ["providers-pane", "providers-endpoint-dialog", "providers-endpoint-edit", "providers-distills"];

fn models() -> Vec<ProviderModel> {
    [
        ("qwen3-coder-30b", "Qwen3 Coder 30B", 131_072),
        ("gpt-oss-120b", "gpt-oss-120b", 131_072),
        ("llama-3.3-70b", "Llama 3.3 70B", 65_536),
    ]
    .into_iter()
    .map(|(id, name, context_window)| ProviderModel { id: id.to_string(), name: name.to_string(), context_window })
    .collect()
}

fn endpoint() -> ProviderStatus {
    ProviderStatus {
        base_url: Some("http://office-gpu.lan:8000/v1".to_string()),
        api: Some(ProviderApi::OpenAiCompatible),
        models: models(),
        ..provider("office-vllm", "Office vLLM", ProviderKind::Custom, ProviderCredential::StoredKey, 3)
    }
}

fn distill(id: &str, task: &str, skill: Option<&str>, phase: DistillPhase, judged: bool) -> DistillState {
    DistillState {
        id: id.to_string(),
        student: ModelKey { provider: "local".to_string(), model: "qwen3-coder-30b".to_string() },
        teacher: ModelKey { provider: "anthropic".to_string(), model: "claude-opus-4-1".to_string() },
        task: task.to_string(),
        skill: skill.map(str::to_string),
        skill_path: format!("/home/me/.local/share/local-studio/distill/{id}/skill"),
        teacher_thread: None,
        student_threads: Vec::new(),
        phase,
        judged_at: judged.then(|| crate::format::now_ms() - 3_600_000),
    }
}

fn distills() -> Vec<DistillState> {
    vec![
        distill("d1", "Write release notes from a git log", None, DistillPhase::Writing { round: 1 }, false),
        distill(
            "d2",
            "Turn a CSV of expenses into a monthly summary table",
            Some("csv-summary"),
            DistillPhase::NotCapable {
                evidence: "The summary table dropped the March rows; the check expected 12 months.".to_string(),
            },
            true,
        ),
        distill(
            "d3",
            "Rename the variables of a Python file to snake case",
            Some("snake-case"),
            DistillPhase::Cancelled,
            false,
        ),
    ]
}

fn to_end(widget: &gtk::Widget) {
    if let Some(scrolled) = widget.downcast_ref::<gtk::ScrolledWindow>() {
        let adjustment = scrolled.vadjustment();
        adjustment.set_value(adjustment.upper());
    }
    std::iter::successors(widget.first_child(), gtk::prelude::WidgetExt::next_sibling).for_each(|child| to_end(&child));
}

fn updates() -> Vec<Update> {
    let mut all = providers();
    all.push(endpoint());
    all.push(ProviderStatus {
        base_url: Some("http://127.0.0.1:11434/v1".to_string()),
        api: Some(ProviderApi::OpenAiCompatible),
        ..provider("ollama", "Ollama", ProviderKind::Custom, ProviderCredential::NotRequired, 2)
    });
    vec![Update::Providers {
        providers: all,
        engines: vec![
            LocalEngine {
                id: "spark:8000".to_string(),
                controller: "spark".to_string(),
                port: 8000,
                base_url: "http://spark:18091/v1".to_string(),
                models: vec!["Qwen/Qwen3-Coder-30B-A3B-Instruct".to_string()],
                provider: "local-spark".to_string(),
                added: false,
            },
            LocalEngine {
                id: "workstation:8001".to_string(),
                controller: "workstation".to_string(),
                port: 8001,
                base_url: "http://workstation:18091/v1".to_string(),
                models: vec!["openai/gpt-oss-120b".to_string()],
                provider: "local-workstation".to_string(),
                added: true,
            },
        ],
        errors: vec!["models.json: providers.legacy.models[0] needs an id".to_string()],
    }]
}

pub fn stage(app: &Rc<App>, scene: &str) {
    match scene {
        "providers-pane" => {
            conversation(app, false);
            app.apply(updates());
            app.open_settings(Some("providers"));
        }
        "providers-endpoint-dialog" => {
            conversation(app, false);
            app.apply(updates());
            crate::providers::fixture_dialog(app, None, models(), "http://office-gpu.lan:8000/v1");
        }
        "providers-endpoint-edit" => {
            conversation(app, false);
            app.apply(updates());
            crate::providers::present(app, Some(endpoint()));
        }
        "providers-distills" => {
            conversation(app, false);
            app.apply(updates());
            app.apply(vec![Update::Distills { distills: distills() }]);
            app.open_settings(Some("providers"));
            if let Some(settings) = app.settings.borrow().as_ref().map(crate::settings::SettingsDialog::widget) {
                gtk::glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || to_end(&settings));
            }
        }
        _ => crate::scenes_pickers::stage(app, scene),
    }
}
