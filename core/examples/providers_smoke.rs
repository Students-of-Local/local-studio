use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context};
use local_studio_core::{
    Block, Connection, CustomProvider, DaemonLaunch, Delivery, Item, ItemKind, LocalEngine, ModelOption, ModelRef,
    PromptDraft, ProviderApi, ProviderCredential, ProviderKey, ProviderKind, ProviderModel, ProviderStatus, Studio,
    StudioConfig, ThreadRow, ThreadSettings, ThreadStatus, TranscriptOp, Update, UsagePeriod, UsageReport, Waker,
    WorktreeChoice,
};
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::Deserialize;

#[path = "support/daemon.rs"]
mod daemon;
#[path = "support/real_model.rs"]
mod real_model;

use daemon::{stop_daemon, Signal};

const STEP_TIMEOUT: Duration = Duration::from_secs(90);
const KEY: &str = "sk-stub-local-smoke-0001";
const WRONG_KEY: &str = "sk-stub-wrong-0002";
const OPENAI_KEY: &str = "sk-openai-smoke-not-real";

#[derive(Default)]
struct View {
    connection: Option<Connection>,
    projects: Vec<String>,
    threads: Vec<ThreadRow>,
    started: HashMap<String, String>,
    transcripts: HashMap<String, Vec<Item>>,
    models: Vec<ModelOption>,
    providers: Option<Vec<ProviderStatus>>,
    engines: Vec<LocalEngine>,
    errors: Vec<String>,
    discovered: Vec<(String, String, Vec<ProviderModel>)>,
    thread_models: HashMap<String, ModelRef>,
    local: Vec<String>,
    done: Vec<(String, String)>,
    failed: Vec<(String, String)>,
    usage: Option<UsageReport>,
}

#[expect(clippy::disallowed_types, reason = "the providers are compared whole, as written")]
type Providers = serde_json::Value;

#[derive(Deserialize, Default)]
struct ProvidersSnapshot {
    #[serde(default)]
    providers: Providers,
}

#[derive(Deserialize)]
struct ModelsFile {
    #[serde(default)]
    providers: HashMap<String, ProviderEntry>,
}

#[derive(Deserialize, PartialEq, Eq, Debug)]
enum Api {
    #[serde(rename = "openai-completions")]
    OpenAiCompletions,
    #[serde(other)]
    Other,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct ProviderEntry {
    api: Option<Api>,
    api_key: Option<String>,
    models: Option<Vec<IgnoredAny>>,
}

#[derive(Deserialize)]
struct AuthEntry {
    #[serde(default)]
    accounts: Vec<Account>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Account {
    ApiKey {
        key: Option<String>,
    },
    #[serde(other)]
    Other,
}

struct Original {
    providers: ProvidersSnapshot,
    keys: BTreeSet<String>,
}

impl View {
    fn answered(&self, request: &str) -> bool {
        self.failure(request).is_some()
            || self.done.iter().any(|(id, _)| id == request)
            || self.discovered.iter().any(|(id, _, _)| id == request)
            || self.local.iter().any(|id| id == request)
    }

    fn failure(&self, request: &str) -> Option<&str> {
        self.failed.iter().find(|(id, _)| id == request).map(|(_, message)| message.as_str())
    }

    fn provider(&self, id: &str) -> Option<&ProviderStatus> {
        self.providers.as_ref()?.iter().find(|provider| provider.id == id)
    }

    fn has_model(&self, provider: &str, model: &str) -> bool {
        self.models.iter().any(|option| option.provider == provider && option.id == model && option.configured)
    }

    fn answer(&self, thread: &str) -> String {
        let texts = self
            .transcripts
            .get(thread)
            .into_iter()
            .flatten()
            .filter_map(|item| match &item.kind {
                ItemKind::Assistant { blocks, .. } => Some(blocks),
                ItemKind::User { .. }
                | ItemKind::Tool { .. }
                | ItemKind::TurnSummary { .. }
                | ItemKind::Notice { .. }
                | ItemKind::Compaction { .. }
                | ItemKind::RunReport { .. } => None,
            })
            .flatten()
            .filter_map(|block| match block {
                Block::Text { text } => Some(text.as_str()),
                Block::Thinking { .. } => None,
            });
        let mut answer = String::new();
        for (index, text) in texts.enumerate() {
            if index > 0 {
                answer.push('\n');
            }
            answer.push_str(text);
        }
        answer
    }

    fn on_model(&self, thread: &str, provider: &str, model: &str) -> bool {
        self.thread_models.get(thread).is_some_and(|known| known.provider == provider && known.id == model)
    }

    fn idle(&self, thread: &str) -> bool {
        self.threads.iter().any(|row| row.id == thread && !matches!(row.status, ThreadStatus::Working))
    }
}

struct Harness {
    studio: Arc<Studio>,
    signal: Arc<Signal>,
    view: View,
    next: u32,
}

impl Harness {
    fn new(config: StudioConfig) -> anyhow::Result<Self> {
        let signal = Arc::new(Signal::default());
        let studio = Studio::new(config, Arc::clone(&signal) as Arc<dyn Waker>)?;
        Ok(Self { studio, signal, view: View::default(), next: 0 })
    }

    fn request(&mut self) -> String {
        self.next += 1;
        format!("providers-{}", self.next)
    }

    fn pump_until(&mut self, step: &str, done: impl Fn(&View) -> bool) -> anyhow::Result<()> {
        let deadline = Instant::now() + STEP_TIMEOUT;
        loop {
            for update in self.studio.tick() {
                self.apply(update)?;
            }
            if done(&self.view) {
                println!("ok   {step}");
                return Ok(());
            }
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                for (thread, items) in &self.view.transcripts {
                    let model = self.view.thread_models.get(thread);
                    println!("     {thread} on {:?}", model.map(|model| (&model.provider, &model.id)));
                    for item in items {
                        println!("     {thread}: {:?}", item.kind);
                    }
                }
                bail!("timed out waiting for: {step}");
            };
            self.signal.wait(left.min(Duration::from_millis(500)));
        }
    }

    fn answer(&mut self, step: &str, request: &str) -> anyhow::Result<()> {
        self.pump_until(step, |view| view.answered(request))?;
        if let Some(message) = self.view.failure(request) {
            bail!("{step} failed: {message}");
        }
        Ok(())
    }

    fn settle(&mut self, period: Duration) -> anyhow::Result<()> {
        let until = Instant::now() + period;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            for update in self.studio.tick() {
                self.apply(update)?;
            }
            self.signal.wait(left.min(Duration::from_millis(250)));
        }
        Ok(())
    }

    fn failure(&mut self, step: &str, request: &str, expected: &str) -> anyhow::Result<()> {
        self.pump_until(step, |view| view.answered(request))?;
        let message = self.view.failure(request).with_context(|| format!("{step}: expected a failure"))?;
        ensure!(message.contains(expected), "{step}: unexpected message {message:?}");
        ensure!(!message.contains(KEY) && !message.contains(WRONG_KEY), "{step}: the error leaked a key");
        println!("     surfaced: {message}");
        Ok(())
    }

    fn start(&mut self, draft: &str, project: &str, text: &str, settings: ThreadSettings) -> anyhow::Result<String> {
        self.studio.start_thread(draft.to_owned(), Some(project.to_owned()), prompt(text), settings);
        self.pump_until(&format!("{draft} started"), |view| view.started.contains_key(draft))?;
        let thread = self.view.started.remove(draft).context("thread")?;
        self.studio.select_thread(Some(thread.clone()));
        Ok(thread)
    }

    fn apply(&mut self, update: Update) -> anyhow::Result<()> {
        let view = &mut self.view;
        match update {
            Update::Connection { state } => view.connection = Some(state),
            Update::Projects { projects } => view.projects = projects.into_iter().map(|project| project.id).collect(),
            Update::Threads { threads } => view.threads = threads,
            Update::ThreadStarted { draft, thread } => {
                view.started.insert(draft, thread);
            }
            Update::Transcript { thread, op } => {
                let items = view.transcripts.entry(thread).or_default();
                match op {
                    TranscriptOp::Reset { items: fresh } => *items = fresh,
                    TranscriptOp::Insert { index, item } => {
                        let index = usize::try_from(index)?.min(items.len());
                        items.insert(index, item);
                    }
                    TranscriptOp::Update { index, item } => {
                        if let Some(slot) = items.get_mut(usize::try_from(index)?) {
                            *slot = item;
                        }
                    }
                }
            }
            Update::Models { models, .. } => view.models = models,
            Update::Usage { report, .. } => view.usage = Some(report),
            Update::Providers { providers, engines, errors } => {
                view.providers = Some(providers);
                view.engines = engines;
                view.errors = errors;
            }
            Update::ProviderModels { request, base_url, models } => view.discovered.push((request, base_url, models)),
            Update::Local { request, .. } => view.local.push(request),
            Update::RequestDone { request, message } => {
                println!("     done {request}: {message}");
                view.done.push((request, message));
            }
            Update::RequestFailed { request, message } => view.failed.push((request, message)),
            Update::Notice { level, text } => println!("     notice {level:?}: {text}"),
            Update::Thread { thread, info } => {
                if let Some(model) = info.model {
                    view.thread_models.insert(thread, model);
                }
            }
            Update::ArchivedThreads { .. }
            | Update::ThreadSearch { .. }
            | Update::Queue { .. }
            | Update::ComposerText { .. }
            | Update::Suggestion { .. }
            | Update::Commands { .. }
            | Update::Skills { .. }
            | Update::Subagents { .. }
            | Update::MessageImage { .. }
            | Update::Notification { .. }
            | Update::ComputerUse { .. }
            | Update::ComputerBar { .. }
            | Update::ComputerSwitch { .. }
            | Update::GitStatus { .. }
            | Update::Branches { .. }
            | Update::Diff { .. }
            | Update::TurnUndone { .. }
            | Update::TurnDiff { .. }
            | Update::Files { .. }
            | Update::FileContent { .. }
            | Update::SearchResults { .. }
            | Update::PullRequests { .. }
            | Update::PullRequestDetail { .. }
            | Update::Devices { .. }
            | Update::TerminalOpened { .. }
            | Update::TerminalFrame { .. }
            | Update::TerminalText { .. }
            | Update::TerminalExited { .. }
            | Update::Settings { .. }
            | Update::Keybindings { .. }
            | Update::ProjectScripts { .. }
            | Update::ProjectSettings { .. }
            | Update::WorktreeSetup { .. }
            | Update::DaemonDefault { .. }
            | Update::Daemon { .. }
            | Update::Kernel { .. }
            | Update::LocalDashboard { .. } => {}
        }
        Ok(())
    }
}

fn prompt(text: &str) -> PromptDraft {
    PromptDraft { text: text.to_string(), images: Vec::new(), files: Vec::new() }
}

fn settings(provider: &str, model: &str) -> ThreadSettings {
    ThreadSettings {
        provider: Some(provider.to_string()),
        model: Some(model.to_string()),
        thinking_level: None,
        worktree: WorktreeChoice::Local,
    }
}

fn free_port() -> anyhow::Result<u16> {
    Ok(TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

fn which(program: &str) -> bool {
    Command::new("/usr/bin/which").arg(program).output().is_ok_and(|output| output.status.success())
        || std::env::var_os("HOME").is_some_and(|home| Path::new(&home).join(".bun/bin").join(program).is_file())
}

fn start_stub() -> anyhow::Result<(Child, u16)> {
    let binary = std::env::current_exe()?.with_file_name("provider_stub");
    ensure!(binary.is_file(), "build the provider_stub example first ({} is missing)", binary.display());
    let mut child = Command::new(&binary).arg(KEY).stdin(Stdio::null()).stdout(Stdio::piped()).spawn()?;
    let stdout = child.stdout.take().context("stub stdout")?;
    let mut line = String::new();
    BufReader::new(stdout).read_line(&mut line)?;
    let port = line.trim().parse().context("stub port")?;
    println!("ok   stub endpoint pid {} on 127.0.0.1:{port}", child.id());
    Ok((child, port))
}

fn stop_stub(mut child: Child) -> anyhow::Result<()> {
    let pid = child.id();
    child.kill()?;
    child.wait()?;
    println!("ok   stub endpoint pid {pid} stopped");
    Ok(())
}

fn mode(path: &Path) -> anyhow::Result<u32> {
    Ok(std::fs::metadata(path)?.permissions().mode() & 0o777)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> anyhow::Result<T> {
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}

#[expect(clippy::zero_sized_map_values, reason = "only the keys of auth.json are read")]
fn auth_keys(agent: &Path) -> anyhow::Result<BTreeSet<String>> {
    let auth: HashMap<String, IgnoredAny> = read_json(&agent.join("auth.json"))?;
    Ok(auth.into_keys().collect())
}

fn is_v1(base_url: &str, port: u16) -> bool {
    base_url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|rest| rest.strip_suffix("/v1"))
        .and_then(|rest| rest.parse::<u16>().ok())
        == Some(port)
}

fn main() -> anyhow::Result<()> {
    let usage = "usage: providers_smoke <eukhe> [scratch dir, default /tmp/ls-providers]";
    let mut args = std::env::args_os().skip(1);
    let daemon = PathBuf::from(args.next().context(usage)?);
    let base = args.next().map_or_else(|| PathBuf::from("/tmp/ls-providers"), PathBuf::from);
    let root = base.join(format!("run-{}", std::process::id()));
    let real = root.join("real");
    let _credentials = real_model::install(&real.join("agent"))?;
    run(&daemon, &real, None)?;
    let custom = root.join("custom");
    let agent = custom.join("agent");
    std::fs::create_dir_all(&agent)?;
    for (name, content) in [("auth.json", "{}"), ("models.json", r#"{"providers":{}}"#)] {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(agent.join(name))?
            .write_all(content.as_bytes())?;
    }
    local_studio_core::check_scratch_agent(&agent).map_err(anyhow::Error::msg)?;
    let (stub, port) = start_stub()?;
    let outcome = run(&daemon, &custom, Some(port));
    let stopped_stub = stop_stub(stub);
    outcome?;
    stopped_stub?;
    println!("PASS providers smoke ({})", root.display());
    Ok(())
}

fn run(daemon: &Path, root: &Path, stub: Option<u16>) -> anyhow::Result<()> {
    let agent = root.join("agent");
    let work = root.join("work");
    std::fs::create_dir_all(&work)?;
    let models = agent.join("models.json");
    let original = Original {
        providers: if models.exists() { read_json(&models)? } else { ProvidersSnapshot::default() },
        keys: auth_keys(&agent)?,
    };
    std::env::set_var("LOCAL_STUDIO_DATA_DIR", root.join("data"));
    std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent);
    std::env::set_var("LOCAL_STUDIO_CONTROLLER_URL", format!("http://127.0.0.1:{}", free_port()?));
    let socket = root.join("d.sock");
    let config = StudioConfig {
        socket_path: Some(socket.to_string_lossy().into_owned()),
        session_dir: Some(agent.join("sessions").to_string_lossy().into_owned()),
        data_dir: None,
        launch: Some(DaemonLaunch { program: daemon.to_string_lossy().into_owned() }),
        controller_main: Some(concat!(env!("CARGO_MANIFEST_DIR"), "/../controller/src/main.ts").to_owned()),
    };
    let outcome = Harness::new(config).and_then(|mut harness| {
        let outcome = drive(&mut harness, &agent, &work, stub, &original);
        harness.studio.shutdown();
        outcome
    });
    let stopped = stop_daemon(&socket);
    outcome?;
    stopped
}

fn drive(
    harness: &mut Harness,
    agent: &Path,
    work: &Path,
    stub: Option<u16>,
    original: &Original,
) -> anyhow::Result<()> {
    let studio = Arc::clone(&harness.studio);
    harness.pump_until("daemon launched and connected", |view| matches!(view.connection, Some(Connection::Ready)))?;
    studio.add_project(work.to_string_lossy().into_owned());
    harness.pump_until("project added", |view| view.projects.len() == 1)?;
    let project = harness.view.projects.pop().context("project id")?;
    let Some(port) = stub else {
        built_in(harness, &project)?;
        let request = harness.request();
        harness.studio.load_usage(request, UsagePeriod::Day);
        harness.pump_until("usage report loaded", |view| view.usage.is_some())?;
        return real_model::check_usage(harness.view.usage.as_ref().context("usage")?);
    };
    discovery(harness, port)?;
    add_and_chat(harness, agent, port, &project)?;
    edit_and_keys(harness, agent, port)?;
    local_fleet(harness, port, &project)?;
    cleanup(harness, agent, original)
}

fn built_in(harness: &mut Harness, project: &str) -> anyhow::Result<()> {
    let (provider, model) = (real_model::PROVIDER, real_model::MODEL);
    harness.studio.load_models();
    harness.pump_until("the real built-in provider is signed in and its model is configured", |view| {
        view.provider(provider).is_some_and(|status| {
            status.kind == ProviderKind::BuiltIn
                && status.credential != ProviderCredential::Missing
                && status.configured
        }) && view.has_model(provider, model)
    })?;
    let thread = harness.start(
        "real-draft",
        project,
        "Reply with only the word pong.",
        real_model::thread_settings(WorktreeChoice::Local),
    )?;
    harness.pump_until("a thread on the real built-in provider gets a streamed reply", |view| {
        !view.answer(&thread).trim().is_empty() && view.idle(&thread) && view.on_model(&thread, provider, model)
    })?;
    println!("     {provider}/{model} replied: {}", harness.view.answer(&thread).trim());
    Ok(())
}

fn discovery(harness: &mut Harness, port: u16) -> anyhow::Result<()> {
    let studio = Arc::clone(&harness.studio);
    studio.load_providers();
    harness.pump_until("built-in providers listed with key state", |view| {
        view.provider("openai").is_some_and(|provider| {
            provider.kind == ProviderKind::BuiltIn
                && provider.credential == ProviderCredential::Missing
                && provider.env_var.as_deref() == Some("OPENAI_API_KEY")
        }) && view
            .providers
            .as_ref()
            .is_some_and(|providers| providers.iter().all(|provider| !provider.id.starts_with("stub-")))
    })?;

    let closed = free_port()?;
    let request = harness.request();
    studio.discover_provider_models(
        request.clone(),
        format!("http://127.0.0.1:{closed}/v1"),
        ProviderApi::OpenAiCompatible,
        None,
        None,
    );
    harness.failure("discovery against a closed port surfaces the error", &request, "Could not connect")?;

    let request = harness.request();
    studio.discover_provider_models(
        request.clone(),
        format!("http://127.0.0.1:{port}"),
        ProviderApi::OpenAiCompatible,
        Some(WRONG_KEY.to_string()),
        None,
    );
    harness.failure("discovery with a wrong key surfaces the rejection", &request, "rejected the API key")?;

    let request = harness.request();
    studio.discover_provider_models(
        request.clone(),
        format!("http://127.0.0.1:{port}/"),
        ProviderApi::OpenAiCompatible,
        Some(KEY.to_string()),
        None,
    );
    harness.answer("discovery lists the endpoint's models", &request)?;
    let (_, base_url, models) =
        harness.view.discovered.iter().find(|(id, _, _)| *id == request).context("discovered")?;
    ensure!(is_v1(base_url, port), "discovery did not settle on /v1: {base_url}");
    ensure!(models.iter().map(|model| model.id.as_str()).eq(["stub-1", "stub-2"]), "models {models:?}");
    ensure!(models.iter().all(|model| model.context_window == 32768), "context windows {models:?}");
    println!("     discovered {base_url} {:?}", models.iter().map(|model| &model.id).collect::<Vec<_>>());
    Ok(())
}

fn add_and_chat(harness: &mut Harness, agent: &Path, port: u16, project: &str) -> anyhow::Result<()> {
    let studio = Arc::clone(&harness.studio);
    let request = harness.request();
    studio.add_custom_provider(
        request.clone(),
        CustomProvider {
            name: "Stub Endpoint".to_string(),
            base_url: format!("http://127.0.0.1:{port}/v1"),
            api: ProviderApi::OpenAiCompatible,
            key: ProviderKey::Set { key: KEY.to_string() },
            models: Some(vec![ProviderModel {
                id: "stub-1".to_string(),
                name: "stub-1".to_string(),
                context_window: 32768,
            }]),
        },
    );
    harness.answer("custom endpoint added with one chosen model", &request)?;
    harness.pump_until("the endpoint's chosen model reaches the model picker", |view| {
        view.has_model("stub-endpoint", "stub-1")
            && !view.has_model("stub-endpoint", "stub-2")
            && view.provider("stub-endpoint").is_some_and(|provider| {
                provider.kind == ProviderKind::Custom
                    && provider.credential == ProviderCredential::StoredKey
                    && provider.model_count == 1
                    && provider.base_url.as_deref().is_some_and(|base_url| is_v1(base_url, port))
            })
    })?;
    check_files(agent, "stub-endpoint", 1)?;

    let thread = harness.start("stub-draft", project, "ping", settings("stub-endpoint", "stub-1"))?;
    harness.pump_until("a new thread on the endpoint gets the stub's streamed reply with the saved key", |view| {
        view.answer(&thread).contains("Stub reply from stub-1 (key ok).") && view.idle(&thread)
    })?;
    println!("     transcript: {}", harness.view.answer(&thread));

    let request = harness.request();
    studio.refresh_provider_models(request.clone(), "stub-endpoint".to_string());
    harness.answer("refresh lists the endpoint's other model", &request)?;
    harness.pump_until("the refreshed model reaches the picker", |view| {
        view.has_model("stub-endpoint", "stub-2")
            && view.provider("stub-endpoint").is_some_and(|provider| provider.model_count == 2)
    })?;

    studio.set_model(thread.clone(), "stub-endpoint".to_owned(), "stub-2".to_owned());
    studio.send(harness.request(), thread.clone(), prompt("ping again"), Delivery::Default);
    harness.pump_until("a thread opened before the model existed switches to it and gets the reply", |view| {
        view.answer(&thread).contains("Stub reply from stub-2 (key ok).")
            && view.on_model(&thread, "stub-endpoint", "stub-2")
    })?;

    let request = harness.request();
    studio.add_custom_provider(
        request.clone(),
        CustomProvider {
            name: "Stub Two".to_string(),
            base_url: format!("http://127.0.0.1:{port}"),
            api: ProviderApi::OpenAiCompatible,
            key: ProviderKey::Set { key: KEY.to_string() },
            models: None,
        },
    );
    harness.answer("a second endpoint added by discovery alone", &request)?;
    harness.pump_until("every discovered model of the second endpoint reaches the picker", |view| {
        view.has_model("stub-two", "stub-1")
            && view.has_model("stub-two", "stub-2")
            && view.provider("stub-two").is_some_and(|provider| {
                provider.base_url.as_deref().is_some_and(|base_url| is_v1(base_url, port))
                    && provider.models.iter().all(|model| model.context_window == 32768)
            })
    })?;
    Ok(())
}

fn edit_and_keys(harness: &mut Harness, agent: &Path, port: u16) -> anyhow::Result<()> {
    let studio = Arc::clone(&harness.studio);
    let request = harness.request();
    studio.update_custom_provider(
        request.clone(),
        "stub-endpoint".to_string(),
        CustomProvider {
            name: "Stub Renamed".to_string(),
            base_url: format!("http://127.0.0.1:{port}/v1"),
            api: ProviderApi::OpenAiCompatible,
            key: ProviderKey::Keep,
            models: Some(vec![ProviderModel {
                id: "stub-1".to_string(),
                name: "Stub One".to_string(),
                context_window: 32768,
            }]),
        },
    );
    harness.answer("endpoint renamed and narrowed to one model", &request)?;
    harness.pump_until("rename and model choice reach the picker", |view| {
        view.provider("stub-endpoint")
            .is_some_and(|provider| provider.name == "Stub Renamed" && provider.models.len() == 1)
            && view.has_model("stub-endpoint", "stub-1")
            && !view.has_model("stub-endpoint", "stub-2")
            && view.models.iter().any(|model| model.provider == "stub-endpoint" && model.name == "Stub One")
    })?;
    ensure!(only_account_is_key(agent, "stub-endpoint")?, "Keep dropped the stored key");

    let request = harness.request();
    studio.refresh_provider_models(request.clone(), "stub-endpoint".to_string());
    harness.answer("refresh re-lists the endpoint's models", &request)?;
    harness.pump_until("refreshed models reach the picker", |view| {
        view.has_model("stub-endpoint", "stub-2")
            && view.provider("stub-endpoint").is_some_and(|provider| provider.models.len() == 2)
    })?;

    let request = harness.request();
    studio.set_provider_key(request.clone(), "openai".to_string(), Some(OPENAI_KEY.to_string()));
    harness.answer("built-in key saved", &request)?;
    harness.pump_until("built-in shows a stored key and its models become available", |view| {
        view.provider("openai")
            .is_some_and(|provider| provider.credential == ProviderCredential::StoredKey && provider.configured)
            && view.models.iter().any(|model| model.provider == "openai" && model.configured)
    })?;
    ensure!(mode(&agent.join("auth.json"))? == 0o600, "auth.json is not 0600");
    let request = harness.request();
    studio.set_provider_key(request.clone(), "openai".to_string(), None);
    harness.answer("built-in key removed", &request)?;
    harness.pump_until("built-in back to missing", |view| {
        view.provider("openai").is_some_and(|provider| provider.credential == ProviderCredential::Missing)
    })?;
    ensure!(!auth_keys(agent)?.contains("openai"), "openai key left in auth.json");
    Ok(())
}

fn cleanup(harness: &mut Harness, agent: &Path, original: &Original) -> anyhow::Result<()> {
    let studio = Arc::clone(&harness.studio);
    for id in ["stub-endpoint", "stub-two"] {
        let request = harness.request();
        studio.remove_custom_provider(request.clone(), id.to_string());
        harness.answer(&format!("{id} removed"), &request)?;
        harness.pump_until("the removed endpoint leaves the picker and the pane", move |view| {
            !view.models.iter().any(|model| model.provider == id) && view.provider(id).is_none()
        })?;
    }
    let models: ProvidersSnapshot = read_json(&agent.join("models.json"))?;
    ensure!(
        models.providers == original.providers.providers,
        "models.json providers changed: {} (was {})",
        models.providers,
        original.providers.providers
    );
    let keys = auth_keys(agent)?;
    ensure!(keys == original.keys, "auth.json providers changed: {keys:?} (was {:?})", original.keys);
    ensure!(harness.view.errors.is_empty(), "models.json errors: {:?}", harness.view.errors);
    println!("ok   models.json and auth.json back to the providers they started with");
    Ok(())
}

fn only_account_is_key(agent: &Path, id: &str) -> anyhow::Result<bool> {
    let auth: HashMap<String, AuthEntry> = read_json(&agent.join("auth.json"))?;
    Ok(auth
        .get(id)
        .is_some_and(|entry| matches!(entry.accounts.as_slice(), [Account::ApiKey { key: Some(key) }] if key == KEY)))
}

fn check_files(agent: &Path, id: &str, count: usize) -> anyhow::Result<()> {
    let models_path = agent.join("models.json");
    let auth_path = agent.join("auth.json");
    ensure!(mode(&models_path)? == 0o600, "models.json is not 0600");
    ensure!(mode(&auth_path)? == 0o600, "auth.json is not 0600");
    ensure!(!std::fs::read_to_string(&models_path)?.contains(KEY), "the key landed in models.json");
    let models: ModelsFile = read_json(&models_path)?;
    let entry = models.providers.get(id).with_context(|| format!("models.json has no {id}"))?;
    ensure!(entry.api == Some(Api::OpenAiCompletions) && entry.api_key.as_deref() == Some("none"), "entry {entry:?}");
    ensure!(entry.models.as_ref().is_some_and(|list| list.len() == count), "entry models {entry:?}");
    ensure!(only_account_is_key(agent, id)?, "auth.json entry for {id} is wrong");
    ensure!(!agent.join("auth.json.lock").exists(), "auth.json.lock left behind");
    println!("ok   models.json and auth.json are 0600, the key lives only in auth.json");
    Ok(())
}

fn local_fleet(harness: &mut Harness, port: u16, project: &str) -> anyhow::Result<()> {
    if !which("bun") {
        println!("skip Local fleet engines: bun is not installed");
        return Ok(());
    }
    let studio = Arc::clone(&harness.studio);
    let request = harness.request();
    studio.local_snapshot(request.clone());
    harness.answer("Local controller started", &request)?;
    let deadline = Instant::now() + STEP_TIMEOUT;
    while !harness.view.engines.iter().any(|engine| engine.port == port) {
        ensure!(Instant::now() < deadline, "the controller never listed the stub engine");
        studio.load_providers();
        harness.settle(Duration::from_secs(2))?;
    }
    println!("ok   the controller lists the stub as a fleet engine");
    let index = harness.view.engines.iter().position(|engine| engine.port == port).context("engine")?;
    let engine = harness.view.engines.swap_remove(index);
    println!("     engine {} via {} models {:?}", engine.id, engine.base_url, engine.models);
    ensure!(!engine.added, "engine already added");
    let request = harness.request();
    studio.use_local_engine(request.clone(), engine.id);
    harness.answer("Use this engine", &request)?;
    let provider = engine.provider;
    harness.pump_until("engine provider reaches the picker", |view| {
        view.has_model(&provider, "stub-1")
            && view.engines.iter().any(|engine| engine.provider == provider && engine.added)
    })?;
    let thread = harness.start("engine-draft", project, "ping", settings(&provider, "stub-1"))?;
    harness.pump_until("a thread on the fleet engine gets the stub's reply through the controller", move |view| {
        view.answer(&thread).contains("Stub reply from stub-1")
    })?;
    let request = harness.request();
    studio.remove_custom_provider(request.clone(), provider);
    harness.answer("engine provider removed", &request)?;
    Ok(())
}
