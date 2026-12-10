use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{ErrorKind, Write as _};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::PoisonError;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::{StatusCode, Url};
use serde::de::IgnoredAny;
use serde::Deserialize;
use serde_json::json;
#[expect(
    clippy::disallowed_types,
    reason = "models.json and auth.json are Eukhe's files: read whole, so an edit keeps every field Local Studio does not know"
)]
use serde_json::{Map, Value};

use super::model::{
    CustomProvider, EndpointPreset, LocalController, LocalEngine, LocalEngineState, ProviderApi, ProviderCredential,
    ProviderKey, ProviderKind, ProviderModel, ProviderStatus,
};
use super::{trimmed, ModelsReloader, Workspace};
use crate::model::{ModelOption, Update};
use crate::session::{Loose, Text};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const DISCOVERY_TIMEOUT: Duration = Duration::from_secs(10);
const LOCK_STALE: Duration = Duration::from_secs(10);
const LOCK_ATTEMPTS: u32 = 50;
const LOCK_DELAY: Duration = Duration::from_millis(20);
pub(super) const NO_KEY: &str = "none";
const ANTHROPIC_VERSION: &str = "2023-06-01";
const ENDPOINT_HEADER: &str = "x-local-studio-endpoint";
const EXCERPT: usize = 200;

struct BuiltIn {
    id: &'static str,
    name: &'static str,
    env: &'static str,
}

const BUILT_INS: [BuiltIn; 16] = [
    BuiltIn { id: "openai", name: "OpenAI", env: "OPENAI_API_KEY" },
    BuiltIn { id: "anthropic", name: "Anthropic", env: "ANTHROPIC_API_KEY" },
    BuiltIn { id: "google", name: "Google Gemini", env: "GEMINI_API_KEY" },
    BuiltIn { id: "openrouter", name: "OpenRouter", env: "OPENROUTER_API_KEY" },
    BuiltIn { id: "groq", name: "Groq", env: "GROQ_API_KEY" },
    BuiltIn { id: "mistral", name: "Mistral", env: "MISTRAL_API_KEY" },
    BuiltIn { id: "xai", name: "xAI", env: "XAI_API_KEY" },
    BuiltIn { id: "deepseek", name: "DeepSeek", env: "DEEPSEEK_API_KEY" },
    BuiltIn { id: "together", name: "Together AI", env: "TOGETHER_API_KEY" },
    BuiltIn { id: "fireworks", name: "Fireworks", env: "FIREWORKS_API_KEY" },
    BuiltIn { id: "cerebras", name: "Cerebras", env: "CEREBRAS_API_KEY" },
    BuiltIn { id: "huggingface", name: "Hugging Face", env: "HF_TOKEN" },
    BuiltIn { id: "moonshotai", name: "Moonshot AI", env: "MOONSHOT_API_KEY" },
    BuiltIn { id: "zai", name: "Z.ai", env: "ZAI_API_KEY" },
    BuiltIn { id: "minimax", name: "MiniMax", env: "MINIMAX_API_KEY" },
    BuiltIn { id: "vercel-ai-gateway", name: "Vercel AI Gateway", env: "AI_GATEWAY_API_KEY" },
];

#[cfg_attr(feature = "ffi", uniffi::export)]
#[must_use]
pub fn endpoint_presets() -> Vec<EndpointPreset> {
    [
        ("Ollama", "http://127.0.0.1:11434/v1"),
        ("LM Studio", "http://127.0.0.1:1234/v1"),
        ("llama.cpp", "http://127.0.0.1:8080/v1"),
        ("vLLM", "http://127.0.0.1:8000/v1"),
    ]
    .into_iter()
    .map(|(name, base_url)| EndpointPreset {
        name: name.to_string(),
        base_url: base_url.to_string(),
        api: ProviderApi::OpenAiCompatible,
        needs_key: false,
    })
    .collect()
}

#[derive(Default)]
pub(super) struct ProviderState {
    catalog: Option<Vec<ModelOption>>,
    errors: Vec<String>,
    fleet: Vec<LocalController>,
}

#[expect(
    clippy::disallowed_types,
    reason = "models.json and auth.json are Eukhe's files: read whole, so an edit keeps every field Local Studio does not know"
)]
type Object = Map<String, Value>;

#[derive(Default)]
pub(super) struct Files {
    providers: Object,
    auth: Object,
    errors: Vec<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(super) struct ProviderView<'a> {
    #[serde(borrow, default)]
    name: Loose<&'a str>,
    #[serde(borrow, default)]
    base_url: Loose<&'a str>,
    #[serde(borrow, default)]
    api: Loose<&'a str>,
    #[serde(borrow, default)]
    api_key: Loose<&'a str>,
    #[serde(borrow, default)]
    models: Loose<Vec<Loose<ModelView<'a>>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModelView<'a> {
    #[serde(borrow, default)]
    id: Loose<&'a str>,
    #[serde(borrow, default)]
    name: Loose<&'a str>,
    #[serde(default)]
    context_window: Loose<u64>,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum AccountKind {
    ApiKey,
    Oauth,
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct Account<'a> {
    #[serde(rename = "type", default)]
    kind: Loose<AccountKind>,
    #[serde(borrow, default)]
    key: Loose<&'a str>,
}

impl<'a> Account<'a> {
    #[expect(clippy::disallowed_types, reason = "views an auth.json account that is kept whole")]
    fn of(account: &'a Value) -> Option<Self> {
        Self::deserialize(account).ok()
    }

    fn is_key(&self) -> bool {
        self.kind.value() == Some(AccountKind::ApiKey)
    }
}

impl<'a> ProviderView<'a> {
    #[expect(clippy::disallowed_types, reason = "views a models.json entry that is kept whole")]
    fn of(entry: &'a Value) -> Self {
        Self::deserialize(entry).unwrap_or_default()
    }

    pub(super) fn name(&self) -> Option<&'a str> {
        self.name.value()
    }

    pub(super) fn base_url(&self) -> Option<&'a str> {
        self.base_url.value()
    }

    pub(super) fn api(&self) -> Option<ProviderApi> {
        self.api.value().and_then(api_of)
    }

    pub(super) fn api_key(&self) -> Option<&'a str> {
        self.api_key.value()
    }

    fn model_entries(&self) -> &[Loose<ModelView<'a>>] {
        self.models.get().map_or(&[], Vec::as_slice)
    }

    fn is_custom(&self, id: &str) -> bool {
        !is_built_in(id) && self.base_url.value().is_some() && !self.model_entries().is_empty()
    }

    fn models(&self) -> Vec<ProviderModel> {
        self.model_entries()
            .iter()
            .filter_map(|model| {
                let model = model.get()?;
                let id = model.id.value()?;
                Some(ProviderModel {
                    id: id.to_string(),
                    name: model.name.value().unwrap_or(id).to_string(),
                    context_window: model.context_window.value().unwrap_or(0),
                })
            })
            .collect()
    }
}

impl Files {
    pub(super) fn customs(&self) -> impl Iterator<Item = (&str, ProviderView<'_>)> + '_ {
        self.providers
            .iter()
            .map(|(id, entry)| (id.as_str(), ProviderView::of(entry)))
            .filter(|(id, view)| view.is_custom(id))
    }

    pub(super) fn own_key(&self, id: &str) -> Option<&str> {
        Account::of(self.auth.get(id)?).filter(Account::is_key)?.key.value()
    }
}

fn display_name(id: &str) -> String {
    if let Some(built_in) = BUILT_INS.iter().find(|built_in| built_in.id == id) {
        return built_in.name.to_string();
    }
    let known = match id {
        "openai-codex" => Some("OpenAI Codex"),
        "azure-openai-responses" => Some("Azure OpenAI"),
        "google-gemini-cli" => Some("Gemini CLI"),
        "google-antigravity" => Some("Antigravity"),
        "google-vertex" => Some("Vertex AI"),
        "github-copilot" => Some("GitHub Copilot"),
        "amazon-bedrock" => Some("Amazon Bedrock"),
        "ollama" => Some("Ollama"),
        "lmstudio" => Some("LM Studio"),
        "local" | "local-studio" => Some("Local"),
        _ => None,
    };
    if let Some(name) = known {
        return name.to_string();
    }
    let mut name = String::with_capacity(id.len());
    for word in id.split(['-', '_']).filter(|word| !word.is_empty()) {
        if !name.is_empty() {
            name.push(' ');
        }
        let mut chars = word.chars();
        if let Some(first) = chars.next() {
            name.extend(first.to_uppercase());
            name.push_str(chars.as_str());
        }
    }
    name
}

const API_NAMES: [(ProviderApi, &str); 3] = [
    (ProviderApi::OpenAiCompatible, "openai-completions"),
    (ProviderApi::OpenAiResponses, "openai-responses"),
    (ProviderApi::Anthropic, "anthropic-messages"),
];

fn api_name(api: ProviderApi) -> &'static str {
    API_NAMES.iter().find(|(known, _)| *known == api).map_or("", |(_, name)| name)
}

fn api_of(name: &str) -> Option<ProviderApi> {
    API_NAMES.iter().find(|(_, known)| *known == name).map(|(api, _)| *api)
}

fn is_built_in(id: &str) -> bool {
    BUILT_INS.iter().any(|built_in| built_in.id == id)
}

#[expect(clippy::disallowed_types, reason = "an auth.json entry keeps accounts Local Studio does not read")]
fn raw_accounts(entry: &Value) -> Vec<&Value> {
    let Value::Object(object) = entry else { return vec![entry] };
    match object.get("accounts") {
        Some(Value::Array(accounts)) => accounts.iter().collect(),
        Some(_) => Vec::new(),
        None => vec![entry],
    }
}

#[expect(clippy::disallowed_types, reason = "views the accounts of an auth.json entry that is kept whole")]
fn accounts(entry: &Value) -> impl Iterator<Item = Account<'_>> {
    raw_accounts(entry).into_iter().filter_map(Account::of)
}

fn stored(auth: &Object, id: &str) -> Option<ProviderCredential> {
    accounts(auth.get(id)?).find_map(|account| match account.kind.value()? {
        AccountKind::ApiKey => Some(ProviderCredential::StoredKey),
        AccountKind::Oauth => Some(ProviderCredential::SignedIn),
        AccountKind::Other => None,
    })
}

pub(super) fn resolve_reference(key: &str) -> Option<String> {
    if key.is_empty() || key.starts_with('!') {
        return None;
    }
    match std::env::var(key) {
        Ok(value) => Some(value).filter(|value| !value.is_empty()),
        Err(_) => Some(key.to_string()),
    }
}

fn stored_key(auth: &Object, id: &str) -> Option<String> {
    accounts(auth.get(id)?).find(Account::is_key)?.key.value().and_then(resolve_reference)
}

fn statuses(state: &ProviderState, files: &Files) -> Vec<ProviderStatus> {
    let mut counts: BTreeMap<&str, (u32, bool)> = BTreeMap::new();
    for model in state.catalog.as_deref().unwrap_or_default() {
        let entry = counts.entry(model.provider.as_str()).or_insert((0, false));
        entry.0 = entry.0.saturating_add(1);
        entry.1 |= model.configured;
    }
    let mut statuses: Vec<ProviderStatus> = BUILT_INS
        .iter()
        .map(|built_in| {
            let (model_count, configured) = counts.get(built_in.id).copied().unwrap_or((0, false));
            let credential = stored(&files.auth, built_in.id).unwrap_or(if configured {
                ProviderCredential::Environment
            } else {
                ProviderCredential::Missing
            });
            ProviderStatus {
                id: built_in.id.to_string(),
                name: built_in.name.to_string(),
                kind: ProviderKind::BuiltIn,
                configured: configured || credential != ProviderCredential::Missing,
                credential,
                model_count,
                env_var: Some(built_in.env.to_string()),
                base_url: None,
                api: None,
                models: Vec::new(),
            }
        })
        .collect();
    let mut customs: Vec<ProviderStatus> = files
        .customs()
        .map(|(id, entry)| {
            let (model_count, configured) = counts.get(id).copied().unwrap_or((0, false));
            let credential = stored(&files.auth, id).unwrap_or(if entry.api_key() == Some(NO_KEY) {
                ProviderCredential::NotRequired
            } else {
                ProviderCredential::ModelsJson
            });
            ProviderStatus {
                id: id.to_string(),
                name: entry.name().filter(|name| !name.is_empty()).unwrap_or(id).to_string(),
                kind: ProviderKind::Custom,
                configured,
                credential,
                model_count,
                env_var: None,
                base_url: entry.base_url().map(str::to_string),
                api: entry.api(),
                models: entry.models(),
            }
        })
        .collect();
    #[expect(clippy::disallowed_methods, reason = "a sort key that ignores case")]
    customs.sort_by_key(|custom| custom.name.to_lowercase());
    let mut others: Vec<ProviderStatus> = counts
        .iter()
        .filter(|(id, (_, configured))| {
            *configured && !is_built_in(id) && !customs.iter().any(|custom| custom.id == **id)
        })
        .map(|(id, (model_count, _))| ProviderStatus {
            id: (*id).to_string(),
            name: display_name(id),
            kind: ProviderKind::Other,
            configured: true,
            credential: stored(&files.auth, id).unwrap_or(ProviderCredential::Environment),
            model_count: *model_count,
            env_var: None,
            base_url: None,
            api: None,
            models: Vec::new(),
        })
        .collect();
    others.sort_by(|left, right| left.name.cmp(&right.name));
    statuses.extend(customs);
    statuses.extend(others);
    statuses
}

fn slug(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    for character in name.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    slug.truncate(slug.trim_end_matches('-').len());
    if slug.is_empty() {
        "endpoint".to_string()
    } else {
        slug
    }
}

fn unique_id(name: &str, providers: &Object, taken: &BTreeSet<String>) -> String {
    let base = slug(name);
    let free = |id: &str| !providers.contains_key(id) && !taken.contains(id) && !is_built_in(id);
    if free(&base) {
        return base;
    }
    let mut index = 2_u32;
    loop {
        let candidate = format!("{base}-{index}");
        if free(&candidate) {
            return candidate;
        }
        index = index.saturating_add(1);
    }
}

fn gateway(controller: &LocalController) -> String {
    format!("{}/v1", controller.url.trim_end_matches('/'))
}

fn engine_provider(controller: &LocalController, port: u16) -> String {
    format!("local-{}-{port}", slug(&controller.name))
}

fn engines(fleet: &[LocalController], providers: &Object) -> Vec<LocalEngine> {
    fleet
        .iter()
        .filter(|controller| controller.reachable && controller.has_controller)
        .flat_map(|controller| {
            controller
                .endpoints
                .iter()
                .filter(|endpoint| {
                    endpoint.state == LocalEngineState::Loaded
                        && !endpoint.controller_id.is_empty()
                        && !endpoint.models.is_empty()
                })
                .map(move |endpoint| {
                    let provider = engine_provider(controller, endpoint.port);
                    LocalEngine {
                        id: endpoint.id.clone(),
                        controller: controller.name.clone(),
                        port: endpoint.port,
                        base_url: gateway(controller),
                        models: endpoint.models.clone(),
                        added: providers.contains_key(&provider),
                        provider,
                    }
                })
        })
        .collect()
}

#[expect(clippy::disallowed_types, reason = "reads Eukhe's JSON file whole, to keep what Local Studio does not know")]
fn read_object(path: &Path) -> Result<Object, String> {
    let name = path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
    match fs::read(path) {
        Ok(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => Ok(Map::new()),
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Ok(Value::Object(object)) => Ok(object),
            Ok(_) => Err(format!("{name} is not a JSON object.")),
            Err(_) => Err(format!(
                "{name} is not plain JSON (comments or trailing commas?), so Local Studio will not rewrite it. Edit {} by hand.",
                path.display()
            )),
        },
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Map::new()),
        Err(error) => Err(format!("Could not read {}: {error}", path.display())),
    }
}

#[expect(clippy::disallowed_types, reason = "takes the providers object of models.json whole, unknown fields included")]
pub(super) fn read_files(agent: Option<&Path>) -> Files {
    let Some(agent) = agent else { return Files::default() };
    let mut errors = Vec::new();
    let providers = match read_object(&agent.join("models.json")) {
        Ok(mut root) => match root.remove("providers") {
            Some(Value::Object(providers)) => providers,
            _ => Map::new(),
        },
        Err(error) => {
            errors.push(error);
            Map::new()
        }
    };
    let auth = read_object(&agent.join("auth.json")).unwrap_or_else(|error| {
        errors.push(error);
        Map::new()
    });
    Files { providers, auth, errors }
}

fn create_private_dir(dir: &Path) -> Result<(), String> {
    if dir.is_dir() {
        return Ok(());
    }
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .map_err(|error| format!("Could not create {}: {error}", dir.display()))
}

fn replace_file(temporary: &Path, target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(temporary)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(temporary, target)?;
    if let Some(parent) = target.parent() {
        fs::File::open(parent)?.sync_all()?;
    }
    Ok(())
}

fn write_private(path: &Path, object: &Object) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(object).map_err(|error| error.to_string())?;
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let parent = target.parent().unwrap_or(Path::new(""));
    create_private_dir(parent)?;
    let name = target.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_nanos());
    let temporary = parent.join(format!(".{name}.{}.{nanos}.tmp", std::process::id()));
    replace_file(&temporary, &target, &bytes).map_err(|error| {
        let _ = fs::remove_file(&temporary);
        format!("Could not save {}: {error}", target.display())
    })
}

struct AuthLock(PathBuf);

impl AuthLock {
    fn acquire(path: &Path) -> Result<Self, String> {
        let lock = path.with_file_name("auth.json.lock");
        if let Some(parent) = path.parent() {
            create_private_dir(parent)?;
        }
        for _ in 0..LOCK_ATTEMPTS {
            match fs::create_dir(&lock) {
                Ok(()) => return Ok(Self(lock)),
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                    let stale = match fs::symlink_metadata(&lock) {
                        Ok(metadata) if !metadata.is_dir() => fs::remove_file(&lock).is_ok(),
                        Ok(metadata) => {
                            metadata
                                .modified()
                                .ok()
                                .and_then(|at| at.elapsed().ok())
                                .is_some_and(|age| age > LOCK_STALE)
                                && fs::remove_dir(&lock).is_ok()
                        }
                        Err(_) => true,
                    };
                    if !stale {
                        std::thread::sleep(LOCK_DELAY);
                    }
                }
                Err(error) => return Err(format!("Could not lock {}: {error}", path.display())),
            }
        }
        Err(format!("{} is locked by another Eukhe process. Try again.", path.display()))
    }
}

impl Drop for AuthLock {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

#[expect(clippy::disallowed_types, reason = "edits the providers object of models.json in place, unknown fields kept")]
fn edit_models<T>(agent: &Path, edit: impl FnOnce(&mut Object) -> Result<T, String>) -> Result<T, String> {
    let path = agent.join("models.json");
    let mut root = read_object(&path)?;
    let Value::Object(providers) = root.entry("providers").or_insert_with(|| Value::Object(Map::new())) else {
        return Err("models.json has a \"providers\" value that is not an object.".to_string());
    };
    let result = edit(providers)?;
    write_private(&path, &root)?;
    Ok(result)
}

fn edit_auth(agent: &Path, edit: impl FnOnce(&mut Object) -> bool) -> Result<(), String> {
    let path = agent.join("auth.json");
    let _lock = AuthLock::acquire(&path)?;
    let mut auth = read_object(&path)?;
    if edit(&mut auth) {
        write_private(&path, &auth)?;
    }
    Ok(())
}

#[expect(clippy::disallowed_types, reason = "auth.json accounts other than API keys pass through unread")]
#[expect(clippy::disallowed_macros, reason = "writes an auth.json account in Eukhe's format")]
fn store_key(agent: &Path, id: &str, key: Option<&str>) -> Result<(), String> {
    edit_auth(agent, |auth| {
        if let Some(key) = key {
            auth.insert(id.to_string(), json!({ "accounts": [{ "type": "api_key", "key": key }] }));
            return true;
        }
        let Some(entry) = auth.get(id) else { return false };
        let (keys, rest): (Vec<&Value>, Vec<&Value>) = raw_accounts(entry)
            .into_iter()
            .partition(|account| Account::of(account).is_some_and(|account| account.is_key()));
        if keys.is_empty() {
            return false;
        }
        if rest.is_empty() {
            auth.remove(id);
        } else {
            let rest: Vec<Value> = rest.into_iter().cloned().collect();
            auth.insert(id.to_string(), json!({ "accounts": rest }));
        }
        true
    })
}

#[expect(
    clippy::disallowed_types,
    reason = "an endpoint entry of models.json keeps the fields Local Studio does not write"
)]
fn take_entry(providers: &mut Object, id: &str) -> Object {
    match providers.get_mut(id).map(std::mem::take) {
        Some(Value::Object(entry)) => entry,
        _ => Map::new(),
    }
}

#[expect(clippy::disallowed_macros, reason = "writes an endpoint entry in Eukhe's models.json format")]
fn fill_entry(entry: &mut Object, name: &str, base_url: &str, api: ProviderApi, models: &[ProviderModel]) {
    let mut previous: BTreeMap<String, Object> = BTreeMap::new();
    if let Some(Value::Array(known)) = entry.get_mut("models").map(std::mem::take) {
        for model in known {
            if let Value::Object(object) = model {
                if let Some(Value::String(id)) = object.get("id") {
                    previous.insert(id.clone(), object);
                }
            }
        }
    }
    entry.insert("name".to_string(), json!(name));
    entry.insert("baseUrl".to_string(), json!(base_url));
    entry.insert("api".to_string(), json!(api_name(api)));
    if !matches!(entry.get("apiKey"), Some(Value::String(key)) if !key.is_empty()) {
        entry.insert("apiKey".to_string(), json!(NO_KEY));
    }
    let models = models
        .iter()
        .map(|model| {
            let mut object = previous.remove(&model.id).unwrap_or_default();
            object.insert("id".to_string(), json!(model.id));
            object.insert("name".to_string(), json!(if model.name.is_empty() { &model.id } else { &model.name }));
            if model.context_window > 0 {
                object.insert("contextWindow".to_string(), json!(model.context_window));
            }
            Value::Object(object)
        })
        .collect();
    entry.insert("models".to_string(), Value::Array(models));
}

fn put_entry(providers: &mut Object, id: String, entry: Object) {
    providers.insert(id, Value::Object(entry));
}

#[expect(
    clippy::disallowed_types,
    reason = "an endpoint entry of models.json keeps the fields Local Studio does not write"
)]
#[expect(clippy::disallowed_macros, reason = "writes an endpoint entry in Eukhe's models.json format")]
fn set_endpoint_header(entry: &mut Object, engine: &str) {
    if let Value::Object(headers) = entry.entry("headers").or_insert_with(|| json!({})) {
        headers.insert(ENDPOINT_HEADER.to_string(), json!(engine));
    }
}

#[expect(clippy::disallowed_macros, reason = "writes an endpoint entry in Eukhe's models.json format")]
fn clear_api_key(entry: &mut Object) {
    entry.insert("apiKey".to_string(), json!(NO_KEY));
}

fn normalize_base(base_url: &str, api: ProviderApi) -> Result<String, String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    let url = Url::parse(trimmed).map_err(|_error| format!("“{trimmed}” is not a URL."))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("Enter an http:// or https:// base URL.".to_string());
    }
    Ok(match api {
        ProviderApi::Anthropic => trimmed.strip_suffix("/v1").unwrap_or(trimmed).to_string(),
        ProviderApi::OpenAiCompatible | ProviderApi::OpenAiResponses => trimmed.to_string(),
    })
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Listing<'a> {
    Bare(#[serde(borrow)] Vec<Listed<'a>>),
    Wrapped {
        #[serde(borrow, default)]
        data: Loose<Vec<Listed<'a>>>,
        #[serde(borrow, default)]
        models: Loose<Vec<Listed<'a>>>,
    },
    Other(IgnoredAny),
}

#[derive(Deserialize)]
#[serde(untagged)]
pub(super) enum Listed<'a> {
    Id(#[serde(borrow)] Cow<'a, str>),
    Model(#[serde(borrow)] ListedModel<'a>),
    Other(IgnoredAny),
}

#[derive(Deserialize)]
pub(super) struct ListedModel<'a> {
    #[serde(borrow, default)]
    id: Text<'a>,
    #[serde(borrow, default)]
    name: Text<'a>,
    #[serde(borrow, default)]
    display_name: Text<'a>,
    #[serde(default)]
    context_length: Loose<u64>,
    #[serde(default)]
    max_context_length: Loose<u64>,
    #[serde(default)]
    context_window: Loose<u64>,
    #[serde(default)]
    max_model_len: Loose<u64>,
}

pub(super) fn parse_models(listing: &Listing<'_>) -> Vec<ProviderModel> {
    let entries = match listing {
        Listing::Bare(entries) => Some(entries),
        Listing::Wrapped { data, models } => data.get().or_else(|| models.get()),
        Listing::Other(_) => None,
    };
    let mut seen = BTreeSet::new();
    entries
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| {
                    let (id, model) = match entry {
                        Listed::Id(id) => (id.as_ref(), None),
                        Listed::Model(model) => (model.id.get().or_else(|| model.name.get())?, Some(model)),
                        Listed::Other(_) => return None,
                    };
                    let id = id.trim();
                    if id.is_empty() || !seen.insert(id) {
                        return None;
                    }
                    let name = model
                        .and_then(|model| model.display_name.get().or_else(|| model.name.get()))
                        .filter(|name| !name.trim().is_empty())
                        .unwrap_or(id);
                    let context_window = model
                        .and_then(|model| {
                            [
                                &model.context_length,
                                &model.max_context_length,
                                &model.context_window,
                                &model.max_model_len,
                            ]
                            .into_iter()
                            .find_map(Loose::value)
                        })
                        .unwrap_or(0);
                    Some(ProviderModel { id: id.to_string(), name: name.to_string(), context_window })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn excerpt(body: &str, key: Option<&str>) -> String {
    let mut out = String::with_capacity(body.len());
    for word in body.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    if let Some(key) = key.filter(|key| !key.is_empty()) {
        out = out.replace(key, "•••");
    }
    if let Some((cut, _)) = out.char_indices().nth(EXCERPT) {
        out.truncate(cut);
        out.push('…');
    }
    out
}

async fn discover(base_url: &str, api: ProviderApi, key: Option<&str>) -> Result<(String, Vec<ProviderModel>), String> {
    let base = normalize_base(base_url, api)?;
    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .build()
        .map_err(|error| format!("Could not prepare the request: {error}"))?;
    let key = key.map(str::trim).filter(|key| !key.is_empty() && *key != NO_KEY);
    let versioned = (api != ProviderApi::Anthropic && !base.ends_with("/v1")).then(|| format!("{base}/v1"));
    let mut missing = String::new();
    let suffix = match api {
        ProviderApi::Anthropic => "/v1/models",
        ProviderApi::OpenAiCompatible | ProviderApi::OpenAiResponses => "/models",
    };
    for candidate in std::iter::once(base).chain(versioned) {
        let url = format!("{candidate}{suffix}");
        let mut request = client.get(&url).timeout(DISCOVERY_TIMEOUT);
        if let Some(key) = key {
            request = match api {
                ProviderApi::Anthropic => {
                    request.header("x-api-key", key).header("anthropic-version", ANTHROPIC_VERSION)
                }
                ProviderApi::OpenAiCompatible | ProviderApi::OpenAiResponses => request.bearer_auth(key),
            };
        }
        let response = request.send().await.map_err(|error| {
            if error.is_timeout() {
                format!("{url} did not answer within {} seconds.", DISCOVERY_TIMEOUT.as_secs())
            } else if error.is_connect() {
                format!("Could not connect to {url}.")
            } else {
                format!("Could not reach {url}.")
            }
        })?;
        let status = response.status();
        if status == StatusCode::NOT_FOUND {
            missing = format!("{url} answered 404 Not Found. Check the base URL.");
            continue;
        }
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(if key.is_some() {
                format!("{url} rejected the API key (HTTP {}).", status.as_u16())
            } else {
                format!("{url} needs an API key (HTTP {}).", status.as_u16())
            });
        }
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(format!("{url} answered HTTP {}: {}", status.as_u16(), excerpt(&body, key)));
        }
        let not_a_list = || format!("{url} did not answer with a JSON list of models.");
        let body = response.bytes().await.map_err(|_error| not_a_list())?;
        let listing: Listing<'_> = serde_json::from_slice(&body).map_err(|_error| not_a_list())?;
        let models = parse_models(&listing);
        if models.is_empty() {
            return Err(format!("{url} lists no models."));
        }
        return Ok((candidate, models));
    }
    Err(missing)
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tokio::task::spawn_blocking(work).await.map_err(|error| error.to_string())?
}

fn chosen_key(key: &ProviderKey) -> Option<&str> {
    match key {
        ProviderKey::Set { key } => Some(key.trim()).filter(|key| !key.is_empty()),
        ProviderKey::Keep | ProviderKey::Clear => None,
    }
}

impl Workspace {
    pub(crate) fn set_models_reloader(&self, reloader: ModelsReloader) {
        *self.inner.models_reloader.lock().unwrap_or_else(PoisonError::into_inner) = Some(reloader);
    }

    fn reload_models(&self, request: String, message: String) {
        let reloader = self.inner.models_reloader.lock().unwrap_or_else(PoisonError::into_inner).clone();
        match reloader {
            Some(reloader) => reloader(Some((request, message))),
            None => self.push(Update::RequestDone { request, message }),
        }
    }

    fn agent(&self) -> Result<PathBuf, String> {
        self.inner
            .agent_dir
            .clone()
            .ok_or_else(|| "Eukhe's agent folder is unknown because HOME is not set.".to_string())
    }

    fn answer_reload<W>(&self, request: String, work: W)
    where
        W: std::future::Future<Output = Result<String, String>> + Send + 'static,
    {
        let workspace = self.clone();
        self.answer(request, work, move |request, message| {
            workspace.reload_models(request, message);
            Vec::new()
        });
    }

    pub(crate) fn models_loaded(&self, models: &[ModelOption], errors: Vec<String>) {
        {
            let mut state = self.inner.providers.lock().unwrap_or_else(PoisonError::into_inner);
            state.catalog = Some(models.to_vec());
            state.errors = errors;
        }
        self.publish_providers();
    }

    pub(crate) fn fleet_seen(&self, fleet: Vec<LocalController>) {
        self.inner.providers.lock().unwrap_or_else(PoisonError::into_inner).fleet = fleet;
        self.publish_providers();
    }

    fn publish_providers(&self) {
        let mut files = read_files(self.inner.agent_dir.as_deref());
        let update = {
            let state = self.inner.providers.lock().unwrap_or_else(PoisonError::into_inner);
            let mut errors = state.errors.clone();
            for error in std::mem::take(&mut files.errors) {
                if !errors.contains(&error) {
                    errors.push(error);
                }
            }
            Update::Providers {
                providers: statuses(&state, &files),
                engines: engines(&state.fleet, &files.providers),
                errors,
            }
        };
        self.push(update);
    }

    pub(crate) fn load_providers(&self) {
        self.publish_providers();
        let workspace = self.clone();
        self.inner.runtime.spawn(async move {
            let fleet = workspace.inner.local.fleet(&workspace.current_settings()).await;
            workspace.fleet_seen(fleet);
        });
    }

    fn taken_ids(&self) -> BTreeSet<String> {
        let state = self.inner.providers.lock().unwrap_or_else(PoisonError::into_inner);
        state.catalog.iter().flatten().map(|model| model.provider.clone()).collect()
    }

    pub(crate) fn discover_provider_models(
        &self,
        request: String,
        base_url: String,
        api: ProviderApi,
        key: Option<String>,
        provider: Option<String>,
    ) {
        let workspace = self.clone();
        self.answer(
            request,
            async move {
                let key = match (key.filter(|key| !key.trim().is_empty()), provider) {
                    (Some(key), _) => Some(key),
                    (None, Some(provider)) => {
                        let agent = workspace.agent()?;
                        blocking(move || Ok(stored_key(&read_object(&agent.join("auth.json"))?, &provider))).await?
                    }
                    (None, None) => None,
                };
                discover(&base_url, api, key.as_deref()).await
            },
            |request, (base_url, models)| vec![Update::ProviderModels { request, base_url, models }],
        );
    }

    pub(crate) fn add_custom_provider(&self, request: String, provider: CustomProvider) {
        let workspace = self.clone();
        self.answer_reload(request, async move {
            let agent = workspace.agent()?;
            let name = trimmed(provider.name);
            if name.is_empty() {
                return Err("Enter a name for the endpoint.".to_string());
            }
            let key = chosen_key(&provider.key).map(str::to_string);
            let (base_url, models) = match provider.models.filter(|models| !models.is_empty()) {
                Some(models) => (normalize_base(&provider.base_url, provider.api)?, models),
                None => discover(&provider.base_url, provider.api, key.as_deref()).await?,
            };
            let _guard = workspace.inner.providers_lock.lock().await;
            let taken = workspace.taken_ids();
            let name = blocking(move || {
                let id = edit_models(&agent, |providers| {
                    let id = unique_id(&name, providers, &taken);
                    let mut entry = take_entry(providers, &id);
                    fill_entry(&mut entry, &name, &base_url, provider.api, &models);
                    put_entry(providers, id.clone(), entry);
                    Ok(id)
                })?;
                if let Some(key) = key {
                    store_key(&agent, &id, Some(&key))?;
                }
                Ok(name)
            })
            .await?;
            Ok(format!("Added {name}."))
        });
    }

    pub(crate) fn update_custom_provider(&self, request: String, id: String, provider: CustomProvider) {
        let workspace = self.clone();
        self.answer_reload(request, async move {
            let agent = workspace.agent()?;
            let name = trimmed(provider.name);
            if name.is_empty() {
                return Err("Enter a name for the endpoint.".to_string());
            }
            let base_url = normalize_base(&provider.base_url, provider.api)?;
            let _guard = workspace.inner.providers_lock.lock().await;
            blocking(move || {
                edit_models(&agent, |providers| {
                    let existing = providers
                        .get(&id)
                        .map(ProviderView::of)
                        .filter(|entry| entry.is_custom(&id))
                        .ok_or_else(|| format!("{id} is not a custom endpoint in models.json."))?;
                    let models = match provider.models.filter(|models| !models.is_empty()) {
                        Some(models) => models,
                        None => existing.models(),
                    };
                    let mut entry = take_entry(providers, &id);
                    fill_entry(&mut entry, &name, &base_url, provider.api, &models);
                    if provider.key == ProviderKey::Clear {
                        clear_api_key(&mut entry);
                    }
                    put_entry(providers, id.clone(), entry);
                    Ok(())
                })?;
                match &provider.key {
                    ProviderKey::Keep => {}
                    ProviderKey::Set { .. } => store_key(&agent, &id, chosen_key(&provider.key))?,
                    ProviderKey::Clear => store_key(&agent, &id, None)?,
                }
                Ok(format!("Saved {name}."))
            })
            .await
        });
    }

    pub(crate) fn remove_custom_provider(&self, request: String, id: String) {
        let workspace = self.clone();
        self.answer_reload(request, async move {
            let agent = workspace.agent()?;
            let _guard = workspace.inner.providers_lock.lock().await;
            blocking(move || {
                let name = edit_models(&agent, |providers| {
                    let entry = providers.get(&id).map(ProviderView::of).filter(|entry| entry.is_custom(&id));
                    let name = entry
                        .map(|entry| entry.name().unwrap_or(&id).to_string())
                        .ok_or_else(|| format!("{id} is not a custom endpoint in models.json."))?;
                    providers.remove(&id);
                    Ok(name)
                })?;
                store_key(&agent, &id, None)?;
                Ok(format!("Removed {name}."))
            })
            .await
        });
    }

    pub(crate) fn refresh_provider_models(&self, request: String, id: String) {
        let workspace = self.clone();
        self.answer_reload(request, async move {
            let agent = workspace.agent()?;
            let files = {
                let agent = agent.clone();
                blocking(move || Ok(read_files(Some(&agent)))).await?
            };
            let entry = files
                .providers
                .get(&id)
                .map(ProviderView::of)
                .filter(|entry| entry.is_custom(&id))
                .ok_or_else(|| format!("{id} is not a custom endpoint in models.json."))?;
            let api = entry.api().ok_or_else(|| format!("{id} uses an API Local Studio cannot query."))?;
            let key = stored_key(&files.auth, &id).or_else(|| entry.api_key().and_then(resolve_reference));
            let base = entry.base_url().unwrap_or_default().to_string();
            let name = entry.name().unwrap_or(&id).to_string();
            let (base_url, models) = discover(&base, api, key.as_deref()).await?;
            let count = models.len();
            let _guard = workspace.inner.providers_lock.lock().await;
            blocking(move || {
                edit_models(&agent, |providers| {
                    if !providers.contains_key(&id) {
                        return Err(format!("{id} was removed meanwhile."));
                    }
                    let mut entry = take_entry(providers, &id);
                    fill_entry(&mut entry, &name, &base_url, api, &models);
                    put_entry(providers, id, entry);
                    Ok(())
                })
            })
            .await?;
            Ok(format!("Found {count} model{}.", if count == 1 { "" } else { "s" }))
        });
    }

    pub(crate) fn set_provider_key(&self, request: String, provider: String, key: Option<String>) {
        let workspace = self.clone();
        self.answer_reload(request, async move {
            let agent = workspace.agent()?;
            let key = key.map(trimmed).filter(|key| !key.is_empty());
            let message = if key.is_some() {
                format!("Saved the {} key.", display_name(&provider))
            } else {
                format!("Removed the {} key.", display_name(&provider))
            };
            let _guard = workspace.inner.providers_lock.lock().await;
            blocking(move || store_key(&agent, &provider, key.as_deref())).await?;
            Ok(message)
        });
    }

    pub(crate) fn use_local_engine(&self, request: String, engine: String) {
        let workspace = self.clone();
        self.answer_reload(request, async move {
            let agent = workspace.agent()?;
            let found = {
                let state = workspace.inner.providers.lock().unwrap_or_else(PoisonError::into_inner);
                state.fleet.iter().find_map(|controller| {
                    let endpoint = controller.endpoints.iter().find(|endpoint| endpoint.id == engine)?;
                    Some((
                        engine_provider(controller, endpoint.port),
                        format!("{} · {}", controller.name, endpoint.port),
                        gateway(controller),
                        endpoint.models.clone(),
                    ))
                })
            };
            let (id, name, base_url, models) = found.ok_or("That engine is no longer running. Refresh the fleet.")?;
            let models: Vec<ProviderModel> = models
                .into_iter()
                .map(|model| ProviderModel { name: model.clone(), id: model, context_window: 0 })
                .collect();
            let key = workspace.inner.local.key(&workspace.current_settings());
            let _guard = workspace.inner.providers_lock.lock().await;
            blocking(move || {
                edit_models(&agent, |providers| {
                    let mut entry = take_entry(providers, &id);
                    fill_entry(&mut entry, &name, &base_url, ProviderApi::OpenAiCompatible, &models);
                    set_endpoint_header(&mut entry, &engine);
                    put_entry(providers, id.clone(), entry);
                    Ok(())
                })?;
                store_key(&agent, &id, key.as_deref())?;
                Ok(format!("Added {name}."))
            })
            .await
        });
    }
}
