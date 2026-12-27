//! What an editor does with its window tab: its stored state, and the panels it fills.

use std::rc::Rc;

use floem::{
    ViewId,
    reactive::{SignalGet, SignalUpdate, SignalWith},
};
use language::{buffer::rope_text::RopeText, rope_text_pos::RopeTextPosition};
use lsp_types::Range;
use rpc::proxy::ProxyResponse;

use crate::{
    panel::{
        call_hierarchy_view::CallHierarchyItemData,
        implementation_view::{init_implementation_root, map_to_location},
    },
    window_tab::WindowTabData,
};
use app_types::answer::{log_no_answer, log_request_error};
use app_types::panel::kind::PanelKind;
use command::InternalCommand;
use editor::{EditorData, EditorInfo};

pub trait EditorDataExt {
    fn editor_info(&self, _data: &WindowTabData) -> EditorInfo;

    fn call_hierarchy(&self, window_tab_data: WindowTabData);

    fn find_reference(&self, window_tab_data: WindowTabData);

    fn go_to_implementation(&self, window_tab_data: WindowTabData);
}

impl EditorDataExt for EditorData {
    fn editor_info(&self, _data: &WindowTabData) -> EditorInfo {
        let offset = self.cursor().get_untracked().offset();
        let scroll_offset = self.viewport().get_untracked().origin();
        let doc = self.doc();
        let is_pristine = doc.is_pristine();
        let unsaved = if is_pristine {
            None
        } else {
            Some(doc.buffer.with_untracked(|b| b.to_string()))
        };
        EditorInfo {
            content: self.doc().content.get_untracked(),
            text_from: unsaved
                .is_some()
                .then(|| doc.text_from.borrow().clone())
                .flatten(),
            unsaved,
            was_on_disk: doc.was_on_disk.get(),
            offset,
            scroll_offset: (scroll_offset.x, scroll_offset.y),
            confirmed: Some(self.confirmed.get_untracked()),
        }
    }

    fn call_hierarchy(&self, window_tab_data: WindowTabData) {
        let doc = self.doc();
        let path = match if doc.loaded() {
            doc.content.with_untracked(|c| c.path().cloned())
        } else {
            None
        } {
            Some(path) => path,
            None => return,
        };

        let offset = self.cursor().with_untracked(|c| c.offset());
        let (_start_position, position) = doc.buffer.with_untracked(|buffer| {
            let start_offset = buffer.prev_code_boundary(offset);
            let start_position = buffer.offset_to_position(start_offset);
            let position = buffer.offset_to_position(offset);
            (start_position, position)
        });
        let scope = window_tab_data.scope;
        let range = Range {
            start: _start_position,
            end: position,
        };
        let file = path.clone();
        self.common.proxy.show_call_hierarchy(
            path,
            position,
            self.scope.create_sender(move |result| {
                if let Err(err) = &result {
                    log_request_error(
                        format_args!(
                            "the callers of what is at {position:?} of {file:?}"
                        ),
                        err,
                    );
                }
                if let Ok(ProxyResponse::ShowCallHierarchyResponse { items, .. }) =
                    result
                    && let Some(item) = items.and_then(|x| x.into_iter().next())
                {
                    let root = scope.create_rw_signal(CallHierarchyItemData {
                        view_id: ViewId::new(),
                        item: Rc::new(item),
                        from_range: range,
                        init: false,
                        open: scope.create_rw_signal(true),
                        children: scope.create_rw_signal(Vec::with_capacity(0)),
                    });
                    let item = root;
                    window_tab_data.call_hierarchy_data.root.update(|x| {
                        *x = Some(root);
                    });
                    window_tab_data.show_panel(PanelKind::CallHierarchy);
                    window_tab_data.common.internal_command.send(
                        InternalCommand::CallHierarchyIncoming {
                            item_id: item.get_untracked().view_id,
                        },
                    );
                }
            }),
        );
    }

    fn find_reference(&self, window_tab_data: WindowTabData) {
        let doc = self.doc();
        let path = match if doc.loaded() {
            doc.content.with_untracked(|c| c.path().cloned())
        } else {
            None
        } {
            Some(path) => path,
            None => return,
        };

        let offset = self.cursor().with_untracked(|c| c.offset());
        let (_start_position, position) = doc.buffer.with_untracked(|buffer| {
            let start_offset = buffer.prev_code_boundary(offset);
            let start_position = buffer.offset_to_position(start_offset);
            let position = buffer.offset_to_position(offset);
            (start_position, position)
        });
        let scope = window_tab_data.scope;
        let update_implementation = self.scope.create_sender({
            let window_tab_data = window_tab_data.clone();
            move |result| {
                if let Ok(ProxyResponse::ReferencesResolveResponse { items }) =
                    result
                {
                    window_tab_data
                        .main_split
                        .references
                        .update(|x| *x = init_implementation_root(items, scope));
                    window_tab_data.show_panel(PanelKind::References);
                } else {
                    log_no_answer("the lines of the references", &result);
                }
            }
        });
        let proxy = self.common.proxy.clone();
        let file = path.clone();
        self.common.proxy.get_references(
            path,
            position,
            self.scope.create_sender(move |result| {
                if let Ok(ProxyResponse::GetReferencesResponse { references }) =
                    result
                {
                    {
                        if !references.is_empty() {
                            proxy.references_resolve(
                                references,
                                update_implementation,
                            );
                        } else {
                            window_tab_data.show_panel(PanelKind::References);
                        }
                    }
                } else {
                    log_no_answer(
                        format_args!(
                            "the references of what is at {position:?} of {file:?}"
                        ),
                        &result,
                    );
                }
            }),
        );
    }

    fn go_to_implementation(&self, window_tab_data: WindowTabData) {
        let doc = self.doc();
        let path = match if doc.loaded() {
            doc.content.with_untracked(|c| c.path().cloned())
        } else {
            None
        } {
            Some(path) => path,
            None => return,
        };

        let offset = self.cursor().with_untracked(|c| c.offset());
        let (_start_position, position) = doc.buffer.with_untracked(|buffer| {
            let start_offset = buffer.prev_code_boundary(offset);
            let start_position = buffer.offset_to_position(start_offset);
            let position = buffer.offset_to_position(offset);
            (start_position, position)
        });
        let scope = window_tab_data.scope;
        let update_implementation = self.scope.create_sender({
            let window_tab_data = window_tab_data.clone();
            move |result| {
                if let Ok(ProxyResponse::ReferencesResolveResponse { items }) =
                    result
                {
                    window_tab_data
                        .main_split
                        .implementations
                        .update(|x| *x = init_implementation_root(items, scope));
                    window_tab_data.show_panel(PanelKind::Implementation);
                } else {
                    log_no_answer("the lines of the implementations", &result);
                }
            }
        });
        let proxy = self.common.proxy.clone();
        let file = path.clone();
        self.common.proxy.go_to_implementation(
            path,
            position,
            self.scope.create_sender({
                move |result| {
                    if let Ok(ProxyResponse::GotoImplementationResponse {
                        resp,
                        ..
                    }) = result
                    {
                        let locations = map_to_location(resp);
                        if !locations.is_empty() {
                            proxy.references_resolve(
                                locations,
                                update_implementation,
                            );
                        } else {
                            window_tab_data.show_panel(PanelKind::Implementation);
                        }
                    } else {
                        log_no_answer(
                            format_args!(
                                "the implementations of what is at {position:?} of \
                                 {file:?}"
                            ),
                            &result,
                        );
                    }
                }
            }),
        );
    }
}
