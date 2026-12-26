use napi::bindgen_prelude::{Buffer, Error, Result, Status};
use napi_derive::napi;

// napi-rs owns conversion into Rust String. Returned objects/strings are fresh JS values.
#[napi(object)]
pub struct TaggedReply {
    pub tag: String,
    pub value: String,
}

#[napi]
pub fn classify(input: String) -> TaggedReply {
    if input.trim().is_empty() {
        TaggedReply {
            tag: "failure".into(),
            value: "empty input".into(),
        }
    } else {
        TaggedReply {
            tag: "success".into(),
            value: input.to_uppercase(),
        }
    }
}

#[napi]
pub fn copied_bytes(input: Buffer) -> Buffer {
    // Never retain borrowed JS memory: the output explicitly owns a copy.
    input.to_vec().into()
}

#[napi]
pub async fn later(input: String) -> Result<String> {
    if input == "reject" {
        Err(Error::new(Status::InvalidArg, "requested rejection"))
    } else {
        Ok(input.to_uppercase())
    }
}

#[napi]
pub fn increment(value: u32) -> u32 {
    value.wrapping_add(1)
}
