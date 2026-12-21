//! Exercise the Study contract through the same input path used by the native and web hosts.
use egui::{Event, Modifiers, PointerButton, Pos2, RawInput};
use jellyflow::{ChangeBatch, GraphSource, ToolMode};
use jellyflow_mindmap::apply_mindmap_command;

use super::*;

impl StudyScene {
    pub(crate) fn apply_test_excerpt(&mut self, intent: DropIntent) {
        let request = DropRequest::new(
            DropPreview::new(intent, None, None),
            vec![],
            vec![],
            CanvasPoint::default(),
            CanvasPoint::default(),
            Some(EXCERPT.into()),
            ChangeBatch::default(),
        );
        let note_size = self.note_size();
        let outcome = commit_drop(
            &mut self.store,
            &self.layout_mode.policy(),
            &LayoutGeometry::sizes_from_view(self.canvas.engine.view()),
            request,
            1,
            note_size,
            |_, _| note_size,
        );
        assert!(
            matches!(outcome, DropCommitOutcome::Committed { .. }),
            "{outcome:?}"
        );
    }
}

const ROOT: NodeId = NodeId::from_u64(1);
const LEFT: NodeId = NodeId::from_u64(2);
const RIGHT: NodeId = NodeId::from_u64(3);
const OTHER: NodeId = NodeId::from_u64(4);

struct Studio {
    scene: StudyScene,
    ctx: Context,
    time: f64,
}

impl Studio {
    fn new() -> Self {
        let mut graph = StudyGraph::new();
        for (id, x, y, parent, order, side) in [
            (ROOT, 400., 240., None, 0, BranchSide::Auto),
            (LEFT, 100., 240., Some(ROOT), 0, BranchSide::Left),
            (RIGHT, 740., 240., Some(ROOT), 10, BranchSide::Right),
            (OTHER, 0., 0., None, 10, BranchSide::Auto),
        ] {
            let mut card = StudyCard::excerpt(id.as_u128() as u32)
                .with_fixed_size(CanvasSize::new(140., 100.));
            card.id = id;
            card.pos = CanvasPoint::new(x, y);
            card.branch_parent = parent;
            card.branch_side = side;
            card.sibling_order = order;
            graph.add_node(card);
        }
        let mut scene = StudyScene::new(false);
        scene.store = StudyStore::new(graph);
        scene.settle_pass = 2;
        let mut studio = Self {
            scene,
            ctx: Context::default(),
            time: 0.,
        };
        studio.step(vec![]);
        studio
    }

    fn step(&mut self, events: Vec<Event>) -> FlowCanvasResponse {
        self.frame(events).0
    }

    fn frame(&mut self, events: Vec<Event>) -> (FlowCanvasResponse, egui::FullOutput) {
        self.render(events, false)
    }

    fn render(
        &mut self,
        events: Vec<Event>,
        toolbar: bool,
    ) -> (FlowCanvasResponse, egui::FullOutput) {
        let raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1050., 700.))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        self.time += 0.05;
        let mut response = None;
        let mut events = Vec::new();
        let mut changed = false;
        let mut drop_handled = false;
        let mut output = self.ctx.run_ui(raw, |ui| {
            if toolbar {
                self.scene.ui_toolbar(ui);
            }
            let mut pass = self.scene.render_canvas(&self.ctx, ui);
            // Input effects can land in a pass discarded after a document edit.
            events.append(&mut pass.events);
            changed |= pass.changed;
            drop_handled |= pass.drop_handled();
            response = Some(pass);
        });
        output.textures_delta.clear();
        let mut response = response.unwrap();
        response.events = events;
        response.changed = changed;
        response.drop_handled = drop_handled;
        (response, output)
    }

    fn click_label(&mut self, label: &str, toolbar: bool) -> egui::FullOutput {
        let output = self.render(vec![], toolbar).1;
        let at = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing button {label}"));
        self.render(vec![Event::PointerMoved(at), button(at, true)], toolbar);
        self.render(vec![button(at, false)], toolbar).1
    }

    fn draft(&mut self, title: &str) {
        self.scene.start_rename(ROOT);
        self.step(vec![]);
        *self.scene.rename.as_mut().unwrap().edit.draft_mut() = title.into();
    }

    fn press(&mut self, at: Pos2) {
        self.step(vec![Event::PointerMoved(at), button(at, true)]);
    }

    fn undo_exactly_once(&mut self, before: &StudyGraph) {
        assert!(self.scene.store.undo());
        assert_eq!(self.scene.store.graph(), before);
        assert!(!self.scene.store.can_undo());
        self.scene.canvas.engine.sync(&self.scene.store);
    }
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

mod drop;
mod editing;
mod layout;
mod navigation;
mod rename;
