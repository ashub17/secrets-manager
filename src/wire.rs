//! What the app and the browser helper agree on: where the app listens, and
//! Chrome's message format, a 32-bit length followed by that many bytes of JSON.

use std::io::{self, Read, Write};

use zeroize::Zeroizing;

/// More than any request or reply needs, and as much as Chrome accepts.
const MAX_LEN: u32 = 1024 * 1024;

/// Each Windows user has their own pipe.
pub fn pipe_name() -> String {
    let user = std::env::var("USERNAME").unwrap_or_default();
    format!(r"\\.\pipe\secrets-manager-{user}")
}

pub fn read_message(from: &mut impl Read) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut len = [0; 4];
    from.read_exact(&mut len)?;
    let len = u32::from_ne_bytes(len);
    if len > MAX_LEN {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut message = Zeroizing::new(vec![0; len as usize]);
    from.read_exact(&mut message)?;
    Ok(message)
}

pub fn write_message(to: &mut impl Write, message: &[u8]) -> io::Result<()> {
    let len = u32::try_from(message.len()).ok().filter(|n| *n <= MAX_LEN);
    let len = len.ok_or(io::ErrorKind::InvalidData)?;
    to.write_all(&len.to_ne_bytes())?;
    to.write_all(message)?;
    to.flush()
}
