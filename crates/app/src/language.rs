//! Which language the app speaks: what the settings say, and English until someone
//! chooses another. It isn't guessed from Windows.

use residue_text::{language, speak, Language};
use slint::SharedString;

use crate::{about, apps, recording, removal, scanning, updates, MainWindow, Ui};

/// Before the first window or message.
pub fn from_settings() {
    let chosen = updates::settings().language;
    #[cfg(not(windows))]
    let chosen = std::env::var("RESIDUE_PREVIEW_LANGUAGE").unwrap_or(chosen);
    speak(Language::of(&chosen));
}

/// Gives a new window its texts. Slint would take the language of Windows.
pub fn show_in(ui: &Ui) {
    let names = Language::ALL.map(|l| SharedString::from(l.name()));
    ui.set_languages(crate::ui::list(names));
    apply(ui);
}

fn apply(ui: &Ui) {
    let now = language();
    let at = Language::ALL.iter().position(|l| *l == now);
    ui.set_language(at.unwrap_or_default() as i32);
    // Fails only for a language that isn't built in.
    let _ = slint::select_bundled_translation(now.code());
}

/// Speaks the language at this place in the list from now on.
pub fn choose(ui: &Ui, at: i32) {
    if let Some(l) = Language::ALL.get(at as usize) {
        speak(*l);
        apply(ui);
    }
}

/// Keeps the language of now for the next start.
pub fn keep() {
    updates::change(|s| s.language = language().code().into());
}

/// Lets the person change the language while the main window is open.
pub fn connect(app: &MainWindow) {
    use slint::ComponentHandle;
    let ui = app.global::<Ui>();
    on!(app, ui.on_speak, |app, at| {
        choose(&app.global::<Ui>(), at);
        keep();
        // Texts that Slint doesn't have itself.
        about::say_again(app);
        scanning::say_again(app);
        recording::say_again(app);
        removal::say_again(app);
        apps::say_again(app);
    });
}
