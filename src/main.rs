// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]
//! CLI `sigma-pw` — audio graph manager.

use clap::{Parser, Subcommand};
use sigmaos_pipewire_studio::{AudioGraph, Dir, Node, NodeKind, Port, PwError};
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "sigma-pw", about = "SigmaOS audio graph manager")]
struct Cli {
    #[arg(long, global = true)]
    db: Option<PathBuf>,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Add a node.
    AddNode {
        id: String,
        kind: String,
        name: String,
    },
    /// Add a port to a node.
    AddPort {
        node: String,
        name: String,
        dir: String,
    },
    /// Link two ports.
    Link {
        from_node: String,
        from_port: String,
        to_node: String,
        to_port: String,
    },
    /// Unlink two ports.
    Unlink {
        from_node: String,
        from_port: String,
        to_node: String,
        to_port: String,
    },
    /// List nodes.
    Nodes,
    /// List links.
    Links,
    /// Apply routing policies.
    Policies,
    /// Remove a node.
    RemoveNode { id: String },
}

fn db_path(cli: &Option<PathBuf>) -> PathBuf {
    cli.clone()
        .or_else(AudioGraph::default_path)
        .unwrap_or_else(|| PathBuf::from("audio-graph.json"))
}

fn load(cli: &Option<PathBuf>) -> Result<AudioGraph, PwError> {
    AudioGraph::load(&db_path(cli))
}

fn save(cli: &Option<PathBuf>, g: &AudioGraph) -> Result<(), PwError> {
    g.save(&db_path(cli))
}

fn kind_of(s: &str) -> NodeKind {
    match s {
        "sink" => NodeKind::Sink,
        "source" => NodeKind::Source,
        "stream" => NodeKind::Stream,
        "filter" => NodeKind::Filter,
        "virtual" => NodeKind::Virtual,
        _ => NodeKind::Stream,
    }
}

fn dir_of(s: &str) -> Dir {
    match s {
        "in" | "input" => Dir::Input,
        _ => Dir::Out,
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::init();
    let cli = Cli::parse();
    match cli.command {
        Commands::AddNode { id, kind, name } => {
            let mut g = load(&cli.db)?;
            g.add_node(Node {
                id,
                kind: kind_of(&kind),
                name,
                ports: vec![],
                active: true,
            })?;
            save(&cli.db, &g)?;
            println!("node added");
        }
        Commands::AddPort { node, name, dir } => {
            let mut g = load(&cli.db)?;
            let n = g
                .nodes
                .get_mut(&node)
                .ok_or_else(|| PwError::NodeNotFound(node.clone()))?;
            n.ports.push(Port {
                name,
                dir: dir_of(&dir),
                format: String::new(),
                channels: 0,
            });
            save(&cli.db, &g)?;
            println!("port added");
        }
        Commands::Link {
            from_node,
            from_port,
            to_node,
            to_port,
        } => {
            let mut g = load(&cli.db)?;
            g.link(&from_node, &from_port, &to_node, &to_port)?;
            save(&cli.db, &g)?;
            println!(
                "linked {}:{} -> {}:{}",
                from_node, from_port, to_node, to_port
            );
        }
        Commands::Unlink {
            from_node,
            from_port,
            to_node,
            to_port,
        } => {
            let mut g = load(&cli.db)?;
            g.unlink(&from_node, &from_port, &to_node, &to_port)?;
            save(&cli.db, &g)?;
            println!("unlinked");
        }
        Commands::Nodes => {
            for n in load(&cli.db)?.nodes.values() {
                println!(
                    "{:<16} {:<8} {} ({} ports)",
                    n.id,
                    format!("{:?}", n.kind).to_lowercase(),
                    n.name,
                    n.ports.len()
                );
            }
        }
        Commands::Links => {
            for l in &load(&cli.db)?.links {
                println!(
                    "{}:{} -> {}:{}",
                    l.from_node, l.from_port, l.to_node, l.to_port
                );
            }
        }
        Commands::Policies => {
            let mut g = load(&cli.db)?;
            let n = g.apply_policies();
            save(&cli.db, &g)?;
            println!("applied {} policy link(s)", n);
        }
        Commands::RemoveNode { id } => {
            let mut g = load(&cli.db)?;
            g.remove_node(&id)?;
            save(&cli.db, &g)?;
            println!("removed {}", id);
        }
    }
    Ok(())
}
