// Installed module metadata and rehearsal statuses.
const catalog=[
 {
  "id": "remote_access",
  "name": "Remote access",
  "version": "1.1.0",
  "summary": "Gives the viewer links an internet address, so people off the venue's Wi-Fi can follow along.",
  "guide": "https://github.com/justin-small/relay#remote-access",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "warn",
   "detail": "Not set up: enter an enrollment code on the Remote access page"
  },
  "pages": [
   {
    "id": "remoteaccess",
    "title": "Remote access"
   }
  ],
  "has_test": true
 },
 {
  "id": "ndi",
  "name": "NDI",
  "version": "1.0.0",
  "summary": "Finds NDI video sources on the network (cameras, converters, software) and shares one receiver per source with everything in Relay that uses NDI.",
  "guide": "/docs/ndi",
  "uses": [
   {
    "id": "blackmagic",
    "name": "Blackmagic",
    "enabled": true
   },
   {
    "id": "obs",
    "name": "OBS Studio",
    "enabled": true
   },
   {
    "id": "tally_arbiter",
    "name": "Tally Arbiter",
    "enabled": true
   }
  ],
  "enabled": true,
  "health": {
   "state": "ok",
   "detail": "No sources found yet"
  },
  "pages": [
   {
    "id": "ndi",
    "title": "NDI"
   }
  ],
  "has_test": false
 },
 {
  "id": "signage",
  "name": "Signage",
  "version": "1.1.0",
  "summary": "Plays your images and videos on any TV with a web browser, each screen at its own address.",
  "guide": "https://github.com/justin-small/relay#signage",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "warn",
   "detail": "Restart Relay to open the signage listener."
  },
  "pages": [
   {
    "id": "signage",
    "title": "Signage"
   }
  ],
  "has_test": false
 },
 {
  "id": "signage_web",
  "name": "Signage: web pages and YouTube",
  "version": "1.1.0",
  "summary": "Adds web pages and YouTube videos or playlists to signage playlists. They need the internet and are skipped while a screen can't reach it.",
  "guide": "https://github.com/justin-small/relay#signage-web-pages-and-youtube",
  "uses": [
   {
    "id": "signage",
    "name": "Signage",
    "enabled": true
   }
  ],
  "enabled": true,
  "health": {
   "state": "ok",
   "detail": "0 saved links"
  },
  "pages": [
   {
    "id": "signageweb",
    "title": "Web & YouTube"
   }
  ],
  "has_test": false
 },
 {
  "id": "planning_center",
  "name": "Planning Center",
  "version": "1.5.0",
  "summary": "Shows today's service plan and its LIVE item on caption panels, lets chosen panels move Services LIVE on, and puts the full rundown (clock times, teams, song leaders and mics) on /screen.",
  "guide": "https://github.com/justin-small/relay#planning-center-services-live",
  "uses": [
   {
    "id": "signage",
    "name": "Signage",
    "enabled": true
   }
  ],
  "enabled": true,
  "health": {
   "state": "warn",
   "detail": "No token saved"
  },
  "pages": [
   {
    "id": "planningcenter",
    "title": "Planning Center"
   }
  ],
  "has_test": true
 },
 {
  "id": "propresenter",
  "name": "ProPresenter",
  "version": "1.2.0",
  "summary": "Follows ProPresenter's slides: lyrics and timers on panels and screens, control from this page, the slide view and lobby rotation, slide-note tags, and the link to Planning Center.",
  "guide": "https://github.com/justin-small/relay#propresenter",
  "uses": [
   {
    "id": "planning_center",
    "name": "Planning Center",
    "enabled": true
   },
   {
    "id": "signage",
    "name": "Signage",
    "enabled": true
   }
  ],
  "enabled": true,
  "health": {
   "state": "warn",
   "detail": "Not set up: enter the address and switch it on"
  },
  "pages": [
   {
    "id": "ppcontrol",
    "title": "Control"
   },
   {
    "id": "ppsongs",
    "title": "Songs"
   },
   {
    "id": "pplive",
    "title": "Slide view and lobby"
   },
   {
    "id": "propresenter",
    "title": "Settings"
   }
  ],
  "has_test": true
 },
 {
  "id": "obs",
  "name": "OBS Studio",
  "version": "1.1.0",
  "summary": "Shows whether OBS is streaming and recording and how healthy it is, switches scenes, and sends captions into the stream.",
  "guide": "https://github.com/justin-small/relay#obs-studio",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "warn",
   "detail": "Not set up: add an OBS computer"
  },
  "pages": [
   {
    "id": "obs",
    "title": "OBS Studio"
   }
  ],
  "has_test": true
 },
 {
  "id": "dante",
  "name": "Dante",
  "version": "1.0.0",
  "summary": "Finds the Dante devices on the network (stage boxes, Dante Virtual Soundcard, Dante Via), lists their transmit channels, checks that Relay can reach each one and changes which channel each receive channel listens to, with confirmation, undo and saved presets.",
  "guide": "https://github.com/justin-small/relay#dante",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "warn",
   "detail": "Looking: no Dante devices found yet"
  },
  "pages": [
   {
    "id": "dante",
    "title": "Dante"
   }
  ],
  "has_test": true
 },
 {
  "id": "cameras",
  "name": "Cameras",
  "version": "1.0.0",
  "summary": "Watch network cameras (RTSP, ONVIF, RTMP, SRT, RTP, WebRTC) in Relay and move PTZ cameras to presets.",
  "guide": "https://github.com/justin-small/relay#cameras",
  "uses": [
   {
    "id": "blackmagic",
    "name": "Blackmagic",
    "enabled": true
   },
   {
    "id": "obs",
    "name": "OBS Studio",
    "enabled": true
   },
   {
    "id": "tally_arbiter",
    "name": "Tally Arbiter",
    "enabled": true
   },
   {
    "id": "signage",
    "name": "Signage",
    "enabled": true
   },
   {
    "id": "ndi",
    "name": "NDI",
    "enabled": true
   },
   {
    "id": "propresenter",
    "name": "ProPresenter",
    "enabled": true
   }
  ],
  "enabled": true,
  "health": {
   "state": "idle",
   "detail": ""
  },
  "pages": [
   {
    "id": "cameras",
    "title": "Cameras"
   }
  ],
  "has_test": false
 },
 {
  "id": "reaper",
  "name": "REAPER",
  "version": "1.0.0",
  "summary": "Starts and stops REAPER recording with the service, drops a marker for each song, and warns when a track is not armed or goes silent.",
  "guide": "https://github.com/justin-small/relay#reaper",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "idle",
   "detail": "Add a REAPER computer"
  },
  "pages": [
   {
    "id": "reaper",
    "title": "REAPER"
   }
  ],
  "has_test": true
 },
 {
  "id": "blackmagic",
  "name": "Blackmagic",
  "version": "2.1.0",
  "summary": "Works with Blackmagic ATEM switchers (tally on camera screens; cut, take, fade and macros), HyperDeck recorders (record, stop, play, clip and time left) and Videohub routers (routing, labels, presets). Finds Blackmagic gear on the network.",
  "guide": "https://github.com/justin-small/relay#cameras-and-tally",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "warn",
   "detail": "Not set up: add a device"
  },
  "pages": [
   {
    "id": "blackmagic",
    "title": "Blackmagic"
   }
  ],
  "has_test": true
 },
 {
  "id": "lighting",
  "name": "Lighting cues",
  "version": "1.3.0",
  "summary": "Fires a lighting program's cues (walk-in, worship, message) from cue pages, without the lighting PC.",
  "guide": "/docs/lighting",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "warn",
   "detail": "Not set up: choose the lighting program"
  },
  "pages": [
   {
    "id": "lighting",
    "title": "Lighting"
   }
  ],
  "has_test": true
 },
 {
  "id": "unifi",
  "name": "UniFi",
  "version": "1.1.0",
  "summary": "Reads the church's UniFi network, read-only: internet health, switch ports and PoE, Wi-Fi, NDI and Dante traffic, firmware, the console's change log, and who is on the network.",
  "guide": "https://github.com/justin-small/relay#unifi",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "idle",
   "detail": "Not set up: add the controller's address and a read-only API key."
  },
  "pages": [
   {
    "id": "unifi",
    "title": "Internet"
   },
   {
    "id": "unifi_wifi",
    "title": "Wi-Fi and who's on"
   },
   {
    "id": "unifi_av",
    "title": "NDI and Dante"
   },
   {
    "id": "unifi_console",
    "title": "UniFi console"
   }
  ],
  "has_test": true
 },
 {
  "id": "ups",
  "name": "UPS monitoring",
  "version": "1.0.0",
  "summary": "Watches each UPS over SNMP and alerts when it runs on battery.",
  "guide": "https://github.com/justin-small/relay#ups-monitoring",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "idle",
   "detail": ""
  },
  "pages": [
   {
    "id": "ups",
    "title": "UPS"
   }
  ],
  "has_test": true
 },
 {
  "id": "network_discovery",
  "name": "Network discovery",
  "version": "1.0.0",
  "summary": "Finds switches and other SNMP devices in the ranges you set and adds them to the network map.",
  "guide": "https://github.com/justin-small/relay#network-discovery",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "idle",
   "detail": ""
  },
  "pages": [
   {
    "id": "discovery",
    "title": "Discovery"
   }
  ],
  "has_test": false
 },
 {
  "id": "youtube",
  "name": "YouTube",
  "version": "1.1.0",
  "summary": "Shows whether the church's YouTube channel is live and how many are watching, schedules its live streams ahead of time, and puts each stream's link in Planning Center Publishing.",
  "guide": "https://github.com/justin-small/relay#youtube",
  "uses": [
   {
    "id": "planning_center",
    "name": "Planning Center",
    "enabled": true
   }
  ],
  "enabled": true,
  "health": {
   "state": "idle",
   "detail": "Not connected. Press Connect on the YouTube page."
  },
  "pages": [
   {
    "id": "youtube",
    "title": "YouTube"
   }
  ],
  "has_test": true
 },
 {
  "id": "parent_paging",
  "name": "Parent paging",
  "version": "1.0.0",
  "summary": "Kids workers page a parent from their room's page: the child's Check-Ins security code goes to a ProPresenter message, never the child's name.",
  "guide": "https://github.com/justin-small/relay#parent-paging",
  "uses": [
   {
    "id": "planning_center",
    "name": "Planning Center",
    "enabled": true
   },
   {
    "id": "propresenter",
    "name": "ProPresenter",
    "enabled": true
   }
  ],
  "enabled": true,
  "health": {
   "state": "idle",
   "detail": "No rooms set up yet"
  },
  "pages": [
   {
    "id": "parentpaging",
    "title": "Parent paging"
   }
  ],
  "has_test": true
 },
 {
  "id": "audio_mixers",
  "name": "Audio Mixers",
  "version": "1.0.0",
  "summary": "Mirrors and controls your sound desks (Allen & Heath, Behringer, Midas, Yamaha): channel names, mutes, faders and scenes on screens and boards, a watchdog for unexpected changes, and mic names from Planning Center.",
  "guide": "https://github.com/justin-small/relay#audio-mixers",
  "uses": [
   {
    "id": "planning_center",
    "name": "Planning Center",
    "enabled": true
   },
   {
    "id": "crew",
    "name": "Crew app",
    "enabled": true
   },
   {
    "id": "dante",
    "name": "Dante",
    "enabled": true
   }
  ],
  "enabled": true,
  "health": {
   "state": "idle",
   "detail": "No desk set up"
  },
  "pages": [
   {
    "id": "audio_mixers",
    "title": "Audio Mixers"
   }
  ],
  "has_test": true
 },
 {
  "id": "signalmap",
  "name": "Signal map",
  "version": "1.0.0",
  "summary": "Paste the patch list (channel, name, port, socket, upstream) and see each line against the live Dante routing: which channels are on the network, which nobody receives and which cannot resolve.",
  "guide": "https://github.com/justin-small/relay#signal-map",
  "uses": [
   {
    "id": "dante",
    "name": "Dante",
    "enabled": true
   },
   {
    "id": "audio_mixers",
    "name": "Audio Mixers",
    "enabled": true
   },
   {
    "id": "unifi",
    "name": "UniFi",
    "enabled": true
   }
  ],
  "enabled": true,
  "health": {
   "state": "idle",
   "detail": ""
  },
  "pages": [
   {
    "id": "signalmap",
    "title": "Signal map"
   }
  ],
  "has_test": false
 },
 {
  "id": "wireless_mics",
  "name": "Wireless mics",
  "version": "0.1.0",
  "summary": "Shows battery, signal, audio and mute for Shure wireless receivers, and lists manual mics and in-ear packs, each tied to a Planning Center position. Unproven on real receivers.",
  "guide": "",
  "uses": [
   {
    "id": "planning_center",
    "name": "Planning Center",
    "enabled": true
   },
   {
    "id": "dante",
    "name": "Dante",
    "enabled": true
   }
  ],
  "enabled": true,
  "health": {
   "state": "warn",
   "detail": "Not set up: add a receiver or a manual mic"
  },
  "pages": [
   {
    "id": "wirelessmics",
    "title": "Wireless mics"
   }
  ],
  "has_test": true
 },
 {
  "id": "rf_monitor",
  "name": "RF monitor",
  "version": "1.0.0",
  "summary": "Watches the wireless mic frequencies with an RTL-SDR and alerts when one drops out.",
  "guide": "https://github.com/justin-small/relay#rf-monitor",
  "uses": [
   {
    "id": "crew",
    "name": "Crew app",
    "enabled": true
   },
   {
    "id": "wireless_mics",
    "name": "Wireless mics",
    "enabled": true
   }
  ],
  "enabled": true,
  "health": {
   "state": "idle",
   "detail": ""
  },
  "pages": [
   {
    "id": "rf_monitor",
    "title": "RF monitor"
   }
  ],
  "has_test": true
 },
 {
  "id": "tally_arbiter",
  "name": "Tally Arbiter",
  "version": "1.1.0",
  "summary": "Shows the tally Tally Arbiter serves (ATEM, OBS, vMix and others) on Relay's camera screens.",
  "guide": "https://github.com/justin-small/relay#cameras-and-tally",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "warn",
   "detail": "Not set up: enter Tally Arbiter's address"
  },
  "pages": [
   {
    "id": "tallyarbiter",
    "title": "Tally Arbiter"
   }
  ],
  "has_test": true
 },
 {
  "id": "crew",
  "name": "Crew app",
  "version": "1.11.0",
  "summary": "An installable page for the crew, signed in with a Relay account, that shows the plan and hosts the other crew features. Served over HTTPS on this network only.",
  "guide": "https://github.com/justin-small/relay#crew-app",
  "uses": [
   {
    "id": "planning_center",
    "name": "Planning Center",
    "enabled": true
   },
   {
    "id": "unifi",
    "name": "UniFi",
    "enabled": true
   }
  ],
  "enabled": true,
  "health": {
   "state": "ok",
   "detail": "The crew page is at /crew on the HTTPS port"
  },
  "pages": [
   {
    "id": "crew",
    "title": "Crew app"
   }
  ],
  "has_test": false
 },
 {
  "id": "intercom",
  "name": "Intercom",
  "version": "0.2.0",
  "summary": "Crew intercom on phones over the church network, using a media server Relay runs itself.",
  "guide": "https://github.com/justin-small/relay#intercom",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "error",
   "detail": "LiveKit: livekit-server is not installed. Install it (on a Mac: brew install livekit) and enter its path under Settings."
  },
  "pages": [
   {
    "id": "intercom",
    "title": "Channels"
   },
   {
    "id": "intercom-phones",
    "title": "Signed-in phones"
   }
  ],
  "has_test": false
 },
 {
  "id": "intercom_remote",
  "name": "Intercom remote",
  "version": "0.1.0",
  "summary": "Lets allowed crew use the intercom from outside the building, through Cloudflare Realtime.",
  "guide": "https://github.com/justin-small/relay#intercom-remote",
  "uses": [
   {
    "id": "intercom",
    "name": "Intercom",
    "enabled": true
   },
   {
    "id": "remote_access",
    "name": "Remote access",
    "enabled": true
   }
  ],
  "enabled": true,
  "health": {
   "state": "warn",
   "detail": "Enroll this install on the Remote access page first"
  },
  "pages": [
   {
    "id": "intercom-remote",
    "title": "Remote crew"
   }
  ],
  "has_test": true
 },
 {
  "id": "alert_events",
  "name": "Alert events out",
  "version": "1.1.0",
  "summary": "Sends a webhook or an OSC message when an alert or stage message is sent or an alert is acknowledged, and shows alert state to Bitfocus Companion.",
  "guide": "https://github.com/justin-small/relay#alert-events-out",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "idle",
   "detail": "Nothing is switched on to send to; Companion can still read the state"
  },
  "pages": [
   {
    "id": "alertevents",
    "title": "Alert events"
   }
  ],
  "has_test": true
 },
 {
  "id": "button_surface",
  "name": "Panel buttons",
  "version": "1.0.0",
  "summary": "Puts your own buttons on a caption panel. Each one presses a Bitfocus Companion button or calls a webhook.",
  "guide": "https://github.com/justin-small/relay#panel-buttons",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "idle",
   "detail": ""
  },
  "pages": [
   {
    "id": "buttonsurface",
    "title": "Panel buttons"
   }
  ],
  "has_test": false
 },
 {
  "id": "open_sound_meter",
  "name": "Open Sound Meter",
  "version": "1.0.0",
  "summary": "Shows the level Open Sound Meter measures in the room, next to Relay's own meter.",
  "guide": "https://github.com/justin-small/relay#sound-level",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "warn",
   "detail": "Listening, nothing heard yet"
  },
  "pages": [
   {
    "id": "opensoundmeter",
    "title": "Open Sound Meter"
   }
  ],
  "has_test": true
 },
 {
  "id": "song_key",
  "name": "Song key out",
  "version": "1.0.0",
  "summary": "Sends the live song's key to the front-of-house rig as MIDI or OSC.",
  "guide": "https://github.com/justin-small/relay#song-key-out",
  "uses": [
   {
    "id": "planning_center",
    "name": "Planning Center",
    "enabled": true
   },
   {
    "id": "propresenter",
    "name": "ProPresenter",
    "enabled": true
   }
  ],
  "enabled": true,
  "health": {
   "state": "warn",
   "detail": "No output is set"
  },
  "pages": [
   {
    "id": "songkey",
    "title": "Song key out"
   }
  ],
  "has_test": false
 },
 {
  "id": "prodmesh_rta",
  "name": "ProdMesh RTA",
  "version": "1.0.0",
  "summary": "Shows a remote ProdMesh analyser's level, loudness and 31-band spectrum next to Relay's own meter.",
  "guide": "https://github.com/justin-small/relay#sound-level",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "warn",
   "detail": "Not set up: enter the analyser's address"
  },
  "pages": [
   {
    "id": "prodmeshrta",
    "title": "ProdMesh RTA"
   }
  ],
  "has_test": true
 },
 {
  "id": "talkback",
  "name": "Talkback",
  "version": "1.0.0",
  "summary": "Transcribes the crew's talkback mic on a session of its own, apart from the caption feed.",
  "guide": "https://github.com/justin-small/relay#talkback",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "idle",
   "detail": "Not running"
  },
  "pages": [
   {
    "id": "talkback",
    "title": "Talkback"
   }
  ],
  "has_test": true
 },
 {
  "id": "stage_timer",
  "name": "Stage timer",
  "version": "1.0.0",
  "summary": "A countdown clock and messages to the stage, on confidence screens and panels.",
  "guide": "/static/modules/stage_timer/screen.html",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "idle",
   "detail": ""
  },
  "pages": [
   {
    "id": "stagetimer",
    "title": "Stage timer"
   }
  ],
  "has_test": false
 },
 {
  "id": "dmx",
  "name": "Art-Net and sACN",
  "version": "1.0.0",
  "summary": "Watches the lighting network, and brings up house lights or blacks out even when the console cannot.",
  "guide": "https://github.com/justin-small/relay#art-net-and-sacn",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "warn",
   "detail": "Not set up: add a universe to watch"
  },
  "pages": [
   {
    "id": "dmx",
    "title": "DMX network"
   }
  ],
  "has_test": true
 },
 {
  "id": "mcp",
  "name": "Command Center",
  "version": "1.0.0",
  "summary": "Drive Relay by chat, or from an AI app over MCP.",
  "guide": "https://github.com/justin-small/relay#command-center",
  "uses": [],
  "enabled": true,
  "health": {
   "state": "idle",
   "detail": ""
  },
  "pages": [
   {
    "id": "commandcenter",
    "title": "Command Center"
   }
  ],
  "has_test": false
 }
]
