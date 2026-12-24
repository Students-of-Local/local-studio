use serde::{Deserialize, Deserializer};

use crate::session::Loose;

#[derive(Default)]
pub(super) struct Lax<T>(pub(super) T);

impl<'de, T: Deserialize<'de> + Default> Deserialize<'de> for Lax<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self(Loose::<T>::deserialize(deserializer)?.into_value().unwrap_or_default()))
    }
}
