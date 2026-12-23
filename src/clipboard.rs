//! Clipboard access that clears copied secrets after a short delay.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use zeroize::Zeroizing;

pub const CLEAR_AFTER: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });

#[derive(Default)]
struct Inner {
    clipboard: Option<arboard::Clipboard>,
    /// The secret we last copied, if it hasn't been cleared yet.
    pending: Option<Zeroizing<String>>,
    generation: u64,
}

impl Inner {
    fn open(&mut self) -> Result<&mut arboard::Clipboard, arboard::Error> {
        if self.clipboard.is_none() {
            self.clipboard = Some(arboard::Clipboard::new()?);
        }
        Ok(self.clipboard.as_mut().unwrap())
    }

    /// Clears the clipboard, unless something else has been copied since.
    fn clear(&mut self) {
        let Some(secret) = self.pending.take() else {
            return;
        };
        if let Ok(clipboard) = self.open()
            && clipboard
                .get_text()
                .is_ok_and(|text| *Zeroizing::new(text) == *secret)
        {
            let _ = clipboard.clear();
        }
    }
}

#[derive(Default)]
pub struct SecretClipboard(Arc<Mutex<Inner>>);

fn lock(inner: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    inner.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SecretClipboard {
    pub fn copy(&self, text: &str) -> Result<(), arboard::Error> {
        let mut inner = lock(&self.0);
        let set = inner.open()?.set();
        // Keep secrets out of Win+V history and cross-device clipboard sync.
        #[cfg(windows)]
        let set = {
            use arboard::SetExtWindows;
            set.exclude_from_cloud().exclude_from_history()
        };
        set.text(text)?;
        inner.pending = Some(Zeroizing::new(text.to_owned()));
        inner.generation += 1;
        let generation = inner.generation;
        drop(inner);

        // A thread rather than a UI timer: a minimised window may not repaint.
        let shared = Arc::clone(&self.0);
        thread::spawn(move || {
            thread::sleep(CLEAR_AFTER);
            let mut inner = lock(&shared);
            if inner.generation == generation {
                inner.clear();
            }
        });
        Ok(())
    }

    pub fn clear(&self) {
        lock(&self.0).clear();
    }
}

impl Drop for SecretClipboard {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uses the real clipboard, putting any text back afterwards.
    #[test]
    #[ignore = "touches the system clipboard; run with --ignored"]
    fn clears_only_its_own_secret() {
        let read = || arboard::Clipboard::new().unwrap().get_text().ok();
        let write = |text: &str| arboard::Clipboard::new().unwrap().set_text(text).unwrap();
        let before = read();
        let clipboard = SecretClipboard::default();

        clipboard.copy("first secret").unwrap();
        let copied = read();
        thread::sleep(CLEAR_AFTER + Duration::from_millis(500));
        let expired = read();

        clipboard.copy("second secret").unwrap();
        write("copied by someone else");
        thread::sleep(CLEAR_AFTER + Duration::from_millis(500));
        let untouched = read();

        clipboard.copy("third secret").unwrap();
        drop(clipboard);
        let dropped = read();

        if let Some(text) = before {
            write(&text);
        }
        assert_eq!(copied.as_deref(), Some("first secret"));
        assert_eq!(expired.unwrap_or_default(), "");
        assert_eq!(untouched.as_deref(), Some("copied by someone else"));
        assert_eq!(dropped.unwrap_or_default(), "");
    }
}
