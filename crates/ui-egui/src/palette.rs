//! The command palette (the search icon of the application bar, Help › Search Commands…): every command and tool,
//! in the suite's `craft-palette` box. It lists what the menus list (and the commands that have no menu), with the
//! menu path as the group, the shortcut and the enabled state the menu shows, and runs the pick through the same
//! code as the menu ([`menus::invoke`]).

use std::sync::Arc;

use craft_palette::{Command, Labels};
use egui::{Event, Key, Modifiers};
use serde_json::json;

use crate::answer_keys::Turn;
use crate::{LocalvectorApp, menus};

/// Commands in no menu that a pick does carry out: the Asset Export ones open their panel
/// ([`menus::invoke`]), and the others act at once.
const PICKED_WITHOUT_A_MENU: &[&str] =
    &["assets.export", "assets.remove", "assets.rename", "assets.settings.set", "importMatches.reset", "plugin.reload", "prefs.reset"];

/// Does a command's parameter text (`{index}`, `{path?, format?}`, `{} → …`) start with one the caller must give?
fn needs_a_parameter(params: &str) -> bool {
    let Some(inside) = params.strip_prefix('{') else { return false };
    let name = inside.trim_start().trim_start_matches(|c: char| c.is_ascii_alphanumeric());
    name.len() < inside.trim_start().len() && !name.starts_with('?')
}

/// A command for scripts and agents, which a pick can't carry out: it only answers with data nobody would see
/// (Document JSON), or it needs a parameter a pick can't give (Activate Document). One in the menus, with a shortcut
/// or whose name ends in "…" is for people.
fn for_programs(id: &str, label: &str, params: &str, answers_only: bool) -> bool {
    if label.ends_with('…') || menus::shortcut_of(id).is_some_and(|s| !s.is_empty()) || PICKED_WITHOUT_A_MENU.contains(&id) {
        return false;
    }
    answers_only || needs_a_parameter(params) || label.ends_with(" Dialog") || label.starts_with("List ")
}

/// Everything the palette lists: (label with its menu path, command id or `tool:<id>`, shortcut). What the menus have
/// comes first, in their order, so that the name a menu shows finds that menu's command before one named alike.
pub fn items() -> Vec<(String, String, String)> {
    let places = menu_places();
    let mut items = vec![];
    // Aliases kept for older scripts run a command that is listed already.
    for c in localvector_engine::command_specs().iter().filter(|c| !localvector_engine::cmd::is_alias(c.id)) {
        if c.menu.is_empty() && !places.contains_key(c.id) && for_programs(c.id, c.label, c.params, !c.journal) {
            continue;
        }
        let path = c.menu.join(" › ");
        let label = if path.is_empty() { c.label.to_string() } else { format!("{path} › {}", c.label) };
        items.push((label, c.id.to_string(), menus::shortcut_of(c.id).unwrap_or("").to_string()));
    }
    // UI Brightness takes the level as a parameter, which a pick cannot give: each level is listed on its own
    // ([`BRIGHTNESS`]).
    for c in menus::UI_COMMANDS.iter().filter(|c| c.0 != "window.brightness") {
        if !places.contains_key(c.0) && for_programs(c.0, c.1, c.3, c.3.starts_with("{} →")) {
            continue;
        }
        items.push((c.1.to_string(), c.0.to_string(), menus::shortcut_of(c.0).unwrap_or("").to_string()));
    }
    items.extend(brightness_levels().map(|(label, id)| (label, id, String::new())));
    for tool in localvector_tools::catalog::all_tools() {
        items.push((tool.label.to_string(), format!("tool:{}", tool.id), crate::shortcut_editor::tool_shortcut(tool.id).unwrap_or("").to_string()));
    }
    // Stable: what no menu has keeps its order.
    items.sort_by_key(|(_, id, _)| places.get(id.as_str()).copied().unwrap_or(usize::MAX));
    items
}

/// The place of each command in the menus, read from the first menu down, whatever parameters its item has.
fn menu_places() -> std::collections::HashMap<&'static str, usize> {
    fn walk(items: &[menus::Item], out: &mut std::collections::HashMap<&'static str, usize>) {
        for item in items {
            match item {
                menus::Item::Cmd(_, id, _) => {
                    let next = out.len();
                    out.entry(*id).or_insert(next);
                }
                menus::Item::Sub(_, children) => walk(children, out),
                _ => {}
            }
        }
    }
    let mut out = std::collections::HashMap::new();
    for (_, items) in menus::menu_tree() {
        walk(&items, &mut out);
    }
    out
}

/// Where the menus keep each command that takes no parameters: id → menu path.
fn menu_paths() -> std::collections::HashMap<&'static str, String> {
    fn walk(path: &[&'static str], items: &[menus::Item], out: &mut std::collections::HashMap<&'static str, String>) {
        for item in items {
            match item {
                menus::Item::Cmd(_, id, params) if params.is_null() || params.as_object().is_some_and(serde_json::Map::is_empty) => {
                    out.entry(*id).or_insert_with(|| path.join(" › "));
                }
                menus::Item::Sub(name, children) => {
                    let mut deeper = path.to_vec();
                    deeper.push(*name);
                    walk(&deeper, children, out);
                }
                _ => {}
            }
        }
    }
    let mut out = std::collections::HashMap::new();
    for (title, items) in menus::menu_tree() {
        walk(&[title], &items, &mut out);
    }
    out
}

/// The id prefix of a palette entry that sets the UI brightness (`window.brightness:<level>`).
const BRIGHTNESS: &str = "window.brightness:";

/// Window › UI Brightness: Automatic, then the four levels, as (label with its path, palette id).
fn brightness_levels() -> impl Iterator<Item = (String, String)> {
    let path = "Window › UI Brightness › ";
    std::iter::once((format!("{path}Automatic"), format!("{BRIGHTNESS}{}", crate::theme::Brightness::SYSTEM_ID)))
        .chain(crate::theme::Brightness::ALL.into_iter().map(move |b| (format!("{path}{}", b.label()), format!("{BRIGHTNESS}{}", b.id()))))
}

/// A palette label in `lang`: each `›`-separated menu segment and the command label translate on
/// their own.
fn shown_label(lang: crate::i18n::Lang, label: &str) -> String {
    label.split(" › ").map(|s| crate::i18n::tr(lang, s)).collect::<Vec<_>>().join(" › ")
}

/// What the entries depend on: the language, the installed plug-ins and the shortcuts.
fn cache_key(lang: crate::i18n::Lang) -> (&'static str, u64, u64) {
    (lang.code(), menus::plugin_revision(), crate::shortcut_editor::GENERATION.load(std::sync::atomic::Ordering::Relaxed))
}

/// The palette's commands in `lang`, every one enabled. They are built when the language, the installed plug-ins or
/// the keyboard shortcuts (shown beside each entry) change, not on every frame while a query is typed.
fn entries(ctx: &egui::Context, lang: crate::i18n::Lang) -> Arc<Vec<Command>> {
    type Cached = ((&'static str, u64, u64), Arc<Vec<Command>>);
    let key = cache_key(lang);
    let id = egui::Id::unique("palette-entries");
    if let Some((k, v)) = ctx.data(|d| d.get_temp::<Cached>(id))
        && k == key
    {
        return v;
    }
    let in_menus = menu_paths();
    let built: Arc<Vec<Command>> = Arc::new(
        items()
            .into_iter()
            .map(|(label, id, shortcut)| {
                // The last segment is the command, the ones before it the menu it lives in; a command with no path of
                // its own is listed under the menu that has it, when one does.
                let shown = match (label.contains(" › "), in_menus.get(id.as_str())) {
                    (false, Some(path)) if !path.is_empty() => format!("{path} › {label}"),
                    _ => label,
                };
                let shown = shown_label(lang, &shown);
                let (group, name) = shown.rsplit_once(" › ").unwrap_or(("", shown.as_str()));
                let command = Command::new(id, name.trim_end_matches('…').to_string(), group.to_string());
                if shortcut.is_empty() { command } else { command.shortcut(menus::shown_shortcut(&shortcut)) }
            })
            .collect(),
    );
    ctx.data_mut(|d| d.insert_temp::<Cached>(id, (key, built.clone())));
    built
}

/// The commands the palette lists now: [`entries`] with the menu's enabled state (a disabled command is listed, so the
/// user learns it exists, but does not run).
pub(crate) fn commands(app: &LocalvectorApp, ctx: &egui::Context, lang: crate::i18n::Lang) -> Vec<Command> {
    entries(ctx, lang)
        .iter()
        .map(|c| {
            let enabled = c.id.starts_with("tool:") || c.id.starts_with(BRIGHTNESS) || menus::enabled(app, &c.id);
            Command { enabled, ..c.clone() }
        })
        .collect()
}

/// Whether `query` is the whole `name`, as the box compares them (case, accents and punctuation ignored).
fn is_the_name(query: &str, name: &str) -> bool {
    let finds = |query: &str, name: &str| !craft_palette::filter(query, &[Command::new("", name, "")]).is_empty();
    finds(query, name) && finds(name, query)
}

/// Puts `list` in the order that the box, which keeps it among equal matches, is to show for `query`: the commands
/// with that very name, wherever they are kept, then what can run now, then the order of [`items`]. With no query
/// the order stays.
fn best_first(list: &mut Vec<Command>, query: &str) {
    if query.trim().is_empty() {
        return;
    }
    let found: std::collections::HashSet<usize> = craft_palette::filter(query, list).into_iter().collect();
    let mut ranked: Vec<_> = std::mem::take(list)
        .into_iter()
        .enumerate()
        .map(|(at, command)| ((!(found.contains(&at) && is_the_name(query, &command.label)), !command.enabled), command))
        .collect();
    ranked.sort_by_key(|(rank, _)| *rank);
    list.extend(ranked.into_iter().map(|(_, command)| command));
}

/// The text of the palette's box, when it changed in this pass: the box doesn't give it, and says it to screen readers.
fn typed_now(ctx: &egui::Context, placeholder: &str) -> Option<String> {
    ctx.output(|o| {
        let boxes = o.events.iter().rev().map(egui::output::OutputEvent::widget_info).filter(|info| info.hint_text.as_deref() == Some(placeholder));
        boxes.filter_map(|info| info.current_text_value.clone()).next()
    })
}

/// Takes out of `events` the first arrow or Enter pressed after something that can change the box's text, and all that
/// comes after it. The order of the list depends on the text, and is known only once the box has it.
fn after_the_text(events: &mut Vec<Event>) -> Vec<Event> {
    let mut typed = false;
    let acts_on_the_list = |event: &Event| match event {
        Event::Key { key: Key::Enter | Key::ArrowUp | Key::ArrowDown, pressed: true, modifiers, .. }
            if modifiers.matches_logically(Modifiers::NONE) =>
        {
            typed
        }
        Event::Text(_) | Event::Paste(_) | Event::Cut | Event::Ime(_) | Event::Key { pressed: true, .. } => {
            typed = true;
            false
        }
        _ => false,
    };
    events.iter().position(acts_on_the_list).map_or_else(Vec::new, |at| events.split_off(at))
}

/// The palette, when open: runs what the user picked.
pub fn show(app: &mut LocalvectorApp, ctx: &egui::Context) {
    // `ui.palette_open` is the flag the menus, the shortcuts and the control channel set; the box follows it.
    if app.ui.palette_open != app.palette_box.is_open() {
        if app.ui.palette_open {
            app.palette_box.open();
            app.palette_query.clear();
        } else {
            app.palette_box.close();
        }
    }
    if !app.ui.palette_open {
        return;
    }
    let mut list = commands(app, ctx, crate::i18n::current());
    best_first(&mut list, &app.palette_query);
    let labels = Labels { placeholder: tl!("Search commands and tools…"), empty: tl!("No matching commands") };
    // Enter runs the first match: not the one that opened the box.
    let id = egui::Id::unique("palette-asked");
    let turn = crate::answer_keys::asking(ctx, id, id);
    // `list` is in the order for the text the box had: what was pressed after a new letter waits for the next pass,
    // which has the list that letter finds, and is heard there before that pass's own input.
    let waited = std::mem::take(&mut app.palette_later);
    app.palette_later = ctx.input_mut(|i| {
        if turn == Turn::Ours {
            let new = std::mem::replace(&mut i.events, waited);
            i.events.extend(new);
        }
        after_the_text(&mut i.events)
    });
    let ran = app.palette_box.show(ctx, &labels, &list);
    if let Some(query) = typed_now(ctx, labels.placeholder) {
        // This pass drew the matches of the new query in the order for the old one: the next one puts them in theirs.
        app.palette_query = query;
        ctx.request_repaint();
    }
    app.ui.palette_open = app.palette_box.is_open();
    if !app.ui.palette_open {
        app.palette_later.clear();
    } else if !app.palette_later.is_empty() {
        ctx.request_repaint();
    }
    let Some(id) = ran else { return };
    if let Some(tool) = id.strip_prefix("tool:") {
        app.select_tool(tool);
    } else if let Some(level) = id.strip_prefix(BRIGHTNESS) {
        menus::invoke(app, "window.brightness", json!({ "brightness": level }));
    } else {
        menus::invoke(app, &id, json!({}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Lang;

    #[test]
    fn entries_are_built_once_per_language_and_translate_the_label_and_the_menu() {
        let ctx = egui::Context::default();
        let zh = Lang::from_code("zh-hant").unwrap();
        // Tests running alongside edit shortcuts and install plug-ins, which rebuilds the entries:
        // look twice until nothing changed in between.
        let (en, again) = (0..100)
            .find_map(|_| {
                let key = cache_key(Lang::EN);
                let pair = (entries(&ctx, Lang::EN), entries(&ctx, Lang::EN));
                (cache_key(Lang::EN) == key).then_some(pair)
            })
            .unwrap();
        assert!(Arc::ptr_eq(&en, &again), "kept while the language stays");
        let zh_entries = entries(&ctx, zh);
        assert!(!Arc::ptr_eq(&en, &zh_entries), "rebuilt for another language");
        // Editing a shortcut rebuilds them, so the palette shows the new one.
        crate::shortcut_editor::GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        assert!(!Arc::ptr_eq(&zh_entries, &entries(&ctx, zh)), "rebuilt after a shortcut edit");
        let group = zh_entries.iter().find(|e| e.id == "object.group").unwrap();
        assert_eq!(group.label, crate::i18n::tr(zh, "Group"), "the label is the command's, in the UI language");
        assert_eq!(group.group, crate::i18n::tr(zh, "Object"), "the group is the menu's, in the UI language");
        // A query finds it by the label as shown.
        assert!(craft_palette::filter(crate::i18n::tr(zh, "Group"), &zh_entries).iter().any(|&i| zh_entries[i].id == "object.group"));
    }

    /// Searching for the preference's name, Use Precise Cursors, finds the command that toggles it,
    /// and choosing the first result changes the preference.
    #[test]
    fn use_precise_cursors_palette_result_toggles_the_preference() {
        let mut app = LocalvectorApp::new(localvector_engine::Session::new(), crate::Services::default());
        let ctx = egui::Context::default();
        let list = commands(&app, &ctx, Lang::EN);
        let found = craft_palette::filter("use precise cursors", &list);
        assert!(found.iter().any(|&i| list[i].id == "view.preciseCursors"), "preference toggle appears for its name");
        assert!(list.iter().filter(|e| e.id == "view.capsLock").all(|e| e.label != "Use Precise Cursors"));
        let before = app.session.prefs.use_precise_cursors;
        let first = &list[*found.first().expect("query has a result")];
        menus::invoke(&mut app, &first.id.clone(), json!({}));
        assert_ne!(app.session.prefs.use_precise_cursors, before, "first result toggles the preference");
    }

    /// The ids the box shows for `query`, best first.
    fn found(app: &LocalvectorApp, lang: Lang, query: &str) -> Vec<String> {
        let mut list = commands(app, &egui::Context::default(), lang);
        best_first(&mut list, query);
        craft_palette::filter(query, &list).into_iter().map(|i| list[i].id.clone()).collect()
    }

    /// The names people type whole, those of the usage script among them: each finds its command first, in a menu or
    /// not, and whether or not it can run.
    #[test]
    fn a_whole_name_finds_its_command_first() {
        let names = [
            ("Unite", "Unir", "object.pathfinder.unite"),
            ("Minus Front", "Menos Frente", "object.pathfinder.minusFront"),
            ("Intersect", "Interseção", "object.pathfinder.intersect"),
            ("Horizontal Align Left", "Alinhar à Esquerda Horizontalmente", "align.horizontalLeft"),
            ("Vertical Distribute Center", "Distribuir Verticalmente pelo Centro", "align.distributeVerticalCenter"),
            ("Duplicate", "Duplicar", "edit.duplicate"),
            ("Export As PNG", "Exportar Como PNG", "file.export.png"),
            ("Save as PDF", "Salvar como PDF", "file.export.pdf"),
            ("clear", "limpar", "edit.clear"),
            ("export as", "exportar como", "file.exportAs"),
            ("rotate", "girar", "object.rotate"),
        ];
        // Two commands of the same name in Portuguese: Object › Path › Join and Clean Up…, which can run when the
        // other can't or come first in the menus. The one asked for is the next.
        let namesakes = [("Unir", "path.join"), ("limpar", "object.path.cleanUp")];
        let pt = Lang::from_code("pt-br").unwrap();
        let mut app = LocalvectorApp::new(localvector_engine::Session::new(), crate::Services::default());
        let mut wrong = vec![];
        for state in ["no document", "two objects selected", "nothing selected"] {
            match state {
                "two objects selected" => {
                    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
                    for x in [10, 40] {
                        app.run("shape.rectangle", json!({"x": x, "y": 10, "width": 50, "height": 20})).unwrap();
                    }
                    app.run("select.all", json!({})).unwrap();
                }
                "nothing selected" => drop(app.run("select.set", json!({"ids": []})).unwrap()),
                _ => {}
            }
            for (en, br, id) in names {
                for (lang, query) in [(Lang::EN, en), (pt, br)] {
                    let found = found(&app, lang, query);
                    let mut best = found.iter().map(String::as_str).peekable();
                    best.next_if(|first| namesakes.contains(&(query, first)));
                    if best.next() != Some(id) {
                        wrong.push(format!("{state}, {query}: {:?}", &found[..found.len().min(4)]));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The whole name first, then what can run, then the list's own order, which an empty box shows.
    #[test]
    fn the_whole_name_comes_before_what_can_run_and_that_before_the_rest() {
        let command = |id: &str, label: &str, enabled: bool| Command { enabled, ..Command::new(id, label, "") };
        let list = [
            command("off", "Clear Slices", false),
            command("on", "Clear Guides", true),
            command("later", "Clear History", true),
            command("name", "Cléar…", false),
            command("inside", "Now Clear", true),
        ];
        for (query, expected) in [
            ("clear", ["name", "on", "later", "off", "inside"]),
            ("cl", ["on", "later", "off", "name", "inside"]),
            (" ", ["off", "on", "later", "name", "inside"]),
        ] {
            let mut list = list.to_vec();
            best_first(&mut list, query);
            let found: Vec<&str> = craft_palette::filter(query, &list).into_iter().map(|i| list[i].id.as_str()).collect();
            assert_eq!(found, expected, "{query:?}");
        }
    }

    /// Typed in the window, with Enter: the query the box holds is the one the order is for.
    #[test]
    fn duplicate_typed_in_the_box_duplicates() {
        let mut window = crate::test_window::Window::new();
        let count = |window: &crate::test_window::Window| window.app.session.active().unwrap().doc.selectable_art().len();
        for (copies, query) in [(2, "Duplicate"), (3, "duplicate")] {
            window.app.ui.palette_open = true;
            window.frame(vec![]);
            window.frame(vec![]);
            for letter in query.chars() {
                window.frame(vec![egui::Event::Text(letter.to_string())]);
            }
            window.press(egui::Key::Enter, egui::Modifiers::NONE);
            assert_eq!((count(&window), window.app.ui.palette_open), (copies, false), "{}", window.app.ui.status);
        }
        // Another opening starts from an empty box, and from the menus' order.
        window.app.ui.palette_open = true;
        window.frame(vec![]);
        assert_eq!(window.app.palette_query, "");
    }

    /// A fast typist's letters and Enter can arrive in one frame: Enter runs the first match of the text with those
    /// letters, in the order the box shows for it, and what comes after the Enter reaches nothing behind the box.
    #[test]
    fn letters_and_enter_in_one_frame_run_the_first_match_shown_for_them() {
        let key = |key: Key, pressed| Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::NONE };
        let text = |text: &str| Event::Text(text.to_string());
        let mut window = crate::test_window::Window::new();
        let count = |window: &crate::test_window::Window| window.app.session.active().unwrap().doc.selectable_art().len();
        let in_the_menus_order = commands(&window.app, &window.ctx, Lang::EN);
        let first = craft_palette::filter("duplicate", &in_the_menus_order)[0];
        assert_ne!(in_the_menus_order[first].id, "edit.duplicate", "only the order for the whole name puts it first");
        // Not the tool of the V that follows the Enter.
        window.app.select_tool("rectangle");
        let tool = window.app.session.tool_id().to_string();
        assert_eq!(tool, "rectangle");
        let at_once = vec![text("duplicate"), key(Key::Enter, true)];
        let in_two_bits = vec![text("dupli"), text("cate"), key(Key::Enter, true), key(Key::Enter, false), text("v")];
        for (copies, events) in [(2, at_once), (3, in_two_bits)] {
            window.app.ui.palette_open = true;
            window.frame(vec![]);
            window.frame(vec![]);
            window.frame(events);
            window.frame(vec![key(Key::Enter, false)]);
            window.frame(vec![]);
            assert_eq!((count(&window), window.app.ui.palette_open), (copies, false), "{}", window.app.ui.status);
            assert!(window.app.palette_later.is_empty());
        }
        assert_eq!(window.app.session.tool_id(), tool);
    }

    /// What waits is what acts on the list after a change of the text, with all that follows it.
    #[test]
    fn only_what_acts_on_the_list_after_a_letter_waits() {
        let key = |key: Key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        let letter = || Event::Text("a".into());
        for (events, stay) in [
            (vec![key(Key::Enter)], 1),
            (vec![key(Key::ArrowDown), key(Key::Enter), letter()], 3),
            (vec![letter(), letter()], 2),
            (vec![letter(), key(Key::Enter)], 1),
            (vec![key(Key::ArrowDown), letter(), key(Key::ArrowDown), key(Key::Enter), letter()], 2),
            (vec![key(Key::Backspace), key(Key::Enter)], 1),
        ] {
            let mut now = events.clone();
            let later = after_the_text(&mut now);
            assert_eq!((now.as_slice(), later.as_slice()), events.split_at(stay));
        }
    }

    /// The name the menu shows finds the menu's command first, and what only a script or an agent can use isn't
    /// offered. Every command of the menus still is.
    #[test]
    fn the_palette_finds_the_menus_names_and_offers_no_commands_for_programs() {
        let app = LocalvectorApp::new(localvector_engine::Session::new(), crate::Services::default());
        let list = commands(&app, &egui::Context::default(), Lang::EN);
        let first = |query: &str| found(&app, Lang::EN, query).into_iter().next();
        assert_eq!(first("Export As").as_deref(), Some("file.exportAs"));
        assert_eq!(first("Export As PNG").as_deref(), Some("file.export.png"));
        for id in ["document.json", "document.inspect", "document.activate", "ui.paramDialog", "file.recentFiles", "window.workspace.list"] {
            assert!(list.iter().all(|c| c.id != id), "{id} is for programs");
        }
        for id in PICKED_WITHOUT_A_MENU.iter().chain(menu_places().keys().filter(|id| !localvector_engine::cmd::is_alias(id))) {
            assert!(*id == "window.brightness" || list.iter().any(|c| c.id == *id), "{id} is listed");
        }
    }

    #[test]
    fn a_parameter_text_says_whether_a_pick_can_run_the_command() {
        for params in ["{index}", "{ids: [id…], to?}", "{path|dataBase64}", "{ name }"] {
            assert!(needs_a_parameter(params), "{params}");
        }
        for params in ["{}", "{} → complete document model", "{path?, format?}", "{…as document.save}", ""] {
            assert!(!needs_a_parameter(params), "{params}");
        }
    }

    /// The palette lists `select.key` once, as Cancel Key Object (#541): a pick runs it with no id,
    /// which cancels the key object. `engine.commands` gives agents the same label.
    #[test]
    fn the_palette_lists_cancel_key_object_once() {
        let items = items();
        let ids: Vec<&str> = items.iter().filter(|(label, ..)| label == "Cancel Key Object").map(|(_, id, _)| id.as_str()).collect();
        assert_eq!(ids, ["select.key"]);
        let mut app = LocalvectorApp::new(localvector_engine::Session::new(), crate::Services::default());
        let commands = crate::control::all_commands(&app);
        let key = commands.as_array().unwrap().iter().find(|c| c["id"] == "select.key").unwrap();
        assert_eq!(key["label"], "Cancel Key Object");
        app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
        let a = app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 10, "height": 10})).unwrap()["id"].clone();
        let b = app.run("shape.rectangle", json!({"x": 80, "y": 50, "width": 30, "height": 30})).unwrap()["id"].clone();
        app.run("select.set", json!({"ids": [a, b]})).unwrap();
        app.run("select.key", json!({"id": b})).unwrap();
        assert!(app.session.active().unwrap().selection.key.is_some());
        // Run a pick the way `show` runs it.
        menus::invoke(&mut app, ids[0], json!({}));
        let st = app.session.active().unwrap();
        assert_eq!((st.selection.len(), st.selection.key), (2, None), "both objects stay selected, without a key");
    }

    /// #4864: a pick of an Asset Export command, which the palette runs with no params, opens the
    /// Asset Export panel instead of failing on the missing params or exporting nowhere.
    #[test]
    fn a_pick_of_an_asset_export_command_opens_its_panel() {
        let ids = ["assets.export", "assets.remove", "assets.rename", "assets.settings.set"];
        for id in ids {
            assert!(items().iter().any(|(_, item, _)| item == id), "{id} is in the palette");
            let mut app = LocalvectorApp::new(localvector_engine::Session::new(), crate::Services::default());
            app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
            app.ui.status.clear();
            assert!(!crate::panel_docking::showing(&app.ui, crate::panels::asset_export::ID), "{id}");
            // Run a pick the way `show` runs it.
            menus::invoke(&mut app, id, json!({}));
            assert!(crate::panel_docking::showing(&app.ui, crate::panels::asset_export::ID), "{id}: {}", app.ui.status);
            assert!(!app.ui.status.contains("invalid parameters"), "{id}: {}", app.ui.status);
            // A second pick leaves the open panel open, docked or floating.
            menus::invoke(&mut app, id, json!({}));
            assert!(crate::panel_docking::showing(&app.ui, crate::panels::asset_export::ID), "{id}: picked twice");
            app.run("window.panel.float", json!({"panel": crate::panels::asset_export::ID})).unwrap();
            assert!(crate::panel_docking::showing(&app.ui, crate::panels::asset_export::ID), "{id}: floating");
            menus::invoke(&mut app, id, json!({}));
            assert!(crate::panel_docking::showing(&app.ui, crate::panels::asset_export::ID), "{id}: floating, picked again");
        }
    }

    /// The palette's list: the menu's own enabled state and shortcut, the menu path as the group, a tool among them,
    /// and the UI brightness levels one by one (the command itself needs a level).
    #[test]
    fn the_palette_lists_the_menus_the_shortcut_and_the_enabled_state() {
        let app = LocalvectorApp::new(localvector_engine::Session::new(), crate::Services::default());
        let ctx = egui::Context::default();
        let list = commands(&app, &ctx, Lang::EN);
        let find = |id: &str| list.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("{id} is listed"));
        let settings = find("edit.preferences");
        assert_eq!((settings.label.as_str(), settings.group.as_str()), ("Settings", "Edit"));
        assert!(!settings.shortcut.is_empty(), "the menu's shortcut shows");
        assert!(settings.enabled);
        assert!(!find("file.save").enabled, "Save is disabled with no document, as in the menu");
        assert!(find("help.about").enabled && find("help.checkForUpdates").enabled);
        assert!(list.iter().any(|c| c.id.starts_with("tool:")), "the tools are listed");
        assert!(list.iter().all(|c| c.id != "window.brightness"), "the brightness command alone cannot run without a level");
        let levels: Vec<(&str, &str)> = list.iter().filter(|c| c.id.starts_with(BRIGHTNESS)).map(|c| (c.label.as_str(), c.group.as_str())).collect();
        assert_eq!(
            levels,
            [
                ("Automatic", "Window › UI Brightness"),
                ("Dark", "Window › UI Brightness"),
                ("Medium Dark", "Window › UI Brightness"),
                ("Medium Light", "Window › UI Brightness"),
                ("Light", "Window › UI Brightness"),
            ]
        );
    }

    /// The suite's box on a real frame: the search icon (or Help › Search Commands…) opens it, typing narrows it,
    /// Enter runs the first match through the menu's code, and Escape closes it.
    #[test]
    fn the_palette_opens_filters_runs_a_command_and_closes() {
        let mut app = LocalvectorApp::new(localvector_engine::Session::new(), crate::Services::default());
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        crate::theme::install_fonts(&ctx);
        let key = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
        let frame = |app: &mut LocalvectorApp, events: Vec<egui::Event>| {
            ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| show(app, ui.ctx())).textures_delta.clear();
        };
        // Pressed and let go, as a person does: without the release egui takes the next press for a held key's repeat.
        let press = |app: &mut LocalvectorApp, k| {
            frame(app, vec![key(k, true)]);
            frame(app, vec![key(k, false)]);
        };
        frame(&mut app, vec![]);
        assert!(!app.ui.palette_open && !app.palette_box.is_open());
        app.run("help.commandPalette", json!({})).unwrap();
        assert!(app.ui.palette_open, "Help › Search Commands… opens it");
        frame(&mut app, vec![]);
        assert!(app.palette_box.is_open());
        frame(&mut app, vec![egui::Event::Text("about local".into())]);
        press(&mut app, egui::Key::Enter);
        assert!(app.ui.about && !app.ui.palette_open, "Enter ran Help › About and closed the box");
        app.ui.about = false;
        app.ui.palette_open = true;
        frame(&mut app, vec![]);
        press(&mut app, egui::Key::Escape);
        assert!(!app.ui.palette_open, "Escape closes it");
        // The Enter that opened it from the menu is still in the input of the pass that first draws it.
        app.ui.palette_open = true;
        press(&mut app, egui::Key::Enter);
        assert!(app.ui.palette_open, "it ran the first command unseen");
        press(&mut app, egui::Key::Escape);
        // A level of the brightness is a palette entry of its own.
        app.ui.palette_open = true;
        frame(&mut app, vec![]);
        frame(&mut app, vec![egui::Event::Text("medium light".into())]);
        press(&mut app, egui::Key::Enter);
        assert_eq!(app.session.prefs.ui_brightness, "mediumLight");
    }
}
