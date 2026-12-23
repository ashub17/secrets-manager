//! What a vault holds. Every struct fills missing fields with defaults, so
//! vaults written by older versions keep opening. Structs that wipe themselves
//! on drop need the default on each field rather than on the whole struct.

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop};

/// Previous values kept per item.
pub const HISTORY_LIMIT: usize = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// A login: username, password and URL.
    #[default]
    Password,
    /// A single named value, such as an API key or connection string.
    Secret,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Space {
    #[default]
    Project,
    Personal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Environment {
    /// The same value everywhere.
    #[default]
    All,
    Development,
    Staging,
    Production,
}

impl Environment {
    pub const SPECIFIC: [Self; 3] = [Self::Development, Self::Staging, Self::Production];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "Every environment",
            Self::Development => "Development",
            Self::Staging => "Staging",
            Self::Production => "Production",
        }
    }
}

/// A username and secret that were replaced.
#[derive(Clone, Default, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct Revision {
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub secret: String,
    /// Unix seconds.
    #[serde(default)]
    pub replaced_at: u64,
}

#[derive(Clone, Default, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct Entry {
    #[serde(default)]
    pub id: u64,
    #[zeroize(skip)]
    #[serde(default)]
    pub kind: Kind,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub secret: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub notes: String,
    /// Unix seconds.
    #[serde(default)]
    pub updated_at: u64,

    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    #[zeroize(skip)]
    #[serde(default)]
    pub environment: Environment,
    #[serde(default)]
    pub purpose: String,
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub used_in: String,
    /// How to replace the secret.
    #[serde(default)]
    pub rotation: String,
    /// Days since the Unix epoch.
    #[serde(default)]
    pub expires: Option<i64>,
    /// Newest first.
    #[serde(default)]
    pub history: Vec<Revision>,
}

impl Entry {
    pub fn new(id: u64, kind: Kind) -> Self {
        let mut entry = Self::default();
        entry.id = id;
        entry.kind = kind;
        entry
    }
}

/// A Markdown page. `[[ITEM NAME]]` links to an item in the same project.
#[derive(Clone, Default, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
pub struct Doc {
    #[serde(default)]
    pub id: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// Unix seconds.
    #[serde(default)]
    pub updated_at: u64,
}

/// A project, or a folder in the personal space.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub id: u64,
    pub name: String,
    pub space: Space,
    pub entries: Vec<Entry>,
    pub docs: Vec<Doc>,
}

/// Something deleted, wrapped in the project it came from. A single item is a
/// project holding only that item, so restoring is always a merge.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Trashed {
    pub id: u64,
    pub deleted_at: u64,
    pub whole_project: bool,
    pub project: Project,
}

impl Trashed {
    pub fn title(&self) -> &str {
        let project = &self.project;
        if self.whole_project {
            &project.name
        } else if let Some(entry) = project.entries.first() {
            &entry.name
        } else {
            project.docs.first().map_or("", |d| &d.title)
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Data {
    pub projects: Vec<Project>,
    pub trash: Vec<Trashed>,
}

impl Data {
    pub fn project(&self, id: u64) -> Option<&Project> {
        self.projects.iter().find(|p| p.id == id)
    }

    pub fn project_mut(&mut self, id: u64) -> Option<&mut Project> {
        self.projects.iter_mut().find(|p| p.id == id)
    }

    pub fn entries(&self) -> impl Iterator<Item = (&Project, &Entry)> {
        self.projects
            .iter()
            .flat_map(|p| p.entries.iter().map(move |e| (p, e)))
    }

    pub fn entry(&self, id: u64) -> Option<(&Project, &Entry)> {
        self.entries().find(|(_, e)| e.id == id)
    }

    pub fn entry_mut(&mut self, id: u64) -> Option<&mut Entry> {
        self.projects
            .iter_mut()
            .flat_map(|p| &mut p.entries)
            .find(|e| e.id == id)
    }

    pub fn doc(&self, id: u64) -> Option<(&Project, &Doc)> {
        self.projects
            .iter()
            .flat_map(|p| p.docs.iter().map(move |d| (p, d)))
            .find(|(_, d)| d.id == id)
    }

    /// Adds the entry, or replaces the one with the same id and remembers the
    /// value it had. Links in the project's documents follow a rename.
    pub fn put_entry(&mut self, project_id: u64, mut entry: Entry, now: u64) {
        let Some(project) = self.project_mut(project_id) else {
            return;
        };
        entry.updated_at = now;
        let Some(at) = project.entries.iter().position(|e| e.id == entry.id) else {
            project.entries.push(entry);
            return;
        };
        let old = std::mem::replace(&mut project.entries[at], entry);
        let entry = &mut project.entries[at];
        entry.history = old.history.clone();
        let changed = old.secret != entry.secret || old.username != entry.username;
        if changed && !(old.secret.is_empty() && old.username.is_empty()) {
            let revision = Revision {
                username: old.username.clone(),
                secret: old.secret.clone(),
                replaced_at: now,
            };
            entry.history.insert(0, revision);
            entry.history.truncate(HISTORY_LIMIT);
        }
        if old.name != entry.name {
            let (from, to) = (format!("[[{}]]", old.name), format!("[[{}]]", entry.name));
            if !project.entries.iter().any(|e| e.name == old.name) {
                for doc in &mut project.docs {
                    doc.body = doc.body.replace(&from, &to);
                }
            }
        }
    }

    pub fn put_doc(&mut self, project_id: u64, mut doc: Doc, now: u64) {
        doc.updated_at = now;
        if let Some(project) = self.project_mut(project_id) {
            match project.docs.iter_mut().find(|d| d.id == doc.id) {
                Some(existing) => *existing = doc,
                None => project.docs.push(doc),
            }
        }
    }

    pub fn trash_project(&mut self, id: u64, trash_id: u64, now: u64) {
        if let Some(at) = self.projects.iter().position(|p| p.id == id) {
            let project = self.projects.remove(at);
            self.trash.push(Trashed {
                id: trash_id,
                deleted_at: now,
                whole_project: true,
                project,
            });
        }
    }

    /// Moves one entry or document to the trash.
    pub fn trash_item(&mut self, id: u64, trash_id: u64, now: u64) {
        for project in &mut self.projects {
            let entries: Vec<_> = project.entries.extract_if(.., |e| e.id == id).collect();
            let docs: Vec<_> = project.docs.extract_if(.., |d| d.id == id).collect();
            if entries.is_empty() && docs.is_empty() {
                continue;
            }
            self.trash.push(Trashed {
                id: trash_id,
                deleted_at: now,
                whole_project: false,
                project: Project {
                    id: project.id,
                    name: project.name.clone(),
                    space: project.space,
                    entries,
                    docs,
                },
            });
            return;
        }
    }

    /// Puts something back where it was, recreating its project if that has
    /// been deleted too.
    pub fn restore(&mut self, trash_id: u64) {
        let Some(at) = self.trash.iter().position(|t| t.id == trash_id) else {
            return;
        };
        let project = self.trash.remove(at).project;
        match self.project_mut(project.id) {
            Some(existing) => {
                existing.entries.extend(project.entries);
                existing.docs.extend(project.docs);
            }
            None => self.projects.push(project),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Data {
        let mut data = Data::default();
        data.projects.push(Project {
            id: 1,
            name: "Billing".into(),
            ..Default::default()
        });
        let mut entry = Entry::new(2, Kind::Secret);
        entry.name = "API_KEY".into();
        entry.secret = "first".into();
        data.put_entry(1, entry, 100);
        let doc = Doc {
            id: 3,
            title: "Setup".into(),
            body: "Use [[API_KEY]].".into(),
            updated_at: 0,
        };
        data.put_doc(1, doc, 100);
        data
    }

    #[test]
    fn opens_vaults_from_the_first_version() {
        let old = r#"{"projects":[{"id":7,"name":"Old","entries":[{"id":8,"kind":"Password",
            "name":"Mail","username":"me","secret":"s","url":"","notes":"n","updated_at":5}]}]}"#;
        let data: Data = serde_json::from_str(old).unwrap();
        let project = &data.projects[0];
        assert_eq!(project.space, Space::Project);
        assert_eq!(project.entries[0].secret, "s");
        assert_eq!(project.entries[0].environment, Environment::All);
        assert!(data.trash.is_empty() && project.docs.is_empty());
    }

    #[test]
    fn keeps_replaced_values() {
        let mut data = sample();
        for n in 0..HISTORY_LIMIT + 5 {
            let mut entry = data.entry(2).unwrap().1.clone();
            entry.secret = format!("value {n}");
            data.put_entry(1, entry, 200 + n as u64);
        }
        let entry = data.entry(2).unwrap().1;
        assert_eq!(entry.history.len(), HISTORY_LIMIT);
        assert_eq!(entry.secret, "value 24");
        assert_eq!(entry.history[0].secret, "value 23");

        // Editing something else doesn't add to the history.
        let mut entry = entry.clone();
        entry.notes = "hello".into();
        data.put_entry(1, entry, 300);
        assert_eq!(data.entry(2).unwrap().1.history[0].secret, "value 23");
    }

    #[test]
    fn renaming_updates_document_links() {
        let mut data = sample();
        let mut entry = data.entry(2).unwrap().1.clone();
        entry.name = "STRIPE_KEY".into();
        data.put_entry(1, entry, 200);
        assert_eq!(data.doc(3).unwrap().1.body, "Use [[STRIPE_KEY]].");
    }

    #[test]
    fn restores_from_trash_in_any_order() {
        let mut data = sample();
        data.trash_item(2, 10, 200);
        assert!(data.entry(2).is_none());
        data.trash_project(1, 11, 200);
        assert!(data.projects.is_empty());
        assert_eq!(data.trash[0].title(), "API_KEY");
        assert_eq!(data.trash[1].title(), "Billing");

        data.restore(10);
        assert_eq!(data.entry(2).unwrap().0.name, "Billing");
        data.restore(11);
        assert_eq!(data.projects.len(), 1);
        assert!(data.doc(3).is_some() && data.entry(2).is_some());
        assert!(data.trash.is_empty());
    }
}
