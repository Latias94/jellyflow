//! Compile-checked integration recipes mirroring `docs/best-practices.md` Section 7A.

use egui::{Color32, Pos2, RawInput, Rect, Sense, vec2};
use jellyflow::{
    CanvasPoint, CanvasProfile, CanvasRect, CanvasSize, Edge, Graph, GraphStore, HandlePosition,
    MiniMapPlacement, Node, NodeSizing, Port, PortDirection, ViewSize, ViewportTransition,
};
use jellyflow_egui::{
    CanvasAppearance, EdgeStyle, EdgeStyleTarget, FlowCanvasCallbacks, FlowCanvasState,
    MiniMapNodeStyle, MiniMapNodeTarget, MiniMapStyle, NodeRenderContext, ime_state,
};

#[test]
fn best_practices_egui_integration_recipe_compiles_and_runs() {
    #[derive(Clone, Debug, Default)]
    struct MyCard {
        title: &'static str,
    }

    let mut graph: Graph<MyCard> = Graph::new();
    let group = graph.add_node(Node::container_frame(
        "cluster",
        CanvasRect::new(CanvasPoint::new(0.0, 0.0), CanvasSize::new(360.0, 180.0)),
        MyCard { title: "Cluster" },
    ));
    let a = graph.add_node(
        Node::new(
            "card",
            CanvasPoint::new(24.0, 48.0),
            MyCard { title: "Source" },
        )
        .with_container(group)
        .with_sizing(NodeSizing::fixed(120.0, 64.0)),
    );
    let b = graph.add_node(
        Node::new(
            "card",
            CanvasPoint::new(200.0, 48.0),
            MyCard { title: "Target" },
        )
        .with_container(group)
        .with_sizing(NodeSizing::fixed(120.0, 64.0)),
    );
    let out_port =
        graph.add_port(Port::new(a, "out", PortDirection::Out).with_side(HandlePosition::Right));
    let in_port =
        graph.add_port(Port::new(b, "in", PortDirection::In).with_side(HandlePosition::Left));
    graph.add_edge(Edge::between_ports(a, out_port, b, in_port));

    let mut store = GraphStore::new(graph);
    let profile = CanvasProfile::mindmap().with_fluid_camera();
    let appearance = CanvasAppearance::default()
        .with_comfortable_hit_targets()
        .with_minimap(MiniMapPlacement::BottomRight)
        .with_minimap_style(MiniMapStyle::floating_light());

    let mut canvas = FlowCanvasState::new(profile)
        .with_context_menu(true)
        .with_appearance(appearance);

    let ctx = egui::Context::default();
    let accent = Color32::from_rgb(56, 132, 212);
    let ports = [out_port, in_port];
    let mut saw_full_detail = false;
    let mut moved_once = false;
    let mut frame_1_passes = 0usize;
    let mut frame_1_discards = 0usize;

    for frame in 0..3 {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 520.0))),
            time: Some(f64::from(frame) * 0.016),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| {
            let ime = ime_state(ui.ctx());
            assert!(!ime.blocked);

            let mut draw_node =
                |ui: &mut egui::Ui, store: &GraphStore<MyCard>, nc: &mut NodeRenderContext<'_>| {
                    let _title = store
                        .graph()
                        .nodes
                        .get(&nc.id())
                        .map(|n| n.data.title)
                        .unwrap_or_default();
                    if !nc.item.shows_full_detail() {
                        let (rect, _) = ui.allocate_exact_size(nc.rect.size(), Sense::hover());
                        let _clipped = ui.painter().with_clip_rect(rect.shrink2(vec2(4.0, 0.0)));
                        return;
                    }
                    saw_full_detail = true;
                    let (rect, _) = ui.allocate_exact_size(nc.rect.size(), Sense::hover());
                    let button_rect = Rect::from_min_size(rect.min, vec2(20.0, 20.0));
                    let btn = ui
                        .interact(
                            button_rect,
                            ui.scope_id().with(("fold", nc.id())),
                            Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    nc.nodrag_response(&btn);
                    for pid in ports {
                        let _hovered = nc.is_port_hovered(pid);
                    }
                };

            let mut edge_style =
                |_s: &GraphStore<MyCard>, _target: EdgeStyleTarget| EdgeStyle::default();
            let mut minimap_style = |_s: &GraphStore<MyCard>, target: MiniMapNodeTarget| {
                if target.is_container {
                    MiniMapNodeStyle::default()
                        .with_fill(accent.gamma_multiply(0.18))
                        .with_border(accent.gamma_multiply(0.45))
                } else {
                    MiniMapNodeStyle::default().with_fill(accent)
                }
            };

            let mut cb = FlowCanvasCallbacks::new(&mut draw_node);
            cb.edge_style = Some(&mut edge_style);
            cb.minimap_style = Some(&mut minimap_style);
            let _response = canvas.show(ui, &mut store, &mut cb);

            if frame == 1 {
                frame_1_passes += 1;
                if !moved_once {
                    moved_once = true;
                    assert!(canvas.fit_content_avoiding_panel(
                        &store,
                        ViewSize::new(800.0, 520.0),
                        24.0,
                        Some(ViewportTransition::SPRING),
                    ));
                    assert!(canvas.engine.needs_tick());
                    // Instant document mutation after `show()` triggers same-frame discard.
                    store
                        .move_nodes([(a, CanvasPoint::new(32.0, 56.0))])
                        .unwrap();
                }
                if canvas.sync_host_mutations(ui.ctx(), &store, "Sync host canvas mutations") {
                    frame_1_discards += 1;
                }
            } else {
                canvas.sync_host_mutations(ui.ctx(), &store, "Sync host canvas mutations");
            }
        });
        out.textures_delta.clear();
    }

    assert!(saw_full_detail);
    assert_eq!(frame_1_discards, 1);
    assert_eq!(frame_1_passes, 2);
    assert!(!canvas.is_content_offscreen(&store));
}
