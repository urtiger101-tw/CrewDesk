//! Stream the initial tag before allocating its payload, preserving the legacy ceiling.
use super::Command;
use serde::Deserialize;
use serde::de::{DeserializeSeed, EnumAccess, VariantAccess, Visitor};
use std::io::{self, Read};

pub(crate) fn read_hello(reader: &mut dyn Read) -> io::Result<Command> {
    let mut header = [0; 4];
    reader.read_exact(&mut header)?;
    let len = u32::from_le_bytes(header);
    if len > 64 * 1024 * 1024 {
        return Err(io::Error::other("message too large"));
    }
    let mut deserializer = serde_json::Deserializer::from_reader(reader.take(u64::from(len)));
    let command = HelloSeed(len)
        .deserialize(&mut deserializer)
        .map_err(io::Error::other)?;
    deserializer.end().map_err(io::Error::other)?;
    Ok(command)
}

struct HelloSeed(u32);
impl<'de> DeserializeSeed<'de> for HelloSeed {
    type Value = Command;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Command, D::Error> {
        d.deserialize_enum("ClientMsg", &["Hello"], self)
    }
}
impl<'de> Visitor<'de> for HelloSeed {
    type Value = Command;
    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a Hello command")
    }
    fn visit_enum<A: EnumAccess<'de>>(self, access: A) -> Result<Command, A::Error> {
        let (tag, variant) = access.variant::<String>()?;
        if tag != "Hello" {
            return Err(serde::de::Error::custom("expected Hello"));
        }
        variant.newtype_variant_seed(CommandSeed(self.0))
    }
}

struct CommandSeed(u32);
impl<'de> DeserializeSeed<'de> for CommandSeed {
    type Value = Command;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Command, D::Error> {
        d.deserialize_enum("Command", &[], self)
    }
}
impl<'de> Visitor<'de> for CommandSeed {
    type Value = Command;
    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a command tag")
    }
    fn visit_enum<A: EnumAccess<'de>>(self, access: A) -> Result<Command, A::Error> {
        let (tag, variant) = access.variant::<String>()?;
        if tag == "AttachGrid" && self.0 > crate::desktop_protocol::MAX_FRAME_BYTES {
            return Err(serde::de::Error::custom(
                "GUI frame exceeds its byte ceiling",
            ));
        }
        Command::deserialize(serde::de::value::EnumAccessDeserializer::new(Replay {
            tag,
            variant,
        }))
    }
}

struct Replay<V> {
    tag: String,
    variant: V,
}
impl<'de, V: VariantAccess<'de>> EnumAccess<'de> for Replay<V> {
    type Error = V::Error;
    type Variant = V;
    fn variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<(S::Value, V), V::Error> {
        let tag = seed.deserialize(serde::de::value::StringDeserializer::<V::Error>::new(
            self.tag,
        ))?;
        Ok((tag, self.variant))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oversized_grid_hello_rejects_before_reading_its_missing_payload() {
        let mut bytes = (crate::desktop_protocol::MAX_FRAME_BYTES + 1)
            .to_le_bytes()
            .to_vec();
        bytes.extend_from_slice(br#"{"Hello":{"AttachGrid":"#);
        let error = read_hello(&mut bytes.as_slice()).unwrap_err();
        assert!(error.to_string().contains("GUI frame exceeds"));
    }

    #[test]
    fn legacy_large_payload_and_unit_commands_keep_their_wire_format() {
        let request = crate::api::Request::PaneSendText {
            pane: 1,
            text: "x".repeat(crate::desktop_protocol::MAX_FRAME_BYTES as usize + 1),
        };
        let mut bytes = Vec::new();
        super::super::write_msg(
            &mut bytes,
            &super::super::ClientMsg::Hello(Command::Api(request)),
        )
        .unwrap();
        assert!(matches!(
            read_hello(&mut bytes.as_slice()).unwrap(),
            Command::Api(_)
        ));
        bytes.clear();
        super::super::write_msg(&mut bytes, &super::super::ClientMsg::Hello(Command::List))
            .unwrap();
        assert!(matches!(
            read_hello(&mut bytes.as_slice()).unwrap(),
            Command::List
        ));
    }
}
