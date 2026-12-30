//! Why a close the person asked for hasn't happened, over everything: the status bar, which says it too, is
//! behind the backdrop of the dialog that holds the close back, and is not drawn in every screen mode.

use std::time::Duration;

use egui::{Align2, Context, Id, Order, Stroke, vec2};

use crate::LocalvectorApp;
use crate::theme::Tokens;

/// Seconds the sentence stays.
const SHOWN: f64 = 6.0;

/// From the top of the window: under its title bar, whose close button was just pressed.
const TOP: f32 = 44.0;

const WIDTH: f32 = 460.0;

/// Something begun holds the close back: said until this time of egui's clock.
#[derive(Clone, Copy, Debug)]
pub(super) struct Notice {
    pub(super) until: f64,
}

pub(super) fn area() -> egui::LayerId {
    egui::LayerId::new(Order::Tooltip, Id::unique("closing-notice"))
}

impl LocalvectorApp {
    /// Says that something begun holds the close back.
    pub(super) fn say_unfinished(&mut self, ctx: &Context) {
        self.status(tl!("Something is still being edited. Finish or cancel it, then close."));
        self.closing.notice = Some(Notice { until: ctx.input(|i| i.time) + SHOWN });
        ctx.request_repaint();
    }

    /// Draws the sentence, while there is one. It takes no click: what it speaks of is under it.
    pub(crate) fn show_closing_notice(&mut self, ctx: &Context) {
        let Some(notice) = self.closing.notice else { return };
        let left = notice.until - ctx.input(|i| i.time);
        if left <= 0.0 {
            self.closing.notice = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_secs_f64(left));
        let t = Tokens::get(ctx);
        let width = WIDTH.min(ctx.content_rect().width() - 48.0).max(120.0);
        let layer = area();
        egui::Area::new(layer.id).order(layer.order).interactable(false).anchor(Align2::CENTER_TOP, vec2(0.0, TOP)).show(ctx, |ui| {
            let frame = egui::Frame::popup(&ctx.global_style()).fill(t.panel).stroke(Stroke::new(1.0, t.accent)).inner_margin(12.0);
            frame.show(ui, |ui| {
                ui.set_max_width(width);
                let text = tl!("Something is still being edited. Finish or cancel it, then close.");
                let said = ui.label(egui::RichText::new(text).size(13.0).color(t.text_strong));
                ctx.accesskit_node_builder(said.id, |node| node.set_live(egui::accesskit::Live::Assertive));
            });
        });
    }
}
