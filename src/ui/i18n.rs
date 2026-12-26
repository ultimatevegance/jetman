use gpui::App;
use jetman_i18n::{ENGLISH, LANGUAGES, Language, resolve};
use std::cell::Cell;

thread_local! {
    static ACTIVE: Cell<&'static Language> = const { Cell::new(ENGLISH) };
}

/// Activates the locale from `JETMAN_LANG` override, user preference, or OS locale.
pub fn activate(preference: &str, cx: &mut App) {
    let env_override = std::env::var("JETMAN_LANG").ok();
    let lang = if let Some(ref tag) = env_override
        && !tag.trim().is_empty()
    {
        resolve(tag, std::iter::empty::<&str>())
    } else {
        resolve(preference, sys_locale::get_locales())
    };
    ACTIVE.set(lang);
    gpui_kit::component::set_locale(lang.tag);
    let _ = cx;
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
