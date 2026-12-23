# Secrets Manager

A desktop app that keeps your personal logins and your project secrets in one encrypted file on your own computer. There is no account, no server and no sync, and the app makes no network requests.

![A project's secrets, with one expiring in 12 days](docs/secret.png)

> [!WARNING]
> This is a young project and its code has not been independently audited. Keep a backup, and try it with unimportant entries before relying on it.

## Features

- **Personal folders and projects** keep everyday logins apart from work. Favorites, tags and search cover both.
- **Logins** can start from a list of about 70 popular websites, with a built-in password generator.
- **Secrets** such as API keys can record what they're for, who owns them, where they're used, how to replace them and when they expire.
- **Environments** let development, staging and production have different values under the same name.
- **Documents** are Markdown pages stored next to the secrets they mention.
- **Import and export**: password exports (CSV) from browsers and password managers, and `.env` files.
- **Chrome extension** (Windows only) that fills in a login when you click it.
- **History and trash**: the last 20 values of each item are kept, and deleted things can be restored.

It does not fill in logins by itself, save new ones from the browser, or have two-factor codes, sync or sharing.

## Install

There are no ready-made downloads yet, so you build it from source. It is developed and tested on Windows 11. The libraries it uses also support macOS and Linux, but the app hasn't been tried there; reports are welcome.

1. Install [Git](https://git-scm.com/downloads) and [Rust](https://rustup.rs) 1.89 or newer. On Windows, Rust also needs the Visual Studio C++ Build Tools, which its installer offers to set up. On Linux you may need your distribution's C compiler and windowing development packages.
2. Download and run the app:

   ```sh
   git clone https://github.com/ashub17/secrets-manager.git
   cd secrets-manager
   cargo run --release
   ```

The first build takes a few minutes. After that, open the program directly: `target\release\secrets-manager.exe` on Windows, `target/release/secrets-manager` elsewhere. You can copy that one file anywhere.

To update, close the app, then run `git pull` and `cargo build --release`. Your vault is stored separately and isn't touched.

## Getting started

1. **Create a master password** of at least 12 characters. It encrypts everything. **Nobody can reset or recover it**, so keep a copy somewhere safe.
2. **Make a folder or project.** Choose **New folder** for personal logins or **New project** for work.
3. **Add something** with **Add**, or bring in what you have with **Import**.

### Import passwords

Export your passwords as a CSV file from your browser or password manager, then choose **Import > Passwords (CSV)**. It recognizes the column names used by Chrome, Edge, Brave, Firefox, Safari, Bitwarden and 1Password.

You see every login before anything is saved, with those already stored left unticked. Two-factor seeds and Bitwarden custom fields go into the item's notes. CSV exports are not encrypted, so the app offers to delete the file once you've imported it. Check the result before you do.

### Use `.env` files

In a project, **Import > .env file** adds variables to the environment you pick. Names already there are updated, and their old values are kept.

**Export** saves or copies one environment. A value set for that environment wins over one shared by every environment. The exported file is plain text, so add it to your project's `.gitignore`.

### Write documentation

Choose **Add > Document** and write in Markdown. Type `[[ITEM NAME]]` to link to an item in the same project. Links follow the item if you rename it.

![A setup guide that links to two secrets](docs/document.png)

### Fill in logins from Chrome

This works on Windows only so far.

1. Run `cargo build --release`, then `target\release\secrets-manager-browser.exe --install`. This tells Chrome where to find the helper program that connects the extension to the app. Run it again if you move the program, or with `--uninstall` to undo it.
2. In Chrome, open `chrome://extensions`, turn on **Developer mode**, choose **Load unpacked** and pick the `extension` folder.
3. With the app open and unlocked, go to a sign-in page and click the extension. The first time, choose **Allow** in the app's window, then click the extension again.

Pick a login to fill it in. Only logins whose website has exactly the same host as the page are offered, so one saved for `example.com` isn't offered on `login.example.com`. The page must use HTTPS. Sign-in forms embedded from another page aren't filled in.

## Your vault file

| System  | Location |
| ------- | -------- |
| Windows | `%APPDATA%\Secrets Manager\data\secrets.vault` |
| macOS   | `~/Library/Application Support/Secrets-Manager/secrets.vault` |
| Linux   | `~/.local/share/secretsmanager/secrets.vault` |

**To back up**, copy this file somewhere else. It is encrypted, and opens with the master password it had when you copied it. **To move to another computer**, put the copy in the same place there.

To use a different file, set the `SECRETS_MANAGER_VAULT` environment variable to its path.

## Security

**What protects your data**

- The whole vault is encrypted with XChaCha20-Poly1305, including names, documents, previous values and the trash. The key is derived from your master password with Argon2id (64 MiB, 3 passes).
- A vault file that has been altered won't open.
- Each save writes a new file and then swaps it in, so a crash can't leave a half-written vault.
- The vault locks after 5 minutes without input. Unsaved edits are discarded.
- Copied values are cleared from the clipboard after 30 seconds, on lock and on exit, unless you've copied something else. On Windows they also stay out of clipboard history and cloud sync.
- The browser extension never sees your master password or the vault. The app gives it only logins saved for the page you're on, only while unlocked, and only after you allow it, which you do again each time you start the app. Using the extension doesn't put off the 5-minute lock.

**What doesn't**

- Malware running under your account can read what you can while the vault is unlocked. Once you allow the browser extension, such a program could ask the app for logins in the same way.
- Secrets are wiped from memory where practical, but the interface library and the system may leave copies behind.
- A weak master password can be guessed by someone who has your vault file.

**Found a vulnerability?** Please don't open a public issue. Use **Report a vulnerability** on the repository's [Security page](https://github.com/ashub17/secrets-manager/security).

## Contributing

Bug reports and pull requests are welcome. Never include a real vault, password export or `.env` file. Before sending a change, run:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

The interface tests run without opening a window. One further test uses the real clipboard and puts back any text it held: `cargo test -- --ignored`.

| File | Contents |
| ---- | -------- |
| [`src/vault.rs`](src/vault.rs) | Encryption, the file format and saving |
| [`src/model.rs`](src/model.rs) | What a vault holds, history and trash |
| [`src/import.rs`](src/import.rs), [`src/dotenv.rs`](src/dotenv.rs) | CSV and `.env` files |
| [`src/clipboard.rs`](src/clipboard.rs), [`src/generator.rs`](src/generator.rs) | Clipboard clearing and password generation |
| [`src/browser.rs`](src/browser.rs), [`src/wire.rs`](src/wire.rs) | Answering the browser extension |
| [`src/bin/secrets-manager-browser.rs`](src/bin/secrets-manager-browser.rs) | The helper Chrome runs to reach the app |
| [`extension/`](extension) | The Chrome extension |
| [`src/sites.rs`](src/sites.rs) | The list of popular websites |
| [`src/app.rs`](src/app.rs), [`src/app/`](src/app) | The interface, built with [egui](https://github.com/emilk/egui) |

To remake the screenshots, set `UI_SHOTS` to `docs` and run `cargo test shows_a_filled_vault`.

## License

[MIT](LICENSE)
