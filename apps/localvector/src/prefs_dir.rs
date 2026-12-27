//! Where Local Vector keeps its settings, `ui.json`, and next to it folders of the user's own
//! (Swatches, Graphic Styles, Fonts, Data Recovery, logs). The desktop app and `localvector-cli`
//! (which shares this file) read the same Fonts folder.

use std::path::PathBuf;

#[path = "profile.rs"]
mod profile;

/// The app's own settings folder names ([`profile::APP_DIR`]).
pub const CURRENT: (&str, &str) = profile::APP_DIR;

/// The settings file `ui.json` of the app folder `name` (`lower` on Linux and BSD): in a folder
/// named `name` in ~/Library/Application Support (macOS) or %APPDATA% (Windows), or `lower` in
/// $XDG_CONFIG_HOME or ~/.config. A former name's folder only supplies settings a current
/// installation lacks (see `prefs::former_prefs_paths`).
pub fn prefs_path_for(name: &str, lower: &str) -> Option<PathBuf> {
    profile::prefs_path(name, lower)
}

/// The settings file of the app's own folder ([`CURRENT`]).
pub fn prefs_path() -> Option<PathBuf> {
    prefs_path_for(CURRENT.0, CURRENT.1)
}

/// Have the font scans read Local Vector's own Fonts folder, next to the settings, which
/// `text.addFontFiles` copies font files into. The folder is set whether or not
/// `LOCALVECTOR_NO_PREFS` is set, as the Swatches and Graphic Styles folders are.
pub fn install_fonts() {
    install_fonts_of(prefs_path());
}

/// [`install_fonts`] for the settings file `prefs`.
fn install_fonts_of(prefs: Option<PathBuf>) {
    if let Some(dir) = prefs.and_then(|p| Some(p.parent()?.join("Fonts"))) {
        localvector_text::set_app_font_dir(dir);
    }
}

/// The folder `name` next to the settings, for what the user keeps: none in a run without
/// preferences (`LOCALVECTOR_NO_PREFS`), which keeps nothing.
fn store_dir(name: &str) -> Option<PathBuf> {
    if std::env::var_os("LOCALVECTOR_NO_PREFS").is_some() {
        return None;
    }
    Some(prefs_path()?.parent()?.join(name))
}

/// Register the ICC profiles `color.loadProfile` kept in the `Color Profiles` folder (#2174), and
/// keep the ones loaded from now on there. Before anything names a profile.
pub fn attach_profile_store(session: &mut localvector_engine::Session) {
    if let Some(dir) = store_dir("Color Profiles") {
        session.attach_profile_store(dir);
    }
}

/// Install the plug-ins Install Plug-in kept in the `Plug-ins` folder (#2541), and keep the ones
/// installed from now on there.
pub fn attach_plugin_store(session: &mut localvector_engine::Session) {
    if let Some(dir) = store_dir("Plug-ins") {
        session.attach_plugin_store(dir);
    }
}

/// Take the saved PDF presets from the `PDF Presets` folder (#2168), and keep the ones saved from
/// now on there. After the preferences were restored: the folder is the one place the presets live.
pub fn attach_pdf_preset_store(session: &mut localvector_engine::Session) {
    if let Some(dir) = store_dir("PDF Presets") {
        session.attach_pdf_preset_store(dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_font_scans_read_the_fonts_folder_next_to_the_settings() {
        // A folder that isn't there: set for the whole process, so not the user's own.
        let settings = std::env::temp_dir().join("no-localvector-settings");
        install_fonts_of(Some(settings.join("ui.json")));
        let fonts = settings.join("Fonts");
        assert_eq!(localvector_text::app_font_dir(), Some(fonts.as_path()));
        assert!(localvector_text::system_font_dirs().contains(&fonts));
    }
}
