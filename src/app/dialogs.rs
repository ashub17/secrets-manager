//! Dialogs, and the file import and export they lead to.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Frame, Margin, ScrollArea, Ui};
use zeroize::{Zeroize, Zeroizing};

use super::detail::environment_picker;
use super::widgets::*;
use super::{App, Secret, View};
use crate::clipboard::CLEAR_AFTER;
use crate::dotenv;
use crate::import::{self, Row, Status};
use crate::model::{Data, Environment, Project, Space};
use crate::vault::{self, MIN_PASSWORD_CHARS, Vault};

pub enum Modal {
    NewProject(Space, String),
    RenameProject(u64, String),
    TrashProject(u64),
    /// Permanently deletes one thing from the trash, or everything.
    Purge(Option<u64>),
    ChangePassword {
        current: Secret,
        new: Secret,
        confirm: Secret,
    },
    ImportLogins {
        project: u64,
        file: PathBuf,
        rows: Vec<Row>,
    },
    ImportEnv {
        project: u64,
        environment: Environment,
        vars: Vec<(String, dotenv::Value)>,
    },
    ExportEnv {
        project: u64,
        environment: Environment,
    },
    /// Offers to delete a password export once it has been imported.
    DeleteFile(PathBuf, String),
}

impl Modal {
    fn title(&self) -> &'static str {
        match self {
            Self::NewProject(Space::Project, _) => "New project",
            Self::NewProject(Space::Personal, _) => "New personal folder",
            Self::RenameProject(..) => "Rename",
            Self::TrashProject(_) => "Move to trash?",
            Self::Purge(Some(_)) => "Delete permanently?",
            Self::Purge(None) => "Empty the trash?",
            Self::ChangePassword { .. } => "Change master password",
            Self::ImportLogins { .. } => "Import passwords",
            Self::ImportEnv { .. } => "Import .env file",
            Self::ExportEnv { .. } => "Export .env file",
            Self::DeleteFile(..) => "Delete the exported file?",
        }
    }

    /// The confirming button, and whether it destroys something.
    fn confirm(&self) -> (&'static str, bool) {
        match self {
            Self::NewProject(..) => ("Create", false),
            Self::RenameProject(..) => ("Save name", false),
            Self::TrashProject(_) => ("Move all to trash", false),
            Self::Purge(Some(_)) => ("Delete forever", true),
            Self::Purge(None) => ("Empty trash", true),
            Self::ChangePassword { .. } => ("Change password", false),
            Self::ImportLogins { .. } => ("Import logins", false),
            Self::ImportEnv { .. } => ("Import variables", false),
            Self::ExportEnv { .. } => ("Save file", false),
            Self::DeleteFile(..) => ("Delete file", true),
        }
    }

    fn cancel(&self) -> &'static str {
        match self {
            Self::DeleteFile(..) => "Keep file",
            _ => "Cancel",
        }
    }
}

impl App {
    pub(super) fn show_modal(&mut self, ctx: &egui::Context) {
        let Some(mut modal) = self.modal.take() else {
            return;
        };
        let focus = std::mem::take(&mut self.focus_modal);
        let mut confirmed = false;
        let mut cancelled = false;
        let mut copy = None;

        let response = egui::Modal::new("dialog".into())
            .frame(Frame::popup(&ctx.style()).inner_margin(Margin::same(20)))
            .show(ctx, |ui| {
                let wide = matches!(modal, Modal::ImportLogins { .. } | Modal::ImportEnv { .. });
                ui.set_width(if wide { 520.0 } else { 360.0 });
                ui.heading(modal.title());
                ui.add_space(8.0);
                if let Some(vault) = &self.vault {
                    confirmed = body(ui, &mut modal, vault.data(), focus);
                }
                if let Some(error) = &self.modal_error {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let (label, danger) = modal.confirm();
                    let button = if danger {
                        danger_button(label)
                    } else {
                        primary_button(ui, label)
                    };
                    confirmed |= ui.add(button).clicked();
                    if let Modal::ExportEnv {
                        project,
                        environment,
                    } = &modal
                        && ui.button("Copy").clicked()
                    {
                        copy = Some((*project, *environment));
                    }
                    cancelled = ui.button(modal.cancel()).clicked();
                });
            });
        cancelled |= response.should_close();

        if let Some((project, environment)) = copy {
            self.copy_env(project, environment);
            return;
        }
        if confirmed {
            match self.confirm_modal(&mut modal) {
                // A confirmed dialog may lead to another, already in `self.modal`.
                Ok(()) => return,
                Err(error) => self.modal_error = Some(error),
            }
        } else if cancelled {
            self.modal_error = None;
            return;
        }
        self.modal = Some(modal);
    }

    /// Asks whether the browser extension may have logins. Kept apart from the
    /// other dialogs so that it can't replace one that's open.
    pub(super) fn show_browser_request(&mut self, ctx: &egui::Context) {
        if self.modal.is_some() || !self.browser.is_asking() {
            return;
        }
        egui::Modal::new("browser".into())
            .frame(Frame::popup(&ctx.style()).inner_margin(Margin::same(20)))
            .show(ctx, |ui| {
                ui.set_width(360.0);
                ui.heading("Connect your browser?");
                ui.add_space(8.0);
                ui.label(
                    "The Secrets Manager extension wants to fill in your logins. It can get \
                     the ones saved for a page while the vault is unlocked, until you close \
                     this app.",
                );
                ui.label("If you didn't just click the extension, don't allow it.");
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.add(primary_button(ui, "Allow")).clicked() {
                        self.browser.decide(true);
                    }
                    if ui.button("Don't allow").clicked() {
                        self.browser.decide(false);
                    }
                });
            });
    }

    /// Carries out a dialog. An error keeps it open.
    fn confirm_modal(&mut self, modal: &mut Modal) -> Result<(), String> {
        let vault = self.vault.as_mut().ok_or("The vault is locked.")?;
        let valid_name = |name: &str| match name.trim() {
            "" => Err("Enter a name.".to_owned()),
            name => Ok(name.to_owned()),
        };
        let text = |e: vault::Error| e.to_string();
        let done = match modal {
            Modal::NewProject(space, name) => {
                let name = valid_name(name)?;
                let id = vault::new_id().map_err(text)?;
                let space = *space;
                vault
                    .update(|d| {
                        d.projects.push(Project {
                            id,
                            name,
                            space,
                            ..Default::default()
                        });
                    })
                    .map_err(text)?;
                self.show(View::Project(id));
                "Created".to_owned()
            }
            Modal::RenameProject(id, name) => {
                let name = valid_name(name)?;
                vault
                    .update(|d| {
                        if let Some(project) = d.project_mut(*id) {
                            project.name = name;
                        }
                    })
                    .map_err(text)?;
                "Renamed".to_owned()
            }
            Modal::TrashProject(id) => {
                let trash_id = vault::new_id().map_err(text)?;
                vault
                    .update(|d| d.trash_project(*id, trash_id, vault::now()))
                    .map_err(text)?;
                let next = vault.data().projects.first().map(|p| p.id);
                self.show(next.map_or(View::Favorites, View::Project));
                "Moved to trash".to_owned()
            }
            Modal::Purge(which) => {
                vault
                    .update(|d| d.trash.retain(|t| which.is_some_and(|id| t.id != id)))
                    .map_err(text)?;
                self.item = None;
                "Deleted permanently".to_owned()
            }
            Modal::ChangePassword {
                current,
                new,
                confirm,
            } => {
                if **new != **confirm {
                    return Err("The new passwords don't match.".into());
                }
                vault.change_password(current, new).map_err(|e| match e {
                    vault::Error::WrongPasswordOrCorrupt => {
                        "The current password is wrong.".to_owned()
                    }
                    e => e.to_string(),
                })?;
                "Master password changed".to_owned()
            }
            Modal::ImportLogins {
                project,
                file,
                rows,
            } => {
                let count = import_rows(vault, *project, rows)?;
                let done = format!("Imported {}", plural(count, "login"));
                let next = Modal::DeleteFile(std::mem::take(file), done.clone());
                self.show(View::Project(*project));
                self.modal = Some(next);
                done
            }
            Modal::ImportEnv {
                project,
                environment,
                vars,
            } => {
                let current = vault
                    .data()
                    .project(*project)
                    .ok_or("The project is gone.")?;
                let rows = import::env(vars, current, *environment)?;
                let count = import_rows(vault, *project, &rows)?;
                self.show(View::Project(*project));
                format!("Imported {}", plural(count, "secret"))
            }
            Modal::ExportEnv {
                project,
                environment,
            } => {
                let current = vault
                    .data()
                    .project(*project)
                    .ok_or("The project is gone.")?;
                let export = import::export_env(current, *environment);
                if export.count == 0 {
                    return Err("There are no secrets to export.".into());
                }
                let chosen = rfd::FileDialog::new()
                    .set_title("Save .env file")
                    .set_file_name(".env")
                    .save_file();
                // Cancelling the file dialog goes back to this one.
                let Some(path) = chosen else {
                    self.modal_error = None;
                    self.modal = Some(Modal::ExportEnv {
                        project: *project,
                        environment: *environment,
                    });
                    return Ok(());
                };
                std::fs::write(&path, export.text.as_bytes())
                    .map_err(|e| format!("Couldn't save the file: {e}"))?;
                format!("Saved {}", plural(export.count, "secret"))
            }
            Modal::DeleteFile(path, _) => {
                std::fs::remove_file(&*path)
                    .map_err(|e| format!("Couldn't delete the file: {e}"))?;
                "File deleted".to_owned()
            }
        };
        self.modal_error = None;
        self.share_logins();
        self.set_status(done, false);
        Ok(())
    }

    fn copy_env(&mut self, project: u64, environment: Environment) {
        let Some(project) = self.vault.as_ref().and_then(|v| v.data().project(project)) else {
            return;
        };
        let export = import::export_env(project, environment);
        if export.count == 0 {
            self.set_status("There are no secrets to copy.", true);
            return;
        }
        match self.clipboard.copy(&export.text) {
            Ok(()) => self.set_status(
                format!(
                    "Copied {}. Clears in {} seconds.",
                    plural(export.count, "secret"),
                    CLEAR_AFTER.as_secs()
                ),
                false,
            ),
            Err(e) => self.set_status(format!("Couldn't copy: {e}"), true),
        }
    }

    pub(super) fn pick_file(&mut self, project: u64, is_env: bool) {
        let dialog = rfd::FileDialog::new();
        let dialog = if is_env {
            // `.env` has no extension to filter on.
            dialog.set_title("Choose a .env file")
        } else {
            dialog
                .set_title("Choose a password export")
                .add_filter("CSV files", &["csv"])
        };
        if let Some(path) = dialog.pick_file() {
            self.open_import(project, &path, is_env);
        }
    }

    /// Reads a file and shows what importing it would do.
    pub(super) fn open_import(&mut self, project: u64, path: &Path, is_env: bool) {
        let Some(vault) = &self.vault else { return };
        let read = || -> Result<Modal, String> {
            let bytes = std::fs::read(path)
                .map(Zeroizing::new)
                .map_err(|e| format!("Couldn't open the file: {e}"))?;
            if is_env {
                let text = std::str::from_utf8(&bytes).map_err(|_| "The file isn't text.")?;
                let vars = dotenv::parse(text)?;
                if vars.is_empty() {
                    return Err("The file has no variables in it.".into());
                }
                Ok(Modal::ImportEnv {
                    project,
                    environment: Environment::Development,
                    vars,
                })
            } else {
                Ok(Modal::ImportLogins {
                    project,
                    file: path.to_owned(),
                    rows: import::logins(&bytes, vault.data())?,
                })
            }
        };
        match read() {
            Ok(modal) => {
                self.modal = Some(modal);
                self.modal_error = None;
            }
            Err(e) => self.set_status(e, true),
        }
    }

    pub(super) fn show(&mut self, view: View) {
        self.view = view;
        self.item = None;
        self.reveal = false;
        self.search.zeroize();
    }
}

/// Saves the chosen rows in one go and returns how many there were.
fn import_rows(vault: &mut Vault, project: u64, rows: &[Row]) -> Result<usize, String> {
    let chosen: Vec<_> = rows.iter().filter(|r| r.include).collect();
    if chosen.is_empty() {
        return Err("There's nothing to import.".into());
    }
    let now = vault::now();
    vault
        .update(|d| {
            for row in &chosen {
                d.put_entry(project, row.entry.clone(), now);
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(chosen.len())
}

/// Draws a dialog's contents. Returns whether Enter confirmed it.
fn body(ui: &mut Ui, modal: &mut Modal, data: &Data, focus: bool) -> bool {
    match modal {
        Modal::NewProject(_, name) | Modal::RenameProject(_, name) => {
            let input = text_field(ui, "Name", "", name);
            if focus {
                input.request_focus();
            }
            return submitted(ui, &input);
        }
        Modal::TrashProject(id) => {
            if let Some(project) = data.project(*id) {
                ui.label(format!(
                    "“{}” moves to the trash with its {} and {}. You can restore it from there.",
                    project.name,
                    plural(project.entries.len(), "item"),
                    plural(project.docs.len(), "document")
                ));
            }
        }
        Modal::Purge(Some(id)) => {
            if let Some(trashed) = data.trash.iter().find(|t| t.id == *id) {
                ui.label(format!(
                    "“{}” can't be restored after this.",
                    trashed.title()
                ));
            }
        }
        Modal::Purge(None) => {
            ui.label(format!(
                "{} can't be restored after this.",
                plural(data.trash.len(), "deleted thing")
            ));
        }
        Modal::ChangePassword {
            current,
            new,
            confirm,
        } => {
            let first = secret_input(ui, "Current password", current);
            if focus {
                first.request_focus();
            }
            secret_input(ui, "New password", new);
            ui.weak(format!("At least {MIN_PASSWORD_CHARS} characters"));
            let last = secret_input(ui, "Repeat new password", confirm);
            return submitted(ui, &last);
        }
        Modal::ImportLogins { project, rows, .. } => {
            let count = |status| rows.iter().filter(|r| r.status == status).count();
            let name = data.project(*project).map_or("", |p| &p.name);
            ui.label(format!(
                "Found {}: {} new, {} already stored, {} with a different password. \
                 Ticked logins go into “{name}”.",
                plural(rows.len(), "login"),
                count(Status::New),
                count(Status::Stored),
                count(Status::Different),
            ));
            ui.add_space(8.0);
            let height = ui.spacing().interact_size.y.max(24.0);
            ScrollArea::vertical().max_height(300.0).show_rows(
                ui,
                height,
                rows.len(),
                |ui, range| {
                    for row in &mut rows[range] {
                        import_row(ui, row, "Stored with another password");
                    }
                },
            );
        }
        Modal::ImportEnv {
            project,
            environment,
            vars,
        } => {
            labelled(ui, "Environment", |ui| {
                environment_picker(ui, environment, true)
            });
            if let Some(project) = data.project(*project)
                && let Ok(mut rows) = import::env(vars, project, *environment)
            {
                ui.label("Replaced values are kept under “Previous values”.");
                ui.add_space(8.0);
                ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    for row in &mut rows {
                        ui.horizontal(|ui| {
                            ui.monospace(&row.entry.name);
                            ui.weak(status_text(row.status, "Replaces the stored value"));
                        });
                    }
                });
            }
        }
        Modal::ExportEnv {
            project,
            environment,
        } => {
            labelled(ui, "Environment", |ui| {
                environment_picker(ui, environment, false)
            });
            if let Some(project) = data.project(*project) {
                let export = import::export_env(project, *environment);
                ui.label(format!(
                    "Writes {} as plain text that anyone with the file can read. \
                     Keep it out of version control.",
                    plural(export.count, "secret")
                ));
                if !export.skipped.is_empty() {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        format!(
                            "Left out, because the name can't be a variable: {}",
                            export.skipped.join(", ")
                        ),
                    );
                }
            }
        }
        Modal::DeleteFile(path, done) => {
            ui.label(format!(
                "{done}. The export still holds your passwords, unencrypted:"
            ));
            ui.monospace(path.display().to_string());
            ui.label("Deleting it doesn't use the Recycle Bin.");
        }
    }
    false
}

fn import_row(ui: &mut Ui, row: &mut Row, different: &str) {
    ui.horizontal(|ui| {
        ui.checkbox(&mut row.include, &row.entry.name);
        let mut detail = row.entry.username.clone();
        let status = status_text(row.status, different);
        if !status.is_empty() {
            if !detail.is_empty() {
                detail += ", ";
            }
            detail += status;
        }
        ui.add(egui::Label::new(egui::RichText::new(detail).weak()).truncate());
    });
}

fn status_text(status: Status, different: &str) -> &str {
    match status {
        Status::New => "",
        Status::Stored => "Already stored",
        Status::Different => different,
    }
}
