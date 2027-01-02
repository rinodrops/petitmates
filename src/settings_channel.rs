//! Newline-delimited JSON on private pipes inherited by a single helper.
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, Read, Write};

pub const SESSION: &str = "PETITMATES_SETTINGS_SESSION";
const LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
pub struct Request {
    pub session: String,
    pub id: u64,
    pub base: String,
    pub draft: String,
}

#[derive(Serialize, Deserialize)]
pub struct Response {
    pub session: String,
    pub id: u64,
    pub result: Result<String, String>,
    #[serde(default)]
    pub pending: bool,
}

pub fn send(out: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    let json = serde_json::to_vec(message)?;
    if json.len() as u64 >= LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    out.write_all(&json)?;
    out.write_all(b"\n")?;
    out.flush()
}

pub fn read<T: serde::de::DeserializeOwned>(input: &mut impl BufRead) -> io::Result<T> {
    let mut line = Vec::new();
    input.take(LIMIT).read_until(b'\n', &mut line)?;
    if !line.ends_with(b"\n") {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(serde_json::from_slice(&line)?)
}
