//! Properties that hold for any input: the ATEM parsers never panic on bytes the switcher did not write, a packet reads back what it wrote, the text wires
//! never panic and never lose a line, and cleaning the settings twice changes nothing.

use quickcheck::quickcheck;
use relay_module_blackmagic::atem as p;
use relay_module_blackmagic::discovery;
use relay_module_blackmagic::hyperdeck::DeckWire;
use relay_module_blackmagic::settings::{clean_config, clean_label, clean_settings};
use relay_module_blackmagic::textlink::{Flags, Wire};
use relay_module_blackmagic::videohub::HubWire;
use serde_json::json;

quickcheck! {
    fn atem_parsers_never_panic(bytes: Vec<u8>) -> bool {
        let _ = p::parse_header(&bytes);
        let _ = p::split_commands(&bytes);
        let _ = (p::parse_version(&bytes), p::parse_topology(&bytes), p::parse_input(&bytes), p::parse_tally(&bytes), p::parse_me_source(&bytes), p::parse_macro(&bytes));
        let _ = p::parse_product(&bytes);
        true
    }

    fn a_packet_reads_back(flags: u8, session: u16, ack: u16, id: u16, payload: Vec<u8>) -> bool {
        let payload: Vec<u8> = payload.into_iter().take(500).collect();
        let flags = u16::from(flags % 32);
        let raw = p::packet(flags, session, ack, 0, id, &payload);
        p::parse_header(&raw).is_ok_and(|h| h.flags == flags && h.session == session && h.ack == ack && h.id == id && h.payload == payload)
    }

    fn commands_read_back(name: u8, data: Vec<u8>) -> bool {
        let name = format!("C{}", format!("{:03}", name % 100).chars().take(3).collect::<String>());
        let data: Vec<u8> = data.into_iter().take(200).collect();
        p::split_commands(&p::command(&name, &data)) == vec![(name, data)]
    }

    fn the_mdns_reader_never_panics(bytes: Vec<u8>) -> bool {
        let _ = discovery::parse_records(&bytes);
        let _ = discovery::parse_txt(&bytes);
        true
    }

    fn the_text_wires_never_panic_and_use_whole_lines(bytes: Vec<u8>) -> bool {
        let (mut deck, mut hub) = (DeckWire::new(1.0), HubWire::new());
        let (mut fd, mut fh) = (Flags::default(), Flags::default());
        let (mut od, mut oh) = (Vec::new(), Vec::new());
        let (used_d, _) = deck.consume(&bytes, &mut fd, &mut od);
        let (used_h, _) = hub.consume(&bytes, &mut fh, &mut oh);
        let last_newline = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        used_d == last_newline && used_h == last_newline
    }

    fn a_label_is_one_short_line(text: String) -> bool {
        let l = clean_label(&json!(text));
        // (Like Python's, a control character taken out of the middle can leave two spaces side by side.)
        l.chars().count() <= 60 && !l.contains('\n') && !l.contains('\t')
    }

    fn cleaning_twice_changes_nothing(host: String, port: i64, offset: i64, names: Vec<String>) -> bool {
        // (A name cut at its limit may end in a space, as Python's did, so a long one is left out.)
        let names: Vec<String> = names.into_iter().filter(|n| n.chars().count() <= 30 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ')).collect();
        let raw = json!({"devices": [
            {"id": "a1", "host": host, "port": port, "tally_offset": offset, "name": names.first().cloned().unwrap_or_default()},
            {"id": "b2", "kind": "videohub", "host": "10.0.0.2", "presets": [{"id": "p1", "name": names.get(1).cloned().unwrap_or_default(), "routes": {"0": 1}}]},
        ], "cables": [{"id": "c1", "a": ["a1", "out1"], "b": ["b2", "in1"]}]});
        let once = clean_settings(&raw);
        let cfg = clean_config(&raw);
        clean_settings(&once) == once && clean_config(&cfg) == cfg
    }
}
