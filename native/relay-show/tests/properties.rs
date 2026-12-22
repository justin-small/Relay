//! Properties that hold for any input.

use quickcheck::quickcheck;
use relay_show::boards::{self, Choices};
use relay_show::trace::{Edge, Graph, Node, MAX_DEPTH, MAX_HOPS};
use serde_json::{json, Value};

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

    /// Saving something else about a board never changes what a widget uses, offered or not.
    fn renaming_a_board_leaves_every_setting(choice: String, offered: Vec<String>) -> bool {
        let definition = json!({"type": "lighting.cue", "kind": "button", "fields": [
            {"key": "cue", "type": "select", "options": offered.iter().take(5).map(|o| json!([o, o])).collect::<Vec<_>>()}]});
        let cat = boards::catalogue(&Choices::default(), &boards::clean_definition(&definition, "lighting").into_iter().collect::<Vec<_>>(), &[]);
        let choice: String = choice.chars().take(80).collect();
        let stored = json!({"id": "b", "pages": [{"items": [{"id": "i", "type": "lighting.cue", "props": {"cue": choice}}]}]});
        let board = boards::clean_board(&stored, None, None);
        boards::update(&board, &json!({"name": "Other"}), &cat).is_ok_and(|saved| {
            let (before, after) = (&board["pages"][0]["items"][0]["props"], &saved["pages"][0]["items"][0]["props"]);
            choice.is_empty() || before == after
        })
    }
}
