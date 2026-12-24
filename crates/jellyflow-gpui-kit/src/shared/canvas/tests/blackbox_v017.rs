use crate::backend::{
    AnyWindowHandle, AppContext as _, Entity, Focusable as _, Keystroke, Modifiers, MouseButton,
    Styled as _, TestAppContext, VisualTestContext, WindowVisibility, div, hsla, point, px, size,
};
use crate::{FlowCanvas, FlowCanvasEvent, NodeViewCache, node_renderer};
use jellyflow::*;
use std::{cell::RefCell, rc::Rc, time::Duration};

struct ControlledHostDoc {
    rows: Graph,
    rev: GraphRevisions,
    copied: Option<Node>,
}

delegate_graph_source!(impl for ControlledHostDoc => |this| &this.rows;
    overrides {
        fn instance_id(&self) -> Option<u64> { Some(17) }
        fn revisions(&self) -> Option<GraphRevisions> { Some(self.rev) }
    }
);

impl ControlledHostDoc {
    fn new(rows: Graph) -> Self {
        Self {
            rows,
            rev: GraphRevisions::default(),
            copied: None,
        }
    }
}

impl GraphCommandTarget for ControlledHostDoc {
    fn copy_selection(&mut self, nodes: &[NodeId]) -> bool {
        let [id] = nodes else { return false };
        self.copied = self.rows.nodes.get(id).cloned();
        self.copied.is_some()
    }

    fn has_graph_clipboard(&self) -> bool {
        self.copied.is_some()
    }

    fn paste_clipboard(&mut self, offset: CanvasPoint) -> PasteOutcome {
        let Some(mut copy) = self.copied.clone() else {
            return PasteOutcome::Empty;
        };
        copy.pos = copy.pos + offset;
        let before = self.rev;
        let id = self.rows.add_node(copy.with_id(NodeId::new()));
        self.rev.topology += 1;
        let mut delta = GraphDelta::default();
        delta.added_nodes.push(id);
        PasteOutcome::Committed {
            receipt: ChangeReceipt::from_transition(self.document_key(), before, self.rev, delta),
            nodes: vec![id],
            edges: vec![],
        }
    }

    fn apply_change_batch(&mut self, batch: &ChangeBatch) -> ApplyOutcome {
        if let Err(error) = batch.validate(self) {
            return ApplyOutcome::Rejected(error);
        }
        panic!("Unexpected edit {:?}", batch.changes);
    }
}

struct Chinese;
impl CanvasA11yFormatter for Chinese {
    fn format(&self, element: jellyflow::CanvasA11yElement<'_>) -> String {
        use jellyflow::CanvasA11yElement::*;
        match element {
            Canvas { total_nodes, .. } => format!("画布，共{total_nodes}项"),
            MiniMap { total_nodes, .. } => format!("缩略图，共{total_nodes}项"),
            Node { .. } => "主题".into(),
            _ => jellyflow::default_a11y_label(element),
        }
    }
}

type Pane = FlowCanvas<ControlledHostDoc>;
fn mount(rows: Graph) -> (AnyWindowHandle, VisualTestContext, Entity<Pane>) {
    let mut app = TestAppContext::single();
    app.update(|cx| cx.set_reduce_motion(false));
    let source = app.new(|_| ControlledHostDoc::new(rows));
    let window = app.open_window(size(px(900.), px(640.)), move |_, cx| {
        FlowCanvas::new(
            "right",
            source,
            node_renderer(|_, ctx, _, _| {
                if ctx.item.explicit_size.is_some() {
                    return div().size_full();
                }
                let height = if ctx.item.lod == NodeLod::Full {
                    82.
                } else {
                    210.
                };
                div()
                    .w(px(165.))
                    .h(px(height))
                    .bg(hsla(0.6, 0.65, 0.48, 1.))
            }),
            cx,
        )
        .with_spatial_preset()
        .with_a11y_formatter(Chinese)
        .with_offscreen_indicator_policy(OffscreenIndicatorPolicy::standard())
    });
    let pane = window.root(&mut app).unwrap();
    let handle = window.into();
    let mut ui = VisualTestContext::from_window(handle, &app);
    ui.update(|window, cx| window.focus(&pane.read(cx).focus_handle(cx), cx));
    ui.refresh().unwrap();
    (handle, ui, pane)
}

fn card(x: f32) -> Node {
    Node::new("topic", CanvasPoint::new(x, 288.), ()).with_sizing(NodeSizing::fixed(96., 64.))
}

#[test]
fn owned_bookmarks_release_borrows_before_anchored_framing() {
    let mut rows = Graph::new();
    let root = rows.add_node(card(100.));
    let child = rows.add_node(card(520.).with_branch_parent(root, 0));
    let (_, mut ui, pane) = mount(rows);
    ui.update(|window, cx| {
        pane.update(cx, |canvas, cx| {
            let instant = Some(ViewportTransition::INSTANT);
            canvas.set_zoom(0.58, instant, window, cx);
            canvas.focus_node(root, false, instant, window, cx);
            assert_eq!(canvas.viewport().zoom, 0.58);
            canvas.save_bookmark("reading", cx);
            let borrowed = canvas.bookmark("reading").unwrap();
            assert!(canvas.try_engine_mut().is_err());
            drop(borrowed);
            let saved = canvas.bookmark_cloned("reading").unwrap();
            assert!(canvas.try_engine_mut().is_ok());
            let options = FocusOptions::default()
                .with_select(true)
                .with_viewport_anchor(ViewportAnchor::new(0.22, 0.5))
                .with_transition(instant);
            canvas.focus_node_with(child, options, window, cx);
            let center = canvas.node_screen_bounds(child, cx).unwrap().center();
            assert!((center.x.as_f32() - 198.).abs() < 1.);
            assert!((center.y.as_f32() - 320.).abs() < 1.);
            assert_eq!(canvas.viewport().zoom, 0.58);
            canvas.fit_subtree(
                root,
                Some(1),
                None,
                Some(ViewportTransition::SPRING),
                window,
                cx,
            );
            canvas.settle_animations(window, cx);
            assert!(!canvas.is_camera_active());
            assert!(canvas.select_all(cx));
            assert_eq!(canvas.selection().nodes.len(), 2);
            assert!(
                canvas
                    .export_svg(&SvgExportOptions::default(), cx)
                    .contains("<svg")
            );
            assert!(canvas.restore_bookmark(&saved, instant, window, cx));
            assert_eq!(canvas.viewport().zoom, 0.58);
        })
    });
    ui.simulate_mouse_down(
        point(px(400.), px(400.)),
        MouseButton::Middle,
        Modifiers::default(),
    );
    ui.simulate_mouse_move(
        point(px(475.), px(400.)),
        Some(MouseButton::Middle),
        Modifiers::default(),
    );
    ui.update(|window, cx| {
        pane.update(cx, |canvas, cx| {
            assert!(canvas.has_active_gesture());
            canvas.cancel_active_gesture(window, cx);
            assert!(!canvas.has_active_gesture());
        })
    });
}

#[test]
fn next_frame_latch_resumes_after_show_and_does_not_restart_disabled_motion() {
    let (_, mut ui, pane) = mount(Graph::new());
    ui.simulate_visibility_change(WindowVisibility::Hidden);
    ui.update(|window, cx| {
        pane.update(cx, |canvas, cx| {
            for zoom in [1.25, 1.5] {
                canvas.set_zoom(zoom, Some(ViewportTransition::SPRING), window, cx);
            }
            assert!(canvas.is_camera_active());
        })
    });
    ui.executor().advance_clock(Duration::from_millis(300));
    ui.simulate_visibility_change(WindowVisibility::Visible);
    ui.executor().advance_clock(Duration::from_millis(16));
    ui.update(|window, cx| {
        assert!(window.simulate_next_frame(cx) > 0);
        pane.update(cx, |canvas, cx| {
            canvas.set_host_reduce_motion(true, cx);
            assert!(canvas.host_reduce_motion() && canvas.is_motion_disabled());
            assert!(!canvas.engine().system_reduce_motion());
            assert_eq!(canvas.viewport().zoom, 1.5);
            canvas.set_zoom(1.8, Some(ViewportTransition::SPRING), window, cx);
            assert_eq!(canvas.viewport().zoom, 1.8);
            assert!(!canvas.is_camera_active());
            canvas.set_host_reduce_motion(false, cx);
            assert!(!canvas.is_motion_disabled());
        });
        window.simulate_next_frame(cx);
        assert_eq!(pane.read(cx).viewport().zoom, 1.8);
    });
}

#[test]
fn localized_minimap_and_simplified_auto_cards_keep_native_bounds() {
    let mut rows = Graph::new();
    let id = rows.add_node(card(100.).with_sizing(NodeSizing::auto()));
    let (_, mut ui, pane) = mount(rows);
    ui.simulate_accessibility_activation();
    ui.refresh().unwrap();
    ui.update(|window, cx| {
        let canvas = pane.read(cx);
        assert_eq!(canvas.accessible_summary(), "画布，共1项");
        assert_eq!(canvas.accessible_node_label(id).as_deref(), Some("主题"));
        assert_ne!(canvas.focus_handle(cx), *canvas.minimap_focus_handle());
        let tree = window.debug_a11y_tree_json().unwrap();
        assert!(
            tree.split('}')
                .any(|node| node.contains("缩略图，共1项") && node.contains("Group")),
            "{tree}"
        );
        assert!(canvas.appearance().lock_simplified_lod_size);
        assert_eq!(
            canvas.node_screen_bounds(id, cx).unwrap().size.height,
            px(82.)
        );
    });
    for lod in [NodeLod::Compact, NodeLod::Overview] {
        ui.update(|_, cx| {
            pane.update(cx, |canvas, cx| {
                canvas.set_node_lod_override(id, Some(lod), cx)
            })
        });
        ui.refresh().unwrap();
        ui.update(|window, cx| {
            assert_eq!(
                pane.read(cx)
                    .node_screen_bounds(id, cx)
                    .unwrap()
                    .size
                    .height,
                px(82.)
            );
            let quads = window.painted_quads();
            let body = quads
                .iter()
                .find(|q| q.background == hsla(0.6, 0.65, 0.48, 1.).into())
                .unwrap();
            let height = body.content_mask.bounds.size.height.as_f32() / window.scale_factor();
            assert!((height - 82.).abs() < 1.);
        });
    }
}

#[test]
fn clicking_a_pill_reveals_the_card_without_selecting_it() {
    let mut rows = Graph::new();
    let far = rows.add_node(card(1750.));
    let (_, mut ui, pane) = mount(rows);
    let clicks = Rc::new(RefCell::new(Vec::new()));
    let capture = clicks.clone();
    let pos = ui.update(|_, cx| {
        cx.subscribe(&pane, move |_, event, _| {
            if let FlowCanvasEvent::Engine(CanvasEvent::OffscreenIndicatorClicked {
                representative,
                ..
            }) = event
            {
                capture.borrow_mut().push(*representative);
            }
        })
        .detach();
        let canvas = pane.read(cx);
        let pos = point(px(877.), px(320.));
        assert_eq!(
            canvas.pick_detail(pos).unwrap().part,
            CanvasPart::OffscreenIndicator {
                representative: far
            }
        );
        pos
    });
    ui.simulate_click(pos, Modifiers::default());
    assert_eq!(*clicks.borrow(), [far]);
    ui.update(|window, cx| {
        pane.update(cx, |canvas, cx| {
            canvas.settle_animations(window, cx);
            let bounds = canvas.node_screen_bounds(far, cx).unwrap();
            assert!((bounds.center().x.as_f32() - 450.).abs() < 1.);
            assert!(canvas.selection().nodes.is_empty());
        })
    });
}

#[test]
fn document_clipboard_routes_between_panes_and_host_shortcuts_bypass_it() {
    let mut rows = Graph::new();
    let id = rows.add_node(card(120.));
    let (handle, mut ui, right) = mount(rows);
    let receipts = Rc::new(RefCell::new(Vec::new()));
    let shortcuts = Rc::new(RefCell::new(Vec::new()));
    ui.update(|window, cx| {
        let source = right.read(cx).source().clone();
        let key = source.read(cx).document_key();
        let left = cx.new(|cx| {
            FlowCanvas::new(
                "left",
                source.clone(),
                node_renderer(|_, _, _, _| div()),
                cx,
            )
        });
        let commits = receipts.clone();
        let requests = shortcuts.clone();
        cx.subscribe(&right, move |_, event, _| match event {
            FlowCanvasEvent::DocumentCommitted {
                document, receipt, ..
            } => {
                assert_eq!(*document, key);
                assert_eq!(receipt.document_key(), key);
                commits.borrow_mut().push(receipt.delta.added_nodes.clone());
            }
            FlowCanvasEvent::Engine(CanvasEvent::ShortcutRequested(key)) => {
                requests.borrow_mut().push(*key)
            }
            _ => {}
        })
        .detach();
        left.update(cx, |pane, cx| {
            pane.select_node(Some(id), cx);
            assert!(pane.copy_selection(cx));
        });
        right.update(cx, |pane, cx| {
            assert!(pane.paste_native(window, cx));
            assert_eq!(source.read(cx).node_count(), 2);
            let mut cache = NodeViewCache::new(8);
            cache.sync_document(key);
            cache.get_or_insert_with(id, || cx.new(|_| ()));
            cache.pin(id);
            cache.sync_document(key);
            assert_eq!(cache.len(), 1);
            cache.sync_document(DocumentKey::new(key.source_id(), Some(18)));
            assert!(cache.is_empty());
            let mut bindings = pane.profile().bindings;
            bindings.host_shortcut_policy = HostShortcutPolicy::EmitEvent;
            pane.set_input_bindings(bindings, cx);
        });
    });
    let key = if cfg!(target_os = "macos") {
        "cmd-v"
    } else {
        "ctrl-v"
    };
    ui.dispatch_keystroke(handle, Keystroke::parse(key).unwrap());
    ui.update(|window, cx| {
        right.update(cx, |pane, cx| {
            assert!(!pane.duplicate_selection(DEFAULT_PASTE_OFFSET, window, cx));
            let doc = pane.source().read(cx);
            assert_eq!(doc.node_count(), 2);
            let commits = receipts.borrow();
            assert_eq!(commits.len(), 1);
            assert_eq!(commits[0].len(), 1);
            assert_ne!(commits[0][0], id);
            assert!(doc.node(commits[0][0]).is_some());
        })
    });
    assert_eq!(
        *shortcuts.borrow(),
        [HostShortcut::Paste, HostShortcut::Duplicate]
    );
}
