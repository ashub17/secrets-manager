//! The right-hand side: showing and editing one item, document or deletion.

use eframe::egui::{self, CollapsingHeader, ComboBox, Key, RichText, TextStyle, Ui};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use zeroize::{Zeroize, Zeroizing};

use super::widgets::*;
use super::{Action, DocDraft, Draft, EntryDraft, Modal};
use crate::model::{Doc, Entry, Environment, Kind, Project, Space, Trashed};
use crate::{date, generator, sites, vault};

// ---- Entries ------------------------------------------------------------

pub fn entry_view(
    ui: &mut Ui,
    project: &Project,
    entry: &Entry,
    reveal: bool,
    actions: &mut Vec<Action>,
) {
    ui.heading(&entry.name);
    let mut summary = format!("{} in {}", kind_label(entry.kind), project.name);
    if entry.environment != Environment::All {
        summary += &format!(", {}", entry.environment.label());
    }
    let age = vault::now().saturating_sub(entry.updated_at);
    ui.weak(format!("{summary}, updated {}", time_ago(age)));
    if let Some((text, urgent)) = expiry(entry) {
        if urgent {
            ui.colored_label(ui.visuals().warn_fg_color, text);
        } else {
            ui.weak(text);
        }
    }
    if !entry.tags.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for tag in &entry.tags {
                if ui.small_button(tag).on_hover_text("Find items").clicked() {
                    actions.push(Action::Search(tag.clone()));
                }
            }
        });
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button("Edit").clicked() {
            actions.push(Action::EditEntry(project.id, Box::new(entry.clone())));
        }
        let favorite = if entry.favorite {
            "Remove from favorites"
        } else {
            "Add to favorites"
        };
        if ui.button(favorite).clicked() {
            actions.push(Action::ToggleFavorite(entry.id));
        }
        if ui.button("Move to trash").clicked() {
            actions.push(Action::TrashItem(entry.id));
        }
    });
    ui.add_space(12.0);

    if !entry.username.is_empty() {
        value_field(ui, "Username", &entry.username, false, |ui| {
            copy_button(ui, "Username", &entry.username, actions);
        });
    }
    if !entry.secret.is_empty() {
        let label = secret_label(entry.kind);
        value_field(ui, label, masked(&entry.secret, reveal), true, |ui| {
            copy_button(ui, label, &entry.secret, actions);
            if ui.button(if reveal { "Hide" } else { "Show" }).clicked() {
                actions.push(Action::ToggleReveal);
            }
        });
    }
    if !entry.url.is_empty() {
        value_field(ui, "URL", &entry.url, false, |ui| {
            copy_button(ui, "URL", &entry.url, actions);
            let is_web = entry.url.starts_with("https://") || entry.url.starts_with("http://");
            if is_web && ui.button("Open").clicked() {
                ui.ctx().open_url(egui::OpenUrl::new_tab(&entry.url));
            }
        });
    }
    for (label, value) in [
        ("Purpose", &entry.purpose),
        ("Owner", &entry.owner),
        ("Used in", &entry.used_in),
        ("How to replace it", &entry.rotation),
        ("Notes", &entry.notes),
    ] {
        if !value.is_empty() {
            value_field(ui, label, value, false, |_| {});
        }
    }

    if !entry.history.is_empty() {
        CollapsingHeader::new(format!("Previous values ({})", entry.history.len()))
            .id_salt(("history", entry.id))
            .show(ui, |ui| {
                for (i, revision) in entry.history.iter().enumerate() {
                    let age = vault::now().saturating_sub(revision.replaced_at);
                    let mut label = format!("Replaced {}", time_ago(age));
                    if revision.username != entry.username {
                        label += &format!(", username “{}”", revision.username);
                    }
                    let shown = masked(&revision.secret, reveal);
                    value_field(ui, &label, shown, true, |ui| {
                        copy_button(ui, "Previous value", &revision.secret, actions);
                        if ui.button("Use this again").clicked() {
                            actions.push(Action::UseRevision(entry.id, i));
                        }
                    });
                }
            });
    }
}

/// A fixed-width mask, so it doesn't give away the length.
fn masked(secret: &str, reveal: bool) -> &str {
    if reveal {
        secret
    } else {
        "••••••••••••••••"
    }
}

fn value_field(ui: &mut Ui, label: &str, value: &str, mono: bool, buttons: impl FnOnce(&mut Ui)) {
    ui.weak(label);
    let text = RichText::new(value);
    ui.add(egui::Label::new(if mono { text.monospace() } else { text }).wrap());
    ui.horizontal(buttons);
    ui.add_space(8.0);
}

fn copy_button(ui: &mut Ui, what: &'static str, text: &str, actions: &mut Vec<Action>) {
    if ui.button("Copy").clicked() {
        actions.push(Action::Copy(what, Zeroizing::new(text.to_owned())));
    }
}

pub fn edit_form(ui: &mut Ui, draft: &mut Draft, project: &Project, actions: &mut Vec<Action>) {
    match draft {
        Draft::Entry(draft) => entry_form(ui, draft, project.space),
        Draft::Doc(draft) => doc_form(ui, draft, project),
    }
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        let ctrl_s = ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::S));
        if ui.add(primary_button(ui, "Save")).clicked() || ctrl_s {
            actions.push(Action::SaveDraft);
        }
        if ui.button("Cancel").clicked() {
            actions.push(Action::CancelDraft);
        }
    });
}

fn entry_form(ui: &mut Ui, draft: &mut EntryDraft, space: Space) {
    let entry = &mut draft.entry;
    let kind = entry.kind;
    ui.heading(match (draft.is_new, kind) {
        (true, Kind::Password) => "New login",
        (true, Kind::Secret) => "New secret",
        (false, Kind::Password) => "Edit login",
        (false, Kind::Secret) => "Edit secret",
    });
    ui.add_space(8.0);
    ui.set_max_width(ui.available_width().min(560.0));

    let hint = match kind {
        Kind::Password => "Type a website or any name",
        Kind::Secret => "STRIPE_SECRET_KEY",
    };
    text_field(ui, "Name", hint, &mut entry.name);
    if draft.is_new && kind == Kind::Password && entry.url.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for site in sites::matching(&entry.name).take(8) {
                if ui.small_button(site.name).clicked() {
                    entry.name = site.name.into();
                    entry.url = site.url.into();
                }
            }
        });
        ui.add_space(4.0);
    }
    if kind == Kind::Password {
        text_field(ui, "Username", "", &mut entry.username);
    }

    labelled(ui, secret_label(kind), |ui| {
        // Secrets may span lines (PEM keys); a single-line field would strip breaks.
        let edit = match kind {
            Kind::Password => single_line(&mut entry.secret),
            Kind::Secret => multi_line(&mut entry.secret, 3),
        };
        ui.add(edit.password(!draft.reveal).font(TextStyle::Monospace))
    });
    ui.horizontal_wrapped(|ui| {
        if ui
            .button(if draft.reveal { "Hide" } else { "Show" })
            .clicked()
        {
            draft.reveal = !draft.reveal;
        }
        if ui.button("Generate").clicked()
            && let Ok(mut password) = generator::generate(draft.generator)
        {
            entry.secret.zeroize();
            std::mem::swap(&mut entry.secret, &mut *password);
            draft.reveal = true;
        }
        let options = &mut draft.generator;
        ui.add(egui::DragValue::new(&mut options.length).range(8..=128))
            .on_hover_text("Length: drag, or click to type");
        ui.label("characters");
        ui.checkbox(&mut options.upper, "A-Z");
        ui.checkbox(&mut options.digits, "0-9");
        ui.checkbox(&mut options.symbols, "Symbols");
    });
    ui.add_space(8.0);

    if kind == Kind::Password {
        text_field(ui, "URL", "https://", &mut entry.url);
    }
    if space == Space::Project {
        labelled(ui, "Environment", |ui| {
            environment_picker(ui, &mut entry.environment, true)
        });
    }
    text_field(ui, "Tags", "work, banking", &mut draft.tags);

    labelled(ui, "Expires", |ui| {
        ui.horizontal(|ui| {
            let input = ui.add(
                single_line(&mut draft.expires)
                    .hint_text("YYYY-MM-DD")
                    .desired_width(110.0),
            );
            for (label, days) in [("In 90 days", 90), ("In a year", 365)] {
                if ui.button(label).clicked() {
                    draft.expires = date::format(date::today() + days);
                }
            }
            input
        })
        .inner
    });

    // Open by default for secrets, where these matter most.
    CollapsingHeader::new("Details")
        .default_open(kind == Kind::Secret)
        .show(ui, |ui| {
            text_field(ui, "Purpose", "What this is for", &mut entry.purpose);
            text_field(ui, "Owner", "Who to ask about it", &mut entry.owner);
            text_field(
                ui,
                "Used in",
                "Services, servers, repositories",
                &mut entry.used_in,
            );
            labelled(ui, "How to replace it", |ui| {
                ui.add(multi_line(&mut entry.rotation, 2))
            });
        });
    ui.add_space(4.0);
    labelled(ui, "Notes", |ui| ui.add(multi_line(&mut entry.notes, 3)));
}

pub fn environment_picker(
    ui: &mut Ui,
    environment: &mut Environment,
    include_all: bool,
) -> egui::Response {
    ComboBox::from_id_salt("environment")
        .selected_text(environment.label())
        .width(180.0)
        .show_ui(ui, |ui| {
            if include_all {
                ui.selectable_value(environment, Environment::All, Environment::All.label());
            }
            for option in Environment::SPECIFIC {
                ui.selectable_value(environment, option, option.label());
            }
        })
        .response
}

// ---- Documents ----------------------------------------------------------

pub fn doc_view(
    ui: &mut Ui,
    project: &Project,
    doc: &Doc,
    cache: &mut CommonMarkCache,
    actions: &mut Vec<Action>,
) {
    ui.heading(&doc.title);
    let age = vault::now().saturating_sub(doc.updated_at);
    ui.weak(format!(
        "Document in {}, updated {}",
        project.name,
        time_ago(age)
    ));
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui.button("Edit").clicked() {
            actions.push(Action::EditDoc(project.id, doc.clone()));
        }
        if ui.button("Move to trash").clicked() {
            actions.push(Action::TrashItem(doc.id));
        }
    });
    ui.add_space(12.0);
    if doc.body.trim().is_empty() {
        ui.weak("This document is empty.");
        return;
    }

    let (markdown, links) = link_items(&doc.body, project);
    cache.link_hooks_clear();
    for id in &links {
        cache.add_link_hook(hook(*id));
    }
    CommonMarkViewer::new().show(ui, cache, &markdown);
    for id in links {
        if cache.get_link_hook(&hook(id)) == Some(true) {
            actions.push(Action::SelectItem(project.id, id));
        }
    }
}

fn hook(id: u64) -> String {
    format!("item:{id}")
}

/// Turns `[[NAME]]` into a link to the item of that name, leaving code alone.
/// Names that don't match anything stay as written.
pub fn link_items(body: &str, project: &Project) -> (String, Vec<u64>) {
    let mut out = String::with_capacity(body.len());
    let mut links = Vec::new();
    let mut fenced = false;
    for line in body.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        if fenced {
            out.push_str(line);
            continue;
        }
        for (i, part) in line.split('`').enumerate() {
            if i > 0 {
                out.push('`');
            }
            if i % 2 == 1 {
                out.push_str(part);
                continue;
            }
            let mut rest = part;
            while let Some(start) = rest.find("[[") {
                let Some(len) = rest[start + 2..].find("]]") else {
                    break;
                };
                let name = &rest[start + 2..start + 2 + len];
                out.push_str(&rest[..start]);
                if let Some(entry) = project.entries.iter().find(|e| e.name == name) {
                    out.push('[');
                    for c in name.chars() {
                        if c.is_ascii_punctuation() {
                            out.push('\\');
                        }
                        out.push(c);
                    }
                    out.push_str(&format!("]({})", hook(entry.id)));
                    links.push(entry.id);
                } else {
                    out.push_str(&rest[start..start + len + 4]);
                }
                rest = &rest[start + len + 4..];
            }
            out.push_str(rest);
        }
    }
    (out, links)
}

fn doc_form(ui: &mut Ui, draft: &mut DocDraft, project: &Project) {
    ui.heading(if draft.is_new {
        "New document"
    } else {
        "Edit document"
    });
    ui.add_space(8.0);
    text_field(ui, "Title", "Local setup", &mut draft.doc.title);
    labelled(ui, "Text", |ui| {
        ui.add(multi_line(&mut draft.doc.body, 18).font(TextStyle::Monospace))
    });
    ui.horizontal_wrapped(|ui| {
        ui.menu_button("Link an item", |ui| {
            if project.entries.is_empty() {
                ui.weak("This project has no items yet.");
            }
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .show(ui, |ui| {
                    for entry in &project.entries {
                        if ui.button(&entry.name).clicked() {
                            draft.doc.body += &format!("[[{}]]", entry.name);
                        }
                    }
                });
        });
        ui.weak("Formatted with Markdown. Link to items instead of pasting secrets here.");
    });
}

// ---- Trash --------------------------------------------------------------

pub fn trashed_view(ui: &mut Ui, trashed: &Trashed, actions: &mut Vec<Action>) {
    let project = &trashed.project;
    ui.heading(trashed.title());
    let age = time_ago(vault::now().saturating_sub(trashed.deleted_at));
    ui.weak(if trashed.whole_project {
        format!(
            "{} and {}, deleted {age}",
            plural(project.entries.len(), "item"),
            plural(project.docs.len(), "document")
        )
    } else {
        format!("From {}, deleted {age}", project.name)
    });
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        if ui.add(primary_button(ui, "Restore")).clicked() {
            actions.push(Action::Restore(trashed.id));
        }
        if ui.button("Delete permanently").clicked() {
            actions.push(Action::Open(Modal::Purge(Some(trashed.id))));
        }
    });
}
