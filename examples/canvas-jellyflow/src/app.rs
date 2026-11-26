use jellyflow::{CanvasPoint, GraphStore, PortDirection, WireDrop};
use jellyflow_layout::{LayoutDirection, LayoutOptions, layout_dag};
use jellyflow_open_gpui::{GraphCanvas, GraphTheme, InputPreset, NodeRegistry};
use open_gpui::{
    App, AppContext, Bounds, Context, Entity, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Render, Styled, WeakEntity, Window, WindowBounds, WindowOptions, div, hsla, px,
    size,
};
use open_gpui_ui_components::prelude::{Sizable, Size};
use open_gpui_ui_components::theme::set_app_theme_mode;
use open_gpui_ui_components::{Activation, Button, ButtonVariant, ThemeMode};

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

use crate::nodes::{build_registry, shader_demo_store, workflow_demo_store};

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

/// Complete interactive showcase shell: toolbar + canvas + dropped-wire quick-spawn popup.
pub struct ShowcaseApp {
    mode: DemoMode,
    registry: NodeRegistry,
    store: Entity<GraphStore>,
    canvas: Entity<GraphCanvas>,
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
            registry,
            store,
            canvas,
            wire_drop: None,
        }
    }

    #[must_use]
    pub fn canvas(&self) -> &Entity<GraphCanvas> {
        &self.canvas
    }

    #[must_use]
    pub fn store(&self) -> &Entity<GraphStore> {
        &self.store
    }

    fn build_canvas(
        mode: DemoMode,
        store: Entity<GraphStore>,
        registry: NodeRegistry,
        cx: &mut Context<Self>,
    ) -> Entity<GraphCanvas> {
        let weak_app = cx.weak_entity();
        let preset = match mode {
            DemoMode::Shader => InputPreset::Blueprint,
            DemoMode::Workflow => InputPreset::Dify,
        };
        cx.new(|cx| {
            GraphCanvas::new(store, registry, cx)
                .with_theme(GraphTheme::dark())
                .with_input_preset(preset)
                .with_fit_on_first_frame(true)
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
        let next_store = match mode {
            DemoMode::Shader => shader_demo_store(&self.registry),
            DemoMode::Workflow => workflow_demo_store(&self.registry),
        };
        self.store = cx.new(|_| next_store);
        self.canvas = Self::build_canvas(mode, self.store.clone(), self.registry.clone(), cx);
        cx.notify();
    }

    fn spawn_from_wire(&mut self, kind: &str, cx: &mut Context<Self>) {
        let Some(drop) = self.wire_drop.take() else {
            return;
        };
        let Some(def) = self.registry.get(kind) else {
            return;
        };
        let (node, ports) = def.instantiate(drop.canvas_pos);
        let compatible_port = ports
            .iter()
            .find(|p| p.direction != drop.from_direction)
            .map(|p| p.id);

        self.store.update(cx, |store, cx| {
            store.add_node_with_ports(node, ports);
            if let Some(target_port) = compatible_port {
                let _ = store.connect(drop.from_port, target_port);
            }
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
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bar_bg = hsla(0.62, 0.16, 0.13, 1.0);
        let border = hsla(0.62, 0.12, 0.24, 1.0);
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
                                let kind = match this.mode {
                                    DemoMode::Shader => "shader.multiply",
                                    DemoMode::Workflow => "workflow.llm",
                                };
                                if let Some(def) = this.registry.get(kind) {
                                    let (node, ports) =
                                        def.instantiate(CanvasPoint::new(260.0, 260.0));
                                    this.store.update(cx, |s, cx| {
                                        s.add_node_with_ports(node, ports);
                                        cx.notify();
                                    });
                                }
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

            let mut menu = div()
                .absolute()
                .left(px(drop.view_pos.x.max(12.0)))
                .top(px(drop.view_pos.y.max(12.0)))
                .w(px(190.0))
                .p(px(8.0))
                .rounded(px(8.0))
                .bg(bar_bg)
                .border_1()
                .border_color(border)
                .flex()
                .flex_col()
                .gap(px(4.0))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .text_xs()
                        .text_color(hsla(0.60, 0.10, 0.65, 1.0))
                        .child(match drop.from_direction {
                            PortDirection::Out => "Connect to new node:",
                            PortDirection::In => "Create source node:",
                        }),
                );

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
            canvas_area = canvas_area.child(menu);
        }

        div()
            .size_full()
            .flex()
            .flex_col()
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
