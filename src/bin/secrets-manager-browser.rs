//! Chrome starts this program for each request from the extension. It passes the
//! request to the running app and the answer back, and keeps nothing.
//!
//! `--install` tells Chrome where to find it, and `--uninstall` undoes that.

#[cfg(windows)]
#[path = "../wire.rs"]
mod wire;

#[cfg(not(windows))]
fn main() {
    eprintln!("The browser extension only works on Windows so far.");
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    let result = match std::env::args().nth(1).as_deref() {
        Some("--install") => windows::install(),
        Some("--uninstall") => windows::uninstall(),
        Some(origin) if origin.starts_with("chrome-extension://") => windows::relay(),
        _ => Err("Chrome runs this program. To set it up, run it with --install.".into()),
    };
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod windows {
    use std::error::Error;
    use std::fs::{self, File, OpenOptions};
    use std::io;
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::PathBuf;
    use std::process::Command;

    use windows_sys::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
    use zeroize::Zeroizing;

    use super::wire::{pipe_name, read_message, write_message};

    type Result = std::result::Result<(), Box<dyn Error>>;

    const HOST: &str = "com.secrets_manager.browser";
    const REGISTRY_KEY: &str =
        r"HKCU\Software\Google\Chrome\NativeMessagingHosts\com.secrets_manager.browser";
    /// Follows from `key` in the extension's manifest.
    const EXTENSION_ID: &str = "agjgpkoeloknoiemkgfbhognbmicgbdf";

    pub fn relay() -> Result {
        let request = read_message(&mut io::stdin().lock())?;
        let reply =
            ask(&request).unwrap_or_else(|_| Zeroizing::new(br#"{"status":"closed"}"#.to_vec()));
        write_message(&mut io::stdout().lock(), &reply)?;
        Ok(())
    }

    fn ask(request: &[u8]) -> io::Result<Zeroizing<Vec<u8>>> {
        let mut app: File = OpenOptions::new()
            .read(true)
            .write(true)
            // Whoever owns the pipe may learn who we are, but not act as us.
            .security_qos_flags(SECURITY_IDENTIFICATION)
            .open(pipe_name())?;
        write_message(&mut app, request)?;
        read_message(&mut app)
    }

    /// The file that describes this program to Chrome, kept next to it.
    fn description() -> io::Result<PathBuf> {
        Ok(std::env::current_exe()?.with_file_name(format!("{HOST}.json")))
    }

    pub fn install() -> Result {
        let file = description()?;
        let text = serde_json::json!({
            "name": HOST,
            "description": "Passes logins from Secrets Manager to its browser extension",
            "path": std::env::current_exe()?,
            "type": "stdio",
            "allowed_origins": [format!("chrome-extension://{EXTENSION_ID}/")],
        });
        fs::write(&file, serde_json::to_vec_pretty(&text)?)?;
        reg(Command::new("reg")
            .args(["add", REGISTRY_KEY, "/ve", "/f", "/d"])
            .arg(&file))?;
        println!("Chrome can now reach Secrets Manager. Run this again if you move the program.");
        Ok(())
    }

    pub fn uninstall() -> Result {
        reg(Command::new("reg").args(["delete", REGISTRY_KEY, "/f"]))?;
        fs::remove_file(description()?)?;
        println!("Chrome can no longer reach Secrets Manager.");
        Ok(())
    }

    fn reg(command: &mut Command) -> Result {
        let output = command.output()?;
        if output.status.success() {
            return Ok(());
        }
        Err(String::from_utf8_lossy(&output.stderr).trim().into())
    }
}
