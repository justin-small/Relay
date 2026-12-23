//! The Furman Contractor Series command set ("Command Set / Protocol Specifications", rev. 2-10-14), as far as this module
//! uses it: what is sent, and what the lines that come back mean. Nothing here touches a connection.
//!
//! Messages are ASCII ending in CR. Commands start `!`, queries `?`, replies `$`, events `*`. A query's reply ends with
//! `<EOT>`, which is taken as either the EOT character (04h) or those five letters.

use std::collections::BTreeMap;

/// Secondary sequencers Relay follows beyond the primary (0).
pub const UNIT_MAX: u8 = 31;
/// The longest line taken as a reply; the sequencer's own buffer is 32 characters.
pub const LINE_MAX: usize = 256;
/// The most lines one reply may have.
pub const LINES_MAX: usize = 96;
/// The three switched (DELAY) outlets of a rack sequencer.
pub const OUTLETS: u8 = 3;
/// Where a line may end. `<EOT>` with no CR after it must end one too.
pub const ENDS: [&[u8]; 5] = [b"\r", b"\n", b"\x04", b"\x00", b"<EOT>"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Query {
    RollCall,
    Id(u8),
    Status(u8),
    Settings(u8),
    Voltage(u8),
    Current(u8),
    Power(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// `None` is the whole chain.
    SequenceOn(Option<u8>),
    SequenceOff(Option<u8>),
    /// Without a number the primary alone would act, so this module always names the unit.
    AllOff(u8),
    BankOn(u8, u8),
    BankOff(u8, u8),
    /// Gives every secondary its unit number again.
    Enumerate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Ask(Query),
    Do(Action),
}

impl Request {
    /// The bytes sent.
    pub fn wire(self) -> String {
        let numbered = |verb: &str, unit: Option<u8>| unit.map_or_else(|| format!("{verb}\r"), |n| format!("{verb} {n}\r"));
        match self {
            Self::Ask(Query::RollCall) => "?ROLLCALL\r".to_owned(),
            Self::Ask(Query::Id(n)) => numbered("?ID", Some(n)),
            Self::Ask(Query::Status(n)) => numbered("?STATUS", Some(n)),
            Self::Ask(Query::Settings(n)) => numbered("?SETTINGS", Some(n)),
            Self::Ask(Query::Voltage(n)) => numbered("?VOLTAGE", Some(n)),
            Self::Ask(Query::Current(n)) => numbered("?CURRENT", Some(n)),
            Self::Ask(Query::Power(n)) => numbered("?POWER", Some(n)),
            Self::Do(Action::SequenceOn(n)) => numbered("!SEQ_ON", n),
            Self::Do(Action::SequenceOff(n)) => numbered("!SEQ_OFF", n),
            Self::Do(Action::AllOff(n)) => numbered("!ALL_OFF", Some(n)),
            Self::Do(Action::BankOn(n, o)) => format!("!BANK_ON {n} {o}\r"),
            Self::Do(Action::BankOff(n, o)) => format!("!BANK_OFF {n} {o}\r"),
            Self::Do(Action::Enumerate) => "!ENUMERATE\r".to_owned(),
        }
    }

    /// The unit whose replies answer this; `None` when any unit may speak.
    fn unit(self) -> Option<u8> {
        match self {
            Self::Ask(Query::RollCall) | Self::Do(Action::Enumerate) => None,
            Self::Ask(Query::Id(n) | Query::Status(n) | Query::Settings(n) | Query::Voltage(n) | Query::Current(n) | Query::Power(n))
            | Self::Do(Action::AllOff(n) | Action::BankOn(n, _) | Action::BankOff(n, _)) => Some(n),
            Self::Do(Action::SequenceOn(n) | Action::SequenceOff(n)) => n,
        }
    }

    /// What follows `$ACK n,` (or `$`) in a reply to this.
    fn word(self) -> &'static str {
        match self {
            Self::Ask(Query::RollCall) | Self::Do(Action::Enumerate) => "",
            Self::Ask(Query::Id(_)) => "ID",
            Self::Ask(Query::Status(_)) => "STATUS",
            Self::Ask(Query::Settings(_)) => "SETTINGS",
            Self::Ask(Query::Voltage(_)) => "VOLTAGE=",
            Self::Ask(Query::Current(_)) => "CURRENT=",
            Self::Ask(Query::Power(_)) => "WATTS=",
            Self::Do(Action::SequenceOn(_)) => "SEQ_ON_DONE",
            Self::Do(Action::SequenceOff(_)) => "SEQ_OFF_DONE",
            Self::Do(Action::AllOff(_)) => "ALL_OFF",
            Self::Do(Action::BankOn(..)) => "BANK_ON",
            Self::Do(Action::BankOff(..)) => "BANK_OFF",
        }
    }
}

/// `$ACK 3, STATUS` as `(3, "STATUS")`. The spec writes the comma with and without spaces, and not at all for voltage.
pub fn ack(line: &str) -> Option<(u8, &str)> {
    let rest = line.strip_prefix("$ACK")?.trim_start();
    let digits = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    let (number, after) = rest.split_at_checked(digits)?;
    let unit = number.parse::<u8>().ok().filter(|n| *n <= UNIT_MAX)?;
    Some((unit, after.trim_start_matches([' ', ',']).trim_end()))
}

/// A unit a roll call (or enumeration) lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub unit: u8,
    pub model: String,
    pub last: bool,
}

fn listed(line: &str) -> Option<Listed> {
    let (unit, rest) = ack(line)?;
    let (rest, last) = rest.strip_suffix("LAST").map_or((rest, false), |r| (r, true));
    let model = plain(rest.trim_end_matches([' ', ',']), 24);
    (model.starts_with("CN-")).then_some(Listed { unit, model, last })
}

/// What a device said, safe to keep and show: printable ASCII, bounded.
pub fn plain(text: &str, most: usize) -> String {
    text.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(most).collect::<String>().trim().to_owned()
}

/// Why a command was not carried out, from the two messages the spec names (and the `INVALID COMMAND` some firmware says).
fn refusal(line: &str) -> Option<&'static str> {
    if line.contains("COMMAND CONFLICT") {
        Some("The sequencer says its current state does not allow that: check its key switch and force off input.")
    } else if line.contains("INVALID PARAMETER") || line.contains("INVALID COMMAND") {
        Some("The sequencer does not take that command for that unit or outlet.")
    } else {
        None
    }
}

/// A reply being gathered, a line at a time.
#[derive(Debug)]
pub struct Reply {
    request: Request,
    /// The reply's own lines: the header first.
    pub lines: Vec<String>,
    /// `*` lines that arrived while waiting.
    pub events: Vec<String>,
    pub refused: Option<&'static str>,
    ended: bool,
}

impl Reply {
    pub fn new(request: Request) -> Self {
        Self { request, lines: Vec::new(), events: Vec::new(), refused: None, ended: false }
    }

    /// One piece of what arrived, with the terminator still on it.
    pub fn push(&mut self, raw: &[u8]) {
        let eot = raw.ends_with(b"\x04") || raw.ends_with(b"<EOT>");
        let body = raw.strip_suffix(b"<EOT>").unwrap_or(raw);
        let line = plain(&String::from_utf8_lossy(body), LINE_MAX);
        if !line.is_empty() {
            self.line(line);
        }
        // An EOT left over from the reply before is no end of this one.
        self.ended |= eot && !self.lines.is_empty();
    }

    fn line(&mut self, line: String) {
        if line.starts_with('*') {
            if self.events.len() < LINES_MAX {
                self.events.push(line);
            }
            return;
        }
        if let Some(why) = refusal(&line) {
            self.refused = Some(why);
            return;
        }
        let starts = match self.request {
            Request::Ask(Query::RollCall) | Request::Do(Action::Enumerate) => listed(&line).is_some(),
            _ if !self.lines.is_empty() => true,
            // The chain-wide sequence commands are answered without a unit: `$SEQ_ON_DONE`.
            Request::Do(Action::SequenceOn(None) | Action::SequenceOff(None)) => line.strip_prefix('$') == Some(self.request.word()),
            _ => ack(&line).is_some_and(|(unit, rest)| Some(unit) == self.request.unit() && rest.starts_with(self.request.word())),
        };
        // A new `$` line inside a reply is a late answer to something else.
        let stray = !self.lines.is_empty() && line.starts_with('$') && !matches!(self.request, Request::Ask(Query::RollCall) | Request::Do(Action::Enumerate));
        if starts && !stray && self.lines.len() < LINES_MAX {
            self.lines.push(line);
        }
    }

    /// Everything this reply must hold is here, so only its end may still be to come.
    pub fn whole(&self) -> bool {
        let has = |key: &str| self.lines.iter().any(|l| field(l).is_some_and(|(k, _)| k == key));
        match self.request {
            Request::Ask(Query::RollCall) | Request::Do(Action::Enumerate) => self.lines.iter().any(|l| listed(l).is_some_and(|u| u.last)),
            Request::Ask(Query::Status(_)) => ["PROTECT", "ALARM", "BANK1", "BANK2", "BANK3"].iter().all(|k| has(k)),
            Request::Ask(Query::Settings(_)) => has("KEY"),
            // Brand, model, serial number, firmware and its date follow the header.
            Request::Ask(Query::Id(_)) => self.lines.len() > 5,
            _ => !self.lines.is_empty(),
        }
    }

    /// Nothing more is worth waiting for.
    pub fn done(&self) -> bool {
        if self.refused.is_some() {
            return true;
        }
        match self.request {
            Request::Do(Action::Enumerate) => self.whole(),
            Request::Do(_) => !self.lines.is_empty(),
            // Some firmware sends an EOT part way through a status reply, so the end counts only once the fields are in.
            Request::Ask(_) => self.ended && self.whole(),
        }
    }

    pub fn roll(&self) -> Vec<Listed> {
        let mut units: BTreeMap<u8, Listed> = BTreeMap::new();
        for found in self.lines.iter().filter_map(|l| listed(l)) {
            units.insert(found.unit, found);
        }
        units.into_values().collect()
    }

    /// The `KEY=VALUE` lines after the header.
    pub fn fields(&self) -> BTreeMap<String, String> {
        self.lines.iter().skip(1).filter_map(|l| field(l)).map(|(k, v)| (k.to_owned(), v.to_owned())).collect()
    }

    /// The number in `VOLTAGE=118.3`, `CURRENT=2.4` or `WATTS=1325`.
    pub fn value(&self) -> Option<f64> {
        let (_, rest) = ack(self.lines.first()?)?;
        let number = rest.strip_prefix(self.request.word())?.trim().parse::<f64>().ok()?;
        (number.is_finite() && (0.0..=100_000.0).contains(&number)).then_some(number)
    }

    /// `(model, serial number, firmware)`.
    pub fn id(&self) -> (String, String, String) {
        let line = |n: usize| self.lines.get(n).map_or_default(|l| plain(l, 32));
        (line(2), line(3), line(4))
    }
}

fn field(line: &str) -> Option<(&str, &str)> {
    line.split_once('=').map(|(k, v)| (k.trim(), v.trim()))
}
