//! The dependency rules of build spec section 5.2, checked against `cargo metadata`.

#![allow(clippy::unwrap_used)] // A failure here should fail the test.

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

use serde_json::Value;

type Graph = BTreeMap<String, BTreeSet<String>>;

/// Workspace crates and the workspace crates they ship with. Dev-dependencies are left out.
fn workspace() -> Graph {
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version=1", "--no-deps", "--offline"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = serde_json::from_slice(&output.stdout).unwrap();
    let packages = metadata["packages"].as_array().unwrap();
    let name = |v: &Value| v["name"].as_str().unwrap().to_owned();
    let members: BTreeSet<_> = packages.iter().map(name).collect();
    packages
        .iter()
        .map(|package| {
            let dependencies = package["dependencies"].as_array().unwrap().iter();
            let shipped = dependencies
                .filter(|d| d["kind"].as_str() != Some("dev"))
                .map(name)
                .filter(|d| members.contains(d))
                .collect();
            (name(package), shipped)
        })
        .collect()
}

fn violations(graph: &Graph) -> Vec<String> {
    // Crates that may use only these workspace crates.
    let only: [(&str, &[&str]); 3] = [
        ("crafter-core", &[]),
        ("crafter-ui", &["crafter-core"]),
        ("crafter-hook", &["crafter-bridge"]),
    ];
    // King and Herald reach Claude Code only through the runtime trait.
    let never = [
        ("crafter-orchestration", "crafter-process"),
        ("crafter-orchestration", "crafter-bridge"),
        ("crafter-herald", "crafter-process"),
        ("crafter-herald", "crafter-bridge"),
    ];
    let mut found = Vec::new();
    for (name, dependencies) in graph {
        for dependency in dependencies {
            let not_listed = only
                .iter()
                .any(|(n, allowed)| n == name && !allowed.contains(&dependency.as_str()));
            let forbidden = never.contains(&(name.as_str(), dependency.as_str()));
            // Test support must never ship.
            if not_listed || forbidden || dependency == "crafter-fakes" {
                found.push(format!("{name} -> {dependency}"));
            }
        }
        if reaches(graph, name, name, &mut BTreeSet::new()) {
            found.push(format!("{name} is in a cycle"));
        }
    }
    found
}

fn reaches<'a>(graph: &'a Graph, from: &str, to: &str, seen: &mut BTreeSet<&'a str>) -> bool {
    graph
        .get(from)
        .into_iter()
        .flatten()
        .any(|next| next == to || (seen.insert(next) && reaches(graph, next, to, seen)))
}

#[test]
fn the_workspace_follows_the_dependency_rules() {
    let graph = workspace();
    assert!(graph.contains_key("crafter-core"), "{graph:?}");
    assert_eq!(violations(&graph), Vec::<String>::new());
}

#[test]
fn every_kind_of_violation_is_caught() {
    let graph = |edges: &[(&str, &str)]| {
        let mut graph = Graph::new();
        for (from, to) in edges {
            graph
                .entry((*from).into())
                .or_default()
                .insert((*to).into());
        }
        graph
    };
    for bad in [
        &[("crafter-ui", "crafter-orchestration")][..],
        &[("crafter-core", "crafter-config")],
        &[("crafter-hook", "crafter-core")],
        &[("crafter-herald", "crafter-process")],
        &[("crafter-app", "crafter-fakes")],
        &[("a", "b"), ("b", "c"), ("c", "a")],
    ] {
        assert!(!violations(&graph(bad)).is_empty(), "missed {bad:?}");
    }
    let good = [
        ("crafter-ui", "crafter-core"),
        ("crafter-app", "crafter-ui"),
    ];
    assert!(violations(&graph(&good)).is_empty());
}
