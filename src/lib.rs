//! SigmaOS audio graph manager (PipeWire-inspired).
//!
//! Low-latency audio routing per FUTURE_LINUX_BSD_PLAN: the system
//! audio graph is a set of `Node`s (sinks, sources, filters,
//! virtual devices) exposing `Port`s; `Link`s connect an output port
//! to an input port; `Policy` rules auto-route streams (e.g. "music
//! player -> headphones"). This crate is the graph bookkeeping layer;
//! real-time scheduling stays in the audio server.

#![forbid(unsafe_code)]

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Errors from graph operations.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PwError {
    #[error("io error: {0}")]
    Io(String),
    #[error("json error: {0}")]
    Json(String),
    #[error("node {0} not found")]
    NodeNotFound(String),
    #[error("node {0} already exists")]
    NodeExists(String),
    #[error("port {0} not found on node {1}")]
    PortNotFound(String, String),
    #[error("port {0}/{1} is {2}, expected {3}")]
    WrongDirection(String, String, &'static str, &'static str),
    #[error("link already exists: {0} -> {1}")]
    LinkExists(String, String),
    #[error("link not found")]
    LinkNotFound,
}

/// Port direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dir {
    /// Produces audio (source side).
    Out,
    /// Consumes audio (sink side).
    Input,
}

/// Node kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeKind {
    /// Hardware/output sink (speakers, headphones).
    Sink,
    /// Hardware/input source (mic, line-in).
    Source,
    /// Application stream endpoint.
    Stream,
    /// DSP/filter node (mixer, EQ, resampler).
    Filter,
    /// Virtual device (loopback, network sink).
    Virtual,
}

/// A port on a node.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Port {
    pub name: String,
    pub dir: Dir,
    /// Audio format hint ("f32", "s16", ...).
    #[serde(default)]
    pub format: String,
    /// Channel count hint.
    #[serde(default)]
    pub channels: u32,
}

/// An audio node.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    pub id: String,
    pub kind: NodeKind,
    pub name: String,
    #[serde(default)]
    pub ports: Vec<Port>,
    /// Whether the node is currently running.
    #[serde(default)]
    pub active: bool,
}

/// A link between two ports ("nodeA:portA" -> "nodeB:portB").
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Link {
    pub from_node: String,
    pub from_port: String,
    pub to_node: String,
    pub to_port: String,
}

impl Link {
    pub fn key(&self) -> String {
        format!(
            "{}:{}->{}:{}",
            self.from_node, self.from_port, self.to_node, self.to_port
        )
    }
}

/// Auto-routing policy: when a `Stream` node named matching
/// `stream_match` appears, link it to the first `Sink` matching
/// `sink_match`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Policy {
    /// Glob-ish substring match on stream node name ("*" = any).
    pub stream_match: String,
    /// Substring match on sink node name.
    pub sink_match: String,
}

/// The audio graph.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AudioGraph {
    #[serde(default)]
    pub nodes: BTreeMap<String, Node>,
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(default)]
    pub policies: Vec<Policy>,
}

fn glob_match(pat: &str, s: &str) -> bool {
    let pat = pat.to_lowercase();
    let s = s.to_lowercase();
    if pat == "*" || pat.is_empty() {
        return true;
    }
    if let Some(prefix) = pat.strip_suffix('*') {
        return s.contains(prefix);
    }
    s.contains(&pat)
}

impl AudioGraph {
    /// Add a node.
    pub fn add_node(&mut self, n: Node) -> Result<(), PwError> {
        if self.nodes.contains_key(&n.id) {
            return Err(PwError::NodeExists(n.id));
        }
        self.nodes.insert(n.id.clone(), n);
        Ok(())
    }

    /// Remove a node and all its links.
    pub fn remove_node(&mut self, id: &str) -> Result<(), PwError> {
        if self.nodes.remove(id).is_none() {
            return Err(PwError::NodeNotFound(id.into()));
        }
        self.links.retain(|l| l.from_node != id && l.to_node != id);
        Ok(())
    }

    /// Connect `from_node:from_port` (must be Out) to
    /// `to_node:to_port` (must be Input).
    pub fn link(
        &mut self,
        from_node: &str,
        from_port: &str,
        to_node: &str,
        to_port: &str,
    ) -> Result<(), PwError> {
        let out = self.port_dir(from_node, from_port)?;
        let inp = self.port_dir(to_node, to_port)?;
        if out != Dir::Out {
            return Err(PwError::WrongDirection(
                from_node.into(),
                from_port.into(),
                dir_name(out),
                "output",
            ));
        }
        if inp != Dir::Input {
            return Err(PwError::WrongDirection(
                to_node.into(),
                to_port.into(),
                dir_name(inp),
                "input",
            ));
        }
        let l = Link {
            from_node: from_node.into(),
            from_port: from_port.into(),
            to_node: to_node.into(),
            to_port: to_port.into(),
        };
        if self.links.iter().any(|x| x.key() == l.key()) {
            return Err(PwError::LinkExists(l.key(), String::new()));
        }
        self.links.push(l);
        Ok(())
    }

    fn port_dir(&self, node: &str, port: &str) -> Result<Dir, PwError> {
        let n = self
            .nodes
            .get(node)
            .ok_or_else(|| PwError::NodeNotFound(node.into()))?;
        n.ports
            .iter()
            .find(|p| p.name == port)
            .map(|p| p.dir)
            .ok_or_else(|| PwError::PortNotFound(port.into(), node.into()))
    }

    /// Remove a link by endpoints.
    pub fn unlink(
        &mut self,
        from_node: &str,
        from_port: &str,
        to_node: &str,
        to_port: &str,
    ) -> Result<(), PwError> {
        let key = format!("{}:{}->{}:{}", from_node, from_port, to_node, to_port);
        let before = self.links.len();
        self.links.retain(|l| l.key() != key);
        if self.links.len() == before {
            return Err(PwError::LinkNotFound);
        }
        Ok(())
    }

    /// Links feeding a node's input ports.
    pub fn inputs_of(&self, node: &str) -> Vec<&Link> {
        self.links.iter().filter(|l| l.to_node == node).collect()
    }

    /// Links sourced from a node's output ports.
    pub fn outputs_of(&self, node: &str) -> Vec<&Link> {
        self.links.iter().filter(|l| l.from_node == node).collect()
    }

    /// Apply policies: for each policy, find a matching active (or
    /// any) Stream node and link its first Out port to the first
    /// matching Sink's first Input port. Idempotent.
    pub fn apply_policies(&mut self) -> usize {
        let mut made = 0;
        let policies = self.policies.clone();
        for pol in policies {
            // Find candidate stream.
            let stream = self
                .nodes
                .values()
                .find(|n| n.kind == NodeKind::Stream && glob_match(&pol.stream_match, &n.name))
                .map(|n| n.id.clone());
            let Some(stream) = stream else { continue };
            let sink = self
                .nodes
                .values()
                .find(|n| n.kind == NodeKind::Sink && glob_match(&pol.sink_match, &n.name))
                .map(|n| n.id.clone());
            let Some(sink) = sink else { continue };
            // First Out port of stream, first Input port of sink.
            let sp = self.nodes[&stream]
                .ports
                .iter()
                .find(|p| p.dir == Dir::Out)
                .map(|p| p.name.clone());
            let kp = self.nodes[&sink]
                .ports
                .iter()
                .find(|p| p.dir == Dir::Input)
                .map(|p| p.name.clone());
            if let (Some(sp), Some(kp)) = (sp, kp) {
                if self.link(&stream, &sp, &sink, &kp).is_ok() {
                    made += 1;
                }
            }
        }
        made
    }

    /// Save graph JSON atomically.
    pub fn save(&self, path: &Path) -> Result<(), PwError> {
        let tmp = path.with_extension("tmp");
        let text = serde_json::to_string_pretty(self).map_err(|e| PwError::Json(e.to_string()))?;
        std::fs::write(&tmp, text).map_err(|e| PwError::Io(e.to_string()))?;
        std::fs::rename(&tmp, path).map_err(|e| PwError::Io(e.to_string()))?;
        Ok(())
    }

    /// Load graph; missing file yields empty.
    pub fn load(path: &Path) -> Result<Self, PwError> {
        match std::fs::read_to_string(path) {
            Ok(t) => serde_json::from_str(&t).map_err(|e| PwError::Json(e.to_string())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(PwError::Io(e.to_string())),
        }
    }

    /// Default graph path.
    pub fn default_path() -> Option<PathBuf> {
        std::env::var("XDG_DATA_HOME")
            .ok()
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|h| PathBuf::from(h).join(".local/share"))
            })
            .map(|d| d.join("sigmaos/audio-graph.json"))
    }
}

fn dir_name(d: Dir) -> &'static str {
    match d {
        Dir::Out => "output",
        Dir::Input => "input",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sink(id: &str, name: &str) -> Node {
        Node {
            id: id.into(),
            kind: NodeKind::Sink,
            name: name.into(),
            ports: vec![Port {
                name: "playback".into(),
                dir: Dir::Input,
                format: "f32".into(),
                channels: 2,
            }],
            active: true,
        }
    }

    fn source(id: &str, name: &str) -> Node {
        Node {
            id: id.into(),
            kind: NodeKind::Stream,
            name: name.into(),
            ports: vec![Port {
                name: "out".into(),
                dir: Dir::Out,
                format: "f32".into(),
                channels: 2,
            }],
            active: true,
        }
    }

    #[test]
    fn link_and_unlink() {
        let mut g = AudioGraph::default();
        g.add_node(sink("spk", "Speakers")).unwrap();
        g.add_node(source("music", "Music")).unwrap();
        g.link("music", "out", "spk", "playback").unwrap();
        assert_eq!(g.links.len(), 1);
        assert_eq!(g.inputs_of("spk").len(), 1);
        assert_eq!(g.outputs_of("music").len(), 1);
        g.unlink("music", "out", "spk", "playback").unwrap();
        assert!(g.links.is_empty());
    }

    #[test]
    fn direction_enforced() {
        let mut g = AudioGraph::default();
        g.add_node(sink("spk", "Speakers")).unwrap();
        g.add_node(source("music", "Music")).unwrap();
        // wrong: input->input
        assert!(g.link("spk", "playback", "spk", "playback").is_err());
        // wrong: output->output
        assert!(g.link("music", "out", "music", "out").is_err());
    }

    #[test]
    fn duplicate_node_and_link() {
        let mut g = AudioGraph::default();
        g.add_node(sink("spk", "Speakers")).unwrap();
        assert!(matches!(
            g.add_node(sink("spk", "Speakers")),
            Err(PwError::NodeExists(_))
        ));
        g.add_node(source("music", "Music")).unwrap();
        g.link("music", "out", "spk", "playback").unwrap();
        assert!(g.link("music", "out", "spk", "playback").is_err());
    }

    #[test]
    fn remove_node_clears_links() {
        let mut g = AudioGraph::default();
        g.add_node(sink("spk", "Speakers")).unwrap();
        g.add_node(source("music", "Music")).unwrap();
        g.link("music", "out", "spk", "playback").unwrap();
        g.remove_node("music").unwrap();
        assert!(g.links.is_empty());
    }

    #[test]
    fn policies_auto_route() {
        let mut g = AudioGraph::default();
        g.add_node(sink("spk", "Headphones")).unwrap();
        g.add_node(source("m1", "Music Player")).unwrap();
        g.policies.push(Policy {
            stream_match: "music".into(),
            sink_match: "head".into(),
        });
        assert_eq!(g.apply_policies(), 1);
        assert_eq!(g.links.len(), 1);
        // idempotent
        assert_eq!(g.apply_policies(), 0);
    }

    #[test]
    fn missing_port_errors() {
        let mut g = AudioGraph::default();
        g.add_node(sink("spk", "Speakers")).unwrap();
        assert!(matches!(
            g.link("spk", "nope", "spk", "playback"),
            Err(PwError::PortNotFound(..))
        ));
        assert!(matches!(
            g.link("ghost", "x", "spk", "playback"),
            Err(PwError::NodeNotFound(_))
        ));
    }

    #[test]
    fn save_load_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("graph.json");
        let mut g = AudioGraph::default();
        g.add_node(sink("spk", "Speakers")).unwrap();
        g.add_node(source("music", "Music")).unwrap();
        g.link("music", "out", "spk", "playback").unwrap();
        g.save(&path).unwrap();
        let loaded = AudioGraph::load(&path).unwrap();
        assert_eq!(loaded.nodes.len(), 2);
        assert_eq!(loaded.links.len(), 1);
        assert!(!path.with_extension("tmp").exists());
    }

    #[test]
    fn default_path_returns_xdg_path() {
        let path = AudioGraph::default_path();
        assert!(path.is_some());
        let p = path.unwrap();
        assert!(p.to_string_lossy().contains("audio-graph"));
    }

    #[test]
    fn empty_graph_operations() {
        let mut g = AudioGraph::default();
        assert!(g.inputs_of("nonexistent").is_empty());
        assert!(g.outputs_of("nonexistent").is_empty());
        assert_eq!(g.apply_policies(), 0);
    }

    #[test]
    fn multiple_links_same_nodes() {
        let mut g = AudioGraph::default();
        // Add node with multiple ports
        g.add_node(Node {
            id: "src".into(),
            kind: NodeKind::Stream,
            name: "Source".into(),
            ports: vec![
                Port {
                    name: "out1".into(),
                    dir: Dir::Out,
                    format: "f32".into(),
                    channels: 2,
                },
                Port {
                    name: "out2".into(),
                    dir: Dir::Out,
                    format: "f32".into(),
                    channels: 2,
                },
            ],
            active: true,
        })
        .unwrap();
        g.add_node(sink("sink", "Sink")).unwrap();
        // Link from both output ports to same input
        g.link("src", "out1", "sink", "playback").unwrap();
        g.link("src", "out2", "sink", "playback").unwrap();
        assert_eq!(g.links.len(), 2);
        assert_eq!(g.outputs_of("src").len(), 2);
    }

    #[test]
    fn unlink_nonexistent_link() {
        let mut g = AudioGraph::default();
        g.add_node(sink("spk", "Speakers")).unwrap();
        assert!(matches!(
            g.unlink("spk", "playback", "spk", "playback"),
            Err(PwError::LinkNotFound)
        ));
    }

    #[test]
    fn glob_match_patterns() {
        // Test glob matching behavior
        assert!(glob_match("*", "anything"));
        assert!(glob_match("", "anything"));
        assert!(glob_match("music*", "music player"));
        assert!(glob_match("music", "my music app")); // substring match
        assert!(glob_match("spotify", "spotify"));
        assert!(!glob_match("spotify", "youtube music"));
    }

    #[test]
    fn policy_no_matching_stream() {
        let mut g = AudioGraph::default();
        g.add_node(sink("spk", "Speakers")).unwrap();
        g.policies.push(Policy {
            stream_match: "nonexistent*".into(),
            sink_match: "spk".into(),
        });
        assert_eq!(g.apply_policies(), 0);
    }

    #[test]
    fn policy_no_matching_sink() {
        let mut g = AudioGraph::default();
        g.add_node(source("music", "Music")).unwrap();
        g.policies.push(Policy {
            stream_match: "music".into(),
            sink_match: "nonexistent*".into(),
        });
        assert_eq!(g.apply_policies(), 0);
    }

    #[test]
    fn inactive_node_still_linkable() {
        let mut g = AudioGraph::default();
        g.add_node(Node {
            id: "inactive".into(),
            kind: NodeKind::Stream,
            name: "Inactive".into(),
            ports: vec![Port {
                name: "out".into(),
                dir: Dir::Out,
                format: "f32".into(),
                channels: 2,
            }],
            active: false,
        })
        .unwrap();
        g.add_node(sink("spk", "Speakers")).unwrap();
        // Inactive nodes can still be linked (active is metadata)
        assert!(g.link("inactive", "out", "spk", "playback").is_ok());
    }

    #[test]
    fn node_with_multiple_ports() {
        let mut g = AudioGraph::default();
        g.add_node(Node {
            id: "multi".into(),
            kind: NodeKind::Stream,
            name: "MultiPort".into(),
            ports: vec![
                Port {
                    name: "out1".into(),
                    dir: Dir::Out,
                    format: "f32".into(),
                    channels: 2,
                },
                Port {
                    name: "out2".into(),
                    dir: Dir::Out,
                    format: "s16".into(),
                    channels: 6,
                },
                Port {
                    name: "in1".into(),
                    dir: Dir::Input,
                    format: "f32".into(),
                    channels: 2,
                },
            ],
            active: true,
        })
        .unwrap();
        assert_eq!(g.nodes["multi"].ports.len(), 3);
        // Can link from either output port
        g.add_node(sink("sink", "Sink")).unwrap();
        assert!(g.link("multi", "out1", "sink", "playback").is_ok());
        assert!(g.link("multi", "out2", "sink", "playback").is_ok());
    }

    #[test]
    fn link_key_uniqueness() {
        let mut g = AudioGraph::default();
        g.add_node(source("src", "Source")).unwrap();
        g.add_node(sink("sink", "Sink")).unwrap();
        g.link("src", "out", "sink", "playback").unwrap();
        // Same endpoints -> duplicate error
        assert!(matches!(
            g.link("src", "out", "sink", "playback"),
            Err(PwError::LinkExists(_, _))
        ));
        // Different port -> allowed
        g.add_node(Node {
            id: "sink2".into(),
            kind: NodeKind::Sink,
            name: "Sink2".into(),
            ports: vec![
                Port {
                    name: "playback".into(),
                    dir: Dir::Input,
                    format: "f32".into(),
                    channels: 2,
                },
                Port {
                    name: "monitor".into(),
                    dir: Dir::Input,
                    format: "f32".into(),
                    channels: 2,
                },
            ],
            active: true,
        })
        .unwrap();
        assert!(g.link("src", "out", "sink2", "monitor").is_ok());
    }

    #[test]
    fn save_load_empty_graph() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.json");
        let g = AudioGraph::default();
        g.save(&path).unwrap();
        let loaded = AudioGraph::load(&path).unwrap();
        assert!(loaded.nodes.is_empty());
        assert!(loaded.links.is_empty());
        assert!(loaded.policies.is_empty());
    }

    #[test]
    fn load_missing_file_returns_empty() {
        let path = PathBuf::from("/nonexistent/path/graph.json");
        let g = AudioGraph::load(&path).unwrap();
        assert!(g.nodes.is_empty());
    }

    #[test]
    fn load_corrupt_json_fails() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("corrupt.json");
        std::fs::write(&path, "{ invalid json").unwrap();
        assert!(matches!(AudioGraph::load(&path), Err(PwError::Json(_))));
    }

    #[test]
    fn policies_multiple_matches() {
        let mut g = AudioGraph::default();
        // Add multiple sinks
        g.add_node(sink("spk1", "Headphones")).unwrap();
        g.add_node(sink("spk2", "Speakers")).unwrap();
        g.add_node(source("music", "Music")).unwrap();
        // Policy matches "head" - should only link to spk1
        g.policies.push(Policy {
            stream_match: "music".into(),
            sink_match: "head".into(),
        });
        assert_eq!(g.apply_policies(), 1);
        assert_eq!(g.links.len(), 1);
        assert_eq!(g.links[0].to_node, "spk1");
    }

    #[test]
    fn port_direction_validation() {
        let mut g = AudioGraph::default();
        // Node with both input and output ports
        g.add_node(Node {
            id: "bidirectional".into(),
            kind: NodeKind::Stream,
            name: "BiDir".into(),
            ports: vec![
                Port {
                    name: "out".into(),
                    dir: Dir::Out,
                    format: "f32".into(),
                    channels: 2,
                },
                Port {
                    name: "in".into(),
                    dir: Dir::Input,
                    format: "f32".into(),
                    channels: 2,
                },
            ],
            active: true,
        })
        .unwrap();
        g.add_node(sink("sink", "Sink")).unwrap();
        // Can link out->in
        assert!(g.link("bidirectional", "out", "sink", "playback").is_ok());
        // Cannot link in->out (wrong direction)
        assert!(matches!(
            g.link("bidirectional", "in", "sink", "playback"),
            Err(PwError::WrongDirection(..))
        ));
    }
}
