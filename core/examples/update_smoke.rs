use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{bail, ensure, Context};
use local_studio_core::{
    AppUpdate, Item, ItemKind, ReleaseSigner, ReleaseSource, StudioConfig, ThreadRow, ThreadStatus, ToolState, Update,
    WorktreeChoice, VERSION,
};
use serde::Deserialize;
use sigstore_verify::bundle::{BundleV03, VerificationMaterialV03};
use sigstore_verify::crypto::{sha256, KeyPair};
use sigstore_verify::types::{
    pae, CanonicalizedBody, DsseEnvelope, DsseSignature, KeyId, KindVersion, LogId, LogIndex, LogKeyId, PayloadBytes,
    PemContent, SignatureContent, TransparencyLogEntry,
};

mod support;

use support::scratch::{arguments, Scratch};
use support::session::Fold;
use support::{daemon, real_model, transcript};

type Session = support::session::Session<View>;

const NEXT: &str = "9.9.9";
const OLD: &str = "0.0.9";
const RUNNING_MARK: &str = "running release\n";
const NEXT_MARK: &str = "next release\n";
const STATEMENT: &str = "application/vnd.in-toto+json";
const MARK: &str = "update-ok";
const PROMPT: &str =
    "Use the bash tool to run exactly this command once: `sleep 45 && echo update-ok`. Then reply with only the word finished.";
const EUKHE_VERSION: &str = "0.10.106";
const EUKHE_WORKFLOW: &str = "https://github.com/gildrb/eukhe/.github/workflows/eukhe-release.yml@refs/heads/main";
const EUKHE_LIST: &[u8] = include_bytes!("update/eukhe-release.json");
const EUKHE_PROOF: &[u8] = include_bytes!("update/eukhe-release.sigstore.json");

#[derive(Default)]
struct View {
    threads: Vec<ThreadRow>,
    transcripts: HashMap<String, Vec<Item>>,
    update: Option<AppUpdate>,
}

impl View {
    fn status(&self, thread: &str) -> Option<ThreadStatus> {
        self.threads.iter().find(|row| row.id == thread).map(|row| row.status)
    }

    fn items(&self, thread: &str) -> &[Item] {
        self.transcripts.get(thread).map_or(&[], Vec::as_slice)
    }

    fn offers(&self, wanted: &str) -> bool {
        matches!(&self.update, Some(AppUpdate::Available { version }) if version == wanted)
    }
}

impl Fold for View {
    const STEP: Duration = Duration::from_secs(120);

    fn apply(&mut self, update: Update) -> anyhow::Result<()> {
        match update {
            Update::Threads { threads } => self.threads = threads,
            Update::Transcript { thread, op } => transcript::fold(self.transcripts.entry(thread).or_default(), op)?,
            Update::Release { state } => {
                println!("     update {state:?}");
                self.update = Some(state);
            }
            Update::RequestFailed { request, message } => println!("     request {request} failed: {message}"),
            _ => {}
        }
        Ok(())
    }
}

#[derive(Clone)]
struct Releases {
    url: String,
    files: Arc<Mutex<HashMap<String, Arc<[u8]>>>>,
}

impl Releases {
    fn serve() -> anyhow::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let releases = Self { url: format!("http://{}", listener.local_addr()?), files: Arc::default() };
        let serving = releases.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if let Err(error) = serving.answer(&stream) {
                    println!("     release stub: {error:#}");
                }
            }
        });
        Ok(releases)
    }

    fn answer(&self, mut stream: &TcpStream) -> anyhow::Result<()> {
        let mut reader = BufReader::new(stream);
        let mut first = String::new();
        reader.read_line(&mut first)?;
        let mut line = String::new();
        while reader.read_line(&mut line)? > 0 && !line.trim().is_empty() {
            line.clear();
        }
        let path = first.split_whitespace().nth(1).unwrap_or_default();
        let file = self.files.lock().unwrap_or_else(PoisonError::into_inner).get(path).map(Arc::clone);
        let (status, body) = file.map_or(("404 Not Found", Arc::default()), |body| ("200 OK", body));
        write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())?;
        stream.write_all(&body)?;
        Ok(stream.flush()?)
    }

    fn put(&self, path: String, body: impl Into<Arc<[u8]>>) {
        self.files.lock().unwrap_or_else(PoisonError::into_inner).insert(path, body.into());
    }

    fn publish(&self, line: &str, version: &str, list: &[u8], proof: &[u8]) {
        self.put(
            format!("/{line}/latest/download/release.json"),
            format!("{{\"version\":\"{version}\"}}").into_bytes(),
        );
        self.put(format!("/{line}/download/v{version}/release.json"), list);
        self.put(format!("/{line}/download/v{version}/release.sigstore.json"), proof);
    }

    fn list(&self, version: &str, archive: &[u8]) -> String {
        format!(
            r#"{{"version":"{version}","assets":{{"linux-x64":{{"url":"{}/archive","sha256":"{}"}}}}}}"#,
            self.url,
            sha256(archive)
        )
    }
}

fn signed(key: &KeyPair, list: &str) -> anyhow::Result<Vec<u8>> {
    let payload = format!(
        r#"{{"_type":"https://in-toto.io/Statement/v1","predicateType":"https://slsa.dev/provenance/v1","predicate":{{}},"subject":[{{"name":"release.json","digest":{{"sha256":"{}"}}}}]}}"#,
        sha256(list.as_bytes())
    );
    let signature = key.sign(&pae(STATEMENT, payload.as_bytes()))?;
    let verifier = serde_json::to_string(&PemContent::new(key.public_key_der()?.to_pem().into_bytes()))?;
    let body = format!(
        r#"{{"spec":{{"envelopeHash":{{"algorithm":"sha256","value":"unused"}},"payloadHash":{{"algorithm":"sha256","value":"{}"}},"signatures":[{{"signature":"{}","verifier":{verifier}}}]}}}}"#,
        sha256(payload.as_bytes()),
        signature.to_base64()
    );
    let entry = TransparencyLogEntry::new(
        LogIndex::new(0)?,
        LogId::new(LogKeyId::from_bytes(&[0; 32])),
        KindVersion::DsseV001,
        CanonicalizedBody::new(body.into_bytes()),
    );
    let envelope = DsseEnvelope::new(
        STATEMENT,
        PayloadBytes::new(payload.into_bytes()),
        DsseSignature::new(signature, KeyId::default()),
    );
    let material = VerificationMaterialV03::PublicKey { hint: "update-smoke".to_owned() };
    let bundle = BundleV03::new(material, SignatureContent::DsseEnvelope(envelope)).with_tlog_entry(entry);
    Ok(serde_json::to_vec(&bundle.into_bundle())?)
}

struct Install {
    apps: PathBuf,
    folder: PathBuf,
}

impl Install {
    fn lay(apps: PathBuf, mark: &str, eukhe: &Path) -> anyhow::Result<Self> {
        let folder = apps.join("local-studio");
        let bundle = folder.join("bundle");
        std::fs::create_dir_all(&bundle)?;
        std::fs::write(folder.join("local-studio"), mark)?;
        std::fs::write(bundle.join("local-studio"), mark)?;
        let release = eukhe.parent().context("the eukhe binary has no folder")?;
        run(Command::new("cp").arg("-a").arg(release.join(".")).arg(&bundle))?;
        Ok(Self { apps, folder })
    }

    fn pack(&self, archive: &Path) -> anyhow::Result<Vec<u8>> {
        let mut tar = Command::new("tar");
        tar.args(["--use-compress-program", "gzip -1", "-cf"])
            .arg(archive)
            .arg("-C")
            .arg(&self.apps)
            .arg("local-studio");
        run(&mut tar)?;
        Ok(std::fs::read(archive)?)
    }

    fn eukhe(&self) -> PathBuf {
        self.folder.join("bundle/eukhe")
    }

    fn holds(&self, mark: &str) -> anyhow::Result<bool> {
        Ok(std::fs::read_to_string(self.folder.join("local-studio"))? == mark)
    }

    fn left(&self) -> anyhow::Result<Vec<PathBuf>> {
        let mut left = Vec::new();
        for entry in std::fs::read_dir(&self.apps)? {
            let path = entry?.path();
            if path != self.folder {
                left.push(path);
            }
        }
        Ok(left)
    }
}

fn run(command: &mut Command) -> anyhow::Result<()> {
    let status = command.status().with_context(|| format!("run {command:?}"))?;
    ensure!(status.success(), "{command:?} ended with {status}");
    Ok(())
}

#[derive(Deserialize)]
struct Hello {
    runtime: Runtime,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Runtime {
    executable_path: PathBuf,
}

fn engine(socket: &Path) -> anyhow::Result<PathBuf> {
    daemon::on_daemon(socket, async |client| Ok(Hello::deserialize(client.hello())?.runtime.executable_path))
}

fn outcome(session: &mut Session, step: &str, version: &str) -> anyhow::Result<AppUpdate> {
    session.studio.check_for_update();
    session.pump(&format!("{step}: version {version} is offered"), |view| view.offers(version))?;
    session.studio.install_update();
    session.take(step, View::STEP, |session| {
        session.view.update.take_if(|state| matches!(state, AppUpdate::Failed { .. } | AppUpdate::Installed { .. }))
    })
}

fn refused(session: &mut Session, step: &str, version: &str, why: &str, install: &Install) -> anyhow::Result<()> {
    match outcome(session, step, version)? {
        AppUpdate::Failed { message, .. } => ensure!(message.contains(why), "{step}: refused for another reason"),
        state => bail!("{step}: the update was not refused: {state:?}"),
    }
    ensure!(install.holds(RUNNING_MARK)?, "{step}: the refused release changed the app folder");
    let left = install.left()?;
    ensure!(left.is_empty(), "{step}: the refused release left {left:?}");
    Ok(())
}

fn answered(items: &[Item]) -> bool {
    let ran = items.iter().position(
        |item| matches!(&item.kind, ItemKind::Tool { state: ToolState::Succeeded, output, .. } if output.contains(MARK)),
    );
    ran.is_some_and(|tool| items.iter().skip(tool + 1).any(transcript::answered))
}

fn real_signature(config: &StudioConfig, releases: &Releases, install: &Install) -> anyhow::Result<()> {
    releases.publish("eukhe", EUKHE_VERSION, EUKHE_LIST, EUKHE_PROOF);
    let url = format!("{}/eukhe", releases.url);
    for (signer, step, why) in [
        (
            ReleaseSigner::Workflow { identity: EUKHE_WORKFLOW.to_owned() },
            "a list GitHub attested for the named workflow passes the signature check",
            "The release list cannot be read",
        ),
        (
            ReleaseSource::default().signer,
            "a list GitHub attested for another workflow is refused",
            "not signed by Local Studio",
        ),
    ] {
        Session::run(config.clone(), View::default(), |session| {
            session.studio.follow_releases(install.folder.clone(), ReleaseSource { url: url.clone(), signer });
            refused(session, step, EUKHE_VERSION, why, install)
        })?;
    }
    Ok(())
}

fn update_mid_turn(
    session: &mut Session,
    releases: &Releases,
    install: &Install,
    archive: Vec<u8>,
    work: &Path,
) -> anyhow::Result<String> {
    let (key, stranger) = (KeyPair::generate_ecdsa_p256()?, KeyPair::generate_ecdsa_p256()?);
    let signer = ReleaseSigner::Key { pem: key.public_key_der()?.to_pem() };
    releases.publish("app", VERSION, b"", b"");
    session
        .studio
        .follow_releases(install.folder.clone(), ReleaseSource { url: format!("{}/app", releases.url), signer });
    session.pump("the running version is the newest", |view| view.update == Some(AppUpdate::Current))?;

    let list = releases.list(NEXT, &archive);
    let proof = signed(&key, &list)?;
    releases.put("/archive".to_owned(), b"not the archive the list names".as_slice());
    releases.publish("app", NEXT, list.as_bytes(), &signed(&stranger, &list)?);
    refused(session, "a list signed by a stranger is refused", NEXT, "not signed by Local Studio", install)?;
    let old = releases.list(OLD, &archive);
    releases.publish("app", NEXT, old.as_bytes(), &signed(&key, &old)?);
    refused(session, "an old signed list offered as new is refused", NEXT, "The release says it is version", install)?;
    releases.publish("app", NEXT, list.as_bytes(), &proof);
    refused(session, "a changed download is refused", NEXT, "does not match its release", install)?;

    releases.put("/archive".to_owned(), archive);
    let project = session.add_project(work)?;
    let thread = session.start("draft-update", &project, PROMPT, real_model::thread_settings(WorktreeChoice::Local))?;
    session.pump("thread working", |view| view.status(&thread) == Some(ThreadStatus::Working))?;
    match outcome(session, "the signed release is installed", NEXT)? {
        AppUpdate::Installed { version } => ensure!(version == NEXT, "version {version} was installed"),
        state => bail!("the signed release was not installed: {state:?}"),
    }
    ensure!(
        session.view.status(&thread) == Some(ThreadStatus::Working) && !answered(session.view.items(&thread)),
        "precondition, not the app: the turn ended before the update was installed"
    );
    ensure!(install.holds(NEXT_MARK)?, "the app folder does not hold the new release");
    println!("ok   the app folder holds the new release while the turn is still running");
    Ok(thread)
}

fn drive(scratch: &Scratch, releases: &Releases, install: &Install, archive: Vec<u8>) -> anyhow::Result<()> {
    let config = scratch.config();
    real_signature(&config, releases, install)?;
    let thread = Session::run(config.clone(), View::default(), |session| {
        update_mid_turn(session, releases, install, archive, &scratch.work)
    })?;
    let left = install.left()?;
    let [old] = left.as_slice() else { bail!("the update left {left:?}, not the one old release") };
    let running = engine(&scratch.socket).context("the Eukhe daemon stopped when the app was updated")?;
    ensure!(running.starts_with(old), "the running daemon is {}, not the old release's", running.display());
    println!("ok   the running turn's daemon goes on from the old release");
    Session::run(config, View::default(), |session| {
        session.studio.select_thread(Some(thread.clone()));
        session.pump("the updated app shows the turn that ran through the update, with its answer", |view| {
            answered(view.items(&thread))
                && view.status(&thread).is_some_and(|status| !matches!(status, ThreadStatus::Working))
        })?;
        let prompts = session.view.items(&thread).iter().filter(|item| matches!(item.kind, ItemKind::User { .. }));
        ensure!(prompts.count() == 1, "the updated app replayed the prompt");
        ensure!(old.is_dir(), "the old release was removed while its daemon was running");
        session.studio.follow_releases(
            install.folder.clone(),
            ReleaseSource { url: format!("{}/app", releases.url), signer: ReleaseSource::default().signer },
        );
        session.studio.restart_daemon(false);
        session.take("the old release is removed once no daemon runs from it", View::STEP, |_| {
            (!old.exists()).then_some(())
        })?;
        real_model::check_usage(&session.usage()?)
    })?;
    let running = engine(&scratch.socket)?;
    ensure!(running == install.eukhe().canonicalize()?, "the restarted daemon is {}", running.display());
    println!("ok   the restarted daemon runs from the new release");
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let [eukhe, root] = arguments("usage: update_smoke <release eukhe> <scratch dir>")?;
    let next = Install::lay(root.join("next"), NEXT_MARK, &eukhe)?;
    let archive = next.pack(&root.join("next.tar.gz"))?;
    let install = Install::lay(root.join("apps"), RUNNING_MARK, &eukhe)?;
    let scratch = Scratch::open(&install.eukhe(), &root)?;
    let _credentials = real_model::install(&scratch.agent)?;
    let outcome = Releases::serve().and_then(|releases| drive(&scratch, &releases, &install, archive));
    scratch.finish(outcome)?;
    println!("PASS update smoke");
    Ok(())
}
