//! Encrypted vault storage.
//!
//! File layout (integers little-endian):
//! `magic[8] | argon2 m_cost u32 | t_cost u32 | p_cost u32 | salt[16] | nonce[24] | ciphertext+tag`
//!
//! The key is Argon2id(master password, salt). The JSON payload is sealed with
//! XChaCha20-Poly1305, with the whole header authenticated as associated data.

use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::Zeroizing;

use crate::model::Data;

const MAGIC: &[u8; 8] = b"SMVAULT1";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;
const NONCE_START: usize = 8 + 12 + SALT_LEN;
const HEADER_LEN: usize = NONCE_START + NONCE_LEN;

pub const MIN_PASSWORD_CHARS: usize = 12;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    AlreadyExists,
    NotAVault,
    /// Authentication failed: wrong password and tampering look identical.
    WrongPasswordOrCorrupt,
    WeakPassword,
    Crypto(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "Couldn't access the vault file: {e}"),
            Self::AlreadyExists => write!(f, "A vault already exists at this location."),
            Self::NotAVault => write!(f, "The vault file is damaged or isn't a vault."),
            Self::WrongPasswordOrCorrupt => {
                write!(f, "Wrong master password, or the vault file is damaged.")
            }
            Self::WeakPassword => write!(
                f,
                "Use at least {MIN_PASSWORD_CHARS} characters for the master password."
            ),
            Self::Crypto(e) => write!(f, "Encryption failed: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy)]
struct KdfParams {
    m_cost: u32,
    t_cost: u32,
    p_cost: u32,
}

impl KdfParams {
    /// 64 MiB, 3 passes: above the OWASP minimum, still well under a second.
    const DEFAULT: Self = Self {
        m_cost: 64 * 1024,
        t_cost: 3,
        p_cost: 1,
    };

    /// The header is read before it can be authenticated, so a tampered file
    /// must not be able to demand unbounded memory or time.
    fn is_sane(self) -> bool {
        self.m_cost <= 1024 * 1024 && self.t_cost <= 20 && self.p_cost <= 16
    }
}

type Key = Zeroizing<[u8; 32]>;

/// An unlocked vault.
pub struct Vault {
    path: PathBuf,
    key: Key,
    kdf: KdfParams,
    salt: [u8; SALT_LEN],
    data: Data,
}

impl Vault {
    pub fn create(path: &Path, password: &str) -> Result<Self> {
        if path.try_exists()? {
            return Err(Error::AlreadyExists);
        }
        check_strength(password)?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let kdf = KdfParams::DEFAULT;
        let salt = random_bytes()?;
        let vault = Self {
            path: path.to_owned(),
            key: derive_key(password, &salt, kdf)?,
            kdf,
            salt,
            data: Data::default(),
        };
        vault.write(&vault.data)?;
        Ok(vault)
    }

    pub fn open(path: &Path, password: &str) -> Result<Self> {
        let bytes = fs::read(path)?;
        if bytes.len() < HEADER_LEN || &bytes[..8] != MAGIC {
            return Err(Error::NotAVault);
        }
        let (header, ciphertext) = bytes.split_at(HEADER_LEN);
        let int = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
        let kdf = KdfParams {
            m_cost: int(8),
            t_cost: int(12),
            p_cost: int(16),
        };
        if !kdf.is_sane() {
            return Err(Error::NotAVault);
        }
        let salt: [u8; SALT_LEN] = header[20..NONCE_START].try_into().unwrap();
        let key = derive_key(password, &salt, kdf)?;

        let plaintext = XChaCha20Poly1305::new(key.as_ref().into())
            .decrypt(
                XNonce::from_slice(&header[NONCE_START..]),
                Payload {
                    msg: ciphertext,
                    aad: header,
                },
            )
            .map(Zeroizing::new)
            .map_err(|_| Error::WrongPasswordOrCorrupt)?;
        let data = serde_json::from_slice(&plaintext).map_err(|_| Error::NotAVault)?;

        Ok(Self {
            path: path.to_owned(),
            key,
            kdf,
            salt,
            data,
        })
    }

    pub fn data(&self) -> &Data {
        &self.data
    }

    /// Applies a change and saves it. If saving fails the change is dropped, so
    /// what's in memory always matches what's on disk.
    pub fn update(&mut self, change: impl FnOnce(&mut Data)) -> Result<()> {
        let mut next = self.data.clone();
        change(&mut next);
        self.write(&next)?;
        self.data = next;
        Ok(())
    }

    /// Re-encrypts the vault under a new password, after checking the current one.
    pub fn change_password(&mut self, current: &str, new: &str) -> Result<()> {
        if *derive_key(current, &self.salt, self.kdf)? != *self.key {
            return Err(Error::WrongPasswordOrCorrupt);
        }
        check_strength(new)?;
        let kdf = KdfParams::DEFAULT;
        let salt = random_bytes()?;
        let next = Self {
            path: self.path.clone(),
            key: derive_key(new, &salt, kdf)?,
            kdf,
            salt,
            data: self.data.clone(),
        };
        next.write(&next.data)?;
        *self = next;
        Ok(())
    }

    fn write(&self, data: &Data) -> Result<()> {
        let nonce: [u8; NONCE_LEN] = random_bytes()?;
        let mut file = Vec::with_capacity(HEADER_LEN);
        file.extend_from_slice(MAGIC);
        for n in [self.kdf.m_cost, self.kdf.t_cost, self.kdf.p_cost] {
            file.extend_from_slice(&n.to_le_bytes());
        }
        file.extend_from_slice(&self.salt);
        file.extend_from_slice(&nonce);

        let plaintext =
            Zeroizing::new(serde_json::to_vec(data).map_err(|e| Error::Crypto(e.to_string()))?);
        let ciphertext = XChaCha20Poly1305::new(self.key.as_ref().into())
            .encrypt(
                XNonce::from_slice(&nonce),
                Payload {
                    msg: &plaintext,
                    aad: &file,
                },
            )
            .map_err(|e| Error::Crypto(e.to_string()))?;
        file.extend_from_slice(&ciphertext);
        write_atomically(&self.path, &file)?;
        Ok(())
    }
}

fn check_strength(password: &str) -> Result<()> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return Err(Error::WeakPassword);
    }
    Ok(())
}

fn derive_key(password: &str, salt: &[u8], kdf: KdfParams) -> Result<Key> {
    let crypto = |e: argon2::Error| Error::Crypto(e.to_string());
    let params = Params::new(kdf.m_cost, kdf.t_cost, kdf.p_cost, Some(32)).map_err(crypto)?;
    let mut key = Zeroizing::new([0u8; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, key.as_mut())
        .map_err(crypto)?;
    Ok(key)
}

fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|e| Error::Crypto(e.to_string()))?;
    Ok(bytes)
}

pub fn new_id() -> Result<u64> {
    random_bytes().map(u64::from_le_bytes)
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Writes to a temporary file and renames it into place, so a crash or full
/// disk can't leave a half-written vault.
fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = sibling(path, ".tmp");
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)
}

/// Held while the app runs, so two windows can't overwrite each other's changes.
pub fn lock_file(path: &Path) -> std::result::Result<File, String> {
    let open = || {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(sibling(path, ".lock"))
    };
    let file = open().map_err(|e| format!("Couldn't open the vault folder: {e}"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(fs::TryLockError::WouldBlock) => {
            Err("This vault is already open in another window.".into())
        }
        Err(fs::TryLockError::Error(e)) => Err(format!("Couldn't lock the vault: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Entry, Kind, Project};

    const PASSWORD: &str = "correct horse battery";

    struct TempVault(PathBuf);

    impl TempVault {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("smtest-{:x}", new_id().unwrap()));
            Self(dir.join("test.vault"))
        }
    }

    impl Drop for TempVault {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0.parent().unwrap());
        }
    }

    fn add_sample(vault: &mut Vault) {
        vault
            .update(|d| {
                d.projects.push(Project {
                    id: 1,
                    name: "billing-api".into(),
                    ..Default::default()
                });
                let mut entry = Entry::new(2, Kind::Secret);
                entry.name = "DATABASE_URL".into();
                entry.secret = "postgres-sëcret".into();
                d.put_entry(1, entry, 0);
            })
            .unwrap();
    }

    #[test]
    fn round_trips_and_hides_plaintext() {
        let tmp = TempVault::new();
        add_sample(&mut Vault::create(&tmp.0, PASSWORD).unwrap());

        let raw = fs::read(&tmp.0).unwrap();
        for needle in ["billing-api", "DATABASE_URL", "postgres"] {
            assert!(!raw.windows(needle.len()).any(|w| w == needle.as_bytes()));
        }
        let vault = Vault::open(&tmp.0, PASSWORD).unwrap();
        assert_eq!(
            vault.data().projects[0].entries[0].secret,
            "postgres-sëcret"
        );
    }

    #[test]
    fn rejects_wrong_password() {
        let tmp = TempVault::new();
        Vault::create(&tmp.0, PASSWORD).unwrap();
        assert!(matches!(
            Vault::open(&tmp.0, "wrong horse battery"),
            Err(Error::WrongPasswordOrCorrupt)
        ));
    }

    #[test]
    fn detects_tampering_anywhere() {
        let tmp = TempVault::new();
        Vault::create(&tmp.0, PASSWORD).unwrap();
        let good = fs::read(&tmp.0).unwrap();
        // magic, KDF cost, salt, nonce, ciphertext, tag
        for at in [0, 12, 20, NONCE_START, HEADER_LEN, good.len() - 1] {
            let mut bad = good.clone();
            bad[at] ^= 1;
            fs::write(&tmp.0, bad).unwrap();
            assert!(Vault::open(&tmp.0, PASSWORD).is_err(), "byte {at}");
        }
        for len in [0, 7, HEADER_LEN - 1, HEADER_LEN, good.len() - 1] {
            fs::write(&tmp.0, &good[..len]).unwrap();
            assert!(Vault::open(&tmp.0, PASSWORD).is_err(), "length {len}");
        }
    }

    #[test]
    fn refuses_extreme_kdf_cost() {
        let tmp = TempVault::new();
        Vault::create(&tmp.0, PASSWORD).unwrap();
        let mut bytes = fs::read(&tmp.0).unwrap();
        bytes[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        fs::write(&tmp.0, bytes).unwrap();
        assert!(matches!(
            Vault::open(&tmp.0, PASSWORD),
            Err(Error::NotAVault)
        ));
    }

    #[test]
    fn create_never_overwrites() {
        let tmp = TempVault::new();
        Vault::create(&tmp.0, PASSWORD).unwrap();
        assert!(matches!(
            Vault::create(&tmp.0, PASSWORD),
            Err(Error::AlreadyExists)
        ));
    }

    #[test]
    fn changes_password() {
        let tmp = TempVault::new();
        let mut vault = Vault::create(&tmp.0, PASSWORD).unwrap();
        add_sample(&mut vault);
        assert!(
            vault
                .change_password("not the password", "a brand new password")
                .is_err()
        );
        assert!(matches!(
            vault.change_password(PASSWORD, "short"),
            Err(Error::WeakPassword)
        ));
        vault
            .change_password(PASSWORD, "a brand new password")
            .unwrap();
        assert!(Vault::open(&tmp.0, PASSWORD).is_err());
        let reopened = Vault::open(&tmp.0, "a brand new password").unwrap();
        assert_eq!(reopened.data().projects.len(), 1);
    }

    #[test]
    fn failed_save_leaves_memory_unchanged() {
        let tmp = TempVault::new();
        let mut vault = Vault::create(&tmp.0, PASSWORD).unwrap();
        // A directory in the temporary file's place makes the write fail.
        fs::create_dir(sibling(&tmp.0, ".tmp")).unwrap();
        assert!(
            vault
                .update(|d| d.projects.push(Project::default()))
                .is_err()
        );
        assert!(vault.data().projects.is_empty());
        assert!(Vault::open(&tmp.0, PASSWORD).is_ok());
    }

    #[test]
    fn lock_is_exclusive() {
        let tmp = TempVault::new();
        let held = lock_file(&tmp.0).unwrap();
        assert!(lock_file(&tmp.0).is_err());
        drop(held);
        assert!(lock_file(&tmp.0).is_ok());
    }
}
