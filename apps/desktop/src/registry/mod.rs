//! Per-user MCP Library workspace and definition forms.

mod editor;
mod library_view;
mod preset_view;
mod probe;
mod server_form;

use agent_env::skills_manager::Catalog;
use nsh_core::prelude::*;

pub(crate) use editor::{Delete, Editor, Filter, Page};

use crate::{Destination, Ui, action, ui};

pub(super) fn navigate(ui: &Ui, page: Page) -> impl Fn() + 'static {
    let ui = ui.clone();
    move || ui.edit(|w| w.request(Destination::Registry(page.clone())))
}

pub(crate) fn page(
    ui: &Ui,
    editor: &Editor,
    catalog: Option<&Catalog>,
) -> impl IntoElement + use<> {
    if let (Page::Server(_), Some(form)) = (&editor.page, &editor.draft) {
        return server_form::server_page(ui, editor, form).into_element();
    }
    let mut body = view().px(px(28.0)).py_5().gap(px(14.0)).min_w_0();
    if let Some(error) = &editor.error {
        body = body.child(text(error.clone()).role(AccessibilityRole::Alert));
    }
    if editor.stale || editor.snapshot.is_none() {
        let ui = ui.clone();
        body = body.child(
            view()
                .items_start()
                .child(action("Reload", move || ui.edit(|w| w.registry.reload()))),
        );
    }
    if let (Page::Preset(id), Some(form)) = (&editor.page, &editor.preset_draft) {
        body = body.child(preset_view::preset_page(ui, editor, id, form, catalog));
    } else if let Some(registry) = editor.registry() {
        body = body.child(library_view::library_body(ui, editor, registry));
    } else {
        body = body.child(ui::breadcrumb(ui, "Library", "MCP")).child(
            text("MCP Library")
                .text_size(px(24.0))
                .font_weight(FontWeight::SEMIBOLD),
        );
    }
    scroll().flex_1().child(body).into_element()
}
