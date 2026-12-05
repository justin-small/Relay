//! `relay-core`'s [`Gear`] on `relay-show`'s registry: what a module sees of core's gear, ports and cables.

use std::collections::HashMap;
use std::sync::Arc;

use relay_core::future::BoxFuture;
use relay_core::gear::{CableItem, Gear, GearError, GearItem, GearResult, PortEnd};
use relay_show::gear::{self, Registry};
use relay_show::screens::{Error, Screens};

pub struct CoreGear {
    pub gear: Arc<Registry>,
    pub places: Screens,
}

fn err(e: Error) -> GearError {
    match e {
        Error::Refused(key) => GearError::Refused { key, sentence: gear::sentence(key) },
        Error::Unavailable(why) => {
            tracing::info!("gear: the database is not available ({why})");
            GearError::Unavailable
        }
    }
}

impl CoreGear {
    async fn item(&self, g: gear::Gear) -> Result<GearItem, Error> {
        let place = if g.rack_id.is_some() { "rack" } else if g.place_id.is_some() { "shelf" } else { "" };
        Ok(GearItem { id: g.id, keys: self.gear.keys_of(g.id).await?, name: g.name, named: g.named, model: g.model, drawing: g.drawing, place, position: g.position })
    }

    async fn port(&self, end: &PortEnd) -> Result<i64, Error> {
        Ok(match self.gear.port_by_key(end.gear, &end.key).await? {
            Some(p) => p.id,
            None => self.gear.port_adopt(end.gear, &end.key, "", "", "", false).await?.id,
        })
    }

    async fn place(&self, gid: i64, place: &str, rack: &str, room: &str) -> Result<(), Error> {
        let held = self.gear.by_id(gid).await?.ok_or(Error::Refused("no_gear"))?;
        let room = match place {
            "" => None,
            _ => self.places.place_add(room).await?["id"].as_i64(),
        };
        if place == "rack" {
            if held.rack_id.is_none() {
                let rack = self.gear.rack_add(room.unwrap_or(0), rack).await?;
                let position = self.gear.next_position(Some(rack)).await?;
                self.gear.set_rack(gid, rack, position).await?;
            }
            Ok(())
        } else {
            self.gear.set_place(gid, room).await
        }
    }
}

impl Gear for CoreGear {
    fn find<'a>(&'a self, key: &'a str) -> BoxFuture<'a, GearResult<Option<GearItem>>> {
        Box::pin(async move {
            match self.gear.by_key(key).await.map_err(err)? {
                Some(g) => self.item(g).await.map(Some).map_err(err),
                None => Ok(None),
            }
        })
    }

    fn adopt<'a>(&'a self, keys: &'a [String], name: &'a str, kind: &'a str) -> BoxFuture<'a, GearResult<GearItem>> {
        Box::pin(async move {
            let g = self.gear.adopt(keys, name, kind, "", false).await.map_err(err)?;
            self.item(g).await.map_err(err)
        })
    }

    fn rename<'a>(&'a self, gear: i64, name: &'a str) -> BoxFuture<'a, GearResult<()>> {
        Box::pin(async move { self.gear.rename(gear, name).await.map_err(err) })
    }

    fn details<'a>(&'a self, gear: i64, kind: &'a str, model: &'a str, drawing: &'a str) -> BoxFuture<'a, GearResult<()>> {
        Box::pin(async move { self.gear.set_details(gear, kind, model, drawing).await.map_err(err) })
    }

    fn set_place<'a>(&'a self, gear: i64, place: &'a str, rack: &'a str, room: &'a str) -> BoxFuture<'a, GearResult<()>> {
        Box::pin(async move { self.place(gear, place, rack, room).await.map_err(err) })
    }

    fn set_position(&self, gear: i64, position: Option<i64>) -> BoxFuture<'_, GearResult<()>> {
        Box::pin(async move {
            let position = match position {
                Some(p) => p,
                None => {
                    let held = self.gear.by_id(gear).await.map_err(err)?.ok_or(Error::Refused("no_gear")).map_err(err)?;
                    self.gear.next_position(held.rack_id).await.map_err(err)?
                }
            };
            self.gear.set_position(gear, position).await.map_err(err)
        })
    }

    fn forget_key<'a>(&'a self, key: &'a str) -> BoxFuture<'a, GearResult<()>> {
        Box::pin(async move { self.gear.forget_key(key).await.map_err(err) })
    }

    fn notes(&self, gear: i64) -> BoxFuture<'_, GearResult<HashMap<String, String>>> {
        Box::pin(async move { Ok(self.gear.ports_of(gear).await.map_err(err)?.into_iter().filter(|p| !p.note.is_empty()).map(|p| (p.key, p.note)).collect()) })
    }

    fn set_note<'a>(&'a self, end: &'a PortEnd, note: &'a str) -> BoxFuture<'a, GearResult<()>> {
        Box::pin(async move {
            let port = self.port(end).await.map_err(err)?;
            self.gear.port_set_note(port, note).await.map_err(err)
        })
    }

    fn cables(&self) -> BoxFuture<'_, GearResult<Vec<CableItem>>> {
        Box::pin(async move {
            let end = |p: gear::Port| PortEnd { gear: p.gear_id, key: p.key };
            let cables = self.gear.cables().await.map_err(err)?;
            Ok(cables.into_iter().map(|c| CableItem { id: c.id, reference: gear::cable_ref(c.id), reported: c.reported(), a: end(c.a), b: end(c.b), by: c.by, note: c.note }).collect())
        })
    }

    fn cable_add<'a>(&'a self, a: &'a PortEnd, b: &'a PortEnd) -> BoxFuture<'a, GearResult<()>> {
        Box::pin(async move {
            let (a, b) = (self.port(a).await.map_err(err)?, self.port(b).await.map_err(err)?);
            self.gear.cable_add(a, b, "").await.map(|_| ()).map_err(err)
        })
    }

    fn cable_remove(&self, cable: i64) -> BoxFuture<'_, GearResult<()>> {
        Box::pin(async move { self.gear.cable_remove(cable).await.map_err(err) })
    }
}
