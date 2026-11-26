use jellyflow::{CanvasPoint, CanvasSize, PortDirection, ViewPoint, WireDrop};
use jellyflow_layout::{LayoutDirection, LayoutOptions, layout_dag};
use jellyflow_open_gpui::{
    CanvasControlsConfig, GraphCanvas, GraphTheme, InputPreset, MiniMapConfig, ThemeProvider,
};
use open_gpui::{
    App, AppContext, Bounds, Context, Entity, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, ParentElement, Render, Styled, WeakEntity, Window, WindowBounds, WindowOptions,
    div, px, size,
};
use open_gpui_ui_components::prelude::{Sizable, Size};
use open_gpui_ui_components::theme::{ThemeResolver, set_app_theme_mode};
use open_gpui_ui_components::{Activation, Button, ButtonVariant, ThemeMode};

use crate::nodes::{
    ShowcaseRegistry, ShowcaseStore, build_registry, edge_style_for_signal,
    instantiate_showcase_node, shader_demo_store, workflow_demo_store,
};

fn on_btn<T: 'static>(
    weak: WeakEntity<T>,
    f: impl Fn(&mut T, &mut Context<T>) + 'static,
) -> impl Fn(Activation, &mut Window, &mut App) + 'static {
    move |_, _, cx| {
        if let Some(entity) = weak.upgrade() {
            entity.update(cx, |this, cx| f(this, cx));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoMode {
    Shader,
    Workflow,
}

impl DemoMode {
    pub fn parse<I, S>(args: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut mode = Self::Shader;
        for arg in args {
            match arg.as_ref() {
                "--workflow" => mode = Self::Workflow,
                unknown => return Err(format!("unknown argument: {unknown}")),
            }
        }
        Ok(mode)
    }
}

/// Complete interactive showcase shell: toolbar + strongly typed canvas + dropped-wire quick-spawn.
pub struct ShowcaseApp {
    mode: DemoMode,
    dark_mode: bool,
    snap_to_grid: bool,
    spawn_counter: usize,
    registry: ShowcaseRegistry,
    store: Entity<ShowcaseStore>,
    canvas: Entity<GraphCanvas<ShowcaseStore>>,
    wire_drop: Option<WireDrop>,
}

impl ShowcaseApp {
    #[must_use]
    pub fn new(mode: DemoMode, cx: &mut Context<Self>) -> Self {
        let registry = build_registry();
        let store = cx.new(|_| match mode {
            DemoMode::Shader => shader_demo_store(&registry),
            DemoMode::Workflow => workflow_demo_store(&registry),
        });
        let canvas = Self::build_canvas(mode, store.clone(), registry.clone(), cx);
        Self {
            mode,
            dark_mode: true,
            snap_to_grid: false,
            spawn_counter: 0,
            registry,
            store,
            canvas,
            wire_drop: None,
        }
    }

    #[must_use]
    pub fn canvas(&self) -> &Entity<GraphCanvas<ShowcaseStore>> {
        &self.canvas
    }

    #[must_use]
    pub fn store(&self) -> &Entity<ShowcaseStore> {
        &self.store
    }

    pub fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.dark_mode = !self.dark_mode;
        let mode = if self.dark_mode {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        let _ = set_app_theme_mode(cx, mode);
        cx.notify();
    }

    pub fn toggle_grid_snap(&mut self, cx: &mut Context<Self>) {
        self.snap_to_grid = !self.snap_to_grid;
        let grid = self.snap_to_grid.then_some(CanvasSize::new(24.0, 24.0));
        self.canvas.update(cx, |canvas, cx| {
            canvas.set_grid_snap(grid, cx);
        });
        cx.notify();
    }

    fn build_canvas(
        mode: DemoMode,
        store: Entity<ShowcaseStore>,
        registry: ShowcaseRegistry,
        cx: &mut Context<Self>,
    ) -> Entity<GraphCanvas<ShowcaseStore>> {
        let weak_app = cx.weak_entity();
        let preset = match mode {
            DemoMode::Shader => InputPreset::Blueprint,
            DemoMode::Workflow => InputPreset::Dify,
        };
        cx.new(|cx| {
            GraphCanvas::new(store, registry, cx)
                .with_theme_provider(ThemeProvider::ui_components())
                .with_input_preset(preset)
                .with_fit_on_first_frame(true)
                .with_minimap(MiniMapConfig::default())
                .with_controls(CanvasControlsConfig::default())
                .with_edge_style_resolver(edge_style_for_signal)
                .with_on_wire_drop(move |drop, _, cx| {
                    if let Some(app) = weak_app.upgrade() {
                        app.update(cx, |this, cx| {
                            this.wire_drop = Some(drop);
                            cx.notify();
                        });
                    }
                })
        })
    }

    fn switch_mode(&mut self, mode: DemoMode, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.wire_drop = None;
        self.spawn_counter = 0;
        let next_store = match mode {
            DemoMode::Shader => shader_demo_store(&self.registry),
            DemoMode::Workflow => workflow_demo_store(&self.registry),
        };
        self.store = cx.new(|_| next_store);
        self.canvas = Self::build_canvas(mode, self.store.clone(), self.registry.clone(), cx);
        if self.snap_to_grid {
            self.canvas.update(cx, |canvas, cx| {
                canvas.set_grid_snap(Some(CanvasSize::new(24.0, 24.0)), cx);
            });
        }
        cx.notify();
    }

    fn spawn_centered_node(&mut self, cx: &mut Context<Self>) {
        let kind = match self.mode {
            DemoMode::Shader => "shader.multiply",
            DemoMode::Workflow => "workflow.llm",
        };
        let vp = self.canvas.read(cx).viewport();
        let offset = (self.spawn_counter % 8) as f32 * 28.0;
        self.spawn_counter += 1;
        let center_view = ViewPoint::new(420.0 + offset, 260.0 + offset);
        let pos = vp
            .canvas_point_at_screen(center_view)
            .unwrap_or(CanvasPoint::new(260.0 + offset, 260.0 + offset));
        if let Some((node, ports)) = instantiate_showcase_node(&self.registry, kind, pos) {
            self.store.update(cx, |s, cx| {
                let _ = s.add_node_with_ports(node, ports);
                cx.notify();
            });
        }
    }

    fn duplicate_selected(&mut self, cx: &mut Context<Self>) {
        self.canvas.update(cx, |canvas, cx| {
            canvas.duplicate_selection(cx);
        });
    }

    fn spawn_from_wire(&mut self, kind: &str, cx: &mut Context<Self>) {
        let Some(drop) = self.wire_drop.take() else {
            return;
        };
        let Some((node, ports)) = instantiate_showcase_node(&self.registry, kind, drop.canvas_pos)
        else {
            return;
        };
        let compatible_port = ports
            .iter()
            .find(|p| p.direction != drop.from_direction)
            .map(|p| p.id);

        // Single atomic transaction -> 1 undo step removes both node and wire!
        self.store.update(cx, |store, cx| {
            let _ = store.transaction(|tx| {
                tx.add_node_with_ports(node, ports)?;
                if let Some(target_port) = compatible_port {
                    let _ = tx.connect(drop.from_port, target_port);
                }
                Ok(())
            });
            cx.notify();
        });
        cx.notify();
    }

    fn run_auto_layout(&mut self, cx: &mut Context<Self>) {
        let measured = self.canvas.read(cx).measured_node_sizes();
        let options = LayoutOptions::default()
            .with_direction(LayoutDirection::LeftToRight)
            .with_node_sizes(measured);
        let result = layout_dag(self.store.read(cx), &options);
        if let Ok(layout_result) = result {
            let change = layout_result.into_move_change();
            self.canvas.update(cx, |canvas, cx| {
                canvas.apply_changes(&[change], cx);
                canvas.fit_view(false, cx);
            });
        }
    }
}

impl Render for ShowcaseApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let snap = ThemeResolver::current_snapshot(window, cx);
        let graph_theme = GraphTheme::from_ui_theme(&snap);
        let bar_bg = graph_theme.node_header_bg;
        let border = graph_theme.node_border;
        let weak = cx.weak_entity();

        let toolbar = div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(12.0))
            .py(px(8.0))
            .bg(bar_bg)
            .border_b_1()
            .border_color(border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        Button::new("mode-shader", "Shader Graph")
                            .variant(if self.mode == DemoMode::Shader {
                                ButtonVariant::Default
                            } else {
                                ButtonVariant::Ghost
                            })
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, cx| {
                                this.switch_mode(DemoMode::Shader, cx);
                            })),
                    )
                    .child(
                        Button::new("mode-workflow", "Workflow")
                            .variant(if self.mode == DemoMode::Workflow {
                                ButtonVariant::Default
                            } else {
                                ButtonVariant::Ghost
                            })
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, cx| {
                                this.switch_mode(DemoMode::Workflow, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        Button::new("add-node", "+ Node")
                            .variant(ButtonVariant::Outline)
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, cx| {
                                this.spawn_centered_node(cx);
                            })),
                    )
                    .child(
                        Button::new("duplicate-node", "Duplicate")
                            .variant(ButtonVariant::Ghost)
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, cx| {
                                this.duplicate_selected(cx);
                            })),
                    )
                    .child(
                        Button::new("auto-layout", "Auto Layout")
                            .variant(ButtonVariant::Outline)
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, cx| {
                                this.run_auto_layout(cx);
                            })),
                    )
                    .child(
                        Button::new("fit-view", "Fit View")
                            .variant(ButtonVariant::Ghost)
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, cx| {
                                this.canvas.update(cx, |c, cx| {
                                    c.fit_view(false, cx);
                                });
                            })),
                    )
                    .child(
                        Button::new("undo", "Undo")
                            .variant(ButtonVariant::Ghost)
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, cx| {
                                this.canvas.update(cx, |c, cx| {
                                    c.undo(cx);
                                });
                            })),
                    )
                    .child(
                        Button::new("redo", "Redo")
                            .variant(ButtonVariant::Ghost)
                            .with_size(Size::Small)
                            .on_activate(on_btn(weak.clone(), |this, cx| {
                                this.canvas.update(cx, |c, cx| {
                                    c.redo(cx);
                                });
                            })),
                    )
                    .child(
                        Button::new(
                            "snap-toggle",
                            if self.snap_to_grid {
                                "Snap: 24px"
                            } else {
                                "Snap: Off"
                            },
                        )
                        .variant(if self.snap_to_grid {
                            ButtonVariant::Outline
                        } else {
                            ButtonVariant::Ghost
                        })
                        .with_size(Size::Small)
                        .on_activate(on_btn(weak.clone(), |this, cx| {
                            this.toggle_grid_snap(cx);
                        })),
                    )
                    .child(
                        Button::new(
                            "theme-toggle",
                            if self.dark_mode { "Light" } else { "Dark" },
                        )
                        .variant(ButtonVariant::Ghost)
                        .with_size(Size::Small)
                        .on_activate(on_btn(weak.clone(), |this, cx| {
                            this.toggle_theme(cx);
                        })),
                    ),
            );

        let mut canvas_area = div()
            .relative()
            .flex_1()
            .size_full()
            .child(self.canvas.clone());

        if let Some(drop) = self.wire_drop {
            let prefix = match self.mode {
                DemoMode::Shader => "shader.",
                DemoMode::Workflow => "workflow.",
            };
            let candidates: Vec<(String, String)> = self
                .registry
                .defs()
                .filter(|d| {
                    d.kind.starts_with(prefix)
                        && d.ports.iter().any(|p| p.direction != drop.from_direction)
                })
                .map(|d| (d.kind.clone(), d.title.clone()))
                .collect();

            let win_size = window.viewport_size();
            let max_left = (win_size.width.as_f32() - 210.0).max(12.0);
            let max_top = (win_size.height.as_f32() - 240.0).max(12.0);
            let left = drop.view_pos.x.clamp(12.0, max_left);
            let top = drop.view_pos.y.clamp(12.0, max_top);

            let dismiss_weak = weak.clone();
            let mut menu = div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(196.0))
                .p(px(8.0))
                .rounded(px(8.0))
                .bg(bar_bg)
                .border_1()
                .border_color(border)
                .occlude()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .child(div().text_xs().text_color(graph_theme.node_muted).child(
                    match drop.from_direction {
                        PortDirection::Out => "Connect to new node:",
                        PortDirection::In => "Create source node:",
                    },
                ));

            for (idx, (kind, title)) in candidates.into_iter().enumerate() {
                let spawn_kind = kind.clone();
                menu = menu.child(
                    Button::new(("spawn", idx), title)
                        .variant(ButtonVariant::Ghost)
                        .with_size(Size::Small)
                        .on_activate(on_btn(weak.clone(), move |this, cx| {
                            this.spawn_from_wire(&spawn_kind, cx);
                        })),
                );
            }
            menu = menu.child(
                Button::new("cancel-spawn", "Cancel")
                    .variant(ButtonVariant::Ghost)
                    .with_size(Size::XSmall)
                    .on_activate(on_btn(weak, |this, cx| {
                        this.wire_drop = None;
                        cx.notify();
                    })),
            );

            // Transparent click-outside backdrop so clicking anywhere dismisses the popup.
            let backdrop = div()
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    if let Some(app) = dismiss_weak.upgrade() {
                        app.update(cx, |this, cx| {
                            this.wire_drop = None;
                            cx.notify();
                        });
                    }
                })
                .child(menu);

            canvas_area = canvas_area.child(backdrop);
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" && this.wire_drop.is_some() {
                    this.wire_drop = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(toolbar)
            .child(canvas_area)
    }
}

pub fn open_showcase_window(
    cx: &mut App,
    mode: DemoMode,
    window_size: (f32, f32),
) -> Result<open_gpui::WindowHandle<ShowcaseApp>, String> {
    set_app_theme_mode(cx, ThemeMode::Dark).map_err(|e| format!("theme init failed: {e:?}"))?;
    let bounds = Bounds::centered(None, size(px(window_size.0), px(window_size.1)), cx);
    let handle = cx
        .open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |_window, cx| cx.new(|cx| ShowcaseApp::new(mode, cx)),
        )
        .map_err(|e| format!("window open failed: {e:?}"))?;
    cx.activate(true);
    Ok(handle)
}
