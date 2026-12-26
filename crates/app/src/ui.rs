//! Small helpers for talking to the window that Slint generates.

use slint::{ModelRc, SharedString, VecModel};

/// Answers a callback of the window: `on!(app, pick.on_toggle, |app, i| toggle(app, i))`.
/// Holds the window weakly, so that a callback never keeps a closed window alive.
macro_rules! on {
    ($window:ident, $of:ident.$set:ident, |$app:ident $(, $arg:ident)*| $body:expr) => {{
        let weak = slint::ComponentHandle::as_weak($window);
        $of.$set(move |$($arg),*| {
            if let Some($app) = weak.upgrade() {
                let $app = &$app;
                $body;
            }
        });
    }};
}

/// A list for the window.
pub fn list<T: Clone + 'static>(items: impl IntoIterator<Item = T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items.into_iter().collect::<Vec<T>>()))
}

/// A list of lines for the window.
pub fn lines<T: Into<SharedString>>(lines: impl IntoIterator<Item = T>) -> ModelRc<SharedString> {
    list(lines.into_iter().map(Into::into))
}
