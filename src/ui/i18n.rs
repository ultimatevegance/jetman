use gpui::App;
use jetman_i18n::{ENGLISH, LANGUAGES, Language, resolve};
use std::cell::Cell;

thread_local! {
    static ACTIVE: Cell<&'static Language> = const { Cell::new(ENGLISH) };
}

/// An explicit settings choice always supersedes the launch language.
pub fn activate(preference: &str, _cx: &mut App) {
    let lang = resolve(preference, sys_locale::get_locales());
    ACTIVE.set(lang);
    gpui_kit::component::set_locale(lang.tag);
}

pub fn active_tag() -> &'static str {
    ACTIVE.get().tag
}

pub fn languages() -> &'static [&'static Language] {
    LANGUAGES
}

pub fn t(key: &'static str) -> &'static str {
    ACTIVE.get().tr(key)
}

pub fn tf(key: &'static str, args: &[(&str, &str)]) -> String {
    ACTIVE.get().fmt(key, args)
}
