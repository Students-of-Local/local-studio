use std::fmt::Write as _;
use std::io::{Cursor, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{bail, ensure, Context};
use local_studio_core::{
    Connection, ItemKind as HostItem, Studio, StudioConfig, TranscriptOp, Update, UsagePeriod, UsageReport,
    Waker as HostWaker, WorktreeChoice,
};
use local_studio_remote::wire::{
    Action, Answer, Changes, Delivery, Device, Down, Greeting, Hello, Item, ItemKind, Picture, Platform, Prompt, Query,
    Row, Start, Status, ToolState, Up, Workspace, PAGE, PROTOCOL,
};
use local_studio_remote::{
    dial, key_text, new_identity, Change, Identity, InboxSection, LinkState, PairingLink, Phone, Shown, Waker,
};

#[path = "support/daemon.rs"]
mod daemon;
#[path = "support/real_model.rs"]
mod real_model;

use daemon::{stop_daemon, Signal};

const STEP: Duration = Duration::from_secs(120);
const LINK: Duration = Duration::from_secs(20);
const SLOW: &str = "Use the bash tool to run exactly this command once: `sleep 8 && echo remote-done > remote.txt && cat remote.txt`. After it finishes, reply with only the word done.";
const DESK: &str = "Reply with only the word desk.";
const OFFLINE: &str = "Reply with only the word offline.";
const TWICE: &str = "Reply with only the word twice.";
const PHOTO: &str = "Reply with only the word photo.";
const PHOTO_SIDE: u32 = 380;
const CROWDED: usize = 60_000;
const OLD: &str = "01900000-0000-7000-8000-000000000001";
const OLD_TURNS: u32 = 120;
const BURIED_AT: u32 = 10;
const BURIED: &str = "The periwinkle semaphore deadlocks when two workers flush at once.";
const CLOSING: &str = "These are the closing words of the old thread.";

struct Ring(Arc<Signal>);

impl Waker for Ring {
    fn wake(&self) {
        HostWaker::wake(self.0.as_ref());
    }
}

#[derive(Default)]
struct Desk {
    connection: Option<Connection>,
    projects: Vec<String>,
    started: Vec<(String, String)>,
    shown: Option<String>,
    items: Vec<local_studio_core::Item>,
    foreign: Vec<String>,
    pairing: Option<String>,
    failed: Vec<String>,
    connected: usize,
    devices: Vec<String>,
    remote_on: bool,
    usage: Option<UsageReport>,
}

#[derive(Default)]
struct Pocket {
    link: Option<LinkState>,
    hosts: usize,
    paired: bool,
    pair_failed: Option<String>,
    sections: Vec<InboxSection>,
    projects: Vec<String>,
    shown: Option<Shown>,
    first: u64,
    items: Vec<Item>,
    place: Option<u64>,
    started: Vec<(String, String)>,
    done: Vec<String>,
    answers: Vec<(String, Answer)>,
    failures: Vec<String>,
}

impl Pocket {
    fn rows(&self) -> impl Iterator<Item = &Row> {
        self.sections.iter().flat_map(|section| &section.rows).map(|row| &row.row)
    }

    fn online(&self) -> bool {
        matches!(self.link, Some(LinkState::Online { .. }))
    }

    fn at(&self, index: u64) -> Option<String> {
        let place = usize::try_from(index.checked_sub(self.first)?).ok()?;
        self.items.get(place).map(|item| phone_text(&item.kind))
    }

    fn users(&self, text: &str) -> usize {
        self.items.iter().filter(|item| matches!(&item.kind, ItemKind::User { text: sent, .. } if sent == text)).count()
    }

    fn replied(&self, word: &str) -> bool {
        let idle = self.shown.as_ref().and_then(|shown| shown.info.as_ref()).is_some_and(|info| !info.busy);
        let last = self.items.iter().rev().find_map(|item| match &item.kind {
            ItemKind::Assistant { streaming: false, .. } => Some(phone_text(&item.kind)),
            _ => None,
        });
        idle && last
            .is_some_and(|text| text.split(|c: char| !c.is_alphanumeric()).any(|said| said.eq_ignore_ascii_case(word)))
    }

    fn take(&mut self, change: Change) {
        match change {
            Change::Hosts { hosts } => {
                self.hosts = hosts.len();
                self.link = hosts.into_iter().next().map(|host| host.link);
            }
            Change::Inbox { sections } => self.sections = sections,
            Change::Catalog { projects, .. } => {
                self.projects = projects.into_iter().map(|project| project.id).collect();
            }
            Change::Shown { shown } => self.shown = shown,
            Change::Items { first, items, .. } => {
                self.first = first;
                self.items = items;
            }
            Change::Place { index, .. } => self.place = Some(index),
            Change::Insert { index, item, .. } => {
                let at = usize::try_from(index).unwrap_or(usize::MAX).min(self.items.len());
                self.items.insert(at, item);
            }
            Change::Put { index, item, .. } => {
                if let Some(known) = usize::try_from(index).ok().and_then(|at| self.items.get_mut(at)) {
                    *known = item;
                }
            }
            Change::Paired { .. } => self.paired = true,
            Change::PairFailed { message } => self.pair_failed = Some(message),
            Change::Started { request, thread, .. } => self.started.push((request, thread)),
            Change::Answer { request, answer } => self.answers.push((request, answer)),
            Change::Unsent { message, .. } | Change::Failed { message, .. } => self.failures.push(message),
            Change::Notice { level, text } => println!("     phone notice {level:?}: {text}"),
            Change::Done { request } => self.done.push(request),
            Change::Alert { .. } | Change::Draft { .. } | Change::Resting => {}
        }
    }
}

fn phone_text(kind: &ItemKind) -> String {
    use local_studio_remote::wire::Block;
    match kind {
        ItemKind::User { text, .. } => format!("user {text}"),
        ItemKind::Assistant { blocks, .. } => blocks
            .iter()
            .filter_map(|block| match block {
                Block::Text { text } => Some(text.as_str()),
                Block::Thinking { .. } => None,
            })
            .collect::<String>(),
        ItemKind::Tool { name, output, .. } => format!("tool {name} {}", output.text),
        ItemKind::Turn { tools, .. } => format!("turn {tools}"),
        ItemKind::Notice { text, .. } | ItemKind::Report { text, .. } => text.clone(),
        ItemKind::Compaction { summary, .. } => summary.clone(),
    }
}

fn host_text(kind: &HostItem) -> String {
    match kind {
        HostItem::User { text, .. } => format!("user {text}"),
        HostItem::Assistant { .. } => kind.answer_texts().collect(),
        HostItem::Tool { name, output, .. } => format!("tool {name} {output}"),
        HostItem::TurnSummary { tool_count, .. } => format!("turn {tool_count}"),
        HostItem::Notice { text, .. } | HostItem::RunReport { text, .. } => text.clone(),
        HostItem::Compaction { summary, .. } => summary.clone(),
    }
}

struct Pair {
    signal: Arc<Signal>,
    studio: Arc<Studio>,
    phone: Arc<Phone>,
    desk: Desk,
    pocket: Pocket,
}

impl Pair {
    fn pump(&mut self) {
        for update in self.studio.tick() {
            match update {
                Update::Connection { state } => self.desk.connection = Some(state),
                Update::Projects { projects } => {
                    self.desk.projects = projects.into_iter().map(|project| project.id).collect();
                }
                Update::ThreadStarted { draft, thread } => self.desk.started.push((draft, thread)),
                Update::Transcript { thread, op } => {
                    if self.desk.shown.as_ref() != Some(&thread) {
                        self.desk.foreign.push(thread);
                        continue;
                    }
                    match op {
                        TranscriptOp::Reset { items } => self.desk.items = items,
                        TranscriptOp::Insert { index, item } => {
                            let at = usize::try_from(index).unwrap_or(usize::MAX).min(self.desk.items.len());
                            self.desk.items.insert(at, item);
                        }
                        TranscriptOp::Update { index, item } => {
                            if let Some(known) = usize::try_from(index).ok().and_then(|at| self.desk.items.get_mut(at))
                            {
                                *known = item;
                            }
                        }
                    }
                }
                Update::Remote { state } => {
                    self.desk.remote_on = state.on;
                    self.desk.connected = state.devices.iter().filter(|device| device.connected).count();
                    self.desk.devices = state.devices.into_iter().map(|device| device.id).collect();
                }
                Update::RemotePairing { pairing, .. } => self.desk.pairing = Some(pairing.link),
                Update::RequestFailed { message, .. } => self.desk.failed.push(message),
                Update::Usage { report, .. } => self.desk.usage = Some(report),
                Update::Notice { level, text } => println!("     host notice {level:?}: {text}"),
                _ => {}
            }
        }
        for change in self.phone.tick() {
            self.pocket.take(change);
        }
    }

    fn until(
        &mut self,
        what: &str,
        limit: Duration,
        done: impl Fn(&Desk, &Pocket) -> bool,
    ) -> anyhow::Result<Duration> {
        let start = Instant::now();
        loop {
            self.pump();
            if done(&self.desk, &self.pocket) {
                let took = start.elapsed();
                println!("ok   {what} ({} ms)", took.as_millis());
                return Ok(took);
            }
            if start.elapsed() > limit {
                bail!(
                    "timed out: {what}; link {:?}, host connection {:?}, phone failures {:?}, host failures {:?}, phone items {:#?}",
                    self.pocket.link,
                    self.desk.connection,
                    self.pocket.failures,
                    self.desk.failed,
                    self.pocket.items.iter().map(|item| phone_text(&item.kind)).collect::<Vec<_>>()
                );
            }
            self.signal.wait(Duration::from_millis(100));
        }
    }

    fn started(&self, request: &str) -> anyhow::Result<String> {
        self.pocket
            .started
            .iter()
            .find(|(known, _)| known == request)
            .map(|(_, thread)| thread.clone())
            .context("the phone's request started no thread")
    }
}

fn device(name: &str) -> Device {
    Device { name: name.to_owned(), platform: Platform::Ios }
}

fn prompt(text: &str) -> Prompt {
    Prompt { text: text.to_owned(), images: Vec::new() }
}

fn start(project: &str, text: &str) -> Start {
    Start {
        project: Some(project.to_owned()),
        prompt: prompt(text),
        provider: Some(real_model::PROVIDER.to_owned()),
        model: Some(real_model::MODEL.to_owned()),
        thinking_level: Some(real_model::THINKING.to_owned()),
        workspace: Workspace::Local,
    }
}

fn phone(folder: &Path, identity: &[u8], signal: &Arc<Signal>) -> anyhow::Result<Arc<Phone>> {
    let folder = folder.to_string_lossy().into_owned();
    Ok(Phone::new(folder, identity, device("Smoke phone"), Arc::new(Ring(Arc::clone(signal))))?)
}

fn free_port() -> anyhow::Result<u16> {
    Ok(TcpListener::bind("127.0.0.1:0")?.local_addr()?.port())
}

fn write_config(data: &Path, port: u16) -> anyhow::Result<()> {
    let identity = Identity::generate()?;
    let identity = format!("{}.{}", key_text(&identity.secret), key_text(&identity.public));
    std::fs::create_dir_all(data)?;
    std::fs::write(data.join("remote.json"), format!("{{\"identity\":\"{identity}\",\"on\":false,\"port\":{port}}}"))?;
    Ok(())
}

fn write_old_thread(sessions: &Path, cwd: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(sessions)?;
    let stamp = std::process::Command::new("date").args(["-u", "+%Y-%m-%dT%H:%M:%S.000Z"]).output()?.stdout;
    let stamp = String::from_utf8(stamp)?;
    let stamp = stamp.trim();
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    let cwd = serde_json::to_string(&cwd.to_string_lossy())?;
    let mut text =
        format!("{{\"type\":\"session\",\"version\":3,\"id\":\"{OLD}\",\"timestamp\":\"{stamp}\",\"cwd\":{cwd}}}\n");
    let mut parent = "null".to_owned();
    for turn in 0..OLD_TURNS {
        let answer = match turn {
            BURIED_AT => BURIED.to_owned(),
            last if last + 1 == OLD_TURNS => CLOSING.to_owned(),
            other => format!("Answer number {other}."),
        };
        let user = format!("{{\"role\":\"user\",\"content\":\"Question number {turn}?\",\"timestamp\":{now}}}");
        let assistant = format!(
            "{{\"role\":\"assistant\",\"content\":[{{\"type\":\"text\",\"text\":\"{answer}\"}}],\"api\":\"anthropic-messages\",\"provider\":\"{}\",\"model\":\"{}\",\"usage\":{{\"input\":0,\"output\":0,\"cacheRead\":0,\"cacheWrite\":0,\"totalTokens\":0,\"cost\":{{\"input\":0,\"output\":0,\"cacheRead\":0,\"cacheWrite\":0,\"total\":0}}}},\"stopReason\":\"stop\",\"timestamp\":{now}}}",
            real_model::PROVIDER,
            real_model::MODEL
        );
        for (side, message) in [("a", user), ("b", assistant)] {
            let id = format!("\"{turn:07x}{side}\"");
            writeln!(
                text,
                "{{\"type\":\"message\",\"id\":{id},\"parentId\":{parent},\"timestamp\":\"{stamp}\",\"message\":{message}}}"
            )?;
            parent = id;
        }
    }
    Ok(std::fs::write(sessions.join(format!("{OLD}.jsonl")), text)?)
}

fn copies(link: &PairingLink, identity: &[u8], thread: &str, count: usize) -> anyhow::Result<()> {
    let identity = Identity::from_bytes(identity).context("the phone identity is unreadable")?;
    let hello = Hello { protocol: PROTOCOL, device: device("Smoke phone"), code: None, rows: None };
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(async {
        let route = link.routes.first().context("the pairing link has no route")?;
        for _ in 0..count {
            let deadline = Instant::now() + LINK;
            let (greeting, mut outgoing, mut incoming) = loop {
                match dial(route, None, &identity, &link.key, &hello).await {
                    Err(_) if Instant::now() < deadline => tokio::time::sleep(Duration::from_millis(250)).await,
                    dialed => break dialed?,
                }
            };
            ensure!(matches!(greeting, Greeting::Welcome { .. }), "the paired key was refused: {greeting:?}");
            outgoing.send(&Up::Ping).await?;
            let action = Action::Send { thread: thread.to_owned(), prompt: prompt(TWICE), delivery: Delivery::Queue };
            outgoing.send(&Up::Do { id: "same-id".to_owned(), action }).await?;
            loop {
                let downs: Option<Vec<Down>> = tokio::time::timeout(LINK, incoming.receive()).await??;
                if downs.iter().flatten().any(|down| matches!(down, Down::Done { id, .. } if id == "same-id")) {
                    break;
                }
            }
            outgoing.close().await;
        }
        anyhow::Ok(())
    })
}

struct Relay {
    route: String,
    slow: Arc<AtomicBool>,
    passed: Arc<AtomicUsize>,
    open: Arc<Mutex<Vec<TcpStream>>>,
}

impl Relay {
    fn to(host: String) -> anyhow::Result<Self> {
        let near = TcpListener::bind("127.0.0.1:0")?;
        let relay = Self {
            route: format!("ws://{}/", near.local_addr()?),
            slow: Arc::default(),
            passed: Arc::default(),
            open: Arc::default(),
        };
        let (slow, passed, open) = (Arc::clone(&relay.slow), Arc::clone(&relay.passed), Arc::clone(&relay.open));
        std::thread::spawn(move || {
            for phone in near.incoming().flatten() {
                let Ok(host) = TcpStream::connect(&host) else { continue };
                let (Ok(phone_back), Ok(host_back), Ok(kept)) =
                    (phone.try_clone(), host.try_clone(), phone.try_clone())
                else {
                    continue;
                };
                open.lock().unwrap_or_else(PoisonError::into_inner).push(kept);
                let (slow, passed) = (Arc::clone(&slow), Arc::clone(&passed));
                std::thread::spawn(move || {
                    carry(phone, host, |count| {
                        passed.fetch_add(count, Ordering::Relaxed);
                        if slow.load(Ordering::Relaxed) {
                            let millis = count * 1000 / CROWDED;
                            std::thread::sleep(Duration::from_millis(u64::try_from(millis).unwrap_or(0)));
                        }
                    });
                });
                std::thread::spawn(move || carry(host_back, phone_back, |_| ()));
            }
        });
        Ok(relay)
    }

    fn cut(&self) {
        for stream in self.open.lock().unwrap_or_else(PoisonError::into_inner).drain(..) {
            stream.shutdown(Shutdown::Both).ok();
        }
    }
}

fn carry(mut from: TcpStream, mut to: TcpStream, passed: impl Fn(usize)) {
    let mut buffer = [0; 4096];
    while let Ok(count @ 1..) = from.read(&mut buffer) {
        if buffer.get(..count).is_none_or(|bytes| to.write_all(bytes).is_err()) {
            break;
        }
        passed(count);
    }
    from.shutdown(Shutdown::Both).ok();
    to.shutdown(Shutdown::Both).ok();
}

fn noise() -> anyhow::Result<Vec<u8>> {
    let mut state = 1_u32;
    let noise = image::RgbImage::from_fn(PHOTO_SIDE, PHOTO_SIDE, |_, _| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let [_, red, green, blue] = state.to_le_bytes();
        image::Rgb([red, green, blue])
    });
    let mut bytes = Cursor::new(Vec::new());
    noise.write_to(&mut bytes, image::ImageFormat::Png)?;
    Ok(bytes.into_inner())
}

fn upload(pair: &mut Pair, scratch: &Path, host: &str, thread: &str) -> anyhow::Result<()> {
    pair.desk.pairing = None;
    pair.studio.pair_device("courier".to_owned());
    pair.until("a pairing link for a phone on a slow network", LINK, |desk, _| desk.pairing.is_some())?;
    let link: PairingLink = pair.desk.pairing.as_deref().context("no pairing link")?.parse()?;
    let port = link.routes.first().and_then(|route| route.trim_end_matches('/').rsplit_once(':')).context("no port")?.1;
    let relay = Relay::to(format!("127.0.0.1:{port}"))?;
    pair.phone = phone(&scratch.join("courier"), &new_identity()?, &pair.signal)?;
    pair.pocket = Pocket::default();
    pair.phone.pair(PairingLink { routes: vec![relay.route.clone()], ..link }.to_string());
    pair.until("it pairs through the slow network", LINK, |_, pocket| pocket.paired && pocket.online())?;
    pair.phone.open(host.to_owned(), thread.to_owned());
    pair.until("and shows the thread", LINK, live)?;

    let photo = noise()?;
    let size = photo.len();
    relay.slow.store(true, Ordering::Relaxed);
    let before = relay.passed.load(Ordering::Relaxed);
    let passed = || relay.passed.load(Ordering::Relaxed) - before;
    let picture = Picture { mime_type: "image/png".to_owned(), data: photo };
    let message = Prompt { text: PHOTO.to_owned(), images: vec![picture] };
    pair.phone.send(host.to_owned(), thread.to_owned(), message, Delivery::Default);
    pair.until("a photo is on its way", LINK, |_, _| passed() > size / 8)?;
    let stop = pair.phone.act(host.to_owned(), Action::Stop { thread: thread.to_owned() });
    pair.until("a Stop passes the photo", Duration::from_secs(4), |_, pocket| pocket.done.contains(&stop))?;
    ensure!(pair.pocket.users(PHOTO) == 0, "the photo arrived before the Stop, so nothing was passed");
    pair.until("most of the photo has left the phone", LINK, |_, _| passed() > size * 3 / 5)?;
    relay.cut();
    pair.until("the link is cut in the middle of the photo", LINK, |_, pocket| !pocket.online())?;
    pair.until("the phone is back", LINK, |_, pocket| pocket.online())?;
    pair.until("the photo arrives and is answered", STEP, |_, pocket| pocket.replied("photo"))?;
    let (shown, passed) = (pair.pocket.users(PHOTO), passed());
    ensure!(shown == 1, "the photo is in the thread {shown} times");
    ensure!(passed < size * 5 / 4, "{passed} bytes were sent for a photo of {size}: it started over after the cut");
    println!("ok   a photo of {size} bytes took {passed} bytes over a link cut once");
    Ok(())
}

fn live(_: &Desk, pocket: &Pocket) -> bool {
    pocket.shown.as_ref().is_some_and(|shown| shown.live)
}

fn same_as_host(pair: &Pair) -> anyhow::Result<()> {
    let host: Vec<String> = pair.desk.items.iter().map(|item| host_text(&item.kind)).collect();
    let phone: Vec<String> = pair.pocket.items.iter().map(|item| phone_text(&item.kind)).collect();
    ensure!(host == phone, "the phone and the desktop show different transcripts\nhost {host:#?}\nphone {phone:#?}");
    println!("ok   phone and desktop show the same {} items", host.len());
    Ok(())
}

#[expect(clippy::too_many_lines, reason = "one flow, read top to bottom")]
fn drive(eukhe: &Path, scratch: &Path) -> anyhow::Result<()> {
    let data = scratch.join("data");
    let project = scratch.join("project");
    std::fs::create_dir_all(&project)?;
    let made = std::process::Command::new("git").args(["init", "-q", "-b", "main"]).current_dir(&project).status()?;
    ensure!(made.success(), "could not make the project a git repository");
    write_config(&data, free_port()?)?;
    write_old_thread(&scratch.join("sessions"), &project)?;
    let signal = Arc::new(Signal::default());
    let config = StudioConfig {
        socket_path: Some(scratch.join("d.sock").to_string_lossy().into_owned()),
        session_dir: Some(scratch.join("sessions").to_string_lossy().into_owned()),
        data_dir: Some(data.to_string_lossy().into_owned()),
        launch: Some(local_studio_core::DaemonLaunch { program: eukhe.to_string_lossy().into_owned() }),
        controller_main: None,
        optimizer_skill: None,
        browser_executable: None,
    };
    let studio = Studio::new(config.clone(), Arc::clone(&signal) as Arc<dyn HostWaker>)?;
    let identity = new_identity()?;
    let mut pair = Pair {
        phone: phone(&scratch.join("phone"), &identity, &signal)?,
        signal: Arc::clone(&signal),
        studio,
        desk: Desk::default(),
        pocket: Pocket::default(),
    };
    pair.until("host connected to the daemon", STEP, |desk, _| desk.connection == Some(Connection::Ready))?;
    pair.studio.add_project(project.to_string_lossy().into_owned());
    pair.until("project added", LINK, |desk, _| desk.projects.len() == 1)?;

    pair.studio.pair_device("early".to_owned());
    pair.until("no pairing link while remote access is off", LINK, |desk, _| desk.failed.len() == 1)?;
    pair.studio.set_remote_access("on".to_owned(), true);
    pair.until("remote access on", LINK, |desk, _| desk.remote_on)?;
    pair.studio.pair_device("link".to_owned());
    pair.until("pairing link made", LINK, |desk, _| desk.pairing.is_some())?;
    let text = pair.desk.pairing.clone().context("no pairing link")?;
    let link: PairingLink = text.parse()?;
    pair.phone.pair(text.clone());
    pair.until("phone paired and shows the host's project", LINK, |desk, pocket| {
        pocket.paired && pocket.online() && pocket.projects == desk.projects && desk.connected == 1
    })?;

    let stranger = new_identity()?;
    let second = phone(&scratch.join("stranger"), &stranger, &signal)?;
    second.pair(text);
    let deadline = Instant::now() + LINK;
    let mut other = Pocket::default();
    while other.pair_failed.is_none() {
        ensure!(Instant::now() < deadline, "a used pairing code was not refused");
        for change in second.tick() {
            other.take(change);
        }
        ensure!(!other.paired, "a pairing code worked twice");
        signal.wait(Duration::from_millis(50));
    }
    ensure!(pair.desk.devices.len() == 1, "the host lists a device it refused");
    drop(second);
    println!("ok   the used pairing code is refused");
    let nowhere = PairingLink { routes: vec!["ws://127.0.0.1:1".to_owned()], ..link.clone() };
    pair.phone.pair(nowhere.to_string());
    pair.until("a link that leads nowhere leaves the paired host connected", LINK, |_, pocket| {
        pocket.pair_failed.is_some() && pocket.hosts == 1 && pocket.online()
    })?;

    let host = key_text(&link.key);
    let folder = pair.desk.projects.first().cloned().context("no project")?;
    let request = pair.phone.start(host.clone(), start(&folder, SLOW));
    pair.until("the phone started a thread", STEP, |_, pocket| {
        pocket.started.iter().any(|(known, _)| *known == request)
    })?;
    let slow = pair.started(&request)?;
    pair.phone.open(host.clone(), slow.clone());

    let draft = "desk".to_owned();
    pair.studio.start_thread(
        draft,
        Some(folder),
        local_studio_core::PromptDraft { text: DESK.to_owned(), images: Vec::new(), files: Vec::new() },
        real_model::thread_settings(WorktreeChoice::Local),
    );
    pair.until("the desktop started another thread", STEP, |desk, _| desk.started.len() == 1)?;
    let desk_thread = pair.desk.started.first().map(|(_, thread)| thread.clone()).context("no desktop thread")?;
    ensure!(desk_thread != slow, "the phone's thread was opened on the desktop");
    pair.desk.shown = Some(desk_thread.clone());
    pair.studio.select_thread(Some(desk_thread));

    pair.until("the phone shows the command running", STEP, |_, pocket| {
        pocket
            .items
            .iter()
            .any(|item| matches!(item.kind, ItemKind::Tool { state: ToolState::Running | ToolState::Pending, .. }))
    })?;
    pair.studio.set_remote_access("cut".to_owned(), false);
    pair.until("the link is cut in the middle of the turn", LINK, |desk, pocket| {
        desk.connected == 0 && !pocket.online()
    })?;
    pair.phone.send(host.clone(), slow.clone(), prompt(OFFLINE), Delivery::Queue);
    pair.until("a message written offline is shown as waiting", LINK, |_, pocket| {
        pocket.shown.as_ref().is_some_and(|shown| shown.outbound.len() == 1)
    })?;
    ensure!(pair.pocket.failures.is_empty(), "the phone failed early: {:?}", pair.pocket.failures);
    pair.phone.act(host.clone(), Action::Stop { thread: slow.clone() });
    pair.until("a Stop pressed while cut off is refused, not kept for later", LINK, |_, pocket| {
        pocket.failures.len() == 1
    })?;
    pair.studio.set_remote_access("back".to_owned(), true);
    let back = pair.until("the phone reconnects by itself", LINK, |_, pocket| pocket.online())?;
    pair.until("and the open thread is live again", LINK, live)?;
    pair.until("the turn's output and the offline message's reply arrive", STEP, |_, pocket| {
        pocket.users(OFFLINE) == 1 && pocket.replied("offline")
    })?;
    ensure!(pair.pocket.users(SLOW) == 1, "the first prompt is shown {} times", pair.pocket.users(SLOW));
    ensure!(
        pair.pocket
            .items
            .iter()
            .any(|item| matches!(&item.kind, ItemKind::Tool { output, .. } if output.text.contains("remote-done"))),
        "the phone never got the output of the command that ran while it was away"
    );
    ensure!(project.join("remote.txt").is_file(), "the command did not run in the project");
    ensure!(
        pair.pocket.shown.as_ref().is_some_and(|shown| shown.outbound.is_empty()),
        "the delivered message still shows as waiting"
    );
    ensure!(pair.desk.foreign.is_empty(), "the desktop was sent the phone's thread: {:?}", pair.desk.foreign);

    pair.phone.set_foreground(false);
    pair.until("the phone rests in the background", LINK, |desk, pocket| {
        desk.connected == 0 && matches!(pocket.link, Some(LinkState::Resting))
    })?;
    let saved = scratch.join("phone/cache").join(&host).join("threads").join(OLD);
    ensure!(saved.is_file(), "the phone did not save a thread it never opened");
    pair.phone.open(host.clone(), OLD.to_owned());
    pair.until("a thread never opened on the phone can be read offline", Duration::from_secs(2), |_, pocket| {
        let live = pocket.shown.as_ref().is_some_and(|shown| shown.live);
        !live && pocket.items.iter().any(|item| phone_text(&item.kind) == CLOSING)
    })?;
    pair.phone.open(host.clone(), slow.clone());
    copies(&link, &identity, &slow, 2)?;
    pair.phone.set_foreground(true);
    pair.until("a message sent twice under one id ran once", STEP, |_, pocket| {
        pocket.users(TWICE) >= 1 && pocket.replied("twice")
    })?;
    ensure!(pair.pocket.users(TWICE) == 1, "the message ran {} times", pair.pocket.users(TWICE));

    let asked = pair.phone.ask(host.clone(), Query::Diff { thread: slow.clone(), changes: Changes::WorkingTree });
    pair.until("the phone shows the file the command wrote in the changes", LINK, |_, pocket| {
        pocket.answers.iter().any(|(known, answer)| {
            *known == asked
                && matches!(answer, Answer::Diff { files } if files.iter().any(|file| file.path == "remote.txt"))
        })
    })?;
    let asked = pair.phone.ask(host.clone(), Query::Search { text: "semaphore".to_owned() });
    let hit = |pocket: &Pocket| {
        let answer = pocket.answers.iter().find(|(known, _)| *known == asked)?;
        let Answer::Search { hits } = &answer.1 else { return None };
        hits.iter().find(|hit| hit.thread == OLD).map(|hit| hit.snippet.clone())
    };
    pair.until("search on the phone finds the old thread", LINK, |_, pocket| hit(pocket).is_some())?;
    let snippet = hit(&pair.pocket).context("no search hit")?;
    pair.phone.open_at(host.clone(), OLD.to_owned(), snippet, "semaphore".to_owned());
    pair.until("the search result opens at its message", STEP, |_, pocket| {
        pocket.place.and_then(|index| pocket.at(index)).as_deref() == Some(BURIED)
    })?;
    let below = pair.pocket.items.len().saturating_sub(usize::try_from(BURIED_AT)? * 2);
    ensure!(below > PAGE, "the found message was already on the thread's last page");
    pair.phone.open(host.clone(), slow.clone());
    pair.until("the phone shows its own thread again", LINK, |_, pocket| {
        pocket.users(TWICE) == 1 && pocket.shown.as_ref().is_some_and(|shown| shown.live)
    })?;
    pair.phone.act(host.clone(), Action::Pin { thread: slow.clone(), on: true });
    pair.until("a pin made on the phone holds", LINK, |_, pocket| {
        pocket.sections.first().is_some_and(|section| {
            section.group == local_studio_remote::InboxGroup::Pinned
                && section.rows.iter().any(|row| row.row.id == slow)
        })
    })?;
    pair.desk.shown = Some(slow.clone());
    pair.desk.items.clear();
    pair.studio.select_thread(Some(slow.clone()));
    pair.until("the desktop opens the phone's thread", STEP, |desk, _| !desk.items.is_empty())?;
    same_as_host(&pair)?;

    let shown_before = pair.pocket.items.clone();
    pair.phone.close();
    pair.phone.set_foreground(false);
    std::thread::sleep(Duration::from_millis(1500));
    pair.phone = phone(&scratch.join("phone"), &identity, &signal)?;
    pair.pocket = Pocket::default();
    pair.phone.open(host.clone(), slow.clone());
    pair.until("a restarted app shows the thread from its cache", Duration::from_secs(2), |_, pocket| {
        pocket.items.len() == shown_before.len() && pocket.rows().any(|row| row.id == slow)
    })?;
    pair.until("and is live again", LINK, live)?;
    ensure!(
        pair.pocket.rows().all(|row| row.status != Status::Working),
        "a finished thread shows as working on the phone"
    );
    same_as_host(&pair)?;

    pair.phone.set_foreground(false);
    pair.until("the phone rests again", LINK, |desk, pocket| {
        desk.connected == 0 && matches!(pocket.link, Some(LinkState::Resting))
    })?;
    pair.studio.shutdown();
    pair.desk = Desk::default();
    pair.studio = Studio::new(config, Arc::clone(&signal) as Arc<dyn HostWaker>)?;
    pair.until("the host restarted", STEP, |desk, _| desk.connection == Some(Connection::Ready) && desk.remote_on)?;
    copies(&link, &identity, &slow, 1)?;
    pair.desk.shown = Some(slow.clone());
    pair.studio.select_thread(Some(slow.clone()));
    pair.until("the restarted desktop shows the thread", STEP, |desk, _| !desk.items.is_empty())?;
    pair.phone.set_foreground(true);
    pair.until("the phone is live on the restarted host", LINK, live)?;
    ensure!(
        pair.pocket.users(TWICE) == 1 && pair.pocket.rows().all(|row| row.status != Status::Working),
        "a message the host had already sent ran again after a restart"
    );
    same_as_host(&pair)?;

    let id = pair.desk.devices.first().cloned().context("the host lists no device")?;
    pair.studio.remove_device("gone".to_owned(), &id);
    pair.until("a removed phone is cut off and told why", LINK, |desk, pocket| {
        desk.devices.is_empty() && matches!(pocket.link, Some(LinkState::Refused { .. }))
    })?;
    upload(&mut pair, scratch, &host, &slow)?;
    pair.studio.load_usage("usage".to_owned(), UsagePeriod::Day);
    pair.until("usage loaded", STEP, |desk, _| desk.usage.is_some())?;
    println!("     reconnect after a cut took {} ms", back.as_millis());
    let report = pair.desk.usage.take().context("no usage report")?;
    pair.studio.shutdown();
    real_model::check_usage(&report)
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let (Some(eukhe), Some(scratch)) = (args.next().map(PathBuf::from), args.next().map(PathBuf::from)) else {
        bail!("usage: remote_smoke <eukhe> <scratch>");
    };
    std::fs::create_dir_all(&scratch)?;
    let scratch = scratch.canonicalize()?;
    let agent = scratch.join("agent");
    std::env::set_var("HOME", scratch.join("home"));
    std::env::set_var("EUKHE_CODING_AGENT_DIR", &agent);
    std::env::set_var("PYTHONDONTWRITEBYTECODE", "1");
    std::fs::create_dir_all(scratch.join("home"))?;
    let _credentials = real_model::install(&agent)?;
    let result = drive(&eukhe, &scratch);
    stop_daemon(&scratch.join("d.sock"))?;
    result?;
    println!("PASS remote smoke");
    Ok(())
}
