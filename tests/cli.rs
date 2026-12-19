// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]

use sigmaos_pipewire_studio::{AudioGraph, Node, NodeKind};

#[test]
fn audio_graph_adds_and_removes_node_and_rejects_duplicate() {
    // Arrange
    let mut graph = AudioGraph::default();
    let node = Node {
        id: "sink0".to_string(),
        name: "SigmaOS Sink".to_string(),
        kind: NodeKind::Sink,
        ports: Vec::new(),
        active: true,
    };

    // Act
    graph.add_node(node.clone()).expect("add node");
    let dup = graph.add_node(node);
    graph.remove_node("sink0").expect("remove node");

    // Assert
    assert!(dup.is_err());
    assert!(graph.nodes.is_empty());
}
