//! Whatever comes down the line, a reply stays bounded and says only what it can stand behind.

use quickcheck::quickcheck;
use relay_module_furman::proto::{ack, Query, Reply, Request, LINES_MAX, LINE_MAX, UNIT_MAX};

fn requests() -> [Request; 4] {
    [Request::Ask(Query::RollCall), Request::Ask(Query::Status(0)), Request::Ask(Query::Id(0)), Request::Ask(Query::Voltage(0))]
}

quickcheck! {
    fn any_bytes_give_a_bounded_reply(pieces: Vec<Vec<u8>>, header: bool) -> bool {
        requests().into_iter().all(|request| {
            let mut reply = Reply::new(request);
            if header {
                reply.push(b"$ACK 0, STATUS\r");
            }
            for piece in &pieces {
                reply.push(piece);
            }
            let _ = (reply.done(), reply.whole(), reply.fields(), reply.id());
            reply.lines.len() <= LINES_MAX
                && reply.events.len() <= LINES_MAX
                && reply.lines.iter().all(|l| l.len() <= LINE_MAX && l.chars().all(|c| !c.is_control()))
                && reply.roll().iter().all(|u| u.unit <= UNIT_MAX)
                && reply.value().is_none_or(|v| (0.0..=100_000.0).contains(&v))
        })
    }

    fn any_line_names_no_unit_past_the_last(line: String) -> bool {
        ack(&line).is_none_or(|(unit, _)| unit <= UNIT_MAX) && ack(&format!("$ACK {line}")).is_none_or(|(unit, _)| unit <= UNIT_MAX)
    }
}
