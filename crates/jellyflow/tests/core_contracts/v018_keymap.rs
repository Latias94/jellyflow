use jellyflow::*;

const CMD: ModifiersState = ModifiersState::new(false, false, false, true, true);
const TOGGLE: KeyBinding = KeyBinding::Action(CanvasKeyAction::ToggleCollapse);
const PASTE: KeyBinding = KeyBinding::Shortcut(HostShortcut::Paste);

fn bare(key: LogicalKey) -> KeyChord {
    KeyChord::new(key, ModifiersState::default())
}

fn sample(chord: KeyChord) -> KeySample {
    KeySample::new(chord.key, chord.modifiers)
}

fn focused() -> InputContext {
    let mut ctx = InputContext::default();
    ctx.has_keyboard_focus = true;
    ctx
}

fn branch() -> (CanvasEngine, GraphStore, NodeId) {
    let mut graph: Graph = Graph::new();
    let root = graph.add_node(Node::new("root", CanvasPoint::default(), ()));
    graph.add_node(Node::new("child", CanvasPoint::new(250., 0.), ()).with_branch_parent(root, 0));
    let store = GraphStore::new(graph);
    let mut engine =
        CanvasEngine::new(CanvasProfile::projected_mindmap().with_motion(MotionProfile::instant()));
    engine.select_node(&store, Some(root));
    (engine, store, root)
}

#[test]
fn unbind_and_clear_cover_all_bare_defaults_and_keep_modifiers_distinct() {
    use LogicalKey::*;
    let base = InputBindings::default();
    let mut map = KeymapOverrides::new();
    assert_eq!(bare(Char('F')), bare(Char('f')));
    for key in [
        Char('f'),
        Char('['),
        Char(']'),
        Zero,
        Char('0'),
        Plus,
        Char('+'),
        Minus,
        Char('-'),
        Enter,
        Delete,
    ] {
        let chord = bare(key);
        let event = sample(chord);
        assert!(base.resolve(event).is_some());
        map.unbind(chord);
        assert_eq!(
            map.entries().get(&chord),
            Some(&KeyBindingOverride::Unbound)
        );
        assert_eq!(map.resolve(base, event), None);
        map.clear(chord);
        assert_eq!(map.resolve(base, event), base.resolve(event));
    }
    map.unbind(bare(Zero));
    assert_eq!(
        map.resolve(base, KeySample::new(Zero, CMD)),
        Some(KeyBinding::Shortcut(HostShortcut::ResetZoom))
    );
    map.clear_all();
    assert_eq!(map, KeymapOverrides::default());
}

#[test]
fn rebind_fold_then_disable_profile_defaults_without_losing_the_chord() {
    let (mut engine, mut store, root) = branch();
    let dot = KeyChord::new(LogicalKey::Char('.'), CMD);
    let f = KeySample::new(LogicalKey::Char('F'), Default::default());
    let mut map = KeymapOverrides::new();
    map.unbind(bare(LogicalKey::Char('f')));
    map.bind(dot, TOGGLE);
    engine.set_keymap_overrides(map);
    assert!(
        !engine
            .dispatch(&mut store, CanvasInput::Key(f), focused())
            .consumed
    );
    assert!(!engine.view().is_collapsed(root));
    assert!(
        engine
            .dispatch(&mut store, CanvasInput::Key(sample(dot)), focused())
            .consumed
    );
    assert!(engine.view().is_collapsed(root));
    let mut host = engine
        .keymap_overrides()
        .clone()
        .with_mode(KeymapMode::HostOnly);
    host.clear(bare(f.key));
    assert_eq!(host.mode(), KeymapMode::HostOnly);
    for key in [
        f.key,
        LogicalKey::Delete,
        LogicalKey::Enter,
        LogicalKey::Space,
        LogicalKey::Escape,
    ] {
        assert_eq!(
            host.resolve(engine.profile().bindings, sample(bare(key))),
            None
        );
    }
    engine.set_keymap_overrides(host);
    assert!(
        engine
            .dispatch(&mut store, CanvasInput::Key(sample(dot)), focused())
            .consumed
    );
    assert!(!engine.view().is_collapsed(root));
    engine.keymap_overrides_mut().clear_all();
    assert_eq!(engine.keymap_overrides(), &KeymapOverrides::host_only());
}

#[test]
fn release_ends_pan_even_if_space_is_unbound_and_focus_or_modifiers_change() {
    let mut engine = CanvasEngine::default();
    let mut store = GraphStore::new(Graph::<()>::new());
    let space = bare(LogicalKey::Space);
    let down = engine.dispatch(&mut store, CanvasInput::Key(sample(space)), focused());
    assert!(down.consumed);
    assert_eq!(down.cursor, Some(CursorHint::Grab));
    engine.keymap_overrides_mut().unbind(space);
    let release = KeySample::new(LogicalKey::Space, CMD)
        .with_pressed(false)
        .with_composing(true);
    let up = engine.dispatch_with_key_resolver(
        &mut store,
        CanvasInput::Key(release),
        InputContext::default(),
        |_| panic!("release must end pan"),
    );
    assert!(up.consumed);
    assert_ne!(up.cursor, Some(CursorHint::Grab));
    assert!(
        !engine
            .dispatch(&mut store, CanvasInput::Key(sample(space)), focused())
            .consumed
    );
    assert!(
        !engine
            .dispatch_key_binding(&mut store, KeyBinding::SpacePan(false), focused())
            .consumed
    );
}

#[test]
fn semantic_dispatch_and_callback_preserve_ownership_and_precedence() {
    let (mut engine, mut store, root) = branch();
    let chord = bare(LogicalKey::Char('q'));
    let input = CanvasInput::Key(sample(chord));
    engine.set_keymap_overrides(KeymapOverrides::host_only());
    engine.keymap_overrides_mut().bind(chord, TOGGLE);
    let ctx = focused();
    assert!(
        !engine
            .dispatch_with_key_resolver(&mut store, input.clone(), ctx, |_| {
                KeyBindingOverride::Unbound
            })
            .consumed
    );
    assert!(!engine.view().is_collapsed(root));
    let mut calls = 0;
    engine.dispatch_with_key_resolver(&mut store, input.clone(), ctx, |event| {
        calls += 1;
        assert_eq!(event, sample(chord));
        KeyBindingOverride::Inherit
    });
    assert_eq!(calls, 1);
    assert!(engine.view().is_collapsed(root));
    engine.keymap_overrides_mut().unbind(chord);
    engine.dispatch_with_key_resolver(&mut store, input, ctx, |_| KeyBindingOverride::Bind(TOGGLE));
    assert!(!engine.view().is_collapsed(root));
    assert!(
        !engine
            .dispatch_key_binding(&mut store, TOGGLE, InputContext::default())
            .consumed
    );
    assert!(
        engine
            .dispatch(&mut store, CanvasInput::KeyBinding(TOGGLE), ctx)
            .consumed
    );
    assert!(engine.view().is_collapsed(root));
    assert!(
        engine
            .dispatch_key_binding(&mut store, TOGGLE, ctx)
            .consumed
    );
    assert!(!engine.view().is_collapsed(root));
    engine.set_external_text_editing(true);
    assert!(
        !engine
            .dispatch_key_binding(&mut store, TOGGLE, ctx)
            .consumed
    );
    engine.set_external_text_editing(false);
    let mut selected = ctx;
    selected.has_text_selection = true;
    assert!(
        !engine
            .dispatch_key_binding(
                &mut store,
                KeyBinding::Shortcut(HostShortcut::Copy),
                selected
            )
            .consumed
    );
    let fx = engine.dispatch_with_key_resolver(
        &mut store,
        CanvasInput::KeyBinding(KeyBinding::Action(CanvasKeyAction::SelectAll)),
        selected,
        |_| panic!("semantic command"),
    );
    assert!(fx.consumed && fx.clear_text_selection);
    assert_eq!(engine.view().selection().nodes.len(), 2);
    assert_eq!(
        fx.events
            .iter()
            .filter(|e| matches!(e, CanvasEvent::SelectionChanged { .. }))
            .count(),
        1
    );
}

#[test]
fn composition_release_and_repeat_filter_explicit_and_callback_bindings() {
    let (mut engine, mut store, _) = branch();
    let chord = bare(LogicalKey::Char('q'));
    let base = engine.profile().bindings;
    for binding in [
        PASTE,
        KeyBinding::Shortcut(HostShortcut::Duplicate),
        KeyBinding::Shortcut(HostShortcut::Copy),
        KeyBinding::Shortcut(HostShortcut::Cut),
        KeyBinding::Action(CanvasKeyAction::EditSelection),
        TOGGLE,
    ] {
        engine.keymap_overrides_mut().bind(chord, binding);
        let key = sample(chord);
        assert_eq!(engine.keymap_overrides().resolve(base, key), Some(binding));
        for event in [
            key.with_composing(true),
            key.with_pressed(false),
            key.with_repeat(true),
        ] {
            assert_eq!(engine.keymap_overrides().resolve(base, event), None);
            let fx = engine.dispatch_with_key_resolver(
                &mut store,
                CanvasInput::Key(event),
                focused(),
                |s| {
                    assert!(!s.composing);
                    KeyBindingOverride::Bind(binding)
                },
            );
            assert!(!fx.consumed);
        }
    }
    let repeatable = KeyBinding::Shortcut(HostShortcut::ZoomIn);
    engine.keymap_overrides_mut().bind(chord, repeatable);
    assert_eq!(
        engine
            .keymap_overrides()
            .resolve(base, sample(chord).with_repeat(true)),
        Some(repeatable)
    );
}

#[test]
fn native_paste_handler_obeys_keymap_and_direct_commands() {
    let (mut engine, mut store, _) = branch();
    let paste = KeyChord::new(LogicalKey::Char('v'), CMD);
    let custom = bare(LogicalKey::Char('p'));
    engine.keymap_overrides_mut().unbind(paste);
    engine.keymap_overrides_mut().bind(custom, PASTE);
    for (input, expected) in [
        (CanvasInput::Key(sample(paste)), false),
        (CanvasInput::Key(sample(custom).with_repeat(true)), false),
        (CanvasInput::Key(sample(custom)), true),
        (CanvasInput::KeyBinding(PASTE), true),
    ] {
        let mut called = false;
        engine.dispatch_with_paste_handler(
            &mut store,
            input,
            focused(),
            Some("text".into()),
            false,
            |_, _| {
                called = true;
                PasteOutcome::Unhandled
            },
        );
        assert_eq!(called, expected);
    }
}

#[cfg(feature = "json")]
#[test]
fn populated_keymap_json_round_trip_normalizes_handwritten_chords() {
    let mut map = KeymapOverrides::host_only();
    map.unbind(bare(LogicalKey::Delete));
    map.bind(KeyChord::new(LogicalKey::Char('.'), CMD), TOGGLE);
    map.bind(bare(LogicalKey::Char('p')), PASTE);
    map.bind(bare(LogicalKey::Space), KeyBinding::SpacePan(true));
    let json = serde_json::to_string(&map).unwrap();
    assert_eq!(serde_json::from_str::<KeymapOverrides>(&json).unwrap(), map);
    assert_eq!(
        serde_json::from_str::<KeymapOverrides>(&json.replace(r#""p""#, r#""P""#)).unwrap(),
        map
    );
}

#[test]
fn projected_presets_keep_derived_connectors_and_use_pane_local_geometry() {
    let mut expected = CanvasProfile::mindmap_derived();
    expected.interaction.layout_coordinate_policy = LayoutCoordinatePolicy::ProjectedView;
    expected.scene.resize_handle_style = ResizeHandleStyle::CornersWithEdgeHit;
    expected.connection.node_handle_trigger = ConnectTriggerMode::ClickEmitOrDrag;
    expected.frame_budget = FrameBudgetPolicy::balanced();
    assert_eq!(CanvasProfile::projected_mindmap(), expected);
    let mut outline = expected;
    outline.drop.orientation = BranchLayoutMode::IndentOutline;
    outline.scene.resize_handle_style = ResizeHandleStyle::EdgeHitOnly;
    assert_eq!(CanvasProfile::projected_outline(), outline);
    assert_eq!(expected, CanvasProfile::projected_mindmap());
    for profile in [CanvasProfile::spatial_hypertext(), CanvasProfile::mindmap()] {
        assert_eq!(
            profile.interaction.layout_coordinate_policy,
            LayoutCoordinatePolicy::PersistentDocument
        );
        assert_eq!(profile.frame_budget, FrameBudgetPolicy::unbounded());
    }
}

#[test]
fn frame_budget_policy_presets_match_documented_budgets() {
    assert_eq!(FrameBudgetPolicy::unbounded(), FrameBudgetPolicy::default());
    assert_eq!(
        FrameBudgetPolicy::unbounded(),
        FrameBudgetPolicy {
            max_dirty_routes_per_frame: None,
            crossing_budget: CrossingBudgetPolicy::Always,
        }
    );
    assert_eq!(
        FrameBudgetPolicy::balanced(),
        FrameBudgetPolicy {
            max_dirty_routes_per_frame: Some(64),
            crossing_budget: CrossingBudgetPolicy::DeferDuringCameraMotion,
        }
    );
    assert_eq!(
        FrameBudgetPolicy::strict(),
        FrameBudgetPolicy {
            max_dirty_routes_per_frame: Some(16),
            crossing_budget: CrossingBudgetPolicy::MinZoom(0.65),
        }
    );
}
