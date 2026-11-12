use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use jellyflow_core::{
    CanvasPoint, CanvasRect, CanvasSize, GraphBuilder, GraphId, Node, NodeId, NodeKindKey,
};
use jellyflow_open_gpui::authoring::OpenGpuiNodeBinding;
use jellyflow_open_gpui::host::{
    OpenGpuiExternalGraphCompletionPort, OpenGpuiExternalGraphHandler, OpenGpuiSceneHost,
};
use jellyflow_open_gpui::registry::{
    OpenGpuiNodeAdapterPresentation, OpenGpuiNodeRegistry, OpenGpuiNodeRendererDescriptor,
};
use jellyflow_runtime::graph::{
    ExternalGraphDocument, ExternalGraphFacts, GraphRuntimePolicy, RuntimePatch,
};
use jellyflow_runtime::interaction::{
    CanvasInteractionPhase, ExternalGraphRequest, GraphMutationIntent, InteractionTerminalReason,
};
use jellyflow_runtime::schema::{NodeCatalog, NodeKindSpec};
use jellyflow_runtime::view::{RendererStamp, ViewSessionOptions, WeakViewSession};
use open_gpui::{
    AppContext, AsyncApp, Context, Entity, FocusHandle, InteractiveElement, KeyUpEvent, Keystroke,
    ParentElement, Render, Styled, TestAppContext, VisualTestContext, WeakEntity, Window, div, px,
};

const KIND: &str = "test.external-command";
const RENDERER: &str = "test.native.external-command";

#[derive(Debug)]
pub struct OwnerBasis {
    pub revision: u64,
}

pub struct Facts {
    nodes: BTreeMap<NodeId, Node>,
    basis: Arc<OwnerBasis>,
}

impl Facts {
    fn new() -> Self {
        Self {
            nodes: [first_node(), second_node()]
                .into_iter()
                .enumerate()
                .map(|(index, node)| {
                    (
                        node,
                        Node {
                            kind: NodeKindKey::new(KIND),
                            kind_version: 1,
                            pos: CanvasPoint {
                                x: 20.0 + index as f32 * 180.0,
                                y: 30.0,
                            },
                            origin: None,
                            selectable: None,
                            draggable: None,
                            connectable: None,
                            deletable: None,
                            parent: None,
                            extent: None,
                            expand_parent: None,
                            size: Some(CanvasSize {
                                width: 140.0,
                                height: 100.0,
                            }),
                            hidden: false,
                            collapsed: false,
                            ports: Vec::new(),
                            data: serde_json::json!({ "label": format!("External {index}") }),
                        },
                    )
                })
                .collect(),
            basis: Arc::new(OwnerBasis { revision: 0 }),
        }
    }

    pub fn observation(&self) -> ExternalGraphFacts {
        let mut builder = GraphBuilder::new(GraphId::from_u128(0xe001));
        for (node, model) in &self.nodes {
            builder.insert_node(*node, model.clone());
        }
        ExternalGraphFacts::new(
            Arc::new(builder.build().expect("valid externally authored graph")),
            self.nodes
                .keys()
                .enumerate()
                .map(|(index, node)| (*node, index as u64 + 1)),
            [],
            [],
        )
        .expect("complete external node incarnations")
        .with_owner_basis(Arc::clone(&self.basis))
    }

    pub fn apply_move(&mut self, request: &ExternalGraphRequest) {
        let GraphMutationIntent::MoveNodes(edits) = request.intent() else {
            panic!("native direction key must produce a typed node move");
        };
        assert_eq!(edits.len(), 1);
        for edit in edits {
            let model = self
                .nodes
                .get_mut(&edit.node())
                .expect("authored moved node");
            if let Some(position) = edit.position() {
                model.pos = position;
            }
            if let Some(size) = edit.size() {
                model.size = size;
            }
        }
        self.next_basis();
    }

    pub fn move_second_node(&mut self, position: CanvasPoint) {
        self.nodes
            .get_mut(&second_node())
            .expect("second authored node")
            .pos = position;
        self.next_basis();
    }

    fn next_basis(&mut self) {
        self.basis = Arc::new(OwnerBasis {
            revision: self.basis.revision + 1,
        });
    }
}

pub struct Delivery {
    pub view_index: usize,
    pub request: ExternalGraphRequest,
    pub port: OpenGpuiExternalGraphCompletionPort,
}

pub struct MountedView {
    pub host: Entity<OpenGpuiSceneHost>,
    pub view: WeakViewSession,
    pub focus: FocusHandle,
}

pub struct Fixture {
    pub views: Vec<MountedView>,
    pub document: ExternalGraphDocument,
    pub facts: Facts,
    pub deliveries: Rc<RefCell<VecDeque<Delivery>>>,
    pub delivery_count: Rc<Cell<usize>>,
    pub host_reentries: Rc<Cell<usize>>,
    pub renders: Rc<Cell<usize>>,
    pub provider: Rc<RefCell<Option<OpenGpuiExternalGraphHandler>>>,
}

struct ExternalNode {
    binding: Entity<OpenGpuiNodeBinding>,
    view_index: usize,
    renders: Rc<Cell<usize>>,
}

impl Render for ExternalNode {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl open_gpui::IntoElement {
        self.renders.set(self.renders.get() + 1);
        let handle = self.binding.read(cx).drag_handle();
        let selector = drag_selector(self.view_index, handle.instance().node());
        handle.wrap(div().size_full().debug_selector(move || selector.clone()))
    }
}

struct ExternalScene {
    hosts: Vec<Entity<OpenGpuiSceneHost>>,
    renders: Rc<Cell<usize>>,
}

impl Render for ExternalScene {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl open_gpui::IntoElement {
        self.renders.set(self.renders.get() + 1);
        div()
            .size_full()
            .flex()
            .children(self.hosts.iter().map(|host| {
                div()
                    .w(px(400.0))
                    .h(px(500.0))
                    .flex_shrink_0()
                    .child(host.clone())
            }))
    }
}

impl Fixture {
    pub fn mount(cx: &mut TestAppContext) -> (Self, &mut VisualTestContext) {
        let facts = Facts::new();
        let document = ExternalGraphDocument::new(
            catalog(),
            GraphRuntimePolicy::default(),
            facts.observation(),
        )
        .expect("external document");
        let views = (0..2)
            .map(|_| {
                document
                    .attach_view(ViewSessionOptions::default())
                    .expect("independent external View")
            })
            .collect::<Vec<_>>();
        let captured = Rc::new(RefCell::new(Vec::new()));
        let deliveries = Rc::new(RefCell::new(VecDeque::new()));
        let delivery_count = Rc::new(Cell::new(0));
        let host_reentries = Rc::new(Cell::new(0));
        let renders = Rc::new(Cell::new(0));
        let provider = Rc::new(RefCell::new(None));
        let scene_captured = Rc::clone(&captured);
        let scene_deliveries = Rc::clone(&deliveries);
        let scene_delivery_count = Rc::clone(&delivery_count);
        let scene_host_reentries = Rc::clone(&host_reentries);
        let scene_renders = Rc::clone(&renders);
        let scene_provider = Rc::clone(&provider);
        let app = cx.to_async();

        let (_, cx) = cx.add_window_view(move |_, cx| {
            let mut hosts = Vec::new();
            for (view_index, view) in views.into_iter().enumerate() {
                let weak_view = view.downgrade();
                let focus = cx.focus_handle().tab_stop(true);
                let host_slot = Rc::new(RefCell::new(None));
                let handler = handler(
                    view_index,
                    weak_view.clone(),
                    Rc::clone(&host_slot),
                    app.clone(),
                    Rc::clone(&scene_deliveries),
                    Rc::clone(&scene_delivery_count),
                    Rc::clone(&scene_host_reentries),
                    Rc::clone(&scene_provider),
                );
                let registry = registry(Rc::clone(&scene_renders), view_index);
                let host = cx.new(|_| {
                    OpenGpuiSceneHost::new(view, registry, viewport())
                        .expect("native external scene host")
                        .with_graph_focus_handle(focus.clone())
                        .with_external_graph_handler(handler)
                });
                *host_slot.borrow_mut() = Some(host.downgrade());
                scene_captured.borrow_mut().push(MountedView {
                    host: host.clone(),
                    view: weak_view,
                    focus,
                });
                hosts.push(host);
            }
            ExternalScene {
                hosts,
                renders: scene_renders,
            }
        });
        let fixture = Self {
            views: std::mem::take(&mut *captured.borrow_mut()),
            document,
            facts,
            deliveries,
            delivery_count,
            host_reentries,
            renders,
            provider,
        };
        settle(cx);
        for view in &fixture.views {
            assert_measured(&view.view);
        }
        assert_eq!(fixture.delivery_count.get(), 0);
        (fixture, cx)
    }

    pub fn nudge(&self, view_index: usize, key: &str, cx: &mut VisualTestContext) {
        let mounted = &self.views[view_index];
        let node = [first_node(), second_node()][view_index];
        nudge_view(mounted, node, key, cx);
    }

    pub fn take_delivery(&self, view_index: usize) -> Delivery {
        let delivery = self
            .deliveries
            .borrow_mut()
            .pop_front()
            .expect("one original request reached the application queue");
        assert_eq!(delivery.view_index, view_index);
        assert_eq!(self.host_reentries.get(), self.delivery_count.get());
        delivery
    }

    pub fn publish(&self) -> RuntimePatch {
        self.document
            .publish(
                self.document
                    .snapshot()
                    .expect("publication predecessor")
                    .version(),
                self.facts.observation(),
            )
            .expect("owner publishes its immutable authored facts")
    }

    pub fn assert_pending(&self, view_index: usize, cx: &mut VisualTestContext) {
        cx.read_entity(&self.views[view_index].host, |host, _| {
            assert_eq!(
                host.interaction_presentation().phase(),
                CanvasInteractionPhase::Committing
            );
            assert!(host.resource_snapshot().interaction_submission_pending());
        });
    }

    pub fn assert_terminal(
        &self,
        view_index: usize,
        terminal: InteractionTerminalReason,
        cx: &mut VisualTestContext,
    ) {
        cx.read_entity(&self.views[view_index].host, |host, _| {
            assert_eq!(
                host.interaction_presentation().phase(),
                CanvasInteractionPhase::Idle
            );
            assert_eq!(host.interaction_presentation().terminal(), Some(terminal));
            assert!(!host.resource_snapshot().interaction_submission_pending());
        });
    }

    /// Checks immediate interaction quiescence and idle after the real-clock VRR input tail.
    ///
    /// The pinned platform retains high-rate input for one second using `Instant`; advancing
    /// the test dispatcher only makes its timers ready and cannot expire that platform state.
    pub fn assert_parked(&self, cx: &mut VisualTestContext) {
        for mounted in &self.views {
            cx.read_entity(&mounted.host, |host, _| {
                let resources = host.resource_snapshot();
                assert!(!resources.interaction_tick_scheduled());
                assert!(!resources.interaction_tick_frame_requested());
                assert!(!resources.interaction_native_tick_wake_active());
            });
        }
        std::thread::sleep(Duration::from_millis(1_100));
        cx.run_until_parked();
        for _ in 0..8 {
            if !cx.simulate_scheduled_frame() {
                break;
            }
            cx.run_until_parked();
        }
        assert!(
            !cx.frame_scheduled(),
            "a pending domain result must not request redraws: {:?}",
            self.views
                .iter()
                .map(|mounted| cx.read_entity(&mounted.host, |host, _| (
                    host.interaction_presentation().phase(),
                    host.resource_snapshot(),
                    host.last_diagnostic()
                        .map(|diagnostic| diagnostic.message().to_owned()),
                )))
                .collect::<Vec<_>>()
        );
        let renders = self.renders.get();
        let deliveries = self.delivery_count.get();
        cx.executor().advance_clock(Duration::from_millis(250));
        cx.run_until_parked();
        cx.run_until_parked();
        assert_eq!(
            self.renders.get(),
            renders,
            "waiting must not rerender node views"
        );
        assert_eq!(
            self.delivery_count.get(),
            deliveries,
            "waiting must not redeliver requests"
        );
        assert!(!cx.frame_scheduled());
        for mounted in &self.views {
            cx.read_entity(&mounted.host, |host, _| {
                let resources = host.resource_snapshot();
                assert!(!resources.interaction_tick_scheduled());
                assert!(!resources.interaction_tick_frame_requested());
                assert!(!resources.interaction_native_tick_wake_active());
            });
        }
    }
}

fn handler(
    view_index: usize,
    view: WeakViewSession,
    host: Rc<RefCell<Option<WeakEntity<OpenGpuiSceneHost>>>>,
    app: AsyncApp,
    deliveries: Rc<RefCell<VecDeque<Delivery>>>,
    delivery_count: Rc<Cell<usize>>,
    host_reentries: Rc<Cell<usize>>,
    provider: Rc<RefCell<Option<OpenGpuiExternalGraphHandler>>>,
) -> OpenGpuiExternalGraphHandler {
    let app = RefCell::new(app);
    Rc::new(move |request, port| {
        assert_measured(&view);
        let other_node = [second_node(), first_node()][view_index];
        let geometry = view
            .geometry_snapshot()
            .expect("accepted callback geometry");
        assert_eq!(
            geometry
                .node(other_node)
                .expect("other node was measured before delivery")
                .bounds()
                .origin,
            request
                .snapshot()
                .graph()
                .node(&other_node)
                .expect("other authored node")
                .pos
        );
        let weak_host = host.borrow().clone().expect("mounted callback Host");
        weak_host
            .update(&mut *app.borrow_mut(), |host, _| {
                assert_eq!(
                    host.interaction_presentation().phase(),
                    CanvasInteractionPhase::Committing
                );
                assert!(host.resource_snapshot().interaction_submission_pending());
            })
            .expect("application callback can reenter its original Host after layout feedback");
        host_reentries.set(host_reentries.get() + 1);
        delivery_count.set(delivery_count.get() + 1);
        let provider = provider.borrow().clone();
        if let Some(provider) = provider {
            provider(request, port);
        } else {
            deliveries.borrow_mut().push_back(Delivery {
                view_index,
                request,
                port,
            });
        }
    })
}

pub fn nudge_view(mounted: &MountedView, node: NodeId, key: &str, cx: &mut VisualTestContext) {
    let snapshot = mounted.view.graph_snapshot().expect("selection source");
    mounted
        .view
        .set_selection(
            vec![
                snapshot
                    .node_lifetime_key(node)
                    .expect("selected node lifetime"),
            ],
            Vec::new(),
            Vec::new(),
        )
        .expect("select only in the originating View");
    cx.update(|window, cx| window.focus(&mounted.focus, cx));
    cx.simulate_keystrokes(key);
    let os = cx.read(|cx| cx.platform_info().os);
    cx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse_with_os(key, os)
            .expect("native direction keystroke")
            .with_simulated_ime(),
    });
    settle(cx);
}

pub fn drag_selector(view_index: usize, node: NodeId) -> String {
    format!("external-command-drag-{view_index}-{node:?}")
}

pub fn first_node() -> NodeId {
    NodeId::from_u128(0xe101)
}

pub fn second_node() -> NodeId {
    NodeId::from_u128(0xe102)
}

pub fn assert_measured(view: &WeakViewSession) {
    let geometry = view.geometry_snapshot().expect("native accepted layout");
    assert!(geometry.layout_revision() > 0);
    let snapshot = view.graph_snapshot().expect("live external source");
    for node in [first_node(), second_node()] {
        let measured = geometry
            .node(node)
            .expect("native node layout was submitted");
        assert!(measured.is_fresh());
        assert_eq!(Some(measured.lifetime()), snapshot.node_lifetime_key(node));
        assert!(measured.bounds().is_positive_finite());
    }
}

pub fn settle(cx: &mut VisualTestContext) {
    for _ in 0..4 {
        cx.update(|window, _| {
            if !window.is_window_active() {
                let _ = window.activate_window();
            }
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
    }
}

fn registry(renders: Rc<Cell<usize>>, view_index: usize) -> OpenGpuiNodeRegistry {
    let mut builder = OpenGpuiNodeRegistry::builder();
    builder
        .register(OpenGpuiNodeRendererDescriptor::new(
            KIND,
            1,
            RendererStamp::new(RENDERER, 1),
            OpenGpuiNodeAdapterPresentation::new("External command node"),
            move |binding, _, cx| {
                Ok(cx.new(|_| ExternalNode {
                    binding,
                    view_index,
                    renders: Rc::clone(&renders),
                }))
            },
        ))
        .expect("register native external nodes");
    builder.seal(&catalog()).expect("sealed native registry")
}

fn catalog() -> NodeCatalog {
    let mut catalog = NodeCatalog::new();
    catalog
        .register(NodeKindSpec::builder(KIND).build())
        .expect("external authored node kind");
    catalog
}

fn viewport() -> CanvasRect {
    CanvasRect {
        origin: CanvasPoint::default(),
        size: CanvasSize {
            width: 400.0,
            height: 500.0,
        },
    }
}
