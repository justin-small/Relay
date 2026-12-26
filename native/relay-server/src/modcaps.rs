//! What the server offers modules by name besides the panels (#666): the directory of teams and positions (`app/directory.py`) and the
//! channels (`app/channels.py`) as `relay_core::caps` shapes, so a module can ask for them with no import.
//!
//! Both read a copy that [`Directory::refresh`] / [`ChannelList::refresh`] bring up to date, because the caps' methods are plain
//! functions and the tables are read with `await`. A caller refreshes once, then reads.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use relay_audio::channels::Channels;
use relay_core::caps::{DIRECTORY_CHANGED, PLAN_CHANGED, team_ref, position_ref, Channel, ChannelCatalog, Described, DirItem, Directory, PlanCap, PCO, PLAN};
use relay_core::future::BoxFuture;
use relay_core::Host;
use serde_json::Value;
use sqlx::{Row, SqlitePool};


// ------------------------------------------------------------------------------------------------------------- directory
#[derive(Clone)]
struct Row_ {
    reference: String,
    kind: String,
    parent: String,
    name: String,
    missing: bool,
}

/// Teams and positions Planning Center lists, cached in `directory_items` so a saved name shows with the module off.
pub struct DirectoryStore {
    pool: SqlitePool,
    host: Host,
    items: Mutex<Vec<Row_>>,
}

impl DirectoryStore {
    pub fn new(pool: SqlitePool, host: Host) -> Arc<Self> {
        Arc::new(Self { pool, host, items: Mutex::new(Vec::new()) })
    }

    /// Hear the followed plans change and read Planning Center's teams and positions into the table (off the announcer's thread).
    pub fn listen(self: &Arc<Self>) {
        let me = Arc::downgrade(self);
        self.host.listen(
            "core",
            PLAN_CHANGED,
            Arc::new(move |_| {
                let Some(me) = me.upgrade() else { return };
                if tokio::runtime::Handle::try_current().is_ok() {
                    tokio::spawn(async move {
                        if let Err(e) = me.sync(PCO).await {
                            tracing::warn!("directory: could not update from Planning Center: {e}");
                        }
                    });
                }
            }),
        );
    }

    async fn reload(&self) -> Result<(), sqlx::Error> {
        let rows = sqlx::query("select ref, kind, parent, name, missing_at from directory_items where provider = ? order by lower(name), ref")
            .bind(PCO)
            .fetch_all(&self.pool)
            .await?;
        let items = rows
            .iter()
            .map(|r| Row_ {
                reference: r.get("ref"),
                kind: r.get("kind"),
                parent: r.get::<Option<String>, _>("parent").unwrap_or_default(),
                name: r.get("name"),
                missing: r.get::<Option<String>, _>("missing_at").is_some(),
            })
            .collect();
        *self.items.lock().unwrap_or_else(PoisonError::into_inner) = items;
        Ok(())
    }

    /// Read the provider's teams and positions into `directory_items`; `true` when something was added, renamed or went missing.
    /// Nothing happens while the provider is off or has listed nothing yet, so what was cached stays (`directory.sync`).
    pub async fn sync(&self, provider: &str) -> Result<bool, sqlx::Error> {
        let Some(plan) = self.host.using::<PlanCap>(PLAN) else { return Ok(false) };
        let catalog = (plan.teams)();
        if catalog.is_empty() || provider != PCO {
            return Ok(false);
        }
        // ref -> (kind, parent, name)
        let mut seen: BTreeMap<String, (&str, String, String)> = BTreeMap::new();
        for t in &catalog {
            let (id, name) = (text(t, "id"), text(t, "name"));
            if id.is_empty() || name.is_empty() {
                continue;
            }
            let tref = team_ref(&id);
            seen.insert(tref.clone(), ("team", String::new(), name));
            for p in t["positions"].as_array().into_iter().flatten() {
                let (pid, pname) = (text(p, "id"), text(p, "name"));
                if !pid.is_empty() && !pname.is_empty() {
                    seen.insert(position_ref(&id, &pid), ("position", tref.clone(), pname));
                }
            }
        }
        // Immediate: what is read here decides what is written, so no other writer may come between.
        let mut tx = relay_core::db::write(&self.pool).await?;
        let old: BTreeMap<String, (String, bool)> = sqlx::query("select ref, name, missing_at from directory_items where provider = ?")
            .bind(provider)
            .fetch_all(&mut *tx)
            .await?
            .iter()
            .map(|r| (r.get::<String, _>("ref"), (r.get::<String, _>("name"), r.get::<Option<String>, _>("missing_at").is_some())))
            .collect();
        let now = relay_auth::now();
        let mut changed = false;
        for (reference, (kind, parent, name)) in &seen {
            let parent_arg = (!parent.is_empty()).then_some(parent.as_str());
            match old.get(reference) {
                None => {
                    sqlx::query("insert into directory_items (ref, kind, provider, parent, name, seen_at) values (?, ?, ?, ?, ?, ?)")
                        .bind(reference).bind(*kind).bind(provider).bind(parent_arg).bind(name).bind(&now)
                        .execute(&mut *tx)
                        .await?;
                    changed = true;
                }
                Some((had, missing)) if had != name || *missing => {
                    sqlx::query("update directory_items set name = ?, parent = ?, seen_at = ?, missing_at = null where ref = ?")
                        .bind(name).bind(parent_arg).bind(&now).bind(reference)
                        .execute(&mut *tx)
                        .await?;
                    changed = true;
                }
                Some(_) => {}
            }
        }
        for (reference, (_, missing)) in &old {
            if !seen.contains_key(reference) && !missing {
                sqlx::query("update directory_items set missing_at = ? where ref = ?").bind(&now).bind(reference).execute(&mut *tx).await?;
                changed = true;
            }
        }
        tx.commit().await?;
        if changed {
            self.reload().await?;
            self.host.announce(DIRECTORY_CHANGED, provider);
        }
        Ok(changed)
    }

    fn rows(&self, kind: &str) -> Vec<Row_> {
        self.items.lock().unwrap_or_else(PoisonError::into_inner).iter().filter(|r| r.kind == kind).cloned().collect()
    }
}

fn text(v: &Value, key: &str) -> String {
    match &v[key] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

impl Directory for DirectoryStore {
    fn positions(&self) -> Vec<DirItem> {
        let teams: BTreeMap<String, String> = self.rows("team").into_iter().map(|t| (t.reference, t.name)).collect();
        self.rows("position")
            .into_iter()
            .map(|p| DirItem { team: teams.get(&p.parent).cloned().unwrap_or_default(), reference: p.reference, name: p.name, parent: p.parent, missing: p.missing })
            .collect()
    }

    fn teams(&self) -> Vec<DirItem> {
        self.rows("team")
            .into_iter()
            .map(|t| DirItem { reference: t.reference, name: t.name, parent: String::new(), team: String::new(), missing: t.missing })
            .collect()
    }

    fn item(&self, reference: &str) -> Option<DirItem> {
        let teams: BTreeMap<String, String> = self.rows("team").into_iter().map(|t| (t.reference, t.name)).collect();
        let items = self.items.lock().unwrap_or_else(PoisonError::into_inner);
        let r = items.iter().find(|r| r.reference == reference)?;
        Some(DirItem { reference: r.reference.clone(), name: r.name.clone(), parent: r.parent.clone(), team: teams.get(&r.parent).cloned().unwrap_or_default(), missing: r.missing })
    }

    fn describe(&self, reference: &str, saved: &str) -> Described {
        if reference.is_empty() {
            return Described { name: saved.to_owned(), missing: false, unmatched: !saved.is_empty() };
        }
        let got = self.items.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|r| r.reference == reference).cloned();
        Described { name: got.as_ref().map(|g| g.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| saved.to_owned()), missing: got.is_some_and(|g| g.missing), unmatched: false }
    }

    fn knows(&self, reference: &str) -> bool {
        self.items.lock().unwrap_or_else(PoisonError::into_inner).iter().any(|r| r.reference == reference)
    }

    fn refresh(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            // What Planning Center lists now, else what was cached (`directory.items`).
            if let Err(e) = self.sync(PCO).await {
                tracing::warn!("directory: sync failed: {e}");
            }
            if let Err(e) = self.reload().await {
                tracing::warn!("directory: could not read the cache: {e}");
            }
        })
    }
}

// -------------------------------------------------------------------------------------------------------------- channels
#[derive(Default)]
struct Held {
    generation: Option<u64>,
    /// Every channel (one per merged group) with its kind.
    all: Vec<(String, Channel)>,
    merges: HashMap<i64, Option<i64>>,
    /// Provider to `{key: channel ref}`.
    refs: HashMap<String, HashMap<String, String>>,
    read: Option<Instant>,
}

/// How long a listing is trusted with nothing written through core's channels: other routes write the same tables.
const CHANNELS_AGE: Duration = Duration::from_secs(1);

/// The channels core holds. One listing is kept and read again when a channel has been written, or after [`CHANNELS_AGE`].
pub struct ChannelList {
    channels: Arc<Channels>,
    held: Mutex<Held>,
}

impl ChannelList {
    pub fn new(channels: Arc<Channels>) -> Arc<Self> {
        Arc::new(Self { channels, held: Mutex::new(Held::default()) })
    }

    /// `{channel ref: name shown}` for every channel, a merged-away ref included.
    pub fn names(&self) -> HashMap<String, String> {
        let ids: Vec<i64> = self.held.lock().unwrap_or_else(PoisonError::into_inner).merges.keys().copied().collect();
        ids.into_iter().map(relay_audio::channels::reference).filter_map(|r| self.by_ref(&r).map(|c| (r, c.shown))).collect()
    }
}

fn shape(c: &relay_audio::channels::Channel) -> Channel {
    Channel { reference: c.reference(), shown: c.shown.clone(), number: c.number.map(|n| n.to_string()), missing: c.missing, direction: c.direction.clone() }
}

impl ChannelCatalog for ChannelList {
    fn by_ref(&self, reference: &str) -> Option<Channel> {
        let mut id = relay_core::caps::channel_id(reference)?;
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        // A merged-away ref still works: follow it to the channel it went into.
        let mut seen = HashSet::new();
        while let Some(Some(next)) = held.merges.get(&id) {
            if !seen.insert(id) {
                return None;
            }
            id = *next;
        }
        let want = relay_audio::channels::reference(id);
        held.all.iter().find(|(_, c)| c.reference == want).map(|(_, c)| c.clone())
    }

    fn audio(&self) -> Vec<Channel> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner).all.iter().filter(|(kind, _)| kind == "audio").map(|(_, c)| c.clone()).collect()
    }

    fn refs(&self, provider: &str) -> HashMap<String, String> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner).refs.get(provider).cloned().unwrap_or_default()
    }

    fn refresh(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let generation = self.channels.generation();
            {
                let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
                if held.generation == Some(generation) && held.read.is_some_and(|at| at.elapsed() < CHANNELS_AGE) {
                    return;
                }
            }
            match (self.channels.listing("").await, self.channels.merges().await) {
                (Ok(all), Ok(merges)) => {
                    let mut refs: HashMap<String, HashMap<String, String>> = HashMap::new();
                    for c in &all {
                        for e in &c.ends {
                            refs.entry(e.provider.clone()).or_default().insert(e.key.clone(), c.reference());
                        }
                    }
                    let all = all.iter().map(|c| (c.kind.clone(), shape(c))).collect();
                    *self.held.lock().unwrap_or_else(PoisonError::into_inner) = Held { generation: Some(generation), all, merges, refs, read: Some(Instant::now()) };
                }
                (Err(e), _) | (_, Err(e)) => tracing::warn!("channels: could not list them: {e}"),
            }
        })
    }
}

// ------------------------------------------------------------------------------------------------ stream status and alert buttons
/// The shared stream status, as a module publishes into it (`relay_core::caps::StreamBoard`).
pub struct StreamBoardForModules(pub Arc<crate::status::StreamStatus>);

impl relay_core::caps::StreamBoard for StreamBoardForModules {
    fn publish(&self, source: &str, e: relay_core::caps::StreamEntry) -> Result<(), &'static str> {
        self.0.publish(source, crate::status::Publish { label: &e.label, on_air: e.on_air, health: &e.health, live_since: e.live_since, viewers: e.viewers, detail: &e.detail })
    }

    fn clear(&self, source: &str) {
        self.0.clear(source);
    }

    fn recording(&self, source: &str, since: Option<f64>) {
        self.0.recording(source, since);
    }

    fn on_air(&self) -> Option<bool> {
        self.0.on_air()
    }

    fn others_on_air(&self, source: &str) -> bool {
        self.0.entries(true).iter().any(|e| e["source"] != source && e["on_air"] == serde_json::Value::Bool(true))
    }
}

/// The operator's alert buttons, as a module that raises one needs them.
pub struct AlertButtonsForModules(pub Arc<relay_show::alerts::Alerts>);

impl relay_core::caps::AlertButtons for AlertButtonsForModules {
    fn buttons(&self) -> Vec<(String, String)> {
        self.0.settings()["buttons"].as_array().into_iter().flatten().filter_map(|b| Some((b["id"].as_str()?.to_owned(), b["name"].as_str().unwrap_or("").to_owned()))).collect()
    }

    fn exists(&self, id: &str) -> bool {
        self.0.button(id).is_some()
    }

    fn is_on(&self, id: &str) -> bool {
        self.0.is_on(id)
    }

    fn press(&self, id: &str, sender: &str) -> bool {
        self.0.press(id, sender, None).is_ok()
    }

    fn cancel(&self, id: &str) -> bool {
        self.0.cancel(id).is_ok()
    }

    fn latest(&self, id: &str) -> Option<(String, String)> {
        self.0.latest_on(id)
    }

    fn messages(&self) -> Vec<(String, String)> {
        saved_messages(&self.0)
    }

    fn show_message(&self, id: &str, sender: &str) -> bool {
        self.0.send_message(sender, Some(&serde_json::Value::from(id)), None, None, None).is_ok()
    }
}

/// The shared tally, for the switcher modules that publish into it.
pub struct TallyForModules(pub Arc<relay_show::tally::Tally>);

impl relay_core::caps::TallyBoard for TallyForModules {
    fn publish(&self, source: &str, cameras: Vec<serde_json::Value>) {
        self.0.publish(source, &cameras);
    }

    fn clear(&self, source: &str) {
        self.0.clear(source);
    }

    fn cameras(&self) -> Vec<serde_json::Value> {
        self.0.cameras()
    }
}

/// The operator's saved stage messages, `(id, text)`, for [`AlertButtonsForModules`].
fn saved_messages(alerts: &relay_show::alerts::Alerts) -> Vec<(String, String)> {
    let state = alerts.message_state();
    let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_owned();
    state["presets"].as_array().into_iter().flatten().map(|p| (text(&p["id"]), text(&p["text"]))).collect()
}

/// Alert events out: the alerts' listeners and the buttons' state.
pub struct AlertEventsForModules(pub Arc<relay_show::alerts::Alerts>);

impl relay_core::caps::AlertEvents for AlertEventsForModules {
    fn listen(&self, name: &str, f: Box<dyn Fn(&serde_json::Value) + Send + Sync>) {
        self.0.add_listener(name, f);
    }

    fn unlisten(&self, name: &str) {
        self.0.remove_listener(name);
    }

    fn buttons(&self) -> Vec<serde_json::Value> {
        self.0.state()["buttons"].as_array().cloned().unwrap_or_default()
    }
}

/// This computer's network ports, for a module that must tell "this computer" from another one.
pub fn interfaces_for_modules() -> relay_core::caps::InterfacesCap {
    relay_core::caps::InterfacesCap(Box::new(|| {
        crate::net::netinfo::interfaces()
            .into_iter()
            .map(|p| relay_core::caps::LocalPort { addresses: p.addresses(), mac: p.mac.clone().unwrap_or_default(), virtual_: p.virtual_ })
            .collect()
    }))
}

/// Other products' sound readings, for the modules that read them (Open Sound Meter, ProdMesh RTA).
pub struct MeteringForModules(pub Arc<relay_audio::metering::Metering>);

impl relay_core::caps::MeterSources for MeteringForModules {
    fn register(&self, id: &str, label: &str) {
        self.0.add_source(id, label);
        self.report();
    }

    fn unregister(&self, id: &str) {
        self.0.remove_source(id);
        self.report();
    }

    fn publish(&self, id: &str, reading: &serde_json::Value) {
        self.0.publish(id, reading);
    }
}

impl MeteringForModules {
    /// Tell the bus which sources there are now (a source is a channel you can meter).
    fn report(&self) {
        let m = Arc::clone(&self.0);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move { m.report_sources().await });
        }
    }
}

// ------------------------------------------------------------------------------------------------------------- transcription (#680)
/// A lane of the bus transcribed on a session of its own, for a module that does that (Talkback). Each session opens a tap and a capture of its own, so the
/// captions' are untouched, and its text goes to the callbacks only: it never reaches the hub.
pub struct TranscriptionForModules {
    bus: Arc<relay_audio::AudioBus>,
    settings: Arc<crate::captions::ConfigSettings>,
    captions: Arc<relay_captions::engine::Captions>,
    connect: Arc<dyn relay_captions::session::Connect>,
}

impl TranscriptionForModules {
    pub fn new(bus: Arc<relay_audio::AudioBus>, settings: Arc<crate::captions::ConfigSettings>, captions: Arc<relay_captions::engine::Captions>, connect: Arc<dyn relay_captions::session::Connect>) -> Self {
        Self { bus, settings, captions, connect }
    }

    /// The settings with the session's own backend in place of the captions', the backend that runs, and the sentence for why it is not the one chosen.
    fn resolve(&self, backend: &str) -> (Value, relay_captions::transcribe::Backend, Option<String>) {
        let mut cfg = Value::clone(&self.settings.get_value());
        if !backend.is_empty() {
            if !cfg.get("realtime").is_some_and(Value::is_object) {
                cfg["realtime"] = serde_json::json!({});
            }
            cfg["realtime"]["backend"] = serde_json::json!(backend);
        }
        let (b, warning) = {
            let backends = self.captions.backends();
            let (b, w) = backends.resolve(&cfg);
            (b.clone(), w)
        };
        (cfg, b, warning)
    }

    /// The backend with its key, or why there is none.
    fn checked(&self, backend: &str) -> Result<(Value, relay_captions::transcribe::Backend, Option<String>, String), relay_core::caps::SessionRefused> {
        let (cfg, b, warning) = self.resolve(backend);
        let key = b.key(&cfg);
        if b.key_setting.is_some() && key.is_empty() {
            let refusal = match b.key_setting.as_deref() {
                Some("openai_api_key") => "no_key",
                Some("vercel_api_key") => "no_vercel_key",
                Some("openrouter_api_key") => "no_openrouter_key",
                Some("elevenlabs_api_key") => "no_elevenlabs_key",
                _ => "no_backend_key",
            };
            return Err(relay_core::caps::SessionRefused { key: refusal, message: relay_captions::engine::start_message(refusal).unwrap_or_default().to_owned() });
        }
        Ok((cfg, b, warning, key))
    }
}

fn source_of(cfg: &Value, own: &str) -> String {
    if own.is_empty() { cfg.get("source_language").and_then(Value::as_str).unwrap_or("ENGLISH").to_owned() } else { own.to_owned() }
}

impl relay_core::caps::Transcription for TranscriptionForModules {
    fn demo(&self) -> bool {
        relay_captions::demo::demo_mode()
    }

    fn environment(&self) -> Value {
        let cfg = self.settings.get_value();
        let mut lanes: Vec<Value> = cfg.pointer("/audio_bus/lanes").and_then(Value::as_array).into_iter().flatten().filter_map(|l| Some(serde_json::json!({"lane": l.get("lane")?.as_i64()?, "name": l.get("name").and_then(Value::as_str).unwrap_or("")}))).collect();
        lanes.sort_by_key(|l| l["lane"].as_i64().unwrap_or(0));
        let backends: Vec<Value> = self.captions.backends().list().iter().map(|b| serde_json::json!({"id": b.id, "label": b.label, "available": b.available(&cfg)})).collect();
        serde_json::json!({
            "lanes": lanes,
            "max_lane": 32,
            "bus_running": self.bus.running(),
            "backends": backends,
            "main_backend": cfg.pointer("/realtime/backend").and_then(Value::as_str).filter(|b| !b.is_empty()).unwrap_or(relay_captions::transcribe::DEFAULT_BACKEND),
            "source_language": source_of(&cfg, ""),
        })
    }

    fn main_billed(&self) -> Value {
        let status = self.captions.status();
        let sessions: Vec<&Value> = status["sessions"].as_array().into_iter().flatten().collect();
        let costs: Vec<f64> = sessions.iter().filter_map(|s| s["cost_usd"].as_f64()).collect();
        let audio: f64 = sessions.iter().map(|s| s["audio_s"].as_f64().unwrap_or(0.0)).sum();
        serde_json::json!({
            "running": status["captions_running"].as_bool().unwrap_or(false),
            "audio_s": (audio * 10.0).round() / 10.0,
            "cost_usd": if costs.is_empty() { Value::Null } else { serde_json::json!((costs.iter().sum::<f64>() * 10_000.0).round() / 10_000.0) },
        })
    }

    fn plan(&self, backend: &str, _language: &str) -> Result<Value, relay_core::caps::SessionRefused> {
        let (_, b, warning, _) = self.checked(backend)?;
        Ok(serde_json::json!({"label": b.label, "warning": warning, "price_per_hour": b.price_per_hour}))
    }

    fn idle_audio(&self) -> Value {
        use relay_captions::engine::Capture;
        crate::captions::TapCapture::new(Arc::clone(&self.bus)).status()
    }

    fn open_fed(&self, request: relay_core::caps::SessionRequest) -> BoxFuture<'_, Result<relay_core::caps::Fed, relay_core::caps::SessionRefused>> {
        Box::pin(async move {
            let (cfg, backend, warning, key) = self.checked(&request.backend)?;
            let language = source_of(&cfg, &request.language);
            let spec = (backend.session)(&cfg, &key, &language);
            let session = Arc::new(relay_captions::session::Session::new(&request.name, spec, Arc::clone(&self.connect), request.on_delta, request.on_final, Arc::new(|| {})));
            let (sender, audio) = relay_captions::session::AudioFeed::channel(FED_QUEUE);
            session.start(audio);
            let view = serde_json::json!({"id": backend.id, "label": backend.label, "warning": warning, "price_per_hour": backend.price_per_hour});
            let feed: relay_core::caps::Feed = Box::new(move |pcm| sender.push(pcm.to_vec()));
            Ok((Arc::new(FedSession { session, backend: view, language }) as Arc<dyn relay_core::caps::Session>, feed))
        })
    }

    fn open(&self, request: relay_core::caps::SessionRequest) -> BoxFuture<'_, Result<Arc<dyn relay_core::caps::Session>, relay_core::caps::SessionRefused>> {
        Box::pin(async move {
            use relay_captions::engine::Capture;
            let refuse = |message: String| relay_core::caps::SessionRefused { key: "capture", message };
            let (cfg, backend, warning, key) = self.checked(&request.backend)?;
            // A lane tap on a bus that is off would open and hear nothing, so say so, as Python's capture did.
            if !self.bus.running() {
                return Err(refuse("The audio bus is not running, so there is no talkback mic to listen to. Set up the audio bus first.".to_owned()));
            }
            let language = source_of(&cfg, &request.language);
            let tap = crate::captions::TapCapture::new(Arc::clone(&self.bus));
            let gate = cfg.pointer("/realtime/gate_silence").and_then(Value::as_bool).unwrap_or(true);
            tap.start(&request.lane.to_string(), gate).map_err(|m| refuse(if m.is_empty() { "The audio input could not be opened.".to_owned() } else { m }))?;
            let mut spec = (backend.session)(&cfg, &key, &language);
            // Only a caller that names speakers pays for working out who spoke.
            if request.on_turn.is_some() {
                relay_captions::offline::ask_speakers(&mut spec.url);
            }
            let session = Arc::new(relay_captions::session::Session::new(&request.name, spec, Arc::clone(&self.connect), request.on_delta, request.on_final, Arc::new(|| {})).speakers(request.on_turn, request.on_merge));
            let (consumer, feed) = tap.add_consumer();
            session.start(feed);
            // The same audio a second time, for a module that tells voices apart (#96): it never leaves this process.
            let listen = request.on_audio.map(|on_audio| {
                let (id, mut feed) = tap.add_consumer();
                let task = tokio::spawn(async move {
                    while let Some(bytes) = feed.recv().await {
                        let pcm: Vec<i16> = bytes.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
                        // The pump hands a chunk over as it is made, so it ended now.
                        let began = relay_captions::clock::wall() - pcm.len() as f64 / f64::from(relay_core::caps::AUDIO_RATE);
                        on_audio(&pcm, began);
                    }
                });
                (id, task.abort_handle())
            });
            let view = serde_json::json!({"id": backend.id, "label": backend.label, "warning": warning, "price_per_hour": backend.price_per_hour});
            Ok(Arc::new(TalkSession { session, tap, consumer, listen, backend: view, language }) as Arc<dyn relay_core::caps::Session>)
        })
    }
}

/// Chunks a fed session may hold while it connects: forty seconds of a panel's 100 ms ones.
const FED_QUEUE: usize = 400;

/// A session fed by its caller, with no lane tap (#827).
struct FedSession {
    session: Arc<relay_captions::session::Session>,
    backend: Value,
    language: String,
}

impl relay_core::caps::Session for FedSession {
    fn health(&self) -> Value {
        self.session.health()
    }

    fn state(&self) -> (&'static str, Option<String>) {
        (self.session.state(), self.session.error())
    }

    fn audio(&self) -> Value {
        Value::Null
    }

    fn backend(&self) -> Value {
        self.backend.clone()
    }

    fn language(&self) -> String {
        self.language.clone()
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.session.stop())
    }
}

struct TalkSession {
    session: Arc<relay_captions::session::Session>,
    tap: Arc<crate::captions::TapCapture>,
    consumer: u64,
    /// The consumer and the task that hands its audio to the module, when the module asked for it.
    listen: Option<(u64, tokio::task::AbortHandle)>,
    backend: Value,
    language: String,
}

impl relay_core::caps::Session for TalkSession {
    fn health(&self) -> Value {
        self.session.health()
    }

    fn state(&self) -> (&'static str, Option<String>) {
        (self.session.state(), self.session.error())
    }

    fn audio(&self) -> Value {
        use relay_captions::engine::Capture;
        self.tap.status()
    }

    fn backend(&self) -> Value {
        self.backend.clone()
    }

    fn language(&self) -> String {
        self.language.clone()
    }

    fn stop(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            use relay_captions::engine::Capture;
            self.session.stop().await;
            if let Some((id, task)) = &self.listen {
                task.abort();
                self.tap.remove_consumer(*id);
            }
            self.tap.remove_consumer(self.consumer);
            self.tap.stop();
        })
    }
}
