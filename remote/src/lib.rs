mod channel;
mod disk;
mod link;
mod phone;
mod socket;
pub mod wire;

pub use channel::{ChannelError, Identity, Key};
pub use link::{key_text, parse_key, read_link, route, Access, LinkError, Offer, PairingLink};
pub use phone::{
    new_identity, Change, HostView, InboxGroup, InboxRow, InboxSection, LinkState, Outbound, Phone, PhoneError, Reach,
    Shown, Waker,
};
pub use socket::{accept, dial, Incoming, Knock, Outgoing, SocketError};

#[cfg(feature = "ffi")]
uniffi::setup_scaffolding!("local_studio_remote");
