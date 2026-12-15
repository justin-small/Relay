#![allow(clippy::unwrap_used, reason = "a test panics to fail")]
//! The signal path's walk (#821): splits, loops, cables with no direction, and where nothing is known.

use relay_show::trace::{Edge, Graph, Node, Side, MAX_HOPS};
use serde_json::{json, Value};

fn graph(nodes: &[(&str, Side, bool)], edges: &[(&str, &str, bool)]) -> Graph {
    let mut g = Graph::default();
    for (id, side, connector) in nodes {
        g.node(id, Node { name: (*id).to_owned(), device: String::new(), side: *side, connector: *connector });
    }
    for (from, to, either) in edges {
        g.edge(Edge { from: (*from).to_owned(), to: (*to).to_owned(), by: "test".to_owned(), state: "ok".to_owned(), why: String::new(), either: *either });
    }
    g
}

fn ids(tree: &Value) -> Vec<&str> {
    tree["links"].as_array().unwrap().iter().map(|l| l["node"]["id"].as_str().unwrap()).collect()
}

#[test]
fn every_branch_of_a_split_is_drawn_and_a_loop_ends() {
    let g = graph(&[("a", Side::Unknown, false), ("b", Side::Unknown, false), ("c", Side::Unknown, false)], &[("a", "b", false), ("a", "c", false), ("b", "a", false)]);
    let down = g.walk("a", false).unwrap();
    assert_eq!(ids(&down), ["b", "c"]);
    assert_eq!(down["links"][0]["node"]["links"][0]["node"]["end"], "loop");
    assert!(g.walk("z", false).is_none());
}

#[test]
fn a_cable_with_no_direction_is_followed_both_ways_but_not_straight_back() {
    let g = graph(&[("a", Side::Unknown, true), ("b", Side::Unknown, true)], &[("a", "b", true)]);
    for up in [true, false] {
        for (from, to) in [("a", "b"), ("b", "a")] {
            let tree = g.walk(from, up).unwrap();
            assert_eq!(ids(&tree), [to]);
            assert_eq!(tree["links"][0]["node"]["links"], json!([]), "no false loop");
        }
    }
}

#[test]
fn where_nothing_is_known_is_marked() {
    let g = graph(&[("in", Side::Takes, true), ("out", Side::Gives, true), ("mic", Side::Unknown, false), ("desk", Side::Takes, false)], &[("out", "in", false)]);
    let up = g.walk("in", true).unwrap();
    assert_eq!(up["links"][0]["node"]["end"], "gap", "what feeds an output inside its device is not known");
    assert_eq!(g.walk("desk", true).unwrap()["note"], "Nothing Relay knows feeds this.");
    assert_eq!(g.walk("mic", true).unwrap()["end"], "", "a patch point is a source");
    assert_eq!(g.walk("out", true).unwrap()["note"], "Relay does not know what feeds this inside the device.", "said from the point itself too");
    let loose = graph(&[("x", Side::Unknown, true)], &[]);
    assert_eq!(loose.walk("x", true).unwrap()["note"], "No cable is recorded into this connector.");
    assert_eq!(loose.walk("x", false).unwrap()["note"], "No cable is recorded out of this connector.");
}

#[test]
fn a_hop_said_twice_is_one_and_the_points_are_listed_by_device_then_name() {
    let mut g = Graph::default();
    for (id, name, device) in [("1", "b", "Hub"), ("2", "a", "Hub"), ("3", "z", "Amp")] {
        g.node(id, Node { name: name.to_owned(), device: device.to_owned(), ..Node::default() });
    }
    for (from, to, by) in [("1", "2", "one"), ("1", "2", "one"), ("1", "2", "two"), ("1", "3", "one"), ("3", "2", "one")] {
        g.edge(Edge { from: from.to_owned(), to: to.to_owned(), by: by.to_owned(), ..Edge::default() });
    }
    assert_eq!(ids(&g.walk("1", false).unwrap()), ["2", "2", "3"], "who said it tells two hops apart");
    let down = g.walk("1", false).unwrap();
    assert_eq!((down["links"][0]["by"].as_str(), down["links"][1]["by"].as_str()), (Some("one"), Some("two")));
    assert_eq!(ids(&g.walk("2", true).unwrap()), ["1", "1", "3"]);
    let listed: Vec<String> = g.points().iter().map(|p| format!("{} {} {}", p["id"], p["device"], p["name"])).collect();
    assert_eq!(listed, [r#""3" "Amp" "z""#, r#""2" "Hub" "a""#, r#""1" "Hub" "b""#]);
}

#[test]
fn a_fault_replaces_a_plain_ok_between_the_same_two_points() {
    for faults_last in [true, false] {
        let mut g = graph(&[("a", Side::Unknown, false), ("b", Side::Unknown, false)], &[]);
        let edge = |by: &str, state: &str| Edge { from: "a".to_owned(), to: "b".to_owned(), by: by.to_owned(), state: state.to_owned(), ..Edge::default() };
        let mut said = [edge("route", "ok"), edge("desk", "muted")];
        if !faults_last {
            said.reverse();
        }
        for e in said {
            g.edge(e);
        }
        let down = g.walk("a", false).unwrap();
        assert_eq!((ids(&down), down["links"][0]["state"].as_str()), (vec!["b"], Some("muted")));
    }
}

#[test]
fn a_hop_to_itself_or_to_nowhere_is_dropped_and_a_wide_matrix_is_cut_off() {
    let g = graph(&[("a", Side::Unknown, false)], &[("a", "a", false), ("a", "gone", false)]);
    assert_eq!(g.walk("a", false).unwrap()["links"], json!([]));

    let names: Vec<String> = (0..=MAX_HOPS + 1).map(|n| format!("n{n}")).collect();
    let mut nodes = vec![("a", Side::Unknown, false)];
    nodes.extend(names.iter().map(|n| (n.as_str(), Side::Unknown, false)));
    let edges: Vec<(&str, &str, bool)> = names.iter().map(|n| ("a", n.as_str(), false)).collect();
    let down = graph(&nodes, &edges).walk("a", false).unwrap();
    assert_eq!((ids(&down).len(), down["end"].as_str()), (MAX_HOPS, Some("more")));
}
