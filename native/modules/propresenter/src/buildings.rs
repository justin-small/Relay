//! A ProPresenter computer per building (#1026). A building whose computer is not the church's primary gets a follower of
//! its own, with its own lyrics and timers feeds and its own link to that building's plan. Control, songs, the lobby,
//! signage and slide tags stay with the church's primary. A church with one building has none of these.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::feeds::{LyricsFeed, TimersFeed};
use crate::follower::{Follower, MakeClient, Timing};
use crate::pclink::Link;
use crate::routes::Ctx;
use crate::settings;
use crate::slidetags::Tags;

/// How often the computers' buildings are looked at again.
const LOOK: Duration = Duration::from_secs(1);

struct Own {
    ctx: Ctx,
    run: tokio::task::JoinHandle<()>,
}

impl Drop for Own {
    fn drop(&mut self) {
        self.ctx.follower.shutdown();
        self.ctx.link.cancel();
        self.run.abort();
        self.ctx.lyrics.close();
        self.ctx.timers.close();
    }
}

#[derive(Default)]
pub struct Buildings {
    own: Mutex<BTreeMap<String, Own>>,
}

impl Buildings {
    fn own(&self) -> MutexGuard<'_, BTreeMap<String, Own>> {
        self.own.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What serves `building`: its own computer's follower and feeds, else the church's.
    pub fn ctx(&self, church: &Ctx, building: &str) -> Ctx {
        self.own().get(building).map_or_else(|| church.clone(), |o| o.ctx.clone())
    }

    /// The buildings' followers, apart from the church's.
    pub fn followers(&self) -> Vec<Arc<Follower>> {
        self.own().values().map(|o| Arc::clone(&o.ctx.follower)).collect()
    }

    pub fn links(&self) -> Vec<Arc<Link>> {
        self.own().values().map(|o| Arc::clone(&o.ctx.link)).collect()
    }

    pub fn clear(&self) {
        self.own().clear();
    }

    /// Start and stop followers as computers are put in buildings, until the host shuts down or the task is aborted.
    pub async fn run(self: Arc<Self>, church: Ctx, maker: MakeClient, timing: Timing) {
        let shutdown = church.host.shutdown.clone();
        loop {
            self.look(&church, &maker, &timing);
            tokio::select! {
                () = shutdown.wait() => return,
                () = tokio::time::sleep(LOOK) => {}
            }
        }
    }

    fn look(&self, church: &Ctx, maker: &MakeClient, timing: &Timing) {
        let wanted = settings::buildings_with_computers(&church.follower.settings());
        let mut own = self.own();
        own.retain(|building, _| wanted.contains(building));
        for building in wanted {
            own.entry(building.clone()).or_insert_with(|| {
                // Its own tags: a slide tag acts from the church's computer only.
                let follower = Follower::for_building(church.host.clone(), Arc::clone(maker), timing.clone(), Tags::new(), &building);
                let mut ctx = church.clone();
                ctx.lyrics = LyricsFeed::new(Arc::clone(&follower));
                ctx.timers = TimersFeed::new(Arc::clone(&follower));
                ctx.link = Link::new(Arc::clone(&follower));
                ctx.follower = Arc::clone(&follower);
                ctx.link.start();
                Own { ctx, run: tokio::spawn(follower.run()) }
            });
        }
    }
}
