//! Turning password exports and `.env` files into entries, and back.

use zeroize::Zeroizing;

use crate::dotenv;
use crate::model::{Data, Entry, Environment, Kind, Project};
use crate::vault;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    New,
    /// Already in the vault with the same value.
    Stored,
    /// In the vault with another value.
    Different,
}

pub struct Row {
    pub entry: Entry,
    pub status: Status,
    pub include: bool,
}

/// Reads a CSV export from a browser or password manager. Columns are matched
/// by name: Chrome, Edge, Brave, Firefox, Safari, Bitwarden and 1Password all
/// use names listed here.
pub fn logins(bytes: &[u8], data: &Data) -> Result<Vec<Row>, String> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let mut reader = csv::ReaderBuilder::new().flexible(true).from_reader(bytes);
    let unreadable = |e: csv::Error| format!("Couldn't read the CSV file: {e}");
    let headers: Vec<String> = reader
        .headers()
        .map_err(unreadable)?
        .iter()
        .map(|h| h.trim().to_lowercase())
        .collect();
    let column = |names: &[&str]| headers.iter().position(|h| names.contains(&h.as_str()));

    let password = column(&["password", "login_password"]);
    let username = column(&["username", "login_username", "user", "login", "email"]);
    let url = column(&["url", "login_uri", "website", "urls"]);
    let name = column(&["name", "title"]);
    let notes = column(&["note", "notes", "comments"]);
    if password.is_none() || (url.is_none() && name.is_none()) {
        return Err(
            "This doesn't look like a password export. The first line needs a \
                    “password” column and a “url” or “name” column."
                .into(),
        );
    }
    // Not supported as fields yet, so keep them readable rather than drop them.
    let extras: Vec<usize> = ["otpauth", "login_totp", "totp", "fields"]
        .iter()
        .filter_map(|h| column(&[h]))
        .collect();

    let mut rows: Vec<Row> = Vec::new();
    for record in reader.records() {
        let record = record.map_err(unreadable)?;
        let get = |i: Option<usize>| i.and_then(|i| record.get(i)).unwrap_or("");
        let mut entry = Entry::new(vault::new_id().map_err(|e| e.to_string())?, Kind::Password);
        entry.username = get(username).trim().into();
        entry.secret = get(password).into();
        entry.url = get(url).trim().into();
        entry.notes = get(notes).trim().into();
        for &i in &extras {
            let value = get(Some(i)).trim();
            if !value.is_empty() {
                if !entry.notes.is_empty() {
                    entry.notes.push('\n');
                }
                entry.notes += &format!("{}: {value}", headers[i]);
            }
        }
        if entry.secret.is_empty() && entry.username.is_empty() && entry.notes.is_empty() {
            continue;
        }
        entry.name = match get(name).trim() {
            "" => host(&entry.url).to_owned(),
            name => name.to_owned(),
        };
        if entry.name.is_empty() {
            entry.name = "Imported login".into();
        }

        let mut status = Status::New;
        let known = data.entries().map(|(_, e)| e);
        for existing in known.chain(rows.iter().map(|r| &r.entry)) {
            if existing.kind == Kind::Password && same_account(existing, &entry) {
                if existing.secret == entry.secret {
                    status = Status::Stored;
                    break;
                }
                status = Status::Different;
            }
        }
        rows.push(Row {
            entry,
            status,
            include: status != Status::Stored,
        });
    }
    if rows.is_empty() {
        return Err("The file has no passwords in it.".into());
    }
    Ok(rows)
}

fn same_account(a: &Entry, b: &Entry) -> bool {
    let (host_a, host_b) = (host(&a.url), host(&b.url));
    a.username.eq_ignore_ascii_case(&b.username)
        && host_a.eq_ignore_ascii_case(host_b)
        && (!host_a.is_empty() || a.name.eq_ignore_ascii_case(&b.name))
}

/// The host part of a URL, without `www.`.
pub fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or("");
    host.strip_prefix("www.").unwrap_or(host)
}

/// Compares `.env` variables with a project. A name already stored for the same
/// environment is updated, so its old value goes to the history.
pub fn env(
    vars: &[(String, dotenv::Value)],
    project: &Project,
    environment: Environment,
) -> Result<Vec<Row>, String> {
    vars.iter()
        .map(|(name, value)| {
            let existing = project.entries.iter().find(|e| {
                e.kind == Kind::Secret && e.environment == environment && e.name == *name
            });
            let (mut entry, status) = match existing {
                Some(e) if e.secret == **value => (e.clone(), Status::Stored),
                Some(e) => (e.clone(), Status::Different),
                None => {
                    let id = vault::new_id().map_err(|e| e.to_string())?;
                    (Entry::new(id, Kind::Secret), Status::New)
                }
            };
            entry.name.clone_from(name);
            entry.secret.clone_from(value);
            entry.environment = environment;
            Ok(Row {
                entry,
                status,
                include: status != Status::Stored,
            })
        })
        .collect()
}

pub struct EnvExport {
    pub text: Zeroizing<String>,
    pub count: usize,
    /// Secrets whose names can't be used as variables.
    pub skipped: Vec<String>,
}

/// Builds a `.env` file. Values set for this environment win over shared ones.
pub fn export_env(project: &Project, environment: Environment) -> EnvExport {
    let mut chosen: Vec<&Entry> = Vec::new();
    let mut skipped = Vec::new();
    for entry in project.entries.iter().filter(|e| e.kind == Kind::Secret) {
        if entry.environment != environment && entry.environment != Environment::All {
            continue;
        }
        if !dotenv::is_valid_name(&entry.name) {
            skipped.push(entry.name.clone());
            continue;
        }
        match chosen.iter_mut().find(|e| e.name == entry.name) {
            Some(other) if entry.environment == environment => *other = entry,
            Some(_) => {}
            None => chosen.push(entry),
        }
    }
    chosen.sort_by(|a, b| a.name.cmp(&b.name));
    // Reserved up front: a growing string leaves copies of secrets behind.
    let size = chosen.iter().map(|e| e.name.len() + 2 * e.secret.len() + 4);
    let mut text = Zeroizing::new(String::with_capacity(size.sum()));
    for entry in &chosen {
        dotenv::write(&mut text, &entry.name, &entry.secret);
    }
    EnvExport {
        text,
        count: chosen.len(),
        skipped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data_with(entry: Entry) -> Data {
        Data {
            projects: vec![Project {
                id: 1,
                entries: vec![entry],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn secret(name: &str, value: &str, environment: Environment) -> Entry {
        let mut entry = Entry::new(vault::new_id().unwrap(), Kind::Secret);
        entry.name = name.into();
        entry.secret = value.into();
        entry.environment = environment;
        entry
    }

    #[test]
    fn reads_browser_and_manager_exports() {
        let none = Data::default();
        let chrome = "name,url,username,password,note\n\
                      github.com,https://github.com/login,me,\"p,\"\"w\",\"two\nlines\"\n";
        let rows = logins(chrome.as_bytes(), &none).unwrap();
        assert_eq!(rows[0].entry.secret, "p,\"w");
        assert_eq!(rows[0].entry.notes, "two\nlines");

        let firefox = "\u{feff}\"url\",\"username\",\"password\",\"httpRealm\",\"guid\"\n\
                       \"https://www.reddit.com\",\"me\",\"pw\",,\"{x}\"\n";
        let rows = logins(firefox.as_bytes(), &none).unwrap();
        assert_eq!(rows[0].entry.name, "reddit.com");

        let bitwarden = "folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp\n\
                         ,,login,Site,hello,,0,https://site.test,me,pw,SEED\n\
                         ,,note,Wifi,the code,,0,,,,\n";
        let rows = logins(bitwarden.as_bytes(), &none).unwrap();
        assert_eq!(rows[0].entry.url, "https://site.test");
        assert_eq!(rows[0].entry.notes, "hello\nlogin_totp: SEED");
        assert_eq!(rows[1].entry.notes, "the code");

        assert!(logins(b"a,b\n1,2\n", &none).is_err());
        assert!(logins(b"name,password\n", &none).is_err());
    }

    #[test]
    fn spots_duplicates() {
        let mut stored = Entry::new(5, Kind::Password);
        stored.url = "https://www.github.com/".into();
        stored.username = "Me".into();
        stored.secret = "same".into();
        let csv = "name,url,username,password\n\
                   a,https://github.com/login,me,same\n\
                   b,https://github.com/login,me,other\n\
                   c,https://github.com/login,someone,same\n\
                   d,https://github.com/x,someone,same\n";
        let rows = logins(csv.as_bytes(), &data_with(stored)).unwrap();
        let found: Vec<_> = rows.iter().map(|r| (r.status, r.include)).collect();
        assert_eq!(
            found,
            [
                (Status::Stored, false),
                (Status::Different, true),
                (Status::New, true),
                (Status::Stored, false),
            ]
        );
    }

    #[test]
    fn env_import_updates_the_matching_environment() {
        let mut data = data_with(secret("KEY", "old", Environment::Staging));
        let vars = dotenv::parse("KEY=new\nOTHER=1").unwrap();

        let production = env(&vars, &data.projects[0], Environment::Production).unwrap();
        assert!(production.iter().all(|r| r.status == Status::New));

        let staging = env(&vars, &data.projects[0], Environment::Staging).unwrap();
        assert_eq!(staging[0].status, Status::Different);
        for row in staging {
            data.put_entry(1, row.entry, 9);
        }
        let entries = &data.projects[0].entries;
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].secret, "new");
        assert_eq!(entries[0].history[0].secret, "old");
    }

    #[test]
    fn env_export_prefers_specific_values() {
        let project = Project {
            entries: vec![
                secret("URL", "prod", Environment::Production),
                secret("URL", "shared", Environment::All),
                secret("DEBUG", "1", Environment::Development),
                secret("not a name", "x", Environment::All),
                secret("B", "it's", Environment::All),
            ],
            ..Default::default()
        };
        let export = export_env(&project, Environment::Production);
        assert_eq!(
            *export.text,
            "B='it's'\nURL=prod\n".replace("'it's'", "\"it's\"")
        );
        assert_eq!((export.count, export.skipped.len()), (2, 1));
        assert!(
            export_env(&project, Environment::Staging)
                .text
                .contains("URL=shared")
        );
    }
}
