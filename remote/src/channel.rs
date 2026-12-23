use std::fmt;
use std::io::{Read, Write};
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::Serialize;
use snow::{Builder, HandshakeState, StatelessTransportState};

use crate::wire::{Greeting, Hello};

const PATTERN: &str = "Noise_IK_25519_ChaChaPoly_BLAKE2s";
const PROLOGUE: &[u8] = b"local-studio remote 1";
pub(crate) const MESSAGE: usize = 65_535;
const TAG: usize = 16;
const PART: usize = 16 * 1024;
const COMPRESS_FROM: usize = 512;
const LARGEST: usize = 64 * 1024 * 1024;

#[derive(Debug)]
pub enum ChannelError {
    Noise(snow::Error),
    Encode(rmp_serde::encode::Error),
    Decode(rmp_serde::decode::Error),
    Io(std::io::Error),
    Truncated,
    TooLarge,
    NoPeerKey,
}

impl fmt::Display for ChannelError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Noise(error) => write!(formatter, "the encrypted link was refused: {error}"),
            Self::Encode(error) => write!(formatter, "could not write a message: {error}"),
            Self::Decode(error) => write!(formatter, "could not read a message: {error}"),
            Self::Io(error) => write!(formatter, "could not unpack a message: {error}"),
            Self::Truncated => formatter.write_str("a message arrived cut short"),
            Self::TooLarge => formatter.write_str("a message is larger than 64 MB"),
            Self::NoPeerKey => formatter.write_str("the other side sent no key"),
        }
    }
}

impl std::error::Error for ChannelError {}

impl From<snow::Error> for ChannelError {
    fn from(error: snow::Error) -> Self {
        Self::Noise(error)
    }
}

impl From<std::io::Error> for ChannelError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

pub type Key = [u8; 32];

#[derive(Clone, PartialEq, Eq)]
pub struct Identity {
    pub secret: Key,
    pub public: Key,
}

impl fmt::Debug for Identity {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Identity").field("public", &self.public).finish_non_exhaustive()
    }
}

impl Identity {
    pub fn generate() -> Result<Self, ChannelError> {
        let pair = Builder::new(PATTERN.parse()?).generate_keypair()?;
        let key = |bytes: Vec<u8>| Key::try_from(bytes).ok().ok_or(ChannelError::Truncated);
        Ok(Self { secret: key(pair.private)?, public: key(pair.public)? })
    }

    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        [self.secret, self.public].concat()
    }

    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (secret, public) = bytes.split_at_checked(32)?;
        Some(Self { secret: secret.try_into().ok()?, public: public.try_into().ok()? })
    }
}

fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, ChannelError> {
    rmp_serde::to_vec_named(value).map_err(ChannelError::Encode)
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, ChannelError> {
    rmp_serde::from_slice(bytes).map_err(ChannelError::Decode)
}

pub(crate) struct Dial(HandshakeState);

impl Dial {
    pub(crate) fn new(identity: &Identity, host: &Key, hello: &Hello) -> Result<(Self, Vec<u8>), ChannelError> {
        let mut state = Builder::new(PATTERN.parse()?)
            .prologue(PROLOGUE)?
            .local_private_key(&identity.secret)?
            .remote_public_key(host)?
            .build_initiator()?;
        let mut message = vec![0; MESSAGE];
        let length = state.write_message(&encode(hello)?, &mut message)?;
        message.truncate(length);
        Ok((Self(state), message))
    }

    pub(crate) fn finish(mut self, answer: &[u8]) -> Result<(Greeting, Sealer, Opener), ChannelError> {
        let mut payload = vec![0; MESSAGE];
        let length = self.0.read_message(answer, &mut payload)?;
        payload.truncate(length);
        let (sealer, opener) = split(self.0)?;
        Ok((decode(&payload)?, sealer, opener))
    }
}

pub(crate) struct Greeted(HandshakeState);

impl Greeted {
    pub(crate) fn read(identity: &Identity, message: &[u8]) -> Result<(Self, Hello, Key), ChannelError> {
        let mut state = Builder::new(PATTERN.parse()?)
            .prologue(PROLOGUE)?
            .local_private_key(&identity.secret)?
            .build_responder()?;
        let mut payload = vec![0; MESSAGE];
        let length = state.read_message(message, &mut payload)?;
        payload.truncate(length);
        let peer = state.get_remote_static().and_then(|key| Key::try_from(key).ok()).ok_or(ChannelError::NoPeerKey)?;
        Ok((Self(state), decode(&payload)?, peer))
    }

    pub(crate) fn answer(mut self, greeting: &Greeting) -> Result<(Vec<u8>, Sealer, Opener), ChannelError> {
        let mut message = vec![0; MESSAGE];
        let length = self.0.write_message(&encode(greeting)?, &mut message)?;
        message.truncate(length);
        let (sealer, opener) = split(self.0)?;
        Ok((message, sealer, opener))
    }
}

fn split(state: HandshakeState) -> Result<(Sealer, Opener), ChannelError> {
    let noise = Arc::new(state.into_stateless_transport_mode()?);
    Ok((Sealer { noise: Arc::clone(&noise), nonce: 0 }, Opener { noise, nonce: 0, plain: Vec::new() }))
}

pub(crate) struct Sealer {
    noise: Arc<StatelessTransportState>,
    nonce: u64,
}

impl Sealer {
    pub(crate) fn seal<T: Serialize>(&mut self, value: &T) -> Result<Vec<Vec<u8>>, ChannelError> {
        let encoded = encode(value)?;
        let plain = if encoded.len() < COMPRESS_FROM {
            [&[0], encoded.as_slice()].concat()
        } else {
            let mut packed = flate2::write::DeflateEncoder::new(vec![1], flate2::Compression::fast());
            packed.write_all(&encoded)?;
            packed.finish()?
        };
        let parts = plain.chunks(PART);
        (0..parts.len())
            .rev()
            .zip(parts)
            .map(|(left, chunk)| {
                let part = [&[u8::from(left > 0)], chunk].concat();
                let mut sealed = vec![0; part.len() + TAG];
                let length = self.noise.write_message(self.nonce, &part, &mut sealed)?;
                self.nonce += 1;
                sealed.truncate(length);
                Ok(sealed)
            })
            .collect()
    }
}

pub(crate) struct Opener {
    noise: Arc<StatelessTransportState>,
    nonce: u64,
    plain: Vec<u8>,
}

impl Opener {
    pub(crate) fn open<T: DeserializeOwned>(&mut self, sealed: &[u8]) -> Result<Option<T>, ChannelError> {
        let mut part = vec![0; sealed.len()];
        let length = self.noise.read_message(self.nonce, sealed, &mut part)?;
        self.nonce += 1;
        part.truncate(length);
        let (more, chunk) = part.split_first().ok_or(ChannelError::Truncated)?;
        if self.plain.len() + chunk.len() > LARGEST {
            return Err(ChannelError::TooLarge);
        }
        self.plain.extend_from_slice(chunk);
        if *more != 0 {
            return Ok(None);
        }
        let plain = std::mem::take(&mut self.plain);
        match plain.split_first() {
            Some((0, encoded)) => decode(encoded).map(Some),
            Some((_, packed)) => {
                let limit = u64::try_from(LARGEST).unwrap_or(u64::MAX);
                let mut encoded = Vec::with_capacity(packed.len() * 4);
                flate2::read::DeflateDecoder::new(packed).take(limit + 1).read_to_end(&mut encoded)?;
                if encoded.len() > LARGEST {
                    return Err(ChannelError::TooLarge);
                }
                decode(&encoded).map(Some)
            }
            None => Err(ChannelError::Truncated),
        }
    }
}
