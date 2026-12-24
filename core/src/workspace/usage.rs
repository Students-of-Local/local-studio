use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use eukhe_types::daemon::DaemonCommand;
use eukhe_types::incident::timestamp_to_ms;
use serde::{Deserialize, Deserializer};

use super::history::{self, DayTokens, HEATMAP_DAYS};
use super::model::{UsageBucket, UsageByModel, UsageLimit, UsagePeriod, UsageReport};
use super::time::{days_since_epoch, epoch_ms, DAY_MS};
use super::wire::Lax;
use crate::daemon::{no_rest, DaemonQuery};
use crate::session::{Loose, Text};

const HOUR_MS: i64 = 3_600_000;
const TRANSCRIPT: &str = "main.jsonl";
pub(crate) const ARCHIVE: &str = "sessions-archive";
const ASSISTANT_KIND: &str = "pi.assistant";

fn window(period: UsagePeriod, now: i64) -> (i64, i64, usize) {
    let days: i64 = match period {
        UsagePeriod::Day => return ((now.div_euclid(HOUR_MS) - 23) * HOUR_MS, HOUR_MS, 24),
        UsagePeriod::Week => 7,
        UsagePeriod::Month => 30,
        UsagePeriod::Quarter => 90,
    };
    ((days_since_epoch(now) - days + 1) * DAY_MS, DAY_MS, usize::try_from(days).unwrap_or(1))
}

#[derive(Deserialize)]
struct Sessions<T> {
    sessions: Vec<Loose<T>>,
}

fn sessions<'a, T: Deserialize<'a>>(answer: impl Deserializer<'a>) -> Vec<Loose<T>> {
    Sessions::deserialize(answer).map(|list| list.sessions).unwrap_or_default()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row<'a> {
    #[serde(borrow, default)]
    path: Text<'a>,
    #[serde(borrow, default)]
    modified: Text<'a>,
    #[serde(borrow, default)]
    created: Text<'a>,
    #[serde(default)]
    usage: Loose<RowSpend>,
    #[serde(default)]
    deleted_descendant_usage: Loose<RowSpend>,
    #[serde(borrow, default)]
    model: Lax<RowModel<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RowSpend {
    #[serde(default)]
    input_tokens: Lax<u64>,
    #[serde(default)]
    output_tokens: Lax<u64>,
    #[serde(default)]
    cost: Lax<f64>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct RowModel<'a> {
    #[serde(borrow, default)]
    provider: Text<'a>,
    #[serde(borrow, default)]
    model_id: Text<'a>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuotaState<'a> {
    #[serde(borrow, default)]
    quota_park: Loose<Park<'a>>,
    #[serde(default)]
    is_quota_parked: Loose<bool>,
    #[serde(borrow, default)]
    model: Lax<ParkedModel<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Park<'a> {
    #[serde(borrow, default)]
    provider: Text<'a>,
    #[serde(borrow, default)]
    resume_at: Text<'a>,
}

#[derive(Deserialize, Default)]
struct ParkedModel<'a> {
    #[serde(borrow, default)]
    provider: Text<'a>,
}

pub(crate) async fn load(
    daemon: &DaemonQuery,
    ledger: Arc<Mutex<Ledger>>,
    archive: Option<PathBuf>,
    period: UsagePeriod,
    now_ms: i64,
) -> Result<UsageReport, String> {
    let cwd = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    let data = daemon
        .call(DaemonCommand::ListSavedSessions {
            id: None,
            active_session_id: None,
            cwd: Some(cwd.display().to_string()),
            session_dir: daemon.session_dir().map(|dir| dir.display().to_string()),
            scope: serde_json::Value::Null,
            rest: no_rest(),
        })
        .await?;
    let mut report = tokio::task::spawn_blocking(move || {
        let rows: Vec<Loose<Row<'_>>> = sessions(&data);
        let archived = archive.map_or_else(|| Ok(Vec::new()), |archive| archived(&archive, &rows))?;
        Ok::<_, String>(ledger.lock().unwrap_or_else(PoisonError::into_inner).report(&rows, &archived, period, now_ms))
    })
    .await
    .map_err(|error| format!("Computing usage failed: {error}"))??;
    let live = daemon
        .call(DaemonCommand::List {
            id: None,
            all: None,
            cwd: None,
            session_dir: None,
            include_client_owned: Some(true),
            rest: no_rest(),
        })
        .await;
    report.limits = live.map(|live| limits(&sessions(&live))).unwrap_or_default();
    Ok(report)
}

fn limits(summaries: &[Loose<QuotaState<'_>>]) -> Vec<UsageLimit> {
    let mut parked: BTreeMap<&str, Option<i64>> = BTreeMap::new();
    for summary in summaries.iter().filter_map(Loose::get) {
        if summary.is_quota_parked.value() != Some(true) {
            continue;
        }
        let park = summary.quota_park.get();
        let provider = park
            .map(|park| &park.provider)
            .filter(|provider| provider.present())
            .map_or_else(|| summary.model.0.provider.get(), Text::get);
        let resets_at = park.and_then(|park| park.resume_at.get()).and_then(timestamp_to_ms);
        let entry = parked.entry(provider.unwrap_or("unknown")).or_insert(None);
        *entry = (*entry).max(resets_at);
    }
    parked
        .into_iter()
        .map(|(provider, resets_at)| UsageLimit {
            provider: provider.to_string(),
            window: "quota park".to_string(),
            used_percent: Some(100.0),
            resets_at,
            parked: true,
        })
        .collect()
}

#[derive(Clone, Copy, Default)]
struct Spend {
    read: u64,
    cache_read: u64,
    written: u64,
    cost: f64,
    requests: u64,
}

impl Spend {
    fn tokens(self) -> u64 {
        self.read.saturating_add(self.written)
    }
}

fn row_spend(value: &Loose<RowSpend>) -> Option<Spend> {
    let value = value.get()?;
    Some(Spend {
        read: value.input_tokens.0,
        cache_read: 0,
        written: value.output_tokens.0,
        cost: value.cost.0,
        requests: 0,
    })
}

#[derive(Deserialize)]
struct Commit<'a> {
    #[serde(borrow, default)]
    writes: Vec<CommitWrite<'a>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "snake_case")]
enum WriteKind {
    Entry,
    #[default]
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct CommitWrite<'a> {
    #[serde(rename = "type", default)]
    kind: WriteKind,
    #[serde(borrow, default)]
    value: Loose<EntryValue<'a>>,
}

#[derive(Deserialize)]
enum EntryKind {
    #[serde(rename = "pi.assistant")]
    Assistant,
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct EntryValue<'a> {
    #[serde(default)]
    id: Loose<u64>,
    #[serde(default)]
    kind: Loose<EntryKind>,
    #[serde(borrow, default)]
    model: Loose<Vec<Loose<Assistant<'a>>>>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "snake_case")]
enum Role {
    Assistant,
    #[default]
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Assistant<'a> {
    #[serde(default)]
    role: Role,
    #[serde(borrow, default)]
    provider: Cow<'a, str>,
    #[serde(borrow, default)]
    model: Cow<'a, str>,
    #[serde(default)]
    timestamp: i64,
    #[serde(default)]
    usage: Tokens,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Tokens {
    #[serde(default)]
    input: u64,
    #[serde(default)]
    output: u64,
    #[serde(default)]
    cache_read: u64,
    #[serde(default)]
    cache_write: u64,
    #[serde(default)]
    cost: Cost,
}

#[derive(Deserialize, Default)]
struct Cost {
    #[serde(default)]
    total: f64,
}

struct Call {
    entry: Option<u64>,
    at: i64,
    model: Arc<(String, String)>,
    spend: Spend,
}

#[derive(Default)]
struct Transcript {
    offset: u64,
    models: Vec<Arc<(String, String)>>,
    calls: Vec<Call>,
}

impl Transcript {
    fn refresh(&mut self, file: &Path) -> std::io::Result<()> {
        let len = std::fs::metadata(file)?.len();
        if len < self.offset {
            *self = Self::default();
        }
        if len == self.offset {
            return Ok(());
        }
        let mut handle = File::open(file)?;
        handle.seek(SeekFrom::Start(self.offset))?;
        let mut bytes = Vec::new();
        handle.take(len - self.offset).read_to_end(&mut bytes)?;
        let Some(end) = bytes.iter().rposition(|byte| *byte == b'\n') else { return Ok(()) };
        for line in bytes.get(..end).unwrap_or_default().split(|byte| *byte == b'\n') {
            self.fold(line);
        }
        self.offset = self.offset.saturating_add(u64::try_from(end + 1).unwrap_or(u64::MAX));
        Ok(())
    }

    fn fold(&mut self, line: &[u8]) {
        let Ok(text) = std::str::from_utf8(line) else { return };
        if !text.contains(ASSISTANT_KIND) {
            return;
        }
        let Ok(commit) = serde_json::from_str::<Commit<'_>>(text) else { return };
        for write in &commit.writes {
            let WriteKind::Entry = write.kind else { continue };
            let Some(value) = write.value.get() else { continue };
            let Some(EntryKind::Assistant) = value.kind.get() else { continue };
            let Some(assistant) = value.model.get().and_then(|model| model.first()).and_then(Loose::get) else {
                continue;
            };
            let Role::Assistant = assistant.role else { continue };
            let usage = &assistant.usage;
            let spend = Spend {
                read: usage.input.saturating_add(usage.cache_read).saturating_add(usage.cache_write),
                cache_read: usage.cache_read,
                written: usage.output,
                cost: usage.cost.total,
                requests: 1,
            };
            let model = self.shared_model(&assistant.provider, &assistant.model);
            self.calls.push(Call { entry: value.id.value(), at: assistant.timestamp, model, spend });
        }
    }

    fn shared_model(&mut self, provider: &str, model: &str) -> Arc<(String, String)> {
        let known = self.models.iter().find(|known| known.0 == provider && known.1 == model).map(Arc::clone);
        known.unwrap_or_else(|| {
            let added = Arc::new((provider.to_string(), model.to_string()));
            self.models.push(Arc::clone(&added));
            added
        })
    }
}

struct Archived {
    dir: PathBuf,
    modified: i64,
}

fn archived(archive: &Path, rows: &[Loose<Row<'_>>]) -> Result<Vec<Archived>, String> {
    let listed: HashSet<&OsStr> = rows.iter().filter_map(|row| Path::new(row.get()?.path.get()?).file_name()).collect();
    let entries = match std::fs::read_dir(archive) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("Could not read {}: {error}", archive.display())),
    };
    Ok(entries
        .flatten()
        .filter(|entry| !listed.contains(entry.file_name().as_os_str()))
        .filter_map(|entry| {
            let dir = entry.path();
            let modified = dir.join(TRANSCRIPT).metadata().ok()?.modified().ok()?;
            Some(Archived { dir, modified: epoch_ms(modified) })
        })
        .collect())
}

#[derive(Default)]
pub(crate) struct Ledger {
    transcripts: HashMap<PathBuf, Transcript>,
}

impl Ledger {
    fn refresh(&mut self, rows: &[Loose<Row<'_>>], archived: &[Archived]) {
        let listed = rows.iter().filter_map(|row| row.get()?.path.get()).map(Path::new);
        let live: HashSet<&Path> = listed.chain(archived.iter().map(|archived| archived.dir.as_path())).collect();
        self.transcripts.retain(|dir, _| live.contains(dir.as_path()));
        for dir in live {
            let transcript = self.transcripts.entry(dir.to_path_buf()).or_default();
            if transcript.refresh(&dir.join(TRANSCRIPT)).is_err() {
                *transcript = Transcript::default();
            }
        }
    }

    fn report(&mut self, rows: &[Loose<Row<'_>>], archived: &[Archived], period: UsagePeriod, now: i64) -> UsageReport {
        self.refresh(rows, archived);
        let mut tally = Tally::new(period, now);
        for row in rows.iter().filter_map(Loose::get) {
            let modified = row.modified.get().and_then(timestamp_to_ms);
            let created = row.created.get().and_then(timestamp_to_ms);
            tally.first_day = tally.first_day.into_iter().chain(created.or(modified).map(days_since_epoch)).min();
            let fallback = modified.unwrap_or(now);
            let transcript = row.path.get().and_then(|dir| self.transcripts.get(Path::new(dir)));
            let calls = transcript.map_or(&[][..], |transcript| transcript.calls.as_slice());
            tally.touched = false;
            tally.add_calls(calls, fallback);
            let (provider, model) = row_model(row);
            let own = calls.is_empty().then_some(&row.usage);
            for spend in own.into_iter().chain([&row.deleted_descendant_usage]).filter_map(row_spend) {
                tally.add(fallback, provider, model, spend);
            }
            tally.sessions += u64::from(tally.touched);
        }
        for Archived { dir, modified } in archived {
            let Some(transcript) = self.transcripts.get(dir) else { continue };
            tally.touched = false;
            tally.add_calls(&transcript.calls, *modified);
            tally.sessions += u64::from(tally.touched);
        }
        tally.finish()
    }
}

fn row_model<'r>(row: &'r Row<'_>) -> (&'r str, &'r str) {
    let model = &row.model.0;
    (model.provider.get().unwrap_or("unknown"), model.model_id.get().unwrap_or("unknown"))
}

struct Tally<'a> {
    period: UsagePeriod,
    now: i64,
    start: i64,
    step: i64,
    buckets: Vec<(u64, f64)>,
    total: Spend,
    sessions: u64,
    touched: bool,
    counted: HashSet<(u64, i64, u64, u64)>,
    by_model: BTreeMap<(&'a str, &'a str), Spend>,
    days: BTreeMap<i64, Spend>,
    first_day: Option<i64>,
}

impl<'a> Tally<'a> {
    fn new(period: UsagePeriod, now: i64) -> Self {
        let (start, step, count) = window(period, now);
        Self {
            period,
            now,
            start,
            step,
            buckets: vec![(0, 0.0); count],
            total: Spend::default(),
            sessions: 0,
            touched: false,
            counted: HashSet::new(),
            by_model: BTreeMap::new(),
            days: BTreeMap::new(),
            first_day: None,
        }
    }

    fn add_calls(&mut self, calls: &'a [Call], fallback: i64) {
        for call in calls {
            let at = if call.at > 0 { call.at } else { fallback };
            let copied = call
                .entry
                .is_some_and(|entry| !self.counted.insert((entry, call.at, call.spend.read, call.spend.written)));
            if copied {
                self.touched |= at >= self.start;
            } else {
                self.add(at, &call.model.0, &call.model.1, call.spend);
            }
        }
    }

    fn add(&mut self, at: i64, provider: &'a str, model: &'a str, spend: Spend) {
        let at = at.min(self.now);
        merge(self.days.entry(days_since_epoch(at)).or_default(), spend);
        if at < self.start {
            return;
        }
        let index = usize::try_from((at - self.start) / self.step).unwrap_or(0).min(self.buckets.len() - 1);
        if let Some(bucket) = self.buckets.get_mut(index) {
            bucket.0 = bucket.0.saturating_add(spend.tokens());
            bucket.1 += spend.cost;
        }
        merge(&mut self.total, spend);
        merge(self.by_model.entry((provider, model)).or_default(), spend);
        self.touched = true;
    }

    fn finish(self) -> UsageReport {
        let today = days_since_epoch(self.now);
        let mut daily_cost_usd = vec![0.0; HEATMAP_DAYS];
        let mut lifetime_cost_usd = 0.0;
        for (day, spend) in &self.days {
            lifetime_cost_usd += spend.cost;
            if let Some(cost) = history::heatmap_slot(&mut daily_cost_usd, *day, today) {
                *cost += spend.cost;
            }
        }
        let days =
            self.days.iter().map(|(day, spend)| DayTokens { day: *day, read: spend.read, written: spend.written });
        let lifetime = history::token_history(days, self.first_day, self.now);
        let mut by_model: Vec<UsageByModel> = self
            .by_model
            .into_iter()
            .map(|((provider, model), spend)| UsageByModel {
                provider: provider.to_string(),
                model: model.to_string(),
                tokens: spend.tokens(),
                cost_usd: spend.cost,
                requests: spend.requests,
            })
            .collect();
        by_model.sort_by(|left, right| right.tokens.cmp(&left.tokens).then_with(|| left.model.cmp(&right.model)));
        let series = self
            .buckets
            .iter()
            .zip(0_i64..)
            .map(|((tokens, cost_usd), index)| UsageBucket {
                start_ms: self.start + index * self.step,
                tokens: *tokens,
                cost_usd: *cost_usd,
            })
            .collect();
        UsageReport {
            period: self.period,
            total_tokens: self.total.tokens(),
            input_tokens: self.total.read,
            cache_read_tokens: self.total.cache_read,
            output_tokens: self.total.written,
            cost_usd: self.total.cost,
            requests: self.total.requests,
            sessions: self.sessions,
            by_model,
            series,
            series_step_ms: self.step,
            lifetime,
            lifetime_cost_usd,
            daily_cost_usd,
            limits: Vec::new(),
        }
    }
}

fn merge(into: &mut Spend, spend: Spend) {
    into.read = into.read.saturating_add(spend.read);
    into.cache_read = into.cache_read.saturating_add(spend.cache_read);
    into.written = into.written.saturating_add(spend.written);
    into.cost += spend.cost;
    into.requests = into.requests.saturating_add(spend.requests);
}
