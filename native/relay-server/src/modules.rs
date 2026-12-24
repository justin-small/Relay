//! The modules compiled into the server (#652). This file, and `Cargo.toml`'s dependencies, are the only places a module
//! crate is named: core never names one. Add a module by adding its crate to `Cargo.toml` and one line here.
//! `tests/test_rust_modules.py` checks the two lists agree and that no other crate depends on a module.

use std::sync::Arc;

use relay_core::{AppError, Module};

/// Every module, in the order they start (they stop in reverse).
pub fn all() -> Vec<Arc<dyn Module>> {
    vec![
        Arc::new(relay_module_remote_access::RemoteAccess::new()),
        Arc::new(relay_module_ndi::Ndi::new()),
        Arc::new(relay_module_signage::Signage::new()),
        Arc::new(relay_module_signage_web::SignageWeb::new()),
        Arc::new(relay_module_planning_center::PlanningCenter::new()),
        Arc::new(relay_module_propresenter::ProPresenter::new()),
        Arc::new(relay_module_obs::Obs::new()),
        Arc::new(relay_module_dante::Dante::new()),
        Arc::new(relay_module_cameras::Cameras::new()),
        Arc::new(relay_module_reaper::Reaper::new()),
        Arc::new(relay_module_ableton::Ableton::new()),
        Arc::new(relay_module_blackmagic::Blackmagic::new()),
        Arc::new(relay_module_lighting::Lighting::new()),
        Arc::new(relay_module_unifi::UniFi::new()),
        Arc::new(relay_module_ups::Ups::new()),
        Arc::new(relay_module_furman::Furman::new()),
        Arc::new(relay_module_network_discovery::NetworkDiscovery::new()),
        Arc::new(relay_module_youtube::YouTube::new()),
        Arc::new(relay_module_parent_paging::ParentPaging::new()),
        Arc::new(relay_module_audio_mixers::AudioMixers::new()),
        Arc::new(relay_module_signalmap::SignalMap::new()),
        Arc::new(relay_module_wireless_mics::WirelessMics::new()),
        Arc::new(relay_module_rf_monitor::RfMonitor::new()),
        Arc::new(relay_module_tally_arbiter::TallyArbiter::new()),
        Arc::new(relay_module_crew::Crew::new()),
        Arc::new(relay_module_intercom::Intercom::new()),
        // Crew outside the building (#277): it uses the intercom and Remote access.
        Arc::new(relay_module_intercom_remote::IntercomRemote::new()),
        Arc::new(relay_module_alert_events::AlertEvents::new()),
        Arc::new(relay_module_button_surface::ButtonSurface::new()),
        Arc::new(relay_module_open_sound_meter::OpenSoundMeter::new()),
        Arc::new(relay_module_song_key::SongKey::new()),
        Arc::new(relay_module_prodmesh_rta::ProdMeshRta::new()),
        Arc::new(relay_module_talkback::Talkback::new()),
        Arc::new(relay_module_stage_timer::StageTimer::new()),
        Arc::new(relay_module_dmx::Dmx::new()),
        Arc::new(relay_module_music::Music::new()),
        // Last: its tools are what the others offer.
        Arc::new(relay_module_mcp::CommandCenter::new()),
    ]
}

/// Registered into `registry` at start-up; returns the first problem a module's manifest has.
pub fn register_all(registry: &mut relay_core::Registry) -> Result<(), AppError> {
    let modules = all();
    crate::modulehost::register_permissions(&modules).map_err(|e| AppError::new(relay_core::ErrorCode::Internal).because(e))?;
    for module in modules {
        registry.register(module)?;
    }
    Ok(())
}
