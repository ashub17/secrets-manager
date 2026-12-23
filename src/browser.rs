//! Answers the browser extension while the vault is unlocked.
//!
//! The extension reaches the app through `src/bin/secrets-manager-browser.rs`,
//! over a named pipe only this Windows user can open. It can list the logins
//! saved for a page's address and fetch one of them, and nothing else.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use url::Url;
use zeroize::Zeroizing;

use crate::model::{Data, Kind};

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Request {
    /// The logins for a page, without their passwords.
    Find { url: String },
    /// One login. The address is checked again.
    Get { url: String, id: String },
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "lowercase")]
enum Reply {
    Found {
        logins: Vec<Summary>,
    },
    Login {
        username: String,
        password: Zeroizing<String>,
    },
    Locked,
    /// Waiting for a yes in the app's window.
    Approve,
    Missing,
    /// The page isn't served over HTTPS.
    Insecure,
    Invalid,
}

#[derive(Debug, PartialEq, Serialize)]
struct Summary {
    /// Text, because JavaScript rounds large numbers.
    id: String,
    name: String,
    username: String,
}

struct Login {
    id: u64,
    site: Site,
    name: String,
    username: String,
    password: Zeroizing<String>,
}

/// Host and port. These must be equal: a looser match would let
/// `github.com.evil.example` ask for the GitHub password.
type Site = (String, u16);

fn page_site(url: &str) -> Option<Site> {
    let url = Url::parse(url).ok().filter(|u| u.scheme() == "https")?;
    Some((url.host_str()?.to_owned(), url.port().unwrap_or(443)))
}

/// Saved addresses are typed by people, so the scheme may be missing or old.
/// The page still has to use HTTPS.
fn saved_site(url: &str) -> Option<Site> {
    let url = url.trim();
    let url = match url.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => format!("https://{rest}"),
        Some(_) => url.to_owned(),
        None => format!("https://{url}"),
    };
    page_site(&url)
}

#[derive(Default)]
struct State {
    /// `None` while the vault is locked.
    logins: Option<Vec<Login>>,
    /// When to stop answering even if the window hasn't locked itself yet.
    /// A minimised window may not get to.
    expires: Option<Instant>,
    approved: bool,
    asking: bool,
}

/// Shared by the window and the threads that answer the extension.
#[derive(Clone, Default)]
pub struct Bridge(Arc<Mutex<State>>);

impl Bridge {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Offers the logins in an unlocked vault. Secrets, documents, previous
    /// values and the trash are never offered.
    pub fn share(&self, data: &Data) {
        let logins = data
            .entries()
            .filter(|(_, e)| e.kind == Kind::Password && !e.secret.is_empty())
            .filter_map(|(_, e)| {
                Some(Login {
                    id: e.id,
                    site: saved_site(&e.url)?,
                    name: e.name.clone(),
                    username: e.username.clone(),
                    password: Zeroizing::new(e.secret.clone()),
                })
            })
            .collect();
        self.state().logins = Some(logins);
    }

    pub fn keep_until(&self, expires: Instant) {
        self.state().expires = Some(expires);
    }

    pub fn lock(&self) {
        let mut state = self.state();
        state.logins = None;
        state.expires = None;
        state.asking = false;
    }

    /// Whether the extension is waiting to be allowed in.
    pub fn is_asking(&self) -> bool {
        self.state().asking
    }

    /// A yes lasts until the app closes. After a no, the extension may ask again.
    pub fn decide(&self, approved: bool) {
        let mut state = self.state();
        state.approved = approved;
        state.asking = false;
    }

    fn answer(&self, request: &[u8]) -> Reply {
        let Ok(request) = serde_json::from_slice(request) else {
            return Reply::Invalid;
        };
        let mut state = self.state();
        if state.expires.is_none_or(|at| Instant::now() >= at) {
            state.logins = None;
        }
        if state.logins.is_none() {
            return Reply::Locked;
        }
        if !state.approved {
            state.asking = true;
            return Reply::Approve;
        }
        let logins = state.logins.as_deref().unwrap_or_default();
        let (Request::Find { url } | Request::Get { url, .. }) = &request;
        let Some(site) = page_site(url) else {
            return Reply::Insecure;
        };
        let mut matching = logins.iter().filter(|l| l.site == site);
        match &request {
            Request::Find { .. } => Reply::Found {
                logins: matching
                    .map(|l| Summary {
                        id: l.id.to_string(),
                        name: l.name.clone(),
                        username: l.username.clone(),
                    })
                    .collect(),
            },
            Request::Get { id, .. } => match matching.find(|l| l.id.to_string() == *id) {
                Some(login) => Reply::Login {
                    username: login.username.clone(),
                    password: login.password.clone(),
                },
                None => Reply::Missing,
            },
        }
    }

    /// Starts answering in the background. `wake` runs after each request, so
    /// the window can show a question or lock itself.
    #[cfg(windows)]
    pub fn listen(
        &self,
        name: &str,
        wake: impl Fn() + Clone + Send + 'static,
    ) -> std::io::Result<()> {
        use crate::wire::{read_message, write_message};
        use std::thread;

        let bridge = self.clone();
        let name = name.to_owned();
        let mut pipe = pipe::create(&name, true)?;
        thread::spawn(move || {
            loop {
                let connected = pipe::wait(&pipe);
                // The next one must exist before this one closes, or another
                // program could take the name.
                let next = loop {
                    match pipe::create(&name, false) {
                        Ok(next) => break next,
                        Err(_) => thread::sleep(std::time::Duration::from_secs(1)),
                    }
                };
                let mut client = std::mem::replace(&mut pipe, next);
                if connected.is_err() {
                    continue;
                }
                let (bridge, wake) = (bridge.clone(), wake.clone());
                thread::spawn(move || {
                    let Ok(request) = read_message(&mut client) else {
                        return;
                    };
                    let reply = bridge.answer(&request);
                    wake();
                    if let Ok(reply) = serde_json::to_vec(&reply).map(Zeroizing::new)
                        && write_message(&mut client, &reply).is_ok()
                    {
                        // Closing the pipe discards what hasn't been read yet.
                        let _ = client.sync_all();
                    }
                });
            }
        });
        Ok(())
    }
}

#[cfg(windows)]
mod pipe {
    use std::fs::File;
    use std::io;
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use std::ptr::null_mut;

    use windows_sys::Win32::Foundation::{ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX,
    };
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_UNLIMITED_INSTANCES,
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// `first` fails if the name is already taken, by anyone.
    pub fn create(name: &str, first: bool) -> io::Result<File> {
        // Full access for the pipe's owner and nobody else. By default Windows
        // lets every account read from a pipe.
        let sddl = wide("D:P(A;;GA;;;OW)");
        let name = wide(name);
        let mut descriptor = null_mut();
        // SAFETY: both strings end in a zero and outlive the calls, and the
        // descriptor is freed once, after its last use.
        let handle = unsafe {
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            let attributes = SECURITY_ATTRIBUTES {
                nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            };
            let first = if first {
                FILE_FLAG_FIRST_PIPE_INSTANCE
            } else {
                0
            };
            let handle = CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | first,
                PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                4096,
                4096,
                0,
                &attributes,
            );
            let error = io::Error::last_os_error();
            LocalFree(descriptor);
            if handle == INVALID_HANDLE_VALUE {
                return Err(error);
            }
            handle
        };
        // SAFETY: the handle is valid and nothing else owns it.
        Ok(unsafe { File::from_raw_handle(handle) })
    }

    pub fn wait(pipe: &File) -> io::Result<()> {
        // SAFETY: the handle is open for as long as `pipe` is borrowed.
        if unsafe { ConnectNamedPipe(pipe.as_raw_handle(), null_mut()) } != 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        // The client got there first.
        if error.raw_os_error() == Some(ERROR_PIPE_CONNECTED as i32) {
            return Ok(());
        }
        Err(error)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::model::{Entry, Project};

    fn entry(id: u64, kind: Kind, url: &str) -> Entry {
        let mut entry = Entry::new(id, kind);
        entry.name = format!("item {id}");
        entry.username = "me".into();
        entry.secret = format!("password {id}");
        entry.url = url.into();
        entry
    }

    fn bridge(entries: Vec<Entry>) -> Bridge {
        let mut data = Data::default();
        data.projects.push(Project {
            id: 1,
            entries,
            ..Default::default()
        });
        let bridge = Bridge::default();
        bridge.share(&data);
        bridge.keep_until(Instant::now() + Duration::from_secs(60));
        bridge.decide(true);
        bridge
    }

    fn found(bridge: &Bridge, url: &str) -> Vec<String> {
        let request = serde_json::json!({ "type": "find", "url": url }).to_string();
        match bridge.answer(request.as_bytes()) {
            Reply::Found { logins } => logins.into_iter().map(|l| l.id).collect(),
            reply => panic!("{reply:?}"),
        }
    }

    fn get(bridge: &Bridge, url: &str, id: &str) -> Reply {
        let request = serde_json::json!({ "type": "get", "url": url, "id": id }).to_string();
        bridge.answer(request.as_bytes())
    }

    #[test]
    fn matches_only_the_same_host() {
        let bridge = bridge(vec![entry(2, Kind::Password, "https://github.com/login")]);
        assert_eq!(found(&bridge, "https://github.com/session?x=1"), ["2"]);
        assert_eq!(found(&bridge, "https://GITHUB.com"), ["2"]);
        for url in [
            "https://github.com.evil.example",
            "https://evil.example/github.com",
            "https://github.com@evil.example",
            "https://notgithub.com",
            "https://gist.github.com",
            "https://github.com:8443",
        ] {
            assert!(found(&bridge, url).is_empty(), "{url}");
            assert_eq!(get(&bridge, url, "2"), Reply::Missing, "{url}");
        }
        for url in ["http://github.com", "file:///github.com", "github.com", ""] {
            assert_eq!(get(&bridge, url, "2"), Reply::Insecure, "{url}");
        }
    }

    #[test]
    fn understands_addresses_as_people_save_them() {
        for url in [
            "example.com",
            " http://example.com/a ",
            "HTTPS://Example.com",
        ] {
            assert_eq!(saved_site(url), Some(("example.com".into(), 443)), "{url}");
        }
        assert_eq!(saved_site("example.com:8443").unwrap().1, 8443);
        for url in ["", "not a site", "android://token@com.example"] {
            assert_eq!(saved_site(url), None, "{url}");
        }
    }

    #[test]
    fn offers_only_logins() {
        let bridge = bridge(vec![
            entry(2, Kind::Password, "example.com"),
            entry(3, Kind::Secret, "example.com"),
        ]);
        assert_eq!(found(&bridge, "https://example.com"), ["2"]);
        assert_eq!(get(&bridge, "https://example.com", "3"), Reply::Missing);
        assert_eq!(
            get(&bridge, "https://example.com", "2"),
            Reply::Login {
                username: "me".into(),
                password: "password 2".to_owned().into(),
            }
        );
    }

    #[test]
    fn needs_approval_and_an_unlocked_vault() {
        let url = "https://example.com";
        let bridge = bridge(vec![entry(2, Kind::Password, url)]);
        bridge.decide(false);
        assert_eq!(get(&bridge, url, "2"), Reply::Approve);
        assert!(bridge.is_asking());
        bridge.decide(true);
        assert!(!bridge.is_asking());
        assert!(matches!(get(&bridge, url, "2"), Reply::Login { .. }));

        // The time limit holds even if the window never locks itself.
        bridge.keep_until(Instant::now());
        assert_eq!(get(&bridge, url, "2"), Reply::Locked);
        assert!(bridge.state().logins.is_none());

        assert_eq!(bridge.answer(b"{}"), Reply::Invalid);
        assert_eq!(bridge.answer(b"\xff"), Reply::Invalid);
    }
}
