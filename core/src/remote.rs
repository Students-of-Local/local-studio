use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use local_studio_remote::wire::{Greeting, Hello, Platform, Refusal, Up, DEFAULT_PORT, PROTOCOL};
use local_studio_remote::{accept, key_text, parse_key, route, Access, Identity, Key, Knock, PairingLink};
use serde::{Deserialize, Serialize};
use tokio::net::{TcpListener, TcpStream};
use tokio::runtime::Handle;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use crate::model::Update;
use crate::workspace::now_ms;

mod session;
mod view;

pub(crate) use session::Desk;
use session::{Attach, Session};

const FILE: &str = "remote.json";
const CODE_FOR_MS: i64 = 10 * 60 * 1000;
const KNOCKS: usize = 32;
const PROOF: Duration = Duration::from_secs(10);
const REBIND: Duration = Duration::from_secs(5);
const LAN_PROBE: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 1);
const TAILNET_PROBE: Ipv4Addr = Ipv4Addr::new(100, 100, 100, 100);

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct RemoteDevice {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub connected: bool,
    pub last_seen: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct RemoteState {
    pub on: bool,
    pub port: u16,
    pub error: Option<String>,
    pub routes: Vec<String>,
    pub tunnel_url: Option<String>,
    pub tunnel_access_id: Option<String>,
    pub devices: Vec<RemoteDevice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct Pairing {
    pub link: String,
    pub expires_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "ffi", derive(uniffi::Record))]
pub struct RemoteTunnel {
    pub url: String,
    pub access_id: String,
    pub access_secret: String,
}

#[derive(Serialize, Deserialize, Clone)]
struct Known {
    key: String,
    name: String,
    platform: Platform,
    #[serde(default)]
    last_seen: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Tunnel {
    url: String,
    #[serde(default)]
    access: Option<Access>,
}

#[derive(Serialize, Deserialize)]
struct Config {
    identity: String,
    on: bool,
    port: u16,
    #[serde(default)]
    tunnel: Option<Tunnel>,
    #[serde(default)]
    devices: Vec<Known>,
}

struct Code {
    text: String,
    expires_at: i64,
}

struct State {
    config: Config,
    code: Option<Code>,
    error: Option<String>,
    listener: Option<AbortHandle>,
    sessions: HashMap<Key, mpsc::UnboundedSender<Attach>>,
    connected: HashMap<Key, u32>,
}

struct Inner {
    path: PathBuf,
    identity: Identity,
    name: String,
    desk: Desk,
    runtime: Handle,
    state: Mutex<State>,
}

#[derive(Clone)]
pub(crate) struct Remote {
    inner: Arc<Inner>,
}

fn platform(platform: Platform) -> &'static str {
    match platform {
        Platform::Ios => "iOS",
        Platform::Android => "Android",
        Platform::Mac => "macOS",
        Platform::Linux => "Linux",
    }
}

fn machine_name() -> String {
    let output = std::process::Command::new("hostname").output().ok();
    let name = output.map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned()).unwrap_or_default();
    let short = name.split_once('.').map_or(name.as_str(), |(short, _)| short);
    if short.is_empty() {
        "Local Studio".to_owned()
    } else {
        short.to_owned()
    }
}

fn address_towards(probe: Ipv4Addr) -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((probe, 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(address) if !address.is_loopback() && !address.is_unspecified() => Some(address),
        IpAddr::V4(_) | IpAddr::V6(_) => None,
    }
}

fn on_tailnet(address: Ipv4Addr) -> bool {
    matches!(address.octets(), [100, second, ..] if (64..128).contains(&second))
}

fn load(path: &Path) -> Result<Config, String> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| format!("read {}: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let identity = Identity::generate().map_err(|error| error.to_string())?;
            let identity = format!("{}.{}", key_text(&identity.secret), key_text(&identity.public));
            Ok(Config { identity, on: false, port: DEFAULT_PORT, tunnel: None, devices: Vec::new() })
        }
        Err(error) => Err(format!("read {}: {error}", path.display())),
    }
}

fn identity(text: &str) -> Option<Identity> {
    let (secret, public) = text.split_once('.')?;
    Some(Identity { secret: parse_key(secret)?, public: parse_key(public)? })
}

fn save(path: &Path, config: &Config) -> std::io::Result<()> {
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&temporary)?;
    file.write_all(&serde_json::to_vec_pretty(config)?)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(temporary, path)
}

impl Remote {
    pub(crate) fn open(data_dir: &Path, desk: Desk, runtime: &Handle) -> Result<Self, String> {
        let path = data_dir.join(FILE);
        let config = load(&path)?;
        let identity = identity(&config.identity).ok_or_else(|| format!("{} holds no usable key", path.display()))?;
        let state = State {
            config,
            code: None,
            error: None,
            listener: None,
            sessions: HashMap::new(),
            connected: HashMap::new(),
        };
        let inner =
            Inner { path, identity, name: machine_name(), desk, runtime: runtime.clone(), state: Mutex::new(state) };
        let remote = Self { inner: Arc::new(inner) };
        remote.listen();
        remote.show();
        Ok(remote)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn save(&self, state: &State) -> Result<(), String> {
        save(&self.inner.path, &state.config).map_err(|error| format!("Could not save remote access: {error}"))
    }

    fn routes(state: &State) -> Vec<String> {
        let port = state.config.port;
        let tailnet = address_towards(TAILNET_PROBE).filter(|address| on_tailnet(*address));
        let lan = address_towards(LAN_PROBE).filter(|address| Some(*address) != tailnet);
        [lan, tailnet]
            .into_iter()
            .flatten()
            .map(|address| format!("ws://{address}:{port}"))
            .chain(state.config.tunnel.as_ref().map(|tunnel| tunnel.url.clone()))
            .collect()
    }

    pub(crate) fn show(&self) {
        let state = self.lock();
        let shown = RemoteState {
            on: state.config.on,
            port: state.config.port,
            error: state.error.clone(),
            routes: Self::routes(&state),
            tunnel_url: state.config.tunnel.as_ref().map(|tunnel| tunnel.url.clone()),
            tunnel_access_id: state
                .config
                .tunnel
                .as_ref()
                .and_then(|tunnel| tunnel.access.as_ref())
                .map(|access| access.id.clone()),
            devices: state
                .config
                .devices
                .iter()
                .map(|known| RemoteDevice {
                    id: known.key.clone(),
                    name: known.name.clone(),
                    platform: platform(known.platform).to_owned(),
                    connected: parse_key(&known.key).is_some_and(|key| state.connected.contains_key(&key)),
                    last_seen: known.last_seen,
                })
                .collect(),
        };
        drop(state);
        self.inner.desk.mailbox.push(Update::Remote { state: shown });
    }

    pub(crate) fn set_on(&self, on: bool) -> Result<(), String> {
        let saved = {
            let mut state = self.lock();
            state.config.on = on;
            if !on {
                state.code = None;
                state.error = None;
                state.sessions.clear();
                if let Some(listener) = state.listener.take() {
                    listener.abort();
                }
            }
            self.save(&state)
        };
        self.listen();
        self.show();
        saved
    }

    pub(crate) fn set_tunnel(&self, tunnel: Option<RemoteTunnel>) -> Result<(), String> {
        let tunnel = match tunnel {
            None => None,
            Some(tunnel) => {
                let url = route(&tunnel.url).filter(|url| url.starts_with("wss://")).ok_or_else(|| {
                    "Enter the tunnel's https address, such as https://studio.example.com.".to_owned()
                })?;
                let (id, secret) = (tunnel.access_id.trim().to_owned(), tunnel.access_secret.trim().to_owned());
                if id.is_empty() != secret.is_empty() {
                    return Err("A Cloudflare Access service token needs both its client id and secret.".to_owned());
                }
                Some(Tunnel { url, access: (!id.is_empty()).then_some(Access { id, secret }) })
            }
        };
        let saved = {
            let mut state = self.lock();
            state.config.tunnel = tunnel;
            self.save(&state)
        };
        self.show();
        saved
    }

    pub(crate) fn pair(&self) -> Result<Pairing, String> {
        let mut state = self.lock();
        if !state.config.on {
            return Err("Turn on remote access first.".to_owned());
        }
        if let Some(error) = &state.error {
            return Err(error.clone());
        }
        let routes = Self::routes(&state);
        if routes.is_empty() {
            return Err("This machine has no network address a phone could reach.".to_owned());
        }
        let code = key_text(&Identity::generate().map_err(|error| error.to_string())?.public);
        let expires_at = now_ms() + CODE_FOR_MS;
        let link = PairingLink {
            key: self.inner.identity.public,
            name: self.inner.name.clone(),
            code: code.clone(),
            routes,
            access: state.config.tunnel.as_ref().and_then(|tunnel| tunnel.access.clone()),
        };
        state.code = Some(Code { text: code, expires_at });
        Ok(Pairing { link: link.to_string(), expires_at })
    }

    pub(crate) fn remove(&self, device: &str) -> Result<(), String> {
        let saved = {
            let mut state = self.lock();
            state.config.devices.retain(|known| known.key != device);
            if let Some(key) = parse_key(device) {
                state.sessions.remove(&key);
            }
            self.save(&state)
        };
        self.show();
        saved
    }

    fn listen(&self) {
        let mut state = self.lock();
        if !state.config.on || state.listener.is_some() {
            return;
        }
        let port = state.config.port;
        let remote = self.clone();
        state.listener = Some(self.inner.runtime.spawn(async move { remote.serve(port).await }).abort_handle());
    }

    async fn serve(&self, port: u16) {
        let listener = loop {
            match TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).await {
                Ok(listener) => break listener,
                Err(error) => {
                    self.problem(Some(format!("Remote access could not open port {port}: {error}")));
                    tokio::time::sleep(REBIND).await;
                }
            }
        };
        self.problem(None);
        let mut knocks: VecDeque<AbortHandle> = VecDeque::with_capacity(KNOCKS);
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                tokio::time::sleep(REBIND).await;
                continue;
            };
            knocks.retain(|knock| !knock.is_finished());
            if knocks.len() >= KNOCKS {
                if let Some(oldest) = knocks.pop_front() {
                    oldest.abort();
                }
            }
            let remote = self.clone();
            knocks.push_back(self.inner.runtime.spawn(async move { remote.greet(stream).await }).abort_handle());
        }
    }

    fn problem(&self, error: Option<String>) {
        let changed = {
            let mut state = self.lock();
            let changed = state.error != error;
            state.error = error;
            changed
        };
        if changed {
            self.show();
        }
    }

    async fn greet(&self, stream: TcpStream) {
        let Ok(knock) = accept(stream, &self.inner.identity).await else { return };
        match self.admit(&knock.hello, knock.key) {
            Ok(greeting) => self.attach(knock, &greeting).await,
            Err(reason) => {
                if let Ok((mut outgoing, _)) = knock.answer(&Greeting::Refused { reason }).await {
                    outgoing.close().await;
                }
            }
        }
    }

    fn admit(&self, hello: &Hello, key: Key) -> Result<Greeting, Refusal> {
        match hello.protocol {
            PROTOCOL => {}
            older if older < PROTOCOL => return Err(Refusal::OldApp),
            _ => return Err(Refusal::OldHost),
        }
        let now = now_ms();
        let id = key_text(&key);
        let mut state = self.lock();
        if !state.config.on {
            return Err(Refusal::UnknownDevice);
        }
        let paired = state.config.devices.iter().any(|known| known.key == id);
        let code = state.code.as_ref().filter(|code| code.expires_at > now).map(|code| code.text.as_str());
        let by_code = hello.code.is_some() && hello.code.as_deref() == code;
        if by_code {
            state.code = None;
        } else if !paired {
            return Err(if hello.code.is_some() { Refusal::WrongCode } else { Refusal::UnknownDevice });
        }
        state.config.devices.retain(|known| known.key != id);
        state.config.devices.push(Known {
            key: id,
            name: hello.device.name.clone(),
            platform: hello.device.platform,
            last_seen: Some(now),
        });
        if self.save(&state).is_err() && !paired {
            return Err(Refusal::UnknownDevice);
        }
        let routes = Self::routes(&state);
        Ok(Greeting::Welcome { name: self.inner.name.clone(), version: crate::VERSION.to_owned(), routes })
    }

    async fn attach(&self, knock: Knock, greeting: &Greeting) {
        let (key, rows) = (knock.key, knock.hello.rows);
        let Ok((outgoing, mut incoming)) = knock.answer(greeting).await else { return };
        let Ok(Ok(Some(Up::Ping))) = tokio::time::timeout(PROOF, incoming.receive()).await else { return };
        let attach = Attach { outgoing, incoming, rows };
        let mut state = self.lock();
        let still_paired = state.config.devices.iter().any(|known| parse_key(&known.key) == Some(key));
        if !state.config.on || !still_paired {
            return;
        }
        let sessions = state.sessions.entry(key).or_insert_with(|| {
            let (attaches, waiting) = mpsc::unbounded_channel();
            let ledger = self.inner.path.with_file_name(format!("remote-{}.json", key_text(&key)));
            let session = Session::new(self.inner.desk.clone(), ledger);
            let remote = self.clone();
            self.inner.runtime.spawn(session.run(waiting, move |connected| remote.presence(key, connected)));
            attaches
        });
        sessions.send(attach).ok();
    }

    fn presence(&self, key: Key, connected: bool) {
        {
            let mut state = self.lock();
            if connected {
                *state.connected.entry(key).or_default() += 1;
            } else if let Some(count) = state.connected.get_mut(&key) {
                *count -= 1;
                if *count == 0 {
                    state.connected.remove(&key);
                }
            }
            let id = key_text(&key);
            if let Some(known) = state.config.devices.iter_mut().find(|known| known.key == id) {
                known.last_seen = Some(now_ms());
            }
        }
        self.show();
    }
}
