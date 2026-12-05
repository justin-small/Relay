//! The modules compiled into the server (#652). This file, and `Cargo.toml`'s dependencies, are the only places a module
//! crate is named: core never names one. Add a module by adding its crate to `Cargo.toml` and one line here.
//! `tests/test_rust_modules.py` checks the two lists agree and that no other crate depends on a module.

use std::sync::Arc;

use relay_core::{AppError, Module};

use crate::launch::Features;

/// Every module `features` serves, in the order they start (they stop in reverse).
pub fn all(features: Features) -> Vec<Arc<dyn Module>> {
    let mut modules: Vec<Arc<dyn Module>> = vec![Arc::new(relay_module_remote_access::RemoteAccess::new()), Arc::new(relay_module_ndi::Ndi::new()), Arc::new(relay_module_signage::Signage::new()), Arc::new(relay_module_signage_web::SignageWeb::new()), Arc::new(relay_module_planning_center::PlanningCenter::new()), Arc::new(relay_module_propresenter::ProPresenter::new()), Arc::new(relay_module_obs::Obs::new()), Arc::new(relay_module_dante::Dante::new()), Arc::new(relay_module_reaper::Reaper::new()), Arc::new(relay_module_blackmagic::Blackmagic::new()), Arc::new(relay_module_lighting::Lighting::new()), Arc::new(relay_module_unifi::UniFi::new()), Arc::new(relay_module_youtube::YouTube::new()), Arc::new(relay_module_parent_paging::ParentPaging::new()), Arc::new(relay_module_audio_mixers::AudioMixers::new()), Arc::new(relay_module_signalmap::SignalMap::new()), Arc::new(relay_module_wireless_mics::WirelessMics::new()), Arc::new(relay_module_tally_arbiter::TallyArbiter::new())];
    // Behind the app, Crew is served here only when asked to (#683), so an install that has run Python keeps all of /crew in the app.
    if features.crew {
        modules.push(Arc::new(relay_module_crew::Crew::new()));
    }
    // So is the intercom (#662).
    if features.intercom {
        modules.push(Arc::new(relay_module_intercom::Intercom::new()));
        // Crew outside the building (#277): it uses the intercom and Remote access.
        modules.push(Arc::new(relay_module_intercom_remote::IntercomRemote::new()));
    }
    // Alert events out hears the alerts through what the Rust alerts offer (#682), so it is served here only when they are: otherwise the app's own
    // alerts and its module keep that.
    if features.show {
        modules.push(Arc::new(relay_module_alert_events::AlertEvents::new()));
    }
    // The sound-level modules publish into the meters the Rust audio bus holds (`core.metering`); without it the app's own meters keep the boards and the
    // app's modules keep the job.
    if features.audio {
        modules.push(Arc::new(relay_module_open_sound_meter::OpenSoundMeter::new()));
        modules.push(Arc::new(relay_module_prodmesh_rta::ProdMeshRta::new()));
    }
    // Talkback transcribes a lane of the audio bus through the captions' backends (`core.transcription`), so it is served here only with the Rust captions
    // (which need the Rust audio bus): otherwise the app's own module keeps the job.
    if features.captions {
        modules.push(Arc::new(relay_module_talkback::Talkback::new()));
    }
    modules
}

/// Registered into `registry` at start-up; returns the first problem a module's manifest has.
pub fn register_all(registry: &mut relay_core::Registry, features: Features) -> Result<(), AppError> {
    let modules = all(features);
    crate::modulehost::register_permissions(&modules).map_err(|e| AppError::new(relay_core::ErrorCode::Internal).because(e))?;
    for module in modules {
        registry.register(module)?;
    }
    Ok(())
}
