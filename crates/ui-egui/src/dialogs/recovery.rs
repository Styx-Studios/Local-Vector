//! Recover Documents (shown at launch when the last session left recovery copies behind):
//! Restore / Discard / Cancel (ask again next launch). The flow lives in [`crate::recovery`]; this
//! is its face in the shared dialog frame.

use serde_json::Value;

use super::DialogSpec;
use crate::theme::Tokens;

pub(super) const SPEC: DialogSpec = DialogSpec {
    heading: |_| tl!("Recover Documents").into(),
    body: |_, ui, d| {
        let t = Tokens::get(ui.ctx());
        ui.label(egui::RichText::new(tl!("Local Vector didn't quit normally last time. These documents had unsaved changes:")).color(t.text_dim));
        ui.add_space(8.0);
        let copies = d.fields.get("copies").and_then(Value::as_array);
        egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
            for c in copies.into_iter().flatten() {
                ui.horizontal(|ui| {
                    let title = ui.label(egui::RichText::new(c["title"].as_str().unwrap_or_default()).color(t.text));
                    let Some(saved) = c["saved"].as_i64() else { return };
                    title.on_hover_text(crate::recovery::saved_at(saved));
                    if let Some(now) = localvector_doc::metadata::now_unix() {
                        let age = ui.label(egui::RichText::new(crate::recovery::age(saved, now)).color(t.text_dim));
                        age.on_hover_text(crate::recovery::saved_at(saved));
                    }
                });
            }
        });
        ui.add_space(8.0);
        ui.label(egui::RichText::new(tl!("Restored documents open unsaved: save them to keep them.")).color(t.text_dim));
        false
    },
    confirm: crate::recovery::confirm,
    ok: Some("Restore"),
    discard: Some("Discard"),
    min_width: 380.0,
    max_width: Some(460.0),
    ..DialogSpec::FORM
};
