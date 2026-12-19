// Rehearsal server role matrix, without user data.
const reference={
 "roles": [
  {
   "id": "member",
   "label": "Member",
   "rank": 1
  },
  {
   "id": "viewer",
   "label": "Viewer",
   "rank": 2
  },
  {
   "id": "operator",
   "label": "Operator",
   "rank": 3
  },
  {
   "id": "admin",
   "label": "Admin",
   "rank": 4
  },
  {
   "id": "owner",
   "label": "Owner",
   "rank": 5
  }
 ],
 "permissions": [
  {
   "id": "admin.open",
   "label": "Open the operator panel",
   "group": "Operator panel",
   "min_role": "viewer"
  },
  {
   "id": "session.view",
   "label": "See session health and status",
   "group": "Session",
   "min_role": "viewer"
  },
  {
   "id": "session.control",
   "label": "Start and stop captions",
   "group": "Session",
   "min_role": "operator"
  },
  {
   "id": "audio.manage",
   "label": "Change audio device, input channel and source language",
   "group": "Audio",
   "min_role": "admin"
  },
  {
   "id": "targets.manage",
   "label": "Change target languages",
   "group": "Session",
   "min_role": "operator"
  },
  {
   "id": "panels.view",
   "label": "See panels",
   "group": "Panels",
   "min_role": "viewer"
  },
  {
   "id": "panels.manage",
   "label": "Change panels, firmware, flash, reboot, forget",
   "group": "Panels",
   "min_role": "admin"
  },
  {
   "id": "alerts.view",
   "label": "See alert setup",
   "group": "Alerts",
   "min_role": "viewer"
  },
  {
   "id": "alerts.manage",
   "label": "Change alert setup",
   "group": "Alerts",
   "min_role": "admin"
  },
  {
   "id": "alerts.history",
   "label": "Read who sent which alerts, and when",
   "group": "Alerts",
   "min_role": "admin"
  },
  {
   "id": "alerts.send",
   "label": "Send alerts from /alert when it needs a sign-in",
   "group": "Alerts",
   "min_role": "member"
  },
  {
   "id": "overlays.view",
   "label": "See overlays",
   "group": "Overlays",
   "min_role": "viewer"
  },
  {
   "id": "overlays.manage",
   "label": "Create, change and delete overlays",
   "group": "Overlays",
   "min_role": "operator"
  },
  {
   "id": "boards.view",
   "label": "Open boards that are not public",
   "group": "Boards",
   "min_role": "member"
  },
  {
   "id": "boards.manage",
   "label": "Create, lay out, change and delete boards",
   "group": "Boards",
   "min_role": "admin"
  },
  {
   "id": "recordings.view",
   "label": "List and download recordings",
   "group": "Recordings",
   "min_role": "operator"
  },
  {
   "id": "recordings.manage",
   "label": "Delete recordings and change recording settings",
   "group": "Recordings",
   "min_role": "admin"
  },
  {
   "id": "schedules.view",
   "label": "See schedules",
   "group": "Schedules",
   "min_role": "viewer"
  },
  {
   "id": "schedules.manage",
   "label": "Change schedules",
   "group": "Schedules",
   "min_role": "admin"
  },
  {
   "id": "automation.view",
   "label": "See automation rules and what they did",
   "group": "Automation",
   "min_role": "viewer"
  },
  {
   "id": "automation.manage",
   "label": "Change automation rules and rehearsal mode",
   "group": "Automation",
   "min_role": "admin"
  },
  {
   "id": "screens.view",
   "label": "See screens and places",
   "group": "Screens",
   "min_role": "viewer"
  },
  {
   "id": "screens.manage",
   "label": "Name, place and set what screens show, and flash them",
   "group": "Screens",
   "min_role": "admin"
  },
  {
   "id": "blocklist.manage",
   "label": "Edit blocked words",
   "group": "Settings",
   "min_role": "admin"
  },
  {
   "id": "settings.view",
   "label": "Read the configuration (secrets hidden)",
   "group": "Settings",
   "min_role": "viewer"
  },
  {
   "id": "settings.manage",
   "label": "Change appearance, tuning and realtime settings",
   "group": "Settings",
   "min_role": "admin"
  },
  {
   "id": "credentials.manage",
   "label": "Change the OpenAI API key and the backup passphrase",
   "group": "Settings",
   "min_role": "owner"
  },
  {
   "id": "modules.view",
   "label": "See which modules exist and their health",
   "group": "Modules",
   "min_role": "viewer"
  },
  {
   "id": "modules.manage",
   "label": "Switch modules on and off, run a module's test",
   "group": "Modules",
   "min_role": "admin"
  },
  {
   "id": "network.view",
   "label": "See this computer's network ports and which traffic uses each",
   "group": "Network",
   "min_role": "viewer"
  },
  {
   "id": "network.manage",
   "label": "Choose which network port each kind of traffic uses",
   "group": "Network",
   "min_role": "admin"
  },
  {
   "id": "connections.view",
   "label": "See the serial, Modbus and MQTT connections",
   "group": "Connections",
   "min_role": "admin"
  },
  {
   "id": "connections.manage",
   "label": "Add, change, test and remove serial, Modbus and MQTT connections",
   "group": "Connections",
   "min_role": "admin"
  },
  {
   "id": "helpers.view",
   "label": "See the helper programs paired with Relay",
   "group": "Helpers",
   "min_role": "admin"
  },
  {
   "id": "helpers.manage",
   "label": "Make pairing codes for, rename and remove helper programs",
   "group": "Helpers",
   "min_role": "admin"
  },
  {
   "id": "users.view",
   "label": "See users and trusted devices",
   "group": "Users",
   "min_role": "admin"
  },
  {
   "id": "users.manage",
   "label": "Create and change users, reset passwords, trust devices",
   "group": "Users",
   "min_role": "admin"
  },
  {
   "id": "tokens.own",
   "label": "Create API tokens for your own scripts",
   "group": "Users",
   "min_role": "admin"
  },
  {
   "id": "tokens.manage",
   "label": "See and revoke everyone's API tokens",
   "group": "Users",
   "min_role": "owner"
  },
  {
   "id": "audit.view",
   "label": "Read the audit log of sign-ins and changes",
   "group": "Users",
   "min_role": "admin"
  },
  {
   "id": "remote_access.view",
   "label": "See the remote viewer link and whether it is connected",
   "group": "Remote access",
   "min_role": "viewer"
  },
  {
   "id": "remote_access.manage",
   "label": "Enroll this install or release its internet address",
   "group": "Remote access",
   "min_role": "admin"
  },
  {
   "id": "ndi.view",
   "label": "See the NDI sources found on the network",
   "group": "NDI",
   "min_role": "viewer"
  },
  {
   "id": "ndi.manage",
   "label": "Scan for NDI sources and set the extra addresses and groups to search",
   "group": "NDI",
   "min_role": "admin"
  },
  {
   "id": "signage.view",
   "label": "See signage screens, playlists and media",
   "group": "Signage",
   "min_role": "viewer"
  },
  {
   "id": "signage.manage",
   "label": "Upload media and change signage screens, groups and playlists",
   "group": "Signage",
   "min_role": "admin"
  },
  {
   "id": "signage_web.view",
   "label": "See the saved web pages and YouTube links",
   "group": "Signage web",
   "min_role": "viewer"
  },
  {
   "id": "signage_web.manage",
   "label": "Add, change and remove saved web pages and YouTube links",
   "group": "Signage web",
   "min_role": "admin"
  },
  {
   "id": "planning_center.view",
   "label": "See the Planning Center setup and plan",
   "group": "Planning Center",
   "min_role": "viewer"
  },
  {
   "id": "planning_center.chart",
   "label": "See chord charts and lyrics on crew pages",
   "group": "Planning Center",
   "min_role": "viewer"
  },
  {
   "id": "planning_center.control",
   "label": "Choose which plan Relay follows today",
   "group": "Planning Center",
   "min_role": "operator"
  },
  {
   "id": "planning_center.manage",
   "label": "Change the Planning Center setup",
   "group": "Planning Center",
   "min_role": "admin"
  },
  {
   "id": "propresenter.view",
   "label": "See ProPresenter slides, playlists and status",
   "group": "ProPresenter",
   "min_role": "viewer"
  },
  {
   "id": "propresenter.control",
   "label": "Control ProPresenter: step, trigger, clear, timers",
   "group": "ProPresenter",
   "min_role": "operator"
  },
  {
   "id": "propresenter.manage",
   "label": "Change the ProPresenter setup and its link to Planning Center",
   "group": "ProPresenter",
   "min_role": "admin"
  },
  {
   "id": "obs.view",
   "label": "See OBS's scene, outputs and preview",
   "group": "OBS Studio",
   "min_role": "viewer"
  },
  {
   "id": "obs.control",
   "label": "Switch OBS scenes, start and stop the stream and recording, and mute audio",
   "group": "OBS Studio",
   "min_role": "operator"
  },
  {
   "id": "obs.manage",
   "label": "Set up OBS computers, captions and scene screens",
   "group": "OBS Studio",
   "min_role": "admin"
  },
  {
   "id": "dante.view",
   "label": "See the Dante devices Relay found and whether they answer",
   "group": "Dante",
   "min_role": "viewer"
  },
  {
   "id": "dante.control",
   "label": "Change which Dante channel each receive channel listens to, and undo it",
   "group": "Dante",
   "min_role": "operator"
  },
  {
   "id": "dante.manage",
   "label": "Look for Dante devices again, star channels, lock receive channels and save routing presets",
   "group": "Dante",
   "min_role": "admin"
  },
  {
   "id": "cameras.view",
   "label": "Watch cameras",
   "group": "Cameras",
   "min_role": "viewer"
  },
  {
   "id": "cameras.control",
   "label": "Move PTZ cameras and recall presets",
   "group": "Cameras",
   "min_role": "operator"
  },
  {
   "id": "cameras.manage",
   "label": "Add, change and remove cameras",
   "group": "Cameras",
   "min_role": "admin"
  },
  {
   "id": "reaper.view",
   "label": "See whether REAPER is recording, its tracks and alarms",
   "group": "REAPER",
   "min_role": "viewer"
  },
  {
   "id": "reaper.control",
   "label": "Start and stop REAPER recording, add markers, run actions and arm or mute tracks",
   "group": "REAPER",
   "min_role": "operator"
  },
  {
   "id": "reaper.manage",
   "label": "Set up REAPER computers, auto-record and alarms",
   "group": "REAPER",
   "min_role": "admin"
  },
  {
   "id": "blackmagic.view",
   "label": "See Blackmagic devices' connection, inputs, tally, recording and routing",
   "group": "Blackmagic",
   "min_role": "viewer"
  },
  {
   "id": "blackmagic.control",
   "label": "Cut, take and run macros on an ATEM, record and play on a HyperDeck, change routes and presets on a Videohub",
   "group": "Blackmagic",
   "min_role": "operator"
  },
  {
   "id": "blackmagic.manage",
   "label": "Add, change and remove Blackmagic devices, look for them on the network, rename Videohub labels, lock Videohub outputs, save presets",
   "group": "Blackmagic",
   "min_role": "admin"
  },
  {
   "id": "lighting.view",
   "label": "See the lighting cue pages",
   "group": "Lighting",
   "min_role": "viewer"
  },
  {
   "id": "lighting.control",
   "label": "Fire lighting cues",
   "group": "Lighting",
   "min_role": "operator"
  },
  {
   "id": "lighting.manage",
   "label": "Choose the lighting program and edit the cue pages",
   "group": "Lighting",
   "min_role": "admin"
  },
  {
   "id": "unifi.view",
   "label": "See who is on the church network and when they joined",
   "group": "UniFi",
   "min_role": "viewer"
  },
  {
   "id": "unifi.manage",
   "label": "Connect Relay to the UniFi controller and trust its certificate",
   "group": "UniFi",
   "min_role": "admin"
  },
  {
   "id": "ups.view",
   "label": "See how each UPS is doing",
   "group": "UPS monitoring",
   "min_role": "viewer"
  },
  {
   "id": "ups.manage",
   "label": "Change which UPSs are watched",
   "group": "UPS monitoring",
   "min_role": "admin"
  },
  {
   "id": "network_discovery.view",
   "label": "See what discovery found",
   "group": "Network discovery",
   "min_role": "operator"
  },
  {
   "id": "network_discovery.manage",
   "label": "Change what is searched",
   "group": "Network discovery",
   "min_role": "admin"
  },
  {
   "id": "youtube.view",
   "label": "See whether YouTube is live and how many are watching",
   "group": "YouTube",
   "min_role": "viewer"
  },
  {
   "id": "youtube.publish",
   "label": "Send the live stream's link to Planning Center now",
   "group": "YouTube",
   "min_role": "operator"
  },
  {
   "id": "youtube.manage",
   "label": "Connect the YouTube channel, schedule its live streams and link them to Planning Center",
   "group": "YouTube",
   "min_role": "admin"
  },
  {
   "id": "parent_paging.view",
   "label": "See the parent pages that are up",
   "group": "Parent paging",
   "min_role": "viewer"
  },
  {
   "id": "parent_paging.control",
   "label": "Show and clear parent pages",
   "group": "Parent paging",
   "min_role": "operator"
  },
  {
   "id": "parent_paging.manage",
   "label": "Change the parent paging setup and the rooms' links",
   "group": "Parent paging",
   "min_role": "admin"
  },
  {
   "id": "audio_mixers.view",
   "label": "See the sound desks' channels, mutes, faders and scenes",
   "group": "Audio Mixers",
   "min_role": "viewer"
  },
  {
   "id": "audio_mixers.control",
   "label": "Mute, move faders, rename channels, recall scenes and send mic names to the sound desks",
   "group": "Audio Mixers",
   "min_role": "operator"
  },
  {
   "id": "audio_mixers.manage",
   "label": "Set up the sound desks, the watchdog and its baseline",
   "group": "Audio Mixers",
   "min_role": "admin"
  },
  {
   "id": "signalmap.view",
   "label": "See the patch list against the live Dante routing",
   "group": "Signal map",
   "min_role": "viewer"
  },
  {
   "id": "signalmap.manage",
   "label": "Paste, replace or remove the patch list",
   "group": "Signal map",
   "min_role": "admin"
  },
  {
   "id": "wireless_mics.view",
   "label": "See the wireless mics' battery, signal and positions",
   "group": "Wireless mics",
   "min_role": "viewer"
  },
  {
   "id": "wireless_mics.manage",
   "label": "Change the receivers, manual mics and positions",
   "group": "Wireless mics",
   "min_role": "admin"
  },
  {
   "id": "rf_monitor.view",
   "label": "See the wireless mics' RF levels and sweeps",
   "group": "RF monitor",
   "min_role": "viewer"
  },
  {
   "id": "rf_monitor.control",
   "label": "Run a sweep or the pre-service RF check",
   "group": "RF monitor",
   "min_role": "operator"
  },
  {
   "id": "rf_monitor.manage",
   "label": "Change which mics and SDRs the RF monitor watches",
   "group": "RF monitor",
   "min_role": "admin"
  },
  {
   "id": "tally_arbiter.view",
   "label": "See Tally Arbiter's connection and cameras",
   "group": "Tally Arbiter",
   "min_role": "viewer"
  },
  {
   "id": "tally_arbiter.manage",
   "label": "Change Tally Arbiter's address",
   "group": "Tally Arbiter",
   "min_role": "admin"
  },
  {
   "id": "crew.use",
   "label": "Open the crew page",
   "group": "Crew app",
   "min_role": "member"
  },
  {
   "id": "crew.view",
   "label": "See how the crew page is set up",
   "group": "Crew app",
   "min_role": "viewer"
  },
  {
   "id": "crew.manage",
   "label": "Change the crew page's name and what it shows",
   "group": "Crew app",
   "min_role": "admin"
  },
  {
   "id": "crew.page",
   "label": "Notify the crew and see who has read it",
   "group": "Crew app",
   "min_role": "operator"
  },
  {
   "id": "crew.chat",
   "label": "Use the crew team chat",
   "group": "Crew app",
   "min_role": "member"
  },
  {
   "id": "crew.checkin",
   "label": "Check in at the church from the crew page",
   "group": "Crew app",
   "min_role": "member"
  },
  {
   "id": "crew.checklist",
   "label": "Tick your position's checklists on the crew page",
   "group": "Crew app",
   "min_role": "member"
  },
  {
   "id": "crew.checklist_edit",
   "label": "Write checklists for every position and name team leads",
   "group": "Crew app",
   "min_role": "operator"
  },
  {
   "id": "crew.resources",
   "label": "See your position's resources on the crew page",
   "group": "Crew app",
   "min_role": "member"
  },
  {
   "id": "crew.resources_edit",
   "label": "Add resources for every position",
   "group": "Crew app",
   "min_role": "operator"
  },
  {
   "id": "crew.activity",
   "label": "See who did what on the crew page",
   "group": "Crew app",
   "min_role": "operator"
  },
  {
   "id": "crew.nosound",
   "label": "Run the \"No sound?\" check from the crew page",
   "group": "Crew app",
   "min_role": "member"
  },
  {
   "id": "crew.moderate",
   "label": "Read every role channel and delete anyone's chat message",
   "group": "Crew app",
   "min_role": "operator"
  },
  {
   "id": "intercom.use",
   "label": "Use the crew intercom on a phone",
   "group": "Intercom",
   "min_role": "member"
  },
  {
   "id": "intercom.view",
   "label": "See the intercom media server and its log",
   "group": "Intercom",
   "min_role": "viewer"
  },
  {
   "id": "intercom.live",
   "label": "Mute, release talk and set the production label on the intercom live page",
   "group": "Intercom",
   "min_role": "operator"
  },
  {
   "id": "intercom.manage",
   "label": "Restart the intercom media server and change its settings",
   "group": "Intercom",
   "min_role": "admin"
  },
  {
   "id": "intercom_remote.view",
   "label": "See who may use the intercom remotely and the link to Cloudflare",
   "group": "Intercom remote",
   "min_role": "viewer"
  },
  {
   "id": "intercom_remote.manage",
   "label": "Allow or cut off remote intercom users",
   "group": "Intercom remote",
   "min_role": "admin"
  },
  {
   "id": "alert_events.view",
   "label": "See where alert events are sent and the alert state for Companion",
   "group": "Alert events",
   "min_role": "viewer"
  },
  {
   "id": "alert_events.manage",
   "label": "Change where alert events are sent, and send a test",
   "group": "Alert events",
   "min_role": "admin"
  },
  {
   "id": "button_surface.view",
   "label": "See the panel buttons and where they go",
   "group": "Panel buttons",
   "min_role": "viewer"
  },
  {
   "id": "button_surface.manage",
   "label": "Change the panel buttons, and press one from the admin page",
   "group": "Panel buttons",
   "min_role": "admin"
  },
  {
   "id": "open_sound_meter.view",
   "label": "See what Open Sound Meter reports",
   "group": "Open Sound Meter",
   "min_role": "viewer"
  },
  {
   "id": "open_sound_meter.manage",
   "label": "Change where Open Sound Meter is heard",
   "group": "Open Sound Meter",
   "min_role": "admin"
  },
  {
   "id": "song_key.view",
   "label": "See which song keys were sent",
   "group": "Song key out",
   "min_role": "viewer"
  },
  {
   "id": "song_key.control",
   "label": "Send a song key by hand",
   "group": "Song key out",
   "min_role": "operator"
  },
  {
   "id": "song_key.manage",
   "label": "Change where song keys are sent",
   "group": "Song key out",
   "min_role": "admin"
  },
  {
   "id": "prodmesh_rta.view",
   "label": "See the ProdMesh analyser's connection and readings",
   "group": "ProdMesh RTA",
   "min_role": "viewer"
  },
  {
   "id": "prodmesh_rta.manage",
   "label": "Change the ProdMesh analyser's address",
   "group": "ProdMesh RTA",
   "min_role": "admin"
  },
  {
   "id": "talkback.read",
   "label": "Read the talkback lanes they are a member of",
   "group": "Talkback",
   "min_role": "member"
  },
  {
   "id": "talkback.view",
   "label": "See the talkback text and what it costs",
   "group": "Talkback",
   "min_role": "operator"
  },
  {
   "id": "talkback.control",
   "label": "Start, stop and restart talkback transcription",
   "group": "Talkback",
   "min_role": "operator"
  },
  {
   "id": "talkback.manage",
   "label": "Choose the talkback lanes, backends, members, guest PINs and keyword alerts",
   "group": "Talkback",
   "min_role": "admin"
  },
  {
   "id": "stage_timer.view",
   "label": "See the stage timer",
   "group": "Stage timer",
   "min_role": "viewer"
  },
  {
   "id": "stage_timer.control",
   "label": "Run the stage timer and send stage messages",
   "group": "Stage timer",
   "min_role": "operator"
  },
  {
   "id": "stage_timer.manage",
   "label": "Change the stage timer's warning times",
   "group": "Stage timer",
   "min_role": "admin"
  },
  {
   "id": "dmx.view",
   "label": "See what the lighting network is sending",
   "group": "Art-Net and sACN",
   "min_role": "viewer"
  },
  {
   "id": "dmx.control",
   "label": "Capture snapshots and recall house lights or blackout",
   "group": "Art-Net and sACN",
   "min_role": "operator"
  },
  {
   "id": "dmx.manage",
   "label": "Choose the universes and how looks are sent",
   "group": "Art-Net and sACN",
   "min_role": "admin"
  },
  {
   "id": "mcp.use",
   "label": "Use Command Center and connect AI apps to Relay",
   "group": "Command Center",
   "min_role": "operator"
  },
  {
   "id": "mcp.manage",
   "label": "Choose Command Center's tools and pipelines",
   "group": "Command Center",
   "min_role": "admin"
  }
 ]
}
