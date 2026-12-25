//! `console.log` and friends: what an app says to whoever is watching it, as a page's console is
//! its DevTools view. Lines are collected where the app runs and taken by its host, which shows
//! them (an instance's trace, the command's stderr). They are never state and never journaled.
use std::cell::RefCell;

/// The most lines kept between two takes, and the most characters of one line.
const MAX_LINES: usize = 1000;
const MAX_CHARS: usize = 16 << 10;

thread_local! {
    static LINES: RefCell<Vec<(&'static str, String)>> = const { RefCell::new(Vec::new()) };
}

/// The console method `name` (`log`, `info`, `warn`, `error`, `debug`) as a level.
pub(crate) fn level(name: &str) -> Option<&'static str> {
    ["log", "info", "warn", "error", "debug"]
        .into_iter()
        .find(|l| *l == name)
}

pub(crate) fn push(level: &'static str, mut text: String) {
    if let Some((at, _)) = text.char_indices().nth(MAX_CHARS) {
        text.truncate(at);
        text.push_str(" ...");
    }
    LINES.with(|lines| {
        let mut lines = lines.borrow_mut();
        if lines.len() < MAX_LINES {
            lines.push((level, text));
        }
    });
}

/// The lines written on this thread since the last take: `(level, text)`.
pub fn take() -> Vec<(&'static str, String)> {
    LINES.with(|lines| std::mem::take(&mut *lines.borrow_mut()))
}

/// Run `f` with an isolated console buffer on this thread: any lines left untaken when `f`
/// returns or unwinds are discarded, and any outer buffer is restored.
pub fn scoped<R>(f: impl FnOnce() -> R) -> R {
    struct Guard(Vec<(&'static str, String)>);
    impl Drop for Guard {
        fn drop(&mut self) {
            LINES.with(|lines| *lines.borrow_mut() = std::mem::take(&mut self.0));
        }
    }
    let outer = LINES.with(|lines| std::mem::take(&mut *lines.borrow_mut()));
    let _guard = Guard(outer);
    f()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_drops_unconsumed_lines_when_closure_panics() {
        take();
        push("log", "outer".into());
        let panicked = std::panic::catch_unwind(|| {
            scoped(|| {
                push("warn", "leaked".into());
                panic!("boom");
            })
        });
        assert!(panicked.is_err());
        assert_eq!(take(), vec![("log", "outer".into())]);
    }
}
