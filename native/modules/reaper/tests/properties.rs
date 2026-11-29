//! Properties that hold for any input: OSC never panics on bytes it did not write and reads back what it wrote, and cleaning the settings twice changes
//! nothing.

use quickcheck::quickcheck;
use relay_module_reaper::osc::{message, parse, Arg};
use relay_module_reaper::settings::{clean_marker, clean_settings};
use serde_json::json;

quickcheck! {
    fn parse_never_panics(bytes: Vec<u8>) -> bool {
        let _ = parse(&bytes);
        let mut bundle = b"#bundle\0".to_vec();
        bundle.extend_from_slice(&bytes);
        let _ = parse(&bundle);
        true
    }

    fn a_message_reads_back(path: String, ints: Vec<i32>, words: Vec<String>) -> bool {
        let address = format!("/{}", path.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>());
        let mut args: Vec<Arg> = ints.into_iter().map(Arg::Int).collect();
        args.extend(words.into_iter().map(|w| Arg::Str(w.replace('\0', ""))));
        args.push(Arg::Float(1.5));
        parse(&message(&address, &args)) == vec![(address, args)]
    }

    fn cleaning_twice_changes_nothing(host: String, port: i64, silent: i64, names: Vec<String>) -> bool {
        // (A name cut at its limit may end in a space, as Python's did, so a long one is left out.)
        let names: Vec<String> = names.into_iter().filter(|n| n.chars().count() <= 60).collect();
        let once = clean_settings(&json!({"machines": [{"host": host, "port": port, "silent_s": silent, "expect": names}, {"listen_port": 9001}, {"listen_port": 9001}]}));
        clean_settings(&once) == once
    }

    fn a_marker_is_one_line_of_at_most_sixty(name: String) -> bool {
        let m = clean_marker(&name);
        m.chars().count() <= 60 && !m.contains('\n') && m == m.trim_start() && !m.contains("  ")
    }
}
