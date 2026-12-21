//! Frozen prior-version JSON compatibility tests.
//!
//! Ensures persisted documents and policies saved before Wave 20/21 additions
//! (missing `center` on `Arc`/`Bezier`, missing `expected_content_rev`, or
//! carrying removed legacy keys like `enable_edge_splice` / `preset_splice`)
//! still deserialize cleanly without breaking user files.

#![cfg(feature = "json")]

use jellyflow::{ChangeBatch, DropPolicy, EdgeDropMode, EdgeRoute};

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
