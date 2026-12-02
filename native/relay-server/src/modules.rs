//! The modules compiled into the server (#652). This file, and `Cargo.toml`'s dependencies, are the only places a module
//! crate is named: core never names one. Add a module by adding its crate to `Cargo.toml` and one line here.
//! `tests/test_rust_modules.py` checks the two lists agree and that no other crate depends on a module.

use std::sync::Arc;

use relay_core::{AppError, Module};

/// Every module, in the order they start (they stop in reverse).
pub fn all() -> Vec<Arc<dyn Module>> {
    let mut modules: Vec<Arc<dyn Module>> = vec![Arc::new(relay_module_remote_access::RemoteAccess::new()), Arc::new(relay_module_ndi::Ndi::new()), Arc::new(relay_module_signage::Signage::new()), Arc::new(relay_module_signage_web::SignageWeb::new()), Arc::new(relay_module_planning_center::PlanningCenter::new()), Arc::new(relay_module_propresenter::ProPresenter::new()), Arc::new(relay_module_obs::Obs::new()), Arc::new(relay_module_dante::Dante::new()), Arc::new(relay_module_reaper::Reaper::new()), Arc::new(relay_module_blackmagic::Blackmagic::new()), Arc::new(relay_module_lighting::Lighting::new()), Arc::new(relay_module_unifi::UniFi::new()), Arc::new(relay_module_youtube::YouTube::new()), Arc::new(relay_module_parent_paging::ParentPaging::new()), Arc::new(relay_module_audio_mixers::AudioMixers::new()), Arc::new(relay_module_signalmap::SignalMap::new()), Arc::new(relay_module_wireless_mics::WirelessMics::new())];
    // Crew is ported in slices (#683): until every route is in Rust, the Rust server serves it only when asked to, so an install that
    // has run Python keeps all of /crew in the app.
    if std::env::var_os("RELAY_RUST_CREW").is_some() {
        modules.push(Arc::new(relay_module_crew::Crew::new()));
    }
    // Intercom is ported in slices (#662): until its phone socket, media server and live page are in Rust, the Rust server serves its channels, phones
    // and log only when asked to, so an install that has run Python keeps the whole module in the app.
    if std::env::var_os("RELAY_RUST_INTERCOM").is_some() {
        modules.push(Arc::new(relay_module_intercom::Intercom::new()));
    }
    // Alert events out hears the alerts through what the Rust alerts offer (#682), so it is served here only when they are: otherwise the app's own
    // alerts and its module keep that.
    if rust_show() {
        modules.push(Arc::new(relay_module_alert_events::AlertEvents::new()));
        // Tally Arbiter publishes into the tally the Rust show holds (`core.tally`, which also answers `/stream?stream=tally`); without it the app's own
        // tally keeps the screens and the app's module keeps the job.
        modules.push(Arc::new(relay_module_tally_arbiter::TallyArbiter::new()));
    }
    // The sound-level modules publish into the meters the Rust audio bus holds (`core.metering`); without it the app's own meters keep the boards and the
    // app's modules keep the job.
    if rust_audio() {
        modules.push(Arc::new(relay_module_open_sound_meter::OpenSoundMeter::new()));
        modules.push(Arc::new(relay_module_prodmesh_rta::ProdMeshRta::new()));
    }
    // Talkback transcribes a lane of the audio bus through the captions' backends (`core.transcription`), so it is served here only with the Rust captions
    // (which need the Rust audio bus): otherwise the app's own module keeps the job.
    if rust_captions() {
        modules.push(Arc::new(relay_module_talkback::Talkback::new()));
    }
    modules
}

/// `--rust-captions` / `RELAY_RUST_CAPTIONS`, read as `main` reads it.
fn rust_captions() -> bool {
    std::env::var("RELAY_RUST_CAPTIONS").is_ok_and(|v| v != "0" && !v.eq_ignore_ascii_case("false")) || std::env::args().any(|a| a == "--rust-captions")
}

/// `--rust-audio` / `RELAY_RUST_AUDIO`, read as `main` reads it.
fn rust_audio() -> bool {
    std::env::var("RELAY_RUST_AUDIO").is_ok_and(|v| v != "0" && !v.eq_ignore_ascii_case("false")) || std::env::args().any(|a| a == "--rust-audio")
}

/// `--rust-show` / `RELAY_RUST_SHOW`, read as `main` reads it.
fn rust_show() -> bool {
    std::env::var("RELAY_RUST_SHOW").is_ok_and(|v| v != "0" && !v.eq_ignore_ascii_case("false")) || std::env::args().any(|a| a == "--rust-show")
}

/// Registered into `registry` by `main`; returns the first problem a module's manifest has.
pub fn register_all(registry: &mut relay_core::Registry) -> Result<(), AppError> {
    let modules = all();
    relay_server::modulehost::register_permissions(&modules).map_err(|e| AppError::new(relay_core::ErrorCode::Internal).because(e))?;
    for module in modules {
        registry.register(module)?;
    }
    Ok(())
}
