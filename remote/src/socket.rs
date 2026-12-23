use std::fmt;
use std::future::Future;
use std::sync::Once;
use std::time::Duration;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use serde::de::DeserializeOwned;
use serde::Serialize;
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{self, Bytes, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use crate::channel::{ChannelError, Dial, Greeted, Identity, Key, Opener, Sealer, MESSAGE};
use crate::link::Access;
use crate::wire::{Greeting, Hello};

const HANDSHAKE: Duration = Duration::from_secs(10);
const WRITE: Duration = Duration::from_secs(20);

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug)]
pub enum SocketError {
    Socket(Box<tungstenite::Error>),
    Channel(ChannelError),
    Timeout,
    Closed,
    BadAccess,
}

impl fmt::Display for SocketError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Socket(error) => write!(formatter, "{error}"),
            Self::Channel(error) => write!(formatter, "{error}"),
            Self::Timeout => formatter.write_str("no answer in time"),
            Self::Closed => formatter.write_str("the connection closed"),
            Self::BadAccess => formatter.write_str("the Cloudflare Access token has characters a header cannot carry"),
        }
    }
}

impl std::error::Error for SocketError {}

impl From<tungstenite::Error> for SocketError {
    fn from(error: tungstenite::Error) -> Self {
        Self::Socket(Box::new(error))
    }
}

impl From<ChannelError> for SocketError {
    fn from(error: ChannelError) -> Self {
        Self::Channel(error)
    }
}

pub struct Outgoing {
    sink: SplitSink<Socket, Message>,
    sealer: Sealer,
}

impl Outgoing {
    pub async fn send<T: Serialize + Sync>(&mut self, value: &T) -> Result<(), SocketError> {
        for part in self.sealer.seal(value)? {
            in_time(WRITE, self.sink.send(Message::Binary(part.into()))).await??;
        }
        Ok(())
    }

    pub async fn close(&mut self) {
        timeout(Duration::from_secs(1), self.sink.close()).await.ok();
    }
}

pub struct Incoming {
    stream: SplitStream<Socket>,
    opener: Opener,
}

impl Incoming {
    pub async fn receive<T: DeserializeOwned>(&mut self) -> Result<Option<T>, SocketError> {
        let bytes = binary(&mut self.stream).await?;
        Ok(self.opener.open(&bytes)?)
    }
}

async fn in_time<T>(limit: Duration, work: impl Future<Output = T>) -> Result<T, SocketError> {
    timeout(limit, Box::pin(work)).await.ok().ok_or(SocketError::Timeout)
}

async fn binary<S>(stream: &mut S) -> Result<Bytes, SocketError>
where
    S: StreamExt<Item = Result<Message, tungstenite::Error>> + Unpin,
{
    while let Some(message) = stream.next().await {
        match message? {
            Message::Binary(bytes) => return Ok(bytes),
            Message::Close(_) => return Err(SocketError::Closed),
            Message::Text(_) | Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
        }
    }
    Err(SocketError::Closed)
}

fn config() -> WebSocketConfig {
    WebSocketConfig::default().max_message_size(Some(MESSAGE)).max_frame_size(Some(MESSAGE))
}

fn link(socket: Socket, sealer: Sealer, opener: Opener) -> (Outgoing, Incoming) {
    let (sink, stream) = socket.split();
    (Outgoing { sink, sealer }, Incoming { stream, opener })
}

pub async fn dial(
    route: &str,
    access: Option<&Access>,
    identity: &Identity,
    host: &Key,
    hello: &Hello,
) -> Result<(Greeting, Outgoing, Incoming), SocketError> {
    static PROVIDER: Once = Once::new();
    PROVIDER.call_once(|| {
        rustls::crypto::ring::default_provider().install_default().ok();
    });
    let mut request = route.into_client_request()?;
    if let Some(access) = access {
        for (name, value) in [("cf-access-client-id", &access.id), ("cf-access-client-secret", &access.secret)] {
            let value = HeaderValue::from_str(value).ok().ok_or(SocketError::BadAccess)?;
            request.headers_mut().insert(name, value);
        }
    }
    in_time(HANDSHAKE, async {
        let (mut socket, _) = tokio_tungstenite::connect_async_with_config(request, Some(config()), true).await?;
        let (dial, message) = Dial::new(identity, host, hello)?;
        socket.send(Message::Binary(message.into())).await?;
        let (greeting, sealer, opener) = dial.finish(&binary(&mut socket).await?)?;
        let (outgoing, incoming) = link(socket, sealer, opener);
        Ok((greeting, outgoing, incoming))
    })
    .await?
}

pub struct Knock {
    pub hello: Hello,
    pub key: Key,
    socket: Socket,
    greeted: Greeted,
}

pub async fn accept(stream: TcpStream, identity: &Identity) -> Result<Knock, SocketError> {
    stream.set_nodelay(true).map_err(|error| SocketError::from(tungstenite::Error::Io(error)))?;
    in_time(HANDSHAKE, async {
        let stream = MaybeTlsStream::Plain(stream);
        let mut socket = tokio_tungstenite::accept_async_with_config(stream, Some(config())).await?;
        let (greeted, hello, key) = Greeted::read(identity, &binary(&mut socket).await?)?;
        Ok(Knock { hello, key, socket, greeted })
    })
    .await?
}

impl Knock {
    pub async fn answer(self, greeting: &Greeting) -> Result<(Outgoing, Incoming), SocketError> {
        let Self { mut socket, greeted, .. } = self;
        let (message, sealer, opener) = greeted.answer(greeting)?;
        in_time(WRITE, socket.send(Message::Binary(message.into()))).await??;
        Ok(link(socket, sealer, opener))
    }
}
