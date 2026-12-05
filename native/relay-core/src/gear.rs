//! Gear, ports and cables as a module sees them (#547, #540, #541, #665). Core owns the tables (`relay-show`'s registry), so
//! the server hands a module this trait (`Host::provide`, `"core.gear"`) and the module never touches them. A module knows its
//! own boxes by a key such as `"<module>:<id>"`.

use std::collections::HashMap;
use std::sync::Arc;

use crate::future::BoxFuture;

/// The database is down, or the change was refused: `key` names the refusal (`"exists"`, `"no_cable"`, ...).
#[derive(Debug, PartialEq, Eq)]
pub enum GearError {
    Refused { key: &'static str, sentence: &'static str },
    Unavailable,
}

pub type GearResult<T> = Result<T, GearError>;

/// One piece of gear.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GearItem {
    pub id: i64,
    /// Every key it is known by.
    pub keys: Vec<String>,
    pub name: String,
    /// An operator typed the name.
    pub named: bool,
    pub model: String,
    /// The picture its module draws it with; `""` picks one.
    pub drawing: String,
    /// `"rack"` in a rack, `"shelf"` in a place outside any rack, `""` neither.
    pub place: &'static str,
    /// Its order in its rack.
    pub position: i64,
}

/// One end of a cable: the port `key` on the gear `gear`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PortEnd {
    pub gear: i64,
    pub key: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CableItem {
    pub id: i64,
    /// `"cable:relay:<id>"`.
    pub reference: String,
    pub a: PortEnd,
    pub b: PortEnd,
    /// `"operator"`, or the module that reports it.
    pub by: String,
    pub reported: bool,
    pub note: String,
}

pub trait Gear: Send + Sync + 'static {
    fn find<'a>(&'a self, key: &'a str) -> BoxFuture<'a, GearResult<Option<GearItem>>>;
    /// The gear these keys stand for, made when none has been seen. Keys two records hold merge them.
    fn adopt<'a>(&'a self, keys: &'a [String], name: &'a str, kind: &'a str) -> BoxFuture<'a, GearResult<GearItem>>;
    fn rename<'a>(&'a self, gear: i64, name: &'a str) -> BoxFuture<'a, GearResult<()>>;
    /// What the module knows about its own box. An empty `model` keeps the one held.
    fn details<'a>(&'a self, gear: i64, kind: &'a str, model: &'a str, drawing: &'a str) -> BoxFuture<'a, GearResult<()>>;
    /// Move it to `"rack"` (the rack `rack` in the place `room`, unless it is in a rack already), `"shelf"` (the place `room`) or `""`.
    fn set_place<'a>(&'a self, gear: i64, place: &'a str, rack: &'a str, room: &'a str) -> BoxFuture<'a, GearResult<()>>;
    /// Its order in its rack; `None` puts it last.
    fn set_position(&self, gear: i64, position: Option<i64>) -> BoxFuture<'_, GearResult<()>>;
    /// Let go of a key; the gear stays.
    fn forget_key<'a>(&'a self, key: &'a str) -> BoxFuture<'a, GearResult<()>>;
    /// The operator's notes on its ports, by port key.
    fn notes(&self, gear: i64) -> BoxFuture<'_, GearResult<HashMap<String, String>>>;
    /// The note on one port, making the port when it is new. Empty text clears it.
    fn set_note<'a>(&'a self, end: &'a PortEnd, note: &'a str) -> BoxFuture<'a, GearResult<()>>;
    /// Every cable, oldest first.
    fn cables(&self) -> BoxFuture<'_, GearResult<Vec<CableItem>>>;
    /// An operator's cable between two ports, making either port when it is new.
    fn cable_add<'a>(&'a self, a: &'a PortEnd, b: &'a PortEnd) -> BoxFuture<'a, GearResult<()>>;
    fn cable_remove(&self, cable: i64) -> BoxFuture<'_, GearResult<()>>;
}

/// What the server provides under [`GEAR`], boxed so a module can name the type.
pub struct GearCap(pub Arc<dyn Gear>);

/// The capability name (`Host::provide`, `Host::using`).
pub const GEAR: &str = "core.gear";
