//! Whether the document hears the keyboard. A menu opened with the mouse takes no focus, so without a
//! word from here its keys would act on the art behind it: Delete on the selection, a letter on the
//! tool, Escape on isolation mode. [`document_hears`] is the one place that decides.
//!
//! Only what is on the screen keeps the keys: a menu counts while something draws it ([`drawn`]), so a
//! flag left on by a hidden toolbar or a closed panel never silences the keyboard.
//!
//! egui knows its own popups. What the app draws with an [`egui::Area`] needs its row in [`MENUS`]: the
//! test at the end reads every one of the crate, and fails until the row, or the reason for none, is
//! there.

use egui::{Context, Id, Key, ViewportId};

use crate::LocalvectorApp;

/// A menu the app draws by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Menu {
    /// The tools behind a button of the toolbar.
    Flyout,
    /// The All Tools drawer.
    Drawer,
    /// The panel a row of the Appearance panel opens beside it.
    RowPanel,
    /// egui's own, popovers that keep their open state themselves too, in any window.
    Popup,
}

struct Row {
    menu: Menu,
    /// The file with its `Area`, under `src`.
    #[cfg_attr(not(test), expect(dead_code, reason = "for the test that looks for menus without a row"))]
    drawn_in: &'static str,
    open: fn(&LocalvectorApp) -> bool,
    close: fn(&mut LocalvectorApp),
}

const MENUS: &[Row] = &[
    Row { menu: Menu::Flyout, drawn_in: "toolbar.rs", open: |app| app.ui.flyout.is_some(), close: |app| app.ui.flyout = None },
    Row { menu: Menu::Drawer, drawn_in: "edit_toolbar.rs", open: |app| app.ui.tools_drawer, close: |app| app.ui.tools_drawer = false },
    Row {
        menu: Menu::RowPanel,
        drawn_in: "panels/appearance.rs",
        open: |app| app.ui.transient_panel.is_some(),
        close: |app| {
            app.ui.transient_panel = None;
            app.ui.transient_focus = false;
        },
    },
];

fn drawn_id(menu: Menu) -> Id {
    Id::unique(("app-menu-drawn", menu as u8))
}

/// `menu` is drawn in this pass. Counted in passes of the main window, whose keys
/// these are, whatever window draws it.
pub(crate) fn drawn(ctx: &Context, menu: Menu) {
    let pass = ctx.cumulative_pass_nr_for(ViewportId::ROOT);
    ctx.data_mut(|d| d.insert_temp(drawn_id(menu), pass));
}

/// Whether `menu` was on the screen in the last pass, or is in this one.
fn on_screen(ctx: &Context, menu: Menu) -> bool {
    let pass = ctx.cumulative_pass_nr_for(ViewportId::ROOT);
    ctx.data(|d| d.get_temp::<u64>(drawn_id(menu))).is_some_and(|at| at + 1 >= pass)
}

/// The window being drawn has been: notes whether it shows a popup of egui's.
pub(crate) fn window_drawn(ctx: &Context) {
    if ctx.any_popup_open() {
        drawn(ctx, Menu::Popup);
    }
}

/// Whether egui has a menu, a list or a popover open.
fn popup_open(ctx: &Context) -> bool {
    egui::Popup::is_any_open(ctx) || on_screen(ctx, Menu::Popup)
}

/// The app's own menu that is open and on the screen.
fn open_row(app: &LocalvectorApp, ctx: &Context) -> Option<&'static Row> {
    MENUS.iter().find(|row| (row.open)(app) && on_screen(ctx, row.menu))
}

/// Whether an open menu keeps the plain keys of this pass from the document. A command with Ctrl or Cmd
/// runs, as under the menus of the menu bar, and a drag on the canvas goes on hearing its keys.
pub(crate) fn keeps_the_keys(app: &LocalvectorApp, ctx: &Context) -> bool {
    (popup_open(ctx) || open_row(app, ctx).is_some()) && !ctx.input(|i| i.modifiers.command || i.modifiers.ctrl) && !app.session.pointer_held()
}

/// Whether the document, and the rows of a panel, hear the keyboard in this pass: not under a dialog, a
/// menu or the card of an update.
pub(crate) fn document_hears(app: &LocalvectorApp, ctx: &Context) -> bool {
    !crate::panel_docking::modal_open(app, ctx) && !keeps_the_keys(app, ctx)
}

/// Escape under an open menu closes that one and nothing else: a popup of egui's, over the others,
/// closes itself on it.
pub(crate) fn close_on_escape(app: &mut LocalvectorApp, ctx: &Context) {
    if popup_open(ctx) || egui::DragAndDrop::has_any_payload(ctx) {
        return;
    }
    let Some(row) = open_row(app, ctx) else { return };
    if crate::answer_keys::take_press(ctx, Key::Escape) {
        (row.close)(app);
    }
}

/// Closes every menu, egui's own too: a question comes up, and what it is about is the whole window.
pub(crate) fn close_all(app: &mut LocalvectorApp, ctx: &Context) {
    egui::Popup::close_all(ctx);
    for row in MENUS {
        (row.close)(app);
    }
}

#[cfg(test)]
#[path = "app_menus_tests.rs"]
mod tests;
