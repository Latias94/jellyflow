//! Frozen prior-version JSON compatibility tests.
//!
//! Ensures persisted documents and policies saved before Wave 20/21 additions
//! (missing `center` on `Arc`/`Bezier`, missing `expected_content_rev`, or
//! carrying removed legacy keys like `enable_edge_splice` / `preset_splice`)
//! still deserialize cleanly without breaking user files.

use jellyflow::{
    ChangeBatch, CollapsedContainerSizing, DropIntent, DropPolicy, EdgeDropMode, EdgeRoute, Graph,
    NodeId, ViewState,
};

#[test]
fn frozen_v013_and_v014_polylines_keep_the_zero_radius_wire_format() {
    const V013: &str = r#"{"kind":"polyline"}"#;
    const V014: &str = r#"{"kind":"polyline","border_radius":0.0}"#;
    for json in [V013, V014] {
        let route: EdgeRoute = serde_json::from_str(json).unwrap();
        assert_eq!(route, EdgeRoute::polyline());
        assert_eq!(serde_json::to_string(&route).unwrap(), V013);
    }
    assert_eq!(
        serde_json::to_string(&EdgeRoute::polyline_rounded(-0.0)).unwrap(),
        V013
    );
    let rounded = EdgeRoute::polyline_rounded(16.0);
    let json = serde_json::to_string(&rounded).unwrap();
    assert_eq!(json, r#"{"kind":"polyline","border_radius":16.0}"#);
    assert_eq!(serde_json::from_str::<EdgeRoute>(&json).unwrap(), rounded);
}

#[test]
fn collapsed_container_sizing_uses_tagged_struct_variants() {
    for (value, json) in [
        (
            CollapsedContainerSizing::HeaderHeight { height: 44.0 },
            r#"{"kind":"header_height","height":44.0}"#,
        ),
        (
            CollapsedContainerSizing::Fixed {
                width: 180.0,
                height: 36.0,
            },
            r#"{"kind":"fixed","width":180.0,"height":36.0}"#,
        ),
    ] {
        assert_eq!(serde_json::to_string(&value).unwrap(), json);
        assert_eq!(
            serde_json::from_str::<CollapsedContainerSizing>(json).unwrap(),
            value
        );
    }
    assert_eq!(
        CollapsedContainerSizing::default(),
        CollapsedContainerSizing::HeaderHeight { height: 44.0 }
    );
}

#[test]
fn legacy_documents_default_new_fold_and_bend_fields_and_roundtrip_unchanged() {
    const LEGACY: &str = r#"{
        "id":"00000000-0000-0000-0000-000000000001",
        "nodes":{
            "00000000-0000-0000-0000-000000000002":{
                "id":"00000000-0000-0000-0000-000000000002",
                "kind":"card","pos":{"x":0.0,"y":0.0},"data":null
            }
        },
        "edges":{},"ports":{}
    }"#;
    let graph: Graph = serde_json::from_str(LEGACY).unwrap();
    let node = graph.nodes.values().next().unwrap();
    assert!(!node.container_collapsed);
    let value = serde_json::to_value(&graph).unwrap();
    assert!(
        value["nodes"]
            .as_object()
            .unwrap()
            .values()
            .all(|node| node.get("container_collapsed").is_none())
    );
    assert_eq!(serde_json::from_value::<Graph>(value).unwrap(), graph);
    let edge: jellyflow::Edge = serde_json::from_str(
        r#"{
        "id":"00000000-0000-0000-0000-000000000003",
        "source":"00000000-0000-0000-0000-000000000002",
        "target":"00000000-0000-0000-0000-000000000002",
        "route":{"kind":"polyline"},"data":null
    }"#,
    )
    .unwrap();
    assert_eq!(edge.bendable, None);
    assert!(
        serde_json::to_value(&edge)
            .unwrap()
            .get("bendable")
            .is_none()
    );
    let edge = edge.with_bendable(Some(false));
    assert_eq!(
        serde_json::from_value::<jellyflow::Edge>(serde_json::to_value(&edge).unwrap()).unwrap(),
        edge
    );
}

#[test]
fn legacy_attach_to_edge_defaults_to_half_progress() {
    let intent: DropIntent = serde_json::from_str(
        r#"{"kind":"attach_to_edge",
        "edge":"00000000-0000-0000-0000-000000000001",
        "label_slot":null,"position":{"x":10.0,"y":20.0}
    }"#,
    )
    .unwrap();
    assert!(matches!(
        intent,
        DropIntent::AttachToEdge { progress: 0.5, .. }
    ));
    assert_eq!(
        serde_json::from_value::<DropIntent>(serde_json::to_value(intent).unwrap()).unwrap(),
        intent
    );
}

#[test]
fn frozen_v013_edge_routes_without_center_deserialize_cleanly() {
    let arc: EdgeRoute = serde_json::from_str(r#"{"kind":"arc","curvature":0.25}"#).unwrap();
    assert_eq!(arc, EdgeRoute::arc(0.25));
    assert_eq!(arc.center(), None);

    let bezier: EdgeRoute = serde_json::from_str(r#"{"kind":"bezier","curvature":0.45}"#).unwrap();
    assert_eq!(bezier, EdgeRoute::bezier_with_curvature(0.45));
    assert_eq!(bezier.center(), None);

    // Round-trip preserves center = Some(...) and omits center when None.
    let bent = EdgeRoute::bezier_with_curvature(0.45)
        .with_center(Some(jellyflow::CanvasPoint::new(120.0, -40.0)));
    let json = serde_json::to_string(&bent).unwrap();
    assert_eq!(serde_json::from_str::<EdgeRoute>(&json).unwrap(), bent);
}

#[test]
fn frozen_v013_drop_policy_with_removed_legacy_fields_deserializes_cleanly() {
    // Old serialized policies may carry removed `enable_edge_splice` and `preset_splice` keys.
    let old_json = r#"{
        "orientation": "bilateral",
        "enable_edge_splice": true,
        "preset_splice": true,
        "edge_drop_mode": "splice",
        "external_allow_edge_attach": true
    }"#;
    let policy: DropPolicy = serde_json::from_str(old_json).unwrap();
    assert_eq!(policy.edge_drop_mode, EdgeDropMode::Splice);
    assert!(policy.external_allow_edge_attach);

    // Minimal empty JSON object falls back cleanly to defaults.
    let empty: DropPolicy = serde_json::from_str("{}").unwrap();
    assert_eq!(empty, DropPolicy::default());
}

#[test]
fn frozen_v013_splice_flags_preserve_conflicting_choices() {
    use EdgeDropMode::{Attach, AttachOnLabelSpliceOnWire, Disabled, Splice};

    // v0.13 let either workflow preset switch veto a splice. On the regular
    // profile, the legacy opt-in could enable a splice when the mode was disabled.
    for (wire, expected) in [
        (
            r#"{"edge_drop_mode":"splice","preset_splice":true,"enable_edge_splice":false}"#,
            Disabled,
        ),
        (
            r#"{"edge_drop_mode":"disabled","preset_splice":true,"enable_edge_splice":true}"#,
            Disabled,
        ),
        (
            r#"{"edge_drop_mode":"disabled","enable_edge_splice":true}"#,
            Splice,
        ),
        (
            r#"{"edge_drop_mode":"disabled","preset_splice":false,"enable_edge_splice":true}"#,
            Splice,
        ),
        (
            r#"{"edge_drop_mode":"splice","preset_splice":false,"enable_edge_splice":false}"#,
            Splice,
        ),
        (
            r#"{"edge_drop_mode":"attach","preset_splice":true,"enable_edge_splice":false}"#,
            Attach,
        ),
        (
            r#"{"edge_drop_mode":"attach_on_label_splice_on_wire","preset_splice":false,"enable_edge_splice":true}"#,
            AttachOnLabelSpliceOnWire,
        ),
        (r#"{"enable_edge_splice":true}"#, Splice),
        (r#"{"edge_drop_mode":"splice"}"#, Splice),
        (r#"{"edge_drop_mode":"disabled"}"#, Disabled),
    ] {
        let migrated: DropPolicy = serde_json::from_str(wire).unwrap();
        assert_eq!(migrated.edge_drop_mode, expected, "{wire}");
        let encoded = serde_json::to_value(migrated).unwrap();
        assert!(encoded.get("enable_edge_splice").is_none());
        assert!(encoded.get("preset_splice").is_none());
        assert_eq!(
            serde_json::from_value::<DropPolicy>(encoded).unwrap(),
            migrated
        );
    }
}

#[test]
fn frozen_view_state_defaults_container_folds_and_hidden_nodes() {
    let wire = r#"{
        "viewport":{"pan":{"x":20.0,"y":-10.0},"zoom":1.25},
        "selection":{"nodes":[],"edges":[]},
        "draw_order":["00000000-0000-0000-0000-000000000001"],
        "fold_overrides":{"00000000-0000-0000-0000-000000000001":true},
        "focus_root":"00000000-0000-0000-0000-000000000001"
    }"#;
    let state: ViewState = serde_json::from_str(wire).unwrap();
    let root = NodeId::from_u64(1);
    assert!(state.container_fold_overrides.is_empty());
    assert!(state.view_hidden_nodes.is_empty());
    assert_eq!(state.fold_overrides.get(&root), Some(&true));
    assert_eq!(state.focus_root, Some(root));
    assert_eq!(state.viewport.zoom, 1.25);
    assert_eq!(
        serde_json::from_value::<ViewState>(serde_json::to_value(&state).unwrap()).unwrap(),
        state
    );
}

#[test]
fn frozen_v013_change_batch_without_optional_fields_deserializes_cleanly() {
    let old_batch = r#"{
        "source_id": null,
        "base_topology_rev": 7,
        "expected_geometry_rev": 3,
        "changes": []
    }"#;
    let batch: ChangeBatch = serde_json::from_str(old_batch).unwrap();
    assert_eq!(batch.expected_topology_rev, Some(7));
    assert_eq!(batch.expected_geometry_rev, Some(3));
    assert_eq!(batch.expected_content_rev, None);
    assert_eq!(batch.expected_instance_id, None);
}
#[test]
fn v015_interaction_settings_default_and_roundtrip() {
    use jellyflow::{DropPolicy, GraphPolicy, SceneSettings, SideBadgeOverflowPolicy};

    let old_scene: SceneSettings = serde_json::from_str("{}").unwrap();
    assert!(old_scene.draggable_edge_labels);
    let mut scene = old_scene;
    scene.draggable_edge_labels = false;
    assert_eq!(
        serde_json::from_value::<SceneSettings>(serde_json::to_value(scene).unwrap()).unwrap(),
        scene
    );
    let drop: DropPolicy = serde_json::from_str("{}").unwrap();
    assert_eq!(
        drop.side_badge_overflow,
        SideBadgeOverflowPolicy::ClampInsideSafeArea
    );
    let clip: DropPolicy = serde_json::from_str(r#"{"side_badge_overflow":"clip"}"#).unwrap();
    assert_eq!(clip.side_badge_overflow, SideBadgeOverflowPolicy::Clip);
    let mut old_policy = serde_json::to_value(GraphPolicy::default()).unwrap();
    old_policy
        .as_object_mut()
        .unwrap()
        .remove("default_label_draggable");
    let old: GraphPolicy = serde_json::from_value(old_policy).unwrap();
    assert!(old.default_label_draggable);
    assert!(!GraphPolicy::read_only().default_label_draggable);
}
