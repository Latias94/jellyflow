#![no_std]

extern crate alloc;

use jellyflow::{Graph, GraphCommandTarget, GraphSource, GraphStore};

struct Host(GraphStore);
jellyflow::delegate_graph_source!(impl for Host => |host| &host.0;);
jellyflow::delegate_graph_command_target!(impl for Host => |host| &mut host.0;);

#[test]
fn delegates_expand_with_only_core_and_alloc_in_scope() {
    let mut host = Host(GraphStore::new(Graph::new()));
    assert_eq!(host.node_count(), 0);
    assert!(!host.undo());
}
