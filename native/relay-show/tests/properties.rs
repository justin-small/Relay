//! Properties that hold for any input.

use quickcheck::quickcheck;
use relay_show::trace::{Edge, Graph, Node, MAX_DEPTH, MAX_HOPS};
use serde_json::Value;

/// How many hops a tree draws and how deep it goes.
fn size(tree: &Value) -> (usize, usize) {
    tree["links"].as_array().into_iter().flatten().fold((0, 0), |(hops, deep), link| {
        let (h, d) = size(&link["node"]);
        (hops + h + 1, deep.max(d + 1))
    })
}

quickcheck! {
    /// Any tangle of hops, loops and undirected cables included, is walked in bounded size and depth.
    fn the_signal_walk_always_ends(hops: Vec<(u8, u8, bool)>, start: u8, up: bool) -> bool {
        let mut graph = Graph::default();
        for (from, to, either) in &hops {
            for id in [from, to] {
                graph.node(&id.to_string(), Node::default());
            }
            graph.edge(Edge { from: from.to_string(), to: to.to_string(), either: *either, ..Edge::default() });
        }
        graph.walk(&start.to_string(), up).is_none_or(|tree| {
            let (drawn, deep) = size(&tree);
            drawn <= MAX_HOPS && deep <= MAX_DEPTH
        })
    }
}
