//! Terminal setup and teardown.

use std::io::{self, stdout};
use std::panic;
use std::sync::atomic::{AtomicBool, Ordering};

use crossterm::event::{
    DisableFocusChange, EnableFocusChange, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::supports_keyboard_enhancement;
use ratatui::DefaultTerminal;

/// Whether the kitty keyboard protocol was switched on and needs undoing.
static KEYBOARD_ENHANCED: AtomicBool = AtomicBool::new(false);

/// Takes over the terminal. Returns it along with whether it will report
/// key-release events.
pub fn enter() -> io::Result<(DefaultTerminal, bool)> {
    // Raw mode and the alternate screen, plus a panic hook that undoes them.
    let terminal = ratatui::try_init()?;

    // Chain our own hook in front so a panic also undoes what's set below.
    let ratatui_hook = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        disable_modes();
        ratatui_hook(info);
    }));

    match enable_modes() {
        Ok(key_releases_reported) => Ok((terminal, key_releases_reported)),
        Err(error) => {
            leave();
            Err(error)
        }
    }
}

/// Hands the terminal back the way it was found.
pub fn leave() {
    disable_modes();
    ratatui::restore();
}

fn enable_modes() -> io::Result<bool> {
    // Key releases are only reported by terminals that implement the kitty
    // keyboard protocol. Terminals that don't simply never answer the query.
    let key_releases_reported = supports_keyboard_enhancement().unwrap_or(false);
    if key_releases_reported {
        execute!(
            stdout(),
            PushKeyboardEnhancementFlags(
                KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                    | KeyboardEnhancementFlags::REPORT_EVENT_TYPES
                    | KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES
                    | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS
            )
        )?;
        KEYBOARD_ENHANCED.store(true, Ordering::Relaxed);
    }
    execute!(stdout(), EnableFocusChange)?;
    Ok(key_releases_reported)
}

fn disable_modes() {
    // Best effort: there is nothing useful to do if the terminal is gone.
    let _ = execute!(stdout(), DisableFocusChange);
    if KEYBOARD_ENHANCED.swap(false, Ordering::Relaxed) {
        let _ = execute!(stdout(), PopKeyboardEnhancementFlags);
    }
}
