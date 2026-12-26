use super::commands::{is_shader_node, node_state_actions};
use super::editing::RenameExit;
use super::layout::{comment_fit_options, solve_shoal_layout_stamped};
use super::render::{chrome_button, studio_panel};
use super::wires::WireStylePreset;
use super::{SPHERE_GRID_SIZE, ShaderDemoState, ShaderGraphWorkspace, StudioAction};
use crate::model::{
    ShaderNodeKind, ShaderStore, build_initial_shader_graph, compatible_shader_ports,
    evaluate_pbr_preview_sphere, generate_wgsl_with_diagnostics,
};
use crate::nodes::{AnimateFlowCell, build_shader_edge_style_resolver, build_shader_node_renderer};
use gpui_kit::base::input::{InputEditorStyle, InputEvent, InputState};
use gpui_kit::{
    AppContext as _, Context, Entity, Focusable as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, hsla, px,
};
use jellyflow::{
    ApplyOutcome, CanvasEngine, CanvasInput, CanvasPoint, CanvasProfile, ChangeBatch,
    DocumentStamp, EdgePathAnchor, InputContext, ModifiersState, PointerButton, PointerSample,
    ToolMode, ViewPoint, ViewSize,
};
use jellyflow_gpui_kit::{
    CanvasAppearance, CanvasTheme, FlowCanvas, MiniMapNodeStyle, edge_hover_action_renderer,
    minimap_style_resolver, selection_overlay_renderer,
};
use jellyflow_layout::{
    ContainerFitGeometry, LayoutApplyOptions, LayoutScratch, apply_stamped_layout_to_engine,
    fit_containers,
};
use std::cell::Cell;
use std::rc::Rc;

impl ShaderGraphWorkspace {
    pub fn new(demo_state: ShaderDemoState, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let seed = build_initial_shader_graph();
        let animate_flow: AnimateFlowCell =
            Rc::new(Cell::new(demo_state == ShaderDemoState::Animated));

        let initial_document = DocumentStamp::of(&seed.store);
        let initial_history_epoch = seed.store.history_epoch();
        let initial_sphere = evaluate_pbr_preview_sphere(seed.store.graph(), SPHERE_GRID_SIZE);
        let initial_codegen = generate_wgsl_with_diagnostics(seed.store.graph());

        let store = cx.new(|_| seed.store);
        let search_input = cx.new(|cx| studio_input("Title, subtitle, or socket", window, cx));
        let rename_input = cx.new(|cx| studio_input("Node title", window, cx));
        let renderer = build_shader_node_renderer(rename_input.clone());
        let edge_resolver = build_shader_edge_style_resolver(animate_flow.clone());

        let minimap_resolver = minimap_style_resolver(|src: &Entity<ShaderStore>, target, cx| {
            let Some(node) = src.read(cx).graph().nodes.get(&target.node) else {
                return MiniMapNodeStyle::default();
            };
            if target.is_container {
                let is_surface =
                    node.data.title.contains("Surface") || node.data.title.contains("Shading");
                let hue = if is_surface { 0.73 } else { 0.56 };
                MiniMapNodeStyle::default()
                    .with_fill(hsla(hue, 0.34, 0.24, 0.30))
                    .with_border(hsla(hue, 0.55, 0.48, 0.65))
            } else if let ShaderNodeKind::Reroute(ty) = node.data.kind {
                MiniMapNodeStyle::default().with_fill(ty.color())
            } else {
                let c = node.data.category().badge_color();
                MiniMapNodeStyle::default().with_fill(hsla(
                    c.h,
                    c.s,
                    c.l,
                    if target.selected { 1.0 } else { 0.85 },
                ))
            }
        });

        let workspace = cx.weak_entity();
        let selection_renderer = selection_overlay_renderer({
            let workspace = workspace.clone();
            move |src: &Entity<ShaderStore>, ctx, _, app| {
                let graph = src.read(app).graph();
                let nodes = &ctx.selected_nodes;
                let mut actions = Vec::from(node_state_actions(graph, nodes));
                if nodes.iter().filter(|id| is_shader_node(graph, id)).count() >= 2 {
                    actions.extend([
                        ("Align", StudioAction::Align),
                        ("Group", StudioAction::Group),
                    ]);
                }
                studio_panel()
                    .p(px(3.0))
                    .flex()
                    .gap(px(2.0))
                    .children(actions.into_iter().map(|(label, action)| {
                        let workspace = workspace.clone();
                        chrome_button(label, label).on_click(move |_, window, app| {
                            let _ = workspace
                                .update(app, |this, cx| this.run_action(&action, window, cx));
                        })
                    }))
            }
        });
        let wire_renderer =
            edge_hover_action_renderer(move |_: &Entity<ShaderStore>, ctx, _, _| {
                let workspace = workspace.clone();
                let action = StudioAction::InsertReroute(ctx.edge, ctx.screen_pos);
                chrome_button("wire-add-reroute", "+")
                    .w(px(22.0))
                    .h(px(22.0))
                    .px(px(0.0))
                    .rounded_full()
                    .bg(hsla(0.62, 0.25, 0.13, 1.0))
                    .border_1()
                    .border_color(hsla(0.54, 0.62, 0.54, 0.95))
                    .text_size(px(15.0))
                    .on_click(move |_, window, app| {
                        let _ =
                            workspace.update(app, |this, cx| this.run_action(&action, window, cx));
                    })
            });

        let mut profile = CanvasProfile::shader_graph();
        profile.bindings.context_menu = true;
        profile.scene.compact_zoom = Some(0.48);
        profile.scene.overview_zoom = Some(0.24);
        profile.scene.minimap.size = ViewSize::new(196.0, 132.0);
        profile.scene.minimap.insets = jellyflow::ViewInsets::all(16.);
        let appearance = CanvasAppearance::default()
            .with_comfortable_hit_targets()
            .with_lock_simplified_lod_size(true)
            .with_theme(
                CanvasTheme::dark()
                    .with_background(hsla(0.62, 0.24, 0.085, 1.0))
                    .with_grid(hsla(0.62, 0.18, 0.24, 0.45)),
            )
            .with_minimap_style(CanvasTheme::floating_minimap_dark())
            .with_background(jellyflow_gpui_kit::CanvasBackground::dots(24., 1.))
            .with_edge_emphasis(jellyflow::EdgeEmphasisMode::Custom(
                jellyflow::EdgeEmphasisScale {
                    selected: 2.8 / 2.3,
                    hovered: 2.6 / 2.3,
                    ..Default::default()
                },
            ))
            .with_edge_width(2.3);
        let canvas = cx.new(|cx| {
            FlowCanvas::new("shader-graph-canvas", store.clone(), renderer, cx)
                .with_profile(profile)
                .with_appearance(appearance)
                .with_edge_style_resolver(edge_resolver)
                .with_edge_splice_resolver(compatible_shader_ports)
                .with_minimap_style_resolver(minimap_resolver)
                .with_selection_overlay_renderer(selection_renderer)
                .with_edge_hover_action_renderer(wire_renderer)
        });

        cx.observe_in(&store, window, |this, store, window, cx| {
            if this
                .quick_add
                .as_ref()
                .is_some_and(|menu| !menu.origin_exists(store.read(cx)))
            {
                this.dismiss_quick_add(window, cx);
            }
            this.reconcile_document(cx);
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&canvas, window, Self::on_canvas_event)
            .detach();
        cx.subscribe_in(&search_input, window, Self::on_search_input)
            .detach();
        cx.subscribe_in(
            &rename_input,
            window,
            |this, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } if !this.rename_input.read(cx).is_composing() => {
                    this.finish_rename(RenameExit::Commit, window, cx);
                }
                InputEvent::Blur
                    if !this
                        .rename_input
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window) =>
                {
                    this.finish_rename(RenameExit::Suspend, window, cx);
                }
                _ => {}
            },
        )
        .detach();
        window.focus(&canvas.read(cx).focus_handle(cx), cx);

        let quick_add_focus = cx.focus_handle();
        let context_menu_focus = cx.focus_handle();

        Self {
            store,
            canvas,
            animate_flow,
            wire_preset: WireStylePreset::Noodle,
            initial_preview: Some(seed.color_ramp_node),
            initial_document,
            initial_history_epoch,
            rename: None,
            layout_scratch: LayoutScratch::default(),
            last_param_step: None,
            quick_add: None,
            quick_add_focus,
            context_menu: None,
            context_menu_focus,
            search: None,
            search_input,
            rename_input,
            lineage_emphasis: false,
            status_banner: "Drag typed sockets to wire (incompatible ports dim live), double-click wires for Reroute knots, drop nodes onto wires to splice (1 Undo), or slice with Cut / Ctrl+RightDrag.".into(),
            initial_settle_pass: 0,
            demo_state,
            noise_out_port: seed.noise_out_port,
            color_ramp_node: seed.color_ramp_node,
            cut_target_edges: seed.cut_target_edges,
            synced: initial_document,
            cached_sphere: initial_sphere,
            cached_wgsl: initial_codegen.source,
            cached_has_cycle: initial_codegen.has_cycle,
            spawn_counter: 0,
        }
    }

    pub(super) fn settle_initial_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shoal = self.demo_state == ShaderDemoState::Shoal;
        let initial_document = self.initial_document;
        let initial_history_epoch = self.initial_history_epoch;
        let scratch = &mut self.layout_scratch;
        let result = self.canvas.update(cx, |canvas, canvas_cx| {
            canvas.sync_now(canvas_cx);
            let store_entity = canvas.source().clone();
            store_entity.update(canvas_cx, |store, store_cx| {
                if initial_document != DocumentStamp::of(store)
                    || initial_history_epoch != store.history_epoch()
                {
                    return None;
                }
                // Keep the exclusive borrow through both writes and cleanup. No user command
                // can enter the initially empty history until after the final notification.
                let result = {
                    let mut engine = canvas.engine_mut();
                    apply_startup_layout(store, &mut engine, scratch, shoal)
                };
                if store.revisions() != initial_document.revisions {
                    store.clear_history();
                    store_cx.notify();
                }
                Some(result)
            })
        });
        let Some(result) = result else {
            return;
        };
        if let Err(error) = result {
            self.status_banner = error;
        } else if shoal {
            self.status_banner =
                "Shoal Port-Aware Compound DAG Layout — ports ordered by measured vertical ratios."
                    .into();
        }

        // Fit viewport cleanly with generous breathing room.
        self.canvas.update(cx, |c, cx| {
            c.sync_now(cx);
            c.fit_view(46.0, None, window, cx);
            if !matches!(
                self.demo_state,
                ShaderDemoState::Default | ShaderDemoState::Shoal
            ) {
                let _ = c.select_node(Some(self.color_ramp_node), cx);
            }
        });

        match self.demo_state {
            ShaderDemoState::Default | ShaderDemoState::Shoal => {}
            ShaderDemoState::Animated => {
                self.animate_flow.set(true);
                self.status_banner =
                    "Flow Animation ON — colored marching-dash pulses stream along typed shader wires.".into();
                self.canvas.update(cx, |_, cx| cx.notify());
            }
            ShaderDemoState::Compact => {
                // Zoom cleanly into Compact LOD band (`zoom = 0.40`).
                self.canvas.update(cx, |c, cx| {
                    c.set_zoom(0.40, None, window, cx);
                });
                self.status_banner =
                    "Compact Semantic LOD (zoom 40%) — crisp color-coded shader pills with zero text clutter.".into();
            }
            ShaderDemoState::Connect => {
                // Arm a live connection wire from Simplex fBm's Float output into open canvas space
                // so compatible f32/vector-splat inputs glow while Texture2D, outputs & cycle-forming
                // inputs dim to 24%!
                self.canvas.update(cx, |c, cx| {
                    let src = self.store.read(cx);
                    let Some(anchor) = c.engine().view().port_anchor(src, self.noise_out_port)
                    else {
                        return;
                    };
                    let start_canvas = anchor.point;
                    let target_canvas =
                        CanvasPoint::new(start_canvas.x + 260.0, start_canvas.y + 270.0);
                    let viewport = c.viewport();
                    if let (Some(start), Some(target)) = (
                        viewport.screen_point_for_canvas(start_canvas),
                        viewport.screen_point_for_canvas(target_canvas),
                    ) {
                        preview_pointer_drag(c, start, [target], cx);
                    }
                });
                self.status_banner =
                    "Live Connect Mode (Float f32) — f32 & vector-splat inputs glow white; Texture2D, outputs & cycle-forming ports dim live!".into();
            }
            ShaderDemoState::Cut => {
                // Arm an active red knife-cut stroke cleanly inside the open gap between the two
                // Comment Groups (`x ≈ 776..796`) crossing the main cross-group wires!
                self.canvas.update(cx, |c, cx| {
                    c.set_tool_mode(ToolMode::Cut, cx);
                    let mut ys = Vec::new();
                    {
                        let engine = c.engine();
                        for &eid in &self.cut_target_edges {
                            if let Some(route) = engine.view().edge_route(eid)
                                && let Ok(mid) = route.path.sample(EdgePathAnchor::Center)
                            {
                                ys.push(mid.point.y);
                            }
                        }
                    }
                    let (min_y, max_y) = if ys.len() >= 2 {
                        (ys[0].min(ys[1]) - 70.0, ys[0].max(ys[1]) + 70.0)
                    } else {
                        (70.0, 420.0)
                    };
                    let p0_canvas = CanvasPoint::new(774.0, min_y);
                    let p1_canvas = CanvasPoint::new(798.0, max_y);
                    let viewport = c.viewport();
                    if let (Some(start), Some(end)) = (
                        viewport.screen_point_for_canvas(p0_canvas),
                        viewport.screen_point_for_canvas(p1_canvas),
                    ) {
                        let mid = ViewPoint::new(
                            f32::midpoint(start.x, end.x) + 8.0,
                            f32::midpoint(start.y, end.y),
                        );
                        preview_pointer_drag(c, start, [mid, end], cx);
                    }
                });
                self.status_banner =
                    "Knife Cut Tool active — release to sever all red highlighted wires in 1 atomic Undo step!".into();
            }
        }
        self.reconcile_document(cx);
        cx.notify();
    }
}

fn preview_pointer_drag(
    canvas: &FlowCanvas<ShaderStore>,
    start: ViewPoint,
    path: impl IntoIterator<Item = ViewPoint>,
    cx: &mut Context<FlowCanvas<ShaderStore>>,
) {
    let viewport_size = canvas.viewport_size();
    let sample = |pos, click_count| {
        PointerSample::new(
            pos,
            PointerButton::Left,
            ModifiersState::default(),
            viewport_size,
            0.0,
            click_count,
        )
    };
    // Leave the startup demo gesture active for the first painted frame.
    canvas.source().update(cx, |source, _| {
        let mut engine = canvas.engine_mut();
        let context = InputContext::default();
        engine.dispatch(source, CanvasInput::PointerDown(sample(start, 1)), context);
        for pos in path {
            engine.dispatch(source, CanvasInput::PointerMove(sample(pos, 0)), context);
        }
    });
    cx.notify();
}

fn studio_input(
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<InputState>,
) -> InputState {
    let mut input = InputState::new(window, cx).placeholder(placeholder);
    input.set_editor_style(InputEditorStyle {
        foreground: hsla(0.60, 0.14, 0.95, 1.0),
        muted_foreground: hsla(0.60, 0.16, 0.67, 1.0),
        selection: hsla(0.53, 0.61, 0.47, 0.45),
        caret: hsla(0.53, 0.80, 0.74, 1.0),
        ..Default::default()
    });
    input
}

fn apply_startup_layout(
    store: &mut ShaderStore,
    engine: &mut CanvasEngine,
    scratch: &mut LayoutScratch,
    shoal: bool,
) -> Result<(), String> {
    engine.sync(store);
    let geometry = ContainerFitGeometry::from_view(store, engine.view());
    let fit = fit_containers(store, &geometry, &comment_fit_options());
    if !fit.is_empty() {
        if let ApplyOutcome::Rejected(error) = store.apply_change_batch(&ChangeBatch::new(fit)) {
            return Err(format!("Cannot fit containers: {error}"));
        }
        engine.sync(store);
    }
    if shoal {
        let (stamped, geometry) = solve_shoal_layout_stamped(store, engine, scratch)
            .map_err(|error| format!("Cannot compute Shoal layout: {error}"))?;
        let prepared = stamped
            .prepare_apply(
                engine,
                store,
                LayoutApplyOptions::fitted(&geometry, comment_fit_options()),
            )
            .map_err(|error| format!("Cannot prepare Shoal layout: {error}"))?;
        let report = apply_stamped_layout_to_engine(engine, store, prepared, false)
            .map_err(|error| format!("Cannot apply Shoal layout: {error}"))?;
        if let ApplyOutcome::Rejected(error) = report.apply_outcome {
            return Err(format!("Cannot apply Shoal layout: {error}"));
        }
    }
    Ok(())
}
