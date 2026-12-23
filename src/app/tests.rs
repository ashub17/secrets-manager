//! Drives the real interface headlessly.
//! Set `UI_SHOTS` to a folder to save a picture of each screen, and pass
//! `--test-threads=1`: rendering from several tests at once can crash the GPU driver.

use eframe::egui::{Theme, accesskit::Role, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::*;

const PASSWORD: &str = "a long test password";

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn start(theme: Theme) -> (Harness<'static, App>, TempDir) {
    let dir = std::env::temp_dir().join(format!("smtest-{:x}", vault::new_id().unwrap()));
    let path = dir.join("test.vault");
    let harness = Harness::builder()
        .with_size(vec2(1160.0, 740.0))
        .with_theme(theme)
        .build_eframe(move |cc| App::new(&cc.egui_ctx, path));
    (harness, TempDir(dir))
}

fn fill(h: &mut Harness<App>, role: Role, label: &str, text: &str) {
    h.get_by_role_and_label(role, label).focus();
    h.run();
    h.get_by_role_and_label(role, label).type_text(text);
    h.run();
}

fn click(h: &mut Harness<App>, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run();
}

fn choose(h: &mut Harness<App>, label: &str) {
    h.get_by_label(label).click();
    h.run();
}

fn shot(h: &mut Harness<App>, name: &str) {
    if let Some(dir) = std::env::var_os("UI_SHOTS") {
        let file = PathBuf::from(dir).join(format!("{name}.png"));
        h.render().unwrap().save(file).unwrap();
    }
}

fn data<'a>(h: &'a Harness<App>) -> &'a Data {
    h.state().vault.as_ref().unwrap().data()
}

fn entries<'a>(h: &'a Harness<App>) -> &'a [Entry] {
    &data(h).projects[0].entries
}

/// A vault with one project or folder, already open.
fn start_with(theme: Theme, button: &str, name: &str) -> (Harness<'static, App>, TempDir) {
    let (mut h, dir) = start(theme);
    fill(&mut h, Role::PasswordInput, "Master password", PASSWORD);
    fill(
        &mut h,
        Role::PasswordInput,
        "Repeat master password",
        PASSWORD,
    );
    click(&mut h, "Create vault");
    click(&mut h, button);
    fill(&mut h, Role::TextInput, "Name", name);
    click(&mut h, "Create");
    (h, dir)
}

fn add_secret(h: &mut Harness<App>, name: &str, value: &str, environment: Environment) -> u64 {
    let id = vault::new_id().unwrap();
    let project = data(h).projects[0].id;
    let mut entry = Entry::new(id, Kind::Secret);
    entry.name = name.into();
    entry.secret = value.into();
    entry.environment = environment;
    assert!(
        h.state_mut()
            .save("", |d| d.put_entry(project, entry, vault::now()))
    );
    h.run();
    id
}

#[test]
fn creates_locks_and_unlocks() {
    let (mut h, _dir) = start(Theme::Dark);
    fill(&mut h, Role::PasswordInput, "Master password", PASSWORD);
    click(&mut h, "Create vault");
    h.get_by_label("The passwords don't match.");
    fill(
        &mut h,
        Role::PasswordInput,
        "Repeat master password",
        PASSWORD,
    );
    click(&mut h, "Create vault");
    click(&mut h, "New project");
    fill(&mut h, Role::TextInput, "Name", "Billing API");
    click(&mut h, "Create");
    click(&mut h, "Lock");
    assert!(h.state().vault.is_none());

    fill(&mut h, Role::PasswordInput, "Master password", "wrong");
    click(&mut h, "Unlock");
    assert!(h.state().unlock_error.is_some());
    h.state_mut().password.zeroize();
    fill(&mut h, Role::PasswordInput, "Master password", PASSWORD);
    click(&mut h, "Unlock");
    assert_eq!(data(&h).projects[0].name, "Billing API");
}

#[test]
fn personal_login_from_a_popular_site() {
    let (mut h, _dir) = start_with(Theme::Light, "New folder", "Home");
    assert_eq!(data(&h).projects[0].space, Space::Personal);
    click(&mut h, "Add");
    click(&mut h, "Login");
    assert!(h.query_by_label("Environment").is_none());
    fill(&mut h, Role::TextInput, "Name", "netf");
    click(&mut h, "Netflix");
    fill(&mut h, Role::TextInput, "Username", "me@example.com");
    fill(
        &mut h,
        Role::TextInput,
        "Tags",
        "streaming, home, streaming",
    );
    fill(&mut h, Role::TextInput, "Expires", "soon");
    click(&mut h, "Generate");
    click(&mut h, "Save");
    assert!(h.state().draft.is_some(), "a bad date must not be saved");
    click(&mut h, "In 90 days");
    shot(&mut h, "1-new-login");
    click(&mut h, "Save");

    let entry = &entries(&h)[0];
    assert_eq!(
        (&*entry.name, &*entry.url),
        ("Netflix", "https://www.netflix.com")
    );
    assert_eq!(entry.tags, ["streaming", "home"]);
    assert_eq!(entry.expires, Some(date::today() + 90));
    assert_eq!(entry.secret.len(), 24);

    // The password stays off screen until asked for.
    let secret = entry.secret.clone();
    assert!(h.query_by_label(&secret).is_none());
    click(&mut h, "Show");
    assert!(h.query_by_label(&secret).is_some());

    click(&mut h, "Add to favorites");
    h.state_mut().show(View::Favorites);
    h.run();
    choose(&mut h, "Netflix");
    assert_eq!(h.state().view, View::Favorites);
    shot(&mut h, "2-favorite");
}

#[test]
fn history_brings_back_an_old_value() {
    let (mut h, _dir) = start_with(Theme::Dark, "New project", "Billing API");
    let id = add_secret(&mut h, "STRIPE_KEY", "old value", Environment::Production);
    let project = data(&h).projects[0].id;
    let mut changed = entries(&h)[0].clone();
    changed.secret = "new value".into();
    changed.purpose = "Takes card payments".into();
    changed.owner = "Platform team".into();
    changed.used_in = "billing-api, invoice worker".into();
    changed.expires = Some(date::today() + 5);
    h.state_mut()
        .save("", |d| d.put_entry(project, changed, vault::now()));
    h.run();
    choose(&mut h, "STRIPE_KEY");
    choose(&mut h, "Previous values (1)");
    shot(&mut h, "3-secret-history");
    click(&mut h, "Use this again");
    let entry = data(&h).entry(id).unwrap().1;
    assert_eq!(entry.secret, "old value");
    assert_eq!(entry.history[0].secret, "new value");
}

#[test]
fn trash_restores_and_purges() {
    let (mut h, _dir) = start_with(Theme::Light, "New project", "Website");
    let id = add_secret(&mut h, "TOKEN", "x", Environment::All);
    choose(&mut h, "TOKEN");
    click(&mut h, "Move to trash");
    assert!(entries(&h).is_empty());

    h.state_mut().show(View::Trash);
    h.run();
    choose(&mut h, "TOKEN");
    click(&mut h, "Restore");
    assert!(data(&h).entry(id).is_some());

    let project = data(&h).projects[0].id;
    h.state_mut().show(View::Project(project));
    h.run();
    click(&mut h, "More");
    click(&mut h, "Move to trash");
    click(&mut h, "Move all to trash");
    assert!(data(&h).projects.is_empty());
    h.state_mut().show(View::Trash);
    h.run();
    click(&mut h, "Empty");
    shot(&mut h, "4-empty-trash");
    click(&mut h, "Cancel");
    assert_eq!(data(&h).trash.len(), 1);
    click(&mut h, "Empty");
    click(&mut h, "Empty trash");
    assert!(data(&h).trash.is_empty());
}

#[test]
fn documents_link_to_items() {
    let (mut h, _dir) = start_with(Theme::Dark, "New project", "Billing API");
    let id = add_secret(&mut h, "DB_URL", "postgres://", Environment::All);
    click(&mut h, "Add");
    click(&mut h, "Document");
    fill(&mut h, Role::TextInput, "Title", "Local setup");
    let Some(Draft::Doc(draft)) = &mut h.state_mut().draft else {
        panic!("not editing a document");
    };
    draft.doc.body = "# Run it locally\n\n1. Install Rust\n2. Set [[DB_URL]] in `[[DB_URL]]`\n\n\
                      ```sh\ncargo run\n```\n\n| Service | Port |\n|---|---|\n| API | 8080 |\n"
        .into();
    h.run();
    shot(&mut h, "5-edit-document");
    click(&mut h, "Save");
    shot(&mut h, "6-document");
    // egui reports links as labels; the list row of that name is a button.
    h.get_by_role_and_label(Role::Label, "DB_URL").click();
    h.run();
    assert_eq!(h.state().item, Some(id));
}

#[test]
fn links_skip_code_and_unknown_names() {
    let mut entry = Entry::new(7, Kind::Secret);
    entry.name = "A_B".into();
    let project = Project {
        entries: vec![entry],
        ..Default::default()
    };
    let body = "[[A_B]] [[nope]] `[[A_B]]`\n```\n[[A_B]]\n```\n[[A_B";
    let (text, links) = detail::link_items(body, &project);
    assert_eq!(
        text,
        "[A\\_B](item:7) [[nope]] `[[A_B]]`\n```\n[[A_B]]\n```\n[[A_B"
    );
    assert_eq!(links, [7]);
}

#[test]
fn imports_passwords_then_offers_to_delete_the_file() {
    let (mut h, dir) = start_with(Theme::Light, "New folder", "Home");
    let project = data(&h).projects[0].id;
    let file = dir.0.join("export.csv");
    std::fs::write(
        &file,
        "name,url,username,password,note\n\
         github.com,https://github.com/login,me,one,\n\
         github.com,https://github.com/login,me,one,\n\
         reddit.com,https://www.reddit.com,me,two,\n",
    )
    .unwrap();
    h.state_mut().open_import(project, &file, false);
    h.run();
    shot(&mut h, "7-import");
    click(&mut h, "Import logins");
    assert_eq!(entries(&h).len(), 2);
    assert!(file.exists());
    shot(&mut h, "8-delete-export");
    click(&mut h, "Delete file");
    assert!(!file.exists());
    assert!(h.state().modal.is_none());

    // Importing the same thing again finds nothing new.
    std::fs::write(&file, "url,username,password\nhttps://github.com,me,one\n").unwrap();
    h.state_mut().open_import(project, &file, false);
    h.run();
    let Some(Modal::ImportLogins { rows, .. }) = &h.state().modal else {
        panic!("no import dialog");
    };
    assert!(!rows[0].include);
}

#[test]
fn environments_filter_and_import() {
    let (mut h, dir) = start_with(Theme::Dark, "New project", "Billing API");
    add_secret(&mut h, "SHARED", "1", Environment::All);
    add_secret(&mut h, "PROD_ONLY", "2", Environment::Production);
    choose(&mut h, "Dev");
    assert!(h.query_by_label("SHARED").is_some());
    assert!(h.query_by_label("PROD_ONLY").is_none());

    let project = data(&h).projects[0].id;
    let file = dir.0.join(".env");
    std::fs::write(&file, "API_URL=http://localhost\nDEBUG='yes'\n").unwrap();
    h.state_mut().open_import(project, &file, true);
    h.run();
    shot(&mut h, "9-import-env");
    let modal = h.state_mut().modal.take();
    let Some(Modal::ImportEnv { vars, .. }) = modal else {
        panic!("no import dialog");
    };
    h.state_mut().modal = Some(Modal::ImportEnv {
        project,
        environment: Environment::Development,
        vars,
    });
    h.run();
    click(&mut h, "Import variables");
    assert_eq!(entries(&h).len(), 4);
    assert_eq!(entries(&h)[3].environment, Environment::Development);
    assert!(h.query_by_label("DEBUG").is_some());

    click(&mut h, "Export");
    shot(&mut h, "10-export-env");
    click(&mut h, "Cancel");
}

#[test]
fn search_spans_everything() {
    let (mut h, _dir) = start_with(Theme::Light, "New project", "Alpha");
    add_secret(&mut h, "DB_URL", "x", Environment::All);
    h.state_mut().save("", |d| {
        let mut entry = Entry::new(12, Kind::Secret);
        entry.name = "STRIPE_KEY".into();
        entry.tags = vec!["payments".into()];
        d.projects.push(Project {
            id: 2,
            name: "Beta".into(),
            entries: vec![entry],
            ..Default::default()
        });
    });
    h.state_mut().search = "payments".into();
    h.run();
    assert!(h.query_by_label("DB_URL").is_none());
    choose(&mut h, "STRIPE_KEY");
    assert_eq!(
        (h.state().view, h.state().item),
        (View::Project(2), Some(12))
    );
}

#[test]
fn locks_when_idle() {
    let (mut h, _dir) = start_with(Theme::Dark, "New project", "Alpha");
    let Some(long_ago) = Instant::now().checked_sub(LOCK_AFTER) else {
        return; // The machine booted under five minutes ago.
    };
    h.state_mut().last_activity = long_ago;
    h.run();
    assert!(h.state().vault.is_none());
    h.get_by_label("Locked after 5 minutes of inactivity.");
}

/// Walks through a filled vault. With `UI_SHOTS` set, this makes the pictures
/// in `docs/`. Everything in it is invented.
#[test]
fn shows_a_filled_vault() {
    let (mut h, _dir) = start_with(Theme::Dark, "New project", "Billing API");
    let billing = data(&h).projects[0].id;
    let key = add_secret(
        &mut h,
        "STRIPE_SECRET_KEY",
        "example",
        Environment::Production,
    );
    add_secret(&mut h, "DATABASE_URL", "example", Environment::Production);
    add_secret(&mut h, "DATABASE_URL", "example", Environment::Development);
    add_secret(&mut h, "SENTRY_DSN", "example", Environment::All);
    h.state_mut().save("", |d| {
        let mut entry = d.entry(key).unwrap().1.clone();
        entry.secret = "replaced example".into();
        entry.purpose = "Charges cards at checkout".into();
        entry.owner = "Payments team".into();
        entry.used_in = "billing-api, invoice worker".into();
        entry.rotation =
            "Roll the key in the Stripe dashboard, then redeploy both services.".into();
        entry.expires = Some(date::today() + 12);
        entry.tags = vec!["payments".into()];
        d.put_entry(billing, entry, vault::now());

        let mut doc = Doc::default();
        doc.id = 31;
        doc.title = "Local setup".into();
        doc.body = "## Run the API locally\n\n1. Start the database with `docker compose up -d`\n\
                    2. Export the **Development** environment to `.env`\n\
                    3. Run the migrations, then the server\n\n\
                    ```sh\ncargo run --bin migrate\ncargo run --bin api\n```\n\n\
                    ## Going live\n\nPayments need [[STRIPE_SECRET_KEY]]. Errors are reported \
                    through [[SENTRY_DSN]].\n\n\
                    | Service | Port |\n|---|---|\n| API | 8080 |\n| Invoice worker | 8081 |\n"
            .into();
        d.put_doc(billing, doc, vault::now());

        let mut home = Project {
            id: 20,
            name: "Everyday".into(),
            space: Space::Personal,
            ..Default::default()
        };
        for (id, name) in [(21, "GitHub"), (22, "Netflix"), (23, "Spotify")] {
            let mut entry = Entry::new(id, Kind::Password);
            entry.name = name.into();
            entry.username = "sam@example.com".into();
            entry.secret = "example".into();
            entry.favorite = id == 21;
            home.entries.push(entry);
        }
        d.projects.push(home);
    });
    h.state_mut().status = None;
    h.state_mut().item = Some(key);
    h.run();
    shot(&mut h, "secret");
    h.state_mut().item = Some(31);
    h.run();
    shot(&mut h, "document");

    h.state_mut().show(View::Project(20));
    h.run();
    click(&mut h, "Add");
    click(&mut h, "Login");
    assert!(h.state().draft.is_some());
}

/// Speaks to the app the way the browser helper does.
#[cfg(windows)]
#[test]
fn browser_gets_a_login_once_allowed() {
    use crate::wire::{read_message, write_message};

    let (mut h, _dir) = start_with(Theme::Light, "New folder", "Home");
    let pipe = format!(r"\\.\pipe\smtest-{:x}", vault::new_id().unwrap());
    let ctx = h.ctx.clone();
    h.state_mut().serve_browser(&ctx, &pipe);
    let ask = |kind: &str| {
        let request = format!(r#"{{"type":"{kind}","url":"https://example.com/in","id":"7"}}"#);
        let mut app = File::options().read(true).write(true).open(&pipe).unwrap();
        write_message(&mut app, request.as_bytes()).unwrap();
        String::from_utf8(read_message(&mut app).unwrap().to_vec()).unwrap()
    };

    let project = data(&h).projects[0].id;
    let mut entry = Entry::new(7, Kind::Password);
    entry.name = "Example".into();
    entry.username = "me".into();
    entry.secret = "hunter2".into();
    entry.url = "example.com".into();
    h.state_mut()
        .save("", |d| d.put_entry(project, entry, vault::now()));

    assert_eq!(ask("find"), r#"{"status":"approve"}"#);
    h.run();
    shot(&mut h, "browser-request");
    click(&mut h, "Don't allow");
    assert!(h.query_by_label("Connect your browser?").is_none());
    assert_eq!(ask("get"), r#"{"status":"approve"}"#);
    h.run();
    click(&mut h, "Allow");
    assert_eq!(
        ask("find"),
        r#"{"status":"found","logins":[{"id":"7","name":"Example","username":"me"}]}"#
    );
    assert_eq!(
        ask("get"),
        r#"{"status":"login","username":"me","password":"hunter2"}"#
    );

    // Deleting a folder takes its logins away from the browser too.
    h.state_mut()
        .apply(&ctx, Action::Open(Modal::TrashProject(project)));
    h.run();
    click(&mut h, "Move all to trash");
    assert_eq!(ask("get"), r#"{"status":"missing"}"#);

    click(&mut h, "Lock");
    assert_eq!(ask("find"), r#"{"status":"locked"}"#);
}
