//! The user interface. Drawing code only collects [`Action`]s; they are applied
//! once the frame is laid out, in [`App::apply`].

mod detail;
mod dialogs;
#[cfg(test)]
mod tests;
mod widgets;

use std::fs::File;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Frame, Layout, Margin, RichText, ScrollArea, Ui};
use egui_commonmark::CommonMarkCache;
use zeroize::{Zeroize, Zeroizing};

use crate::browser::Bridge;
use crate::clipboard::{CLEAR_AFTER, SecretClipboard};
use crate::model::{Data, Doc, Entry, Environment, Kind, Project, Space};
use crate::vault::{self, MIN_PASSWORD_CHARS, Vault};
use crate::{date, generator};
use dialogs::Modal;
use widgets::*;

const LOCK_AFTER: Duration = Duration::from_secs(5 * 60);
const STATUS_FOR: Duration = Duration::from_secs(5);

type Secret = Zeroizing<String>;

/// What the middle column lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    Favorites,
    Project(u64),
    Trash,
}

enum Draft {
    Entry(Box<EntryDraft>),
    Doc(DocDraft),
}

struct EntryDraft {
    project: u64,
    entry: Entry,
    /// Comma-separated.
    tags: String,
    expires: String,
    is_new: bool,
    reveal: bool,
    generator: generator::Options,
}

struct DocDraft {
    project: u64,
    doc: Doc,
    is_new: bool,
}

impl Draft {
    fn project(&self) -> u64 {
        match self {
            Self::Entry(draft) => draft.project,
            Self::Doc(draft) => draft.project,
        }
    }
}

enum Action {
    Show(View),
    /// Project, then entry or document.
    SelectItem(u64, u64),
    SelectTrashed(u64),
    Search(String),
    Filter(Environment),
    NewEntry(u64, Kind),
    EditEntry(u64, Box<Entry>),
    NewDoc(u64),
    EditDoc(u64, Doc),
    SaveDraft,
    CancelDraft,
    Copy(&'static str, Secret),
    ToggleReveal,
    ToggleFavorite(u64),
    /// Entry, then position in its history.
    UseRevision(u64, usize),
    TrashItem(u64),
    Restore(u64),
    ImportFile {
        project: u64,
        is_env: bool,
    },
    Open(Modal),
    Lock,
}

struct Status {
    text: String,
    is_error: bool,
    since: Instant,
}

pub struct App {
    path: PathBuf,
    /// Keeps other instances away from the vault while this one runs.
    instance: Result<File, String>,
    vault: Option<Vault>,
    clipboard: SecretClipboard,
    browser: Bridge,
    last_activity: Instant,

    // Lock screen
    password: Secret,
    confirm: Secret,
    unlock_error: Option<String>,
    focus_password: bool,

    // Main screen
    view: View,
    /// The selected entry, document or deletion. Their ids never overlap.
    item: Option<u64>,
    /// Limits a project's list to one environment, plus shared items.
    environment: Environment,
    search: String,
    reveal: bool,
    draft: Option<Draft>,
    modal: Option<Modal>,
    modal_error: Option<String>,
    focus_modal: bool,
    status: Option<Status>,
    markdown: CommonMarkCache,
}

impl App {
    pub fn new(ctx: &egui::Context, path: PathBuf) -> Self {
        apply_style(ctx);
        Self {
            instance: vault::lock_file(&path),
            path,
            vault: None,
            clipboard: SecretClipboard::default(),
            browser: Bridge::default(),
            last_activity: Instant::now(),
            password: Secret::default(),
            confirm: Secret::default(),
            unlock_error: None,
            focus_password: true,
            view: View::Favorites,
            item: None,
            environment: Environment::All,
            search: String::new(),
            reveal: false,
            draft: None,
            modal: None,
            modal_error: None,
            focus_modal: false,
            status: None,
            markdown: CommonMarkCache::default(),
        }
    }

    /// Lets the browser extension ask for logins while the vault is unlocked.
    #[cfg(windows)]
    pub fn serve_browser(&mut self, ctx: &egui::Context, pipe: &str) {
        // Another window already has the vault, and answers for it.
        if self.instance.is_err() {
            return;
        }
        let (ctx, browser) = (ctx.clone(), self.browser.clone());
        let wake = move || {
            if browser.is_asking() {
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                    egui::UserAttentionType::Informational,
                ));
            }
            ctx.request_repaint();
        };
        if let Err(e) = self.browser.listen(pipe, wake) {
            self.unlock_error = Some(format!("The browser extension won't work: {e}"));
        }
    }

    /// Call after any change, so the extension sees the same logins.
    fn share_logins(&self) {
        if let Some(vault) = &self.vault {
            self.browser.share(vault.data());
        }
    }

    fn lock(&mut self, ctx: &egui::Context) {
        self.vault = None;
        self.browser.lock();
        self.draft = None;
        self.modal = None;
        self.modal_error = None;
        self.show(View::Favorites);
        self.environment = Environment::All;
        self.markdown = CommonMarkCache::default();
        self.status = None;
        self.password.zeroize();
        self.confirm.zeroize();
        self.unlock_error = None;
        self.focus_password = true;
        self.clipboard.clear();
        // Text fields keep their undo history here.
        ctx.data_mut(|d| d.clear());
    }

    fn set_status(&mut self, text: impl Into<String>, is_error: bool) {
        self.status = Some(Status {
            text: text.into(),
            is_error,
            since: Instant::now(),
        });
    }

    /// Saves a change, reporting the outcome in the status bar.
    fn save(&mut self, done: &str, change: impl FnOnce(&mut Data)) -> bool {
        let Some(vault) = &mut self.vault else {
            return false;
        };
        match vault.update(change) {
            Ok(()) => {
                self.share_logins();
                self.set_status(done, false);
                true
            }
            Err(e) => {
                self.set_status(format!("Not saved. {e}"), true);
                false
            }
        }
    }

    /// A fresh id, or `None` with the failure shown in the status bar.
    fn new_id(&mut self) -> Option<u64> {
        vault::new_id()
            .map_err(|e| self.set_status(e.to_string(), true))
            .ok()
    }

    // ---- Lock screen ----------------------------------------------------

    fn lock_screen(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.24).max(24.0));
                ui.set_max_width(340.0);
                ui.with_layout(Layout::top_down(Align::LEFT), |ui| self.lock_form(ui));
            });
        });
    }

    fn lock_form(&mut self, ui: &mut Ui) {
        if let Err(message) = &self.instance {
            ui.heading("Can't open the vault");
            ui.label(message);
            return;
        }
        // If the path can't be checked, treat it as existing: opening reports why.
        let creating = matches!(self.path.try_exists(), Ok(false));
        if creating {
            ui.heading("Create your vault");
            ui.weak(
                "Your master password encrypts everything stored here. It can't be reset \
                 or recovered, so keep a copy somewhere safe.",
            );
        } else {
            ui.heading("Unlock your vault");
        }
        ui.add_space(12.0);

        let password = secret_input(ui, "Master password", &mut self.password);
        if std::mem::take(&mut self.focus_password) {
            password.request_focus();
        }
        let mut last = password;
        if creating {
            ui.weak(format!("At least {MIN_PASSWORD_CHARS} characters"));
            ui.add_space(4.0);
            last = secret_input(ui, "Repeat master password", &mut self.confirm);
        }
        if let Some(error) = &self.unlock_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.add_space(8.0);
        let label = if creating { "Create vault" } else { "Unlock" };
        let clicked = ui
            .add_sized([ui.available_width(), 36.0], primary_button(ui, label))
            .clicked();
        if clicked || submitted(ui, &last) {
            self.unlock(creating);
        }
    }

    fn unlock(&mut self, creating: bool) {
        if creating && *self.password != *self.confirm {
            self.unlock_error = Some("The passwords don't match.".into());
            return;
        }
        let result = if creating {
            Vault::create(&self.path, &self.password)
        } else {
            Vault::open(&self.path, &self.password)
        };
        match result {
            Ok(vault) => {
                let data = vault.data();
                self.view = match data.projects.first() {
                    Some(project) if !data.entries().any(|(_, e)| e.favorite) => {
                        View::Project(project.id)
                    }
                    _ => View::Favorites,
                };
                self.vault = Some(vault);
                self.share_logins();
                self.browser.keep_until(self.last_activity + LOCK_AFTER);
                self.unlock_error = None;
                self.password.zeroize();
                self.confirm.zeroize();
            }
            Err(e) => {
                self.unlock_error = Some(e.to_string());
                self.focus_password = true;
            }
        }
    }

    // ---- Main screen ----------------------------------------------------

    fn main_screen(&mut self, ctx: &egui::Context) {
        let mut actions = Vec::new();
        let editing = self.draft.is_some();
        let Some(vault) = &self.vault else { return };
        let data = vault.data();

        egui::TopBottomPanel::bottom("status")
            .frame(panel_frame(ctx).inner_margin(Margin::symmetric(16, 8)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add_enabled_ui(!editing, |ui| {
                        if ui.button("Lock").clicked() {
                            actions.push(Action::Lock);
                        }
                        if ui.button("Change master password").clicked() {
                            actions.push(Action::Open(Modal::ChangePassword {
                                current: Secret::default(),
                                new: Secret::default(),
                                confirm: Secret::default(),
                            }));
                        }
                    });
                    if let Some(status) = &self.status {
                        let color = if status.is_error {
                            ui.visuals().error_fg_color
                        } else {
                            ui.visuals().text_color()
                        };
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let text = RichText::new(&status.text).color(color);
                            ui.add(egui::Label::new(text).truncate());
                        });
                    }
                });
            });

        egui::SidePanel::left("projects")
            .exact_width(220.0)
            .resizable(false)
            .frame(panel_frame(ctx))
            .show(ctx, |ui| {
                ui.add_enabled_ui(!editing, |ui| sidebar(ui, data, self.view, &mut actions));
            });

        egui::SidePanel::left("entries")
            .exact_width(300.0)
            .resizable(false)
            .frame(panel_frame(ctx))
            .show(ctx, |ui| {
                ui.add_enabled_ui(!editing, |ui| {
                    ui.add(single_line(&mut self.search).hint_text("Search everything"));
                    ui.add_space(4.0);
                    let query = self.search.trim().to_lowercase();
                    if query.is_empty() {
                        list(
                            ui,
                            data,
                            self.view,
                            self.environment,
                            self.item,
                            &mut actions,
                        );
                    } else {
                        search_results(ui, data, &query, self.item, &mut actions);
                    }
                });
            });

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(ctx.style().visuals.panel_fill)
                    .inner_margin(Margin::same(24)),
            )
            .show(ctx, |ui| {
                // Scroll positions are kept per item.
                ScrollArea::vertical()
                    .id_salt((self.item, editing))
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        if let Some(draft) = &mut self.draft {
                            if let Some(project) = data.project(draft.project()) {
                                detail::edit_form(ui, draft, project, &mut actions);
                            }
                            return;
                        }
                        let Some(id) = self.item else {
                            ui.weak(match self.view {
                                View::Project(_) if data.projects.is_empty() => "",
                                _ => "Select something to see its details.",
                            });
                            return;
                        };
                        if let Some((project, entry)) = data.entry(id) {
                            detail::entry_view(ui, project, entry, self.reveal, &mut actions);
                        } else if let Some((project, doc)) = data.doc(id) {
                            detail::doc_view(ui, project, doc, &mut self.markdown, &mut actions);
                        } else if let Some(trashed) = data.trash.iter().find(|t| t.id == id) {
                            detail::trashed_view(ui, trashed, &mut actions);
                        }
                    });
            });

        for action in actions {
            self.apply(ctx, action);
        }
        self.show_modal(ctx);
        self.show_browser_request(ctx);
    }

    fn apply(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::Show(view) => self.show(view),
            Action::SelectItem(project, id) => {
                if self.view != View::Favorites || !self.search.trim().is_empty() {
                    self.view = View::Project(project);
                }
                self.item = Some(id);
                self.reveal = false;
            }
            Action::SelectTrashed(id) => self.item = Some(id),
            Action::Search(query) => self.search = query,
            Action::Filter(environment) => self.environment = environment,
            Action::NewEntry(project, kind) => {
                if let Some(id) = self.new_id() {
                    let mut entry = Entry::new(id, kind);
                    // Match the environment being looked at.
                    entry.environment = self.environment;
                    self.edit_entry(project, entry, true);
                }
            }
            Action::EditEntry(project, entry) => self.edit_entry(project, *entry, false),
            Action::NewDoc(project) => {
                if let Some(id) = self.new_id() {
                    let mut doc = Doc::default();
                    doc.id = id;
                    self.edit_doc(project, doc, true);
                }
            }
            Action::EditDoc(project, doc) => self.edit_doc(project, doc, false),
            Action::SaveDraft => self.save_draft(),
            Action::CancelDraft => self.draft = None,
            Action::Copy(what, text) => match self.clipboard.copy(&text) {
                Ok(()) => self.set_status(
                    format!(
                        "{what} copied. Clears in {} seconds.",
                        CLEAR_AFTER.as_secs()
                    ),
                    false,
                ),
                Err(e) => self.set_status(format!("Couldn't copy: {e}"), true),
            },
            Action::ToggleReveal => self.reveal = !self.reveal,
            Action::ToggleFavorite(id) => {
                self.save("Favorites updated", |d| {
                    if let Some(entry) = d.entry_mut(id) {
                        entry.favorite = !entry.favorite;
                    }
                });
            }
            Action::UseRevision(id, index) => {
                self.save("Previous value is in use again", |d| {
                    let Some((project, entry)) = d.entry(id) else {
                        return;
                    };
                    let (project, mut entry) = (project.id, entry.clone());
                    if let Some(revision) = entry.history.get(index).cloned() {
                        entry.username.clone_from(&revision.username);
                        entry.secret.clone_from(&revision.secret);
                        d.put_entry(project, entry, vault::now());
                    }
                });
                self.reveal = false;
            }
            Action::TrashItem(id) => {
                if let Some(trash_id) = self.new_id()
                    && self.save("Moved to trash", |d| {
                        d.trash_item(id, trash_id, vault::now());
                    })
                {
                    self.item = None;
                }
            }
            Action::Restore(id) => {
                if self.save("Restored", |d| d.restore(id)) {
                    self.item = None;
                }
            }
            Action::ImportFile { project, is_env } => self.pick_file(project, is_env),
            Action::Open(modal) => {
                self.modal = Some(modal);
                self.modal_error = None;
                self.focus_modal = true;
            }
            Action::Lock => self.lock(ctx),
        }
    }

    fn edit_entry(&mut self, project: u64, entry: Entry, is_new: bool) {
        self.search.zeroize();
        self.draft = Some(Draft::Entry(Box::new(EntryDraft {
            project,
            tags: entry.tags.join(", "),
            expires: entry.expires.map(date::format).unwrap_or_default(),
            entry,
            is_new,
            reveal: false,
            generator: Default::default(),
        })));
    }

    fn edit_doc(&mut self, project: u64, doc: Doc, is_new: bool) {
        self.search.zeroize();
        self.draft = Some(Draft::Doc(DocDraft {
            project,
            doc,
            is_new,
        }));
    }

    fn save_draft(&mut self) {
        let now = vault::now();
        let (id, saved) = match &self.draft {
            None => return,
            Some(Draft::Entry(draft)) => {
                let project = draft.project;
                let mut entry = draft.entry.clone();
                entry.name = entry.name.trim().to_owned();
                if entry.name.is_empty() {
                    self.set_status("Give this item a name before saving.", true);
                    return;
                }
                entry.expires = match draft.expires.trim() {
                    "" => None,
                    text => match date::parse(text) {
                        Some(days) => Some(days),
                        None => {
                            self.set_status("Write the expiry date as YYYY-MM-DD.", true);
                            return;
                        }
                    },
                };
                entry.tags.clear();
                for tag in draft.tags.split(',').map(str::trim) {
                    if !tag.is_empty() && !entry.tags.iter().any(|t| t == tag) {
                        entry.tags.push(tag.to_owned());
                    }
                }
                // Don't let the filter hide what was just saved.
                if entry.environment != Environment::All && self.environment != entry.environment {
                    self.environment = Environment::All;
                }
                let id = entry.id;
                (id, self.save("Saved", |d| d.put_entry(project, entry, now)))
            }
            Some(Draft::Doc(draft)) => {
                let project = draft.project;
                let mut doc = draft.doc.clone();
                doc.title = doc.title.trim().to_owned();
                if doc.title.is_empty() {
                    self.set_status("Give this document a title before saving.", true);
                    return;
                }
                let id = doc.id;
                (id, self.save("Saved", |d| d.put_doc(project, doc, now)))
            }
        };
        if saved {
            self.draft = None;
            self.item = Some(id);
            self.reveal = false;
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.vault.is_some() {
            // Checked before input counts as activity, so waking the PC or
            // restoring the window can't extend an expired session.
            if self.last_activity.elapsed() >= LOCK_AFTER {
                self.lock(ctx);
                self.unlock_error = Some("Locked after 5 minutes of inactivity.".into());
            } else {
                if ctx.input(|i| !i.events.is_empty()) {
                    self.last_activity = Instant::now();
                    self.browser.keep_until(self.last_activity + LOCK_AFTER);
                }
                ctx.request_repaint_after(LOCK_AFTER.saturating_sub(self.last_activity.elapsed()));
            }
        } else {
            self.last_activity = Instant::now();
        }

        if let Some(status) = &self.status {
            match STATUS_FOR.checked_sub(status.since.elapsed()) {
                Some(left) if !left.is_zero() => ctx.request_repaint_after(left),
                _ => self.status = None,
            }
        }

        if self.draft.is_some() && ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.set_status("Save or cancel your changes before closing.", true);
        }

        if self.vault.is_some() {
            self.main_screen(ctx);
        } else {
            self.lock_screen(ctx);
        }
    }
}

// ---- Panels -------------------------------------------------------------

fn sidebar(ui: &mut Ui, data: &Data, view: View, actions: &mut Vec<Action>) {
    let mut link = |ui: &mut Ui, target: View, title: &str, subtitle: &str| {
        if row(ui, view == target, title, subtitle, false).clicked() {
            actions.push(Action::Show(target));
        }
    };
    let favorites = data.entries().filter(|(_, e)| e.favorite).count();
    let mut create = None;
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        link(ui, View::Favorites, "Favorites", &count(favorites));
        for (space, title, button) in [
            (Space::Personal, "Personal", "New folder"),
            (Space::Project, "Projects", "New project"),
        ] {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.strong(title);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(button).clicked() {
                        create = Some(space);
                    }
                });
            });
            for project in data.projects.iter().filter(|p| p.space == space) {
                let total = project.entries.len() + project.docs.len();
                link(ui, View::Project(project.id), &project.name, &count(total));
            }
        }
        ui.add_space(10.0);
        link(ui, View::Trash, "Trash", &count(data.trash.len()));
    });
    if let Some(space) = create {
        actions.push(Action::Open(Modal::NewProject(space, String::new())));
    }
}

fn count(n: usize) -> String {
    if n == 0 {
        "Empty".into()
    } else {
        plural(n, "item")
    }
}

fn list(
    ui: &mut Ui,
    data: &Data,
    view: View,
    environment: Environment,
    selected: Option<u64>,
    actions: &mut Vec<Action>,
) {
    match view {
        View::Favorites => {
            ui.strong("Favorites");
            let favorites: Vec<_> = data.entries().filter(|(_, e)| e.favorite).collect();
            if favorites.is_empty() {
                ui.weak(if data.projects.is_empty() {
                    "Create a personal folder or a project to get started."
                } else {
                    "Open an item and choose “Add to favorites” to keep it here."
                });
            }
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for (project, entry) in favorites {
                    entry_row(ui, project, entry, true, selected, actions);
                }
            });
        }
        View::Trash => {
            ui.horizontal(|ui| {
                ui.strong("Trash");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !data.trash.is_empty() && ui.button("Empty").clicked() {
                        actions.push(Action::Open(Modal::Purge(None)));
                    }
                });
            });
            if data.trash.is_empty() {
                ui.weak("Deleted items stay here until you empty the trash.");
            }
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for trashed in data.trash.iter().rev() {
                    let from = if trashed.whole_project {
                        "Everything in it"
                    } else {
                        &trashed.project.name
                    };
                    if row(
                        ui,
                        selected == Some(trashed.id),
                        trashed.title(),
                        from,
                        false,
                    )
                    .clicked()
                    {
                        actions.push(Action::SelectTrashed(trashed.id));
                    }
                }
            });
        }
        View::Project(id) => {
            if let Some(project) = data.project(id) {
                project_list(ui, project, environment, selected, actions);
            }
        }
    }
}

fn project_list(
    ui: &mut Ui,
    project: &Project,
    environment: Environment,
    selected: Option<u64>,
    actions: &mut Vec<Action>,
) {
    let is_project = project.space == Space::Project;
    ui.add(egui::Label::new(RichText::new(&project.name).strong()).truncate());
    ui.horizontal(|ui| {
        ui.menu_button("Add", |ui| {
            if ui.button("Login").clicked() {
                actions.push(Action::NewEntry(project.id, Kind::Password));
            }
            if ui.button("Secret or API key").clicked() {
                actions.push(Action::NewEntry(project.id, Kind::Secret));
            }
            if ui.button("Document").clicked() {
                actions.push(Action::NewDoc(project.id));
            }
        });
        ui.menu_button("Import", |ui| {
            if ui.button("Passwords (CSV)").clicked() {
                actions.push(Action::ImportFile {
                    project: project.id,
                    is_env: false,
                });
            }
            if is_project && ui.button(".env file").clicked() {
                actions.push(Action::ImportFile {
                    project: project.id,
                    is_env: true,
                });
            }
        });
        if is_project && ui.button("Export").clicked() {
            let environment = match environment {
                Environment::All => Environment::Development,
                specific => specific,
            };
            actions.push(Action::Open(Modal::ExportEnv {
                project: project.id,
                environment,
            }));
        }
        ui.menu_button("More", |ui| {
            if ui.button("Rename").clicked() {
                let name = project.name.clone();
                actions.push(Action::Open(Modal::RenameProject(project.id, name)));
            }
            if ui.button("Move to trash").clicked() {
                actions.push(Action::Open(Modal::TrashProject(project.id)));
            }
        });
    });
    // Personal folders have no environments, so the filter must not apply.
    let environment = if is_project {
        environment
    } else {
        Environment::All
    };
    if is_project {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for (option, label) in [
                (Environment::All, "All"),
                (Environment::Development, "Dev"),
                (Environment::Staging, "Staging"),
                (Environment::Production, "Production"),
            ] {
                if ui.selectable_label(environment == option, label).clicked() {
                    actions.push(Action::Filter(option));
                }
            }
        });
    }
    ui.add_space(4.0);

    let mut entries: Vec<&Entry> = project
        .entries
        .iter()
        .filter(|e| {
            environment == Environment::All
                || e.environment == Environment::All
                || e.environment == environment
        })
        .collect();
    entries.sort_by_cached_key(|e| (!e.favorite, e.name.to_lowercase()));
    if project.entries.is_empty() && project.docs.is_empty() {
        ui.weak("Nothing here yet. Add something, or import what you have.");
    } else if entries.is_empty() && !project.entries.is_empty() {
        ui.weak("No items for this environment.");
    }
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for entry in entries {
            entry_row(ui, project, entry, false, selected, actions);
        }
        if !project.docs.is_empty() {
            ui.add_space(8.0);
            ui.strong("Documents");
            for doc in &project.docs {
                doc_row(ui, project, doc, false, selected, actions);
            }
        }
    });
}

fn search_results(
    ui: &mut Ui,
    data: &Data,
    query: &str,
    selected: Option<u64>,
    actions: &mut Vec<Action>,
) {
    let has = |text: &String| text.to_lowercase().contains(query);
    let entries: Vec<_> = data
        .entries()
        .filter(|(p, e)| {
            [
                &p.name,
                &e.name,
                &e.username,
                &e.url,
                &e.purpose,
                &e.used_in,
            ]
            .into_iter()
            .chain(&e.tags)
            .any(has)
        })
        .collect();
    let docs: Vec<_> = data
        .projects
        .iter()
        .flat_map(|p| p.docs.iter().map(move |d| (p, d)))
        .filter(|(p, d)| [&p.name, &d.title, &d.body].into_iter().any(has))
        .collect();
    if entries.is_empty() && docs.is_empty() {
        ui.weak("No matches.");
    }
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for (project, entry) in entries {
            entry_row(ui, project, entry, true, selected, actions);
        }
        for (project, doc) in docs {
            doc_row(ui, project, doc, true, selected, actions);
        }
    });
}

fn entry_row(
    ui: &mut Ui,
    project: &Project,
    entry: &Entry,
    show_project: bool,
    selected: Option<u64>,
    actions: &mut Vec<Action>,
) {
    let mut parts = Vec::new();
    if show_project {
        parts.push(project.name.clone());
    }
    if !entry.username.is_empty() {
        parts.push(entry.username.clone());
    } else if !show_project {
        parts.push(kind_label(entry.kind).into());
    }
    if entry.environment != Environment::All {
        parts.push(entry.environment.label().into());
    }
    let mut warn = false;
    if let Some((text, true)) = expiry(entry) {
        // First, so it's never the part that gets cut off.
        parts.insert(0, text);
        warn = true;
    }
    let is_selected = selected == Some(entry.id);
    if row(ui, is_selected, &entry.name, &parts.join(", "), warn).clicked() {
        actions.push(Action::SelectItem(project.id, entry.id));
    }
}

fn doc_row(
    ui: &mut Ui,
    project: &Project,
    doc: &Doc,
    show_project: bool,
    selected: Option<u64>,
    actions: &mut Vec<Action>,
) {
    let subtitle = if show_project {
        format!("Document in {}", project.name)
    } else {
        "Document".into()
    };
    if row(ui, selected == Some(doc.id), &doc.title, &subtitle, false).clicked() {
        actions.push(Action::SelectItem(project.id, doc.id));
    }
}
