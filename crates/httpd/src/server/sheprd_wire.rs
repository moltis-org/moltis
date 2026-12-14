//! Private daemon-to-helper protocol. build_host.py includes this source in
//! the standalone helper so both ends use the same field names and lengths.
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Serve {
    pub port: std::num::NonZeroU16,
    pub peer: [u8; 32],
    #[serde(serialize_with = "write_dial", deserialize_with = "read_dial")]
    pub dial: [u8; 33],
}

// Serde's fixed-size array implementations stop at 32 elements.
fn write_dial<S: Serializer>(dial: &[u8; 33], serializer: S) -> Result<S::Ok, S::Error> {
    dial.as_slice().serialize(serializer)
}

fn read_dial<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u8; 33], D::Error> {
    Vec::<u8>::deserialize(deserializer)?
        .try_into()
        .map_err(|_| serde::de::Error::custom("expected a 33-byte dial key"))
}
