// Sanitized, disposable Relay demo. No requests leave the rehearsal.
window.rehearsalData={
 "/api/admin/metering": {
  "config": {
   "meters": []
  },
  "status": [],
  "lanes": 32
 },
 "/api/admin/mixreport": {
  "config": {
   "enabled": false,
   "left": 1,
   "right": 2,
   "silence_dbfs": -50.0,
   "target_lufs": -16.0,
   "tolerance_lu": 2.0,
   "peak_limit_dbfs": -1.0,
   "rehearsal": false
  },
  "status": {
   "running": false,
   "session": null,
   "rows": 0,
   "latest": null,
   "error": "",
   "labels": [
    "31",
    "63",
    "125",
    "250",
    "500",
    "1k",
    "2k",
    "4k",
    "8k",
    "16k"
   ]
  },
  "sessions": [],
  "lanes": 32
 },
 "/api/admin/levels": {
  "config": {
   "log": false,
   "button": "",
   "after_s": 10,
   "weighting": "a",
   "spl": false,
   "quiet": false,
   "quiet_lufs": -30.0,
   "clip": false
  },
  "status": {
   "session": null,
   "rows": 0,
   "error": "",
   "alert": null
  },
  "sessions": [],
  "buttons": []
 },
 "/api/admin/modules": {
  "modules": [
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
     "detail": "Restart Relay to open port 57527 for the screens"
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
 },
 "/api/admin/me/phones": {
  "phones": []
 },
 "/api/admin/alert-events": {
  "webhook": {
   "enabled": false,
   "url": ""
  },
  "osc": {
   "enabled": false,
   "host": "",
   "port": 8000
  },
  "events": [
   "alert.sent",
   "alert.acknowledged",
   "alert.ended",
   "message.sent"
  ],
  "last_error": ""
 },
 "/api/admin/screens": {
  "places": [],
  "screens": [],
  "signage_on": true,
  "boards": [],
  "playlists": [],
  "schedules": [],
  "limits": {
   "name": 40
  },
  "now": 1797737084.524218
 },
 "/api/admin/audio_mixers/people": {
  "people": [
   {
    "id": 1,
    "name": "Owner"
   }
  ]
 },
 "/api/admin/audio_mixers/wait": {
  "version": 1,
  "desks": [],
  "settings": {
   "desks": [],
   "watchdog": {
    "on": false,
    "user_id": 0,
    "names": true,
    "scene": true,
    "mutes": []
   },
   "baselines": {},
   "patches": {},
   "names": {
    "style": "first"
   }
  },
  "models": [
   {
    "id": "avantis",
    "label": "Allen & Heath Avantis",
    "family": "Allen & Heath (MIDI)",
    "port": 51325,
    "tested": false,
    "names": true,
    "note": "MIDI over TCP. Turn on the console's MIDI and set its base channel (Utility > Control > MIDI).",
    "ahnet": true
   },
   {
    "id": "dlive",
    "label": "Allen & Heath dLive",
    "family": "Allen & Heath (MIDI)",
    "port": 51325,
    "tested": false,
    "names": true,
    "note": "MIDI over TCP to the MixRack (51325). Set the base MIDI channel to match the MixRack.",
    "ahnet": false
   },
   {
    "id": "gld",
    "label": "Allen & Heath GLD",
    "family": "Allen & Heath (MIDI)",
    "port": 51325,
    "tested": false,
    "names": true,
    "note": "MIDI over TCP. Set the MIDI channel to match Setup > Control > MIDI.",
    "ahnet": false
   },
   {
    "id": "qu16",
    "label": "Allen & Heath Qu-16",
    "family": "Allen & Heath (MIDI)",
    "port": 51325,
    "tested": false,
    "names": true,
    "note": "MIDI over TCP. Set the MIDI channel to match Setup > Control > MIDI.",
    "ahnet": false
   },
   {
    "id": "qu24",
    "label": "Allen & Heath Qu-24",
    "family": "Allen & Heath (MIDI)",
    "port": 51325,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "qu32",
    "label": "Allen & Heath Qu-32",
    "family": "Allen & Heath (MIDI)",
    "port": 51325,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "sq5",
    "label": "Allen & Heath SQ-5",
    "family": "Allen & Heath SQ (MIDI)",
    "port": 51325,
    "tested": false,
    "names": false,
    "note": "MIDI over TCP (NRPN). The SQ sends no channel names or colours over MIDI.",
    "ahnet": false
   },
   {
    "id": "sq6",
    "label": "Allen & Heath SQ-6",
    "family": "Allen & Heath SQ (MIDI)",
    "port": 51325,
    "tested": false,
    "names": false,
    "note": "",
    "ahnet": false
   },
   {
    "id": "sq7",
    "label": "Allen & Heath SQ-7",
    "family": "Allen & Heath SQ (MIDI)",
    "port": 51325,
    "tested": false,
    "names": false,
    "note": "",
    "ahnet": false
   },
   {
    "id": "x32",
    "label": "Behringer X32",
    "family": "Behringer X32 / Midas M32 (OSC)",
    "port": 10023,
    "tested": false,
    "names": true,
    "note": "OSC over UDP 10023. Relay asks for updates every few seconds (/xremote).",
    "ahnet": false
   },
   {
    "id": "m32",
    "label": "Midas M32",
    "family": "Behringer X32 / Midas M32 (OSC)",
    "port": 10023,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "wing",
    "label": "Behringer WING",
    "family": "Behringer WING (OSC)",
    "port": 2223,
    "tested": false,
    "names": true,
    "note": "OSC over UDP 2223. Relay renews its subscription every few seconds.",
    "ahnet": false
   },
   {
    "id": "cl1",
    "label": "Yamaha CL1",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "RCP over TCP 49280. Allow remote control from this computer's address on the console.",
    "ahnet": false
   },
   {
    "id": "cl3",
    "label": "Yamaha CL3",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "cl5",
    "label": "Yamaha CL5",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "ql1",
    "label": "Yamaha QL1",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "ql5",
    "label": "Yamaha QL5",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "tf1",
    "label": "Yamaha TF1",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "tf3",
    "label": "Yamaha TF3",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "tf5",
    "label": "Yamaha TF5",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "dm3",
    "label": "Yamaha DM3",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "dm7",
    "label": "Yamaha DM7",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   }
  ],
  "colours": [
   "off",
   "red",
   "green",
   "yellow",
   "blue",
   "purple",
   "cyan",
   "white",
   "orange",
   "pink"
  ],
  "max_desks": 8
 },
 "/api/admin/network/channels": {
  "channels": [
   {
    "id": 1,
    "ref": "channel:relay:1",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Alert tones",
    "gear_name": "Alert tones",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 1,
      "provider": "audiobus",
      "key": "dest:alerts",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Alert tones",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 2,
    "ref": "channel:relay:2",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Test tone",
    "gear_name": "Test tone",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 2,
      "provider": "audiobus",
      "key": "dest:test",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Test tone",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 3,
    "ref": "channel:relay:3",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Spoken translation: Arabic",
    "gear_name": "Spoken translation: Arabic",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 3,
      "provider": "audiobus",
      "key": "dest:speech:arabic",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Spoken translation: Arabic",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 4,
    "ref": "channel:relay:4",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Spoken translation: Chinese",
    "gear_name": "Spoken translation: Chinese",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 4,
      "provider": "audiobus",
      "key": "dest:speech:chinese",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Spoken translation: Chinese",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 5,
    "ref": "channel:relay:5",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Spoken translation: French",
    "gear_name": "Spoken translation: French",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 5,
      "provider": "audiobus",
      "key": "dest:speech:french",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Spoken translation: French",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 6,
    "ref": "channel:relay:6",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Spoken translation: German",
    "gear_name": "Spoken translation: German",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 6,
      "provider": "audiobus",
      "key": "dest:speech:german",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Spoken translation: German",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 7,
    "ref": "channel:relay:7",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Spoken translation: Hindi",
    "gear_name": "Spoken translation: Hindi",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 7,
      "provider": "audiobus",
      "key": "dest:speech:hindi",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Spoken translation: Hindi",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 8,
    "ref": "channel:relay:8",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Spoken translation: Hmong",
    "gear_name": "Spoken translation: Hmong",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 8,
      "provider": "audiobus",
      "key": "dest:speech:hmong",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Spoken translation: Hmong",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 9,
    "ref": "channel:relay:9",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Spoken translation: Indonesian",
    "gear_name": "Spoken translation: Indonesian",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 9,
      "provider": "audiobus",
      "key": "dest:speech:indonesian",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Spoken translation: Indonesian",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 10,
    "ref": "channel:relay:10",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Spoken translation: Italian",
    "gear_name": "Spoken translation: Italian",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 10,
      "provider": "audiobus",
      "key": "dest:speech:italian",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Spoken translation: Italian",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 11,
    "ref": "channel:relay:11",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Spoken translation: Japanese",
    "gear_name": "Spoken translation: Japanese",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 11,
      "provider": "audiobus",
      "key": "dest:speech:japanese",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Spoken translation: Japanese",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 12,
    "ref": "channel:relay:12",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Spoken translation: Korean",
    "gear_name": "Spoken translation: Korean",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 12,
      "provider": "audiobus",
      "key": "dest:speech:korean",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Spoken translation: Korean",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 13,
    "ref": "channel:relay:13",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Spoken translation: Nepali",
    "gear_name": "Spoken translation: Nepali",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 13,
      "provider": "audiobus",
      "key": "dest:speech:nepali",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Spoken translation: Nepali",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 14,
    "ref": "channel:relay:14",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Spoken translation: Portuguese",
    "gear_name": "Spoken translation: Portuguese",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 14,
      "provider": "audiobus",
      "key": "dest:speech:portuguese",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Spoken translation: Portuguese",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 15,
    "ref": "channel:relay:15",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Spoken translation: Russian",
    "gear_name": "Spoken translation: Russian",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 15,
      "provider": "audiobus",
      "key": "dest:speech:russian",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Spoken translation: Russian",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 16,
    "ref": "channel:relay:16",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Spoken translation: Spanish",
    "gear_name": "Spoken translation: Spanish",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 16,
      "provider": "audiobus",
      "key": "dest:speech:spanish",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Spoken translation: Spanish",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 17,
    "ref": "channel:relay:17",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Spoken translation: Telugu",
    "gear_name": "Spoken translation: Telugu",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 17,
      "provider": "audiobus",
      "key": "dest:speech:telugu",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Spoken translation: Telugu",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 18,
    "ref": "channel:relay:18",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Spoken translation: Vietnamese",
    "gear_name": "Spoken translation: Vietnamese",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 18,
      "provider": "audiobus",
      "key": "dest:speech:vietnamese",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": null,
      "gear_name": "Spoken translation: Vietnamese",
      "missing": false
     }
    ],
    "providers": [
     "audiobus"
    ],
    "direction": "source",
    "number": null,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 19,
    "ref": "channel:relay:19",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "NDI Audio 1",
    "gear_name": "NDI Audio 1",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 19,
      "provider": "portaudio",
      "key": "NDI Audio#1",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": 1,
      "gear_name": "NDI Audio 1",
      "missing": false
     }
    ],
    "providers": [
     "portaudio"
    ],
    "direction": "source",
    "number": 1,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 20,
    "ref": "channel:relay:20",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "NDI Audio 2",
    "gear_name": "NDI Audio 2",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 20,
      "provider": "portaudio",
      "key": "NDI Audio#2",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": 2,
      "gear_name": "NDI Audio 2",
      "missing": false
     }
    ],
    "providers": [
     "portaudio"
    ],
    "direction": "source",
    "number": 2,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 21,
    "ref": "channel:relay:21",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "MacBook Pro Microphone 1",
    "gear_name": "MacBook Pro Microphone 1",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 21,
      "provider": "portaudio",
      "key": "MacBook Pro Microphone#1",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": 1,
      "gear_name": "MacBook Pro Microphone 1",
      "missing": false
     }
    ],
    "providers": [
     "portaudio"
    ],
    "direction": "source",
    "number": 1,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 22,
    "ref": "channel:relay:22",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Microsoft Teams Audio 1",
    "gear_name": "Microsoft Teams Audio 1",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 22,
      "provider": "portaudio",
      "key": "Microsoft Teams Audio#1",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": 1,
      "gear_name": "Microsoft Teams Audio 1",
      "missing": false
     }
    ],
    "providers": [
     "portaudio"
    ],
    "direction": "source",
    "number": 1,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 23,
    "ref": "channel:relay:23",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Virgil Virtual Soundcard 1",
    "gear_name": "Virgil Virtual Soundcard 1",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 23,
      "provider": "portaudio",
      "key": "Virgil Virtual Soundcard#1",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": 1,
      "gear_name": "Virgil Virtual Soundcard 1",
      "missing": false
     }
    ],
    "providers": [
     "portaudio"
    ],
    "direction": "source",
    "number": 1,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 24,
    "ref": "channel:relay:24",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Virgil Virtual Soundcard 2",
    "gear_name": "Virgil Virtual Soundcard 2",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 24,
      "provider": "portaudio",
      "key": "Virgil Virtual Soundcard#2",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": 2,
      "gear_name": "Virgil Virtual Soundcard 2",
      "missing": false
     }
    ],
    "providers": [
     "portaudio"
    ],
    "direction": "source",
    "number": 2,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 25,
    "ref": "channel:relay:25",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Virgil Virtual Soundcard 3",
    "gear_name": "Virgil Virtual Soundcard 3",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 25,
      "provider": "portaudio",
      "key": "Virgil Virtual Soundcard#3",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": 3,
      "gear_name": "Virgil Virtual Soundcard 3",
      "missing": false
     }
    ],
    "providers": [
     "portaudio"
    ],
    "direction": "source",
    "number": 3,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 26,
    "ref": "channel:relay:26",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Virgil Virtual Soundcard 4",
    "gear_name": "Virgil Virtual Soundcard 4",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 26,
      "provider": "portaudio",
      "key": "Virgil Virtual Soundcard#4",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": 4,
      "gear_name": "Virgil Virtual Soundcard 4",
      "missing": false
     }
    ],
    "providers": [
     "portaudio"
    ],
    "direction": "source",
    "number": 4,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 27,
    "ref": "channel:relay:27",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Virgil Virtual Soundcard 5",
    "gear_name": "Virgil Virtual Soundcard 5",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 27,
      "provider": "portaudio",
      "key": "Virgil Virtual Soundcard#5",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": 5,
      "gear_name": "Virgil Virtual Soundcard 5",
      "missing": false
     }
    ],
    "providers": [
     "portaudio"
    ],
    "direction": "source",
    "number": 5,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 28,
    "ref": "channel:relay:28",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Virgil Virtual Soundcard 6",
    "gear_name": "Virgil Virtual Soundcard 6",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 28,
      "provider": "portaudio",
      "key": "Virgil Virtual Soundcard#6",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": 6,
      "gear_name": "Virgil Virtual Soundcard 6",
      "missing": false
     }
    ],
    "providers": [
     "portaudio"
    ],
    "direction": "source",
    "number": 6,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 29,
    "ref": "channel:relay:29",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Virgil Virtual Soundcard 7",
    "gear_name": "Virgil Virtual Soundcard 7",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 29,
      "provider": "portaudio",
      "key": "Virgil Virtual Soundcard#7",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": 7,
      "gear_name": "Virgil Virtual Soundcard 7",
      "missing": false
     }
    ],
    "providers": [
     "portaudio"
    ],
    "direction": "source",
    "number": 7,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   },
   {
    "id": 30,
    "ref": "channel:relay:30",
    "kind": "audio",
    "name": "",
    "note": "",
    "shown": "Virgil Virtual Soundcard 8",
    "gear_name": "Virgil Virtual Soundcard 8",
    "can_device": false,
    "missing": false,
    "ends": [
     {
      "id": 30,
      "provider": "portaudio",
      "key": "Virgil Virtual Soundcard#8",
      "gear": null,
      "gear_ref": "",
      "direction": "source",
      "number": 8,
      "gear_name": "Virgil Virtual Soundcard 8",
      "missing": false
     }
    ],
    "providers": [
     "portaudio"
    ],
    "direction": "source",
    "number": 8,
    "gear_ref": "",
    "fed_by": [],
    "asked": [],
    "feeds": []
   }
  ],
  "suggestions": []
 },
 "/api/admin/state": {
  "config": {
   "security": {
    "rate": {
     "login": [
      1000,
      60
     ]
    }
   },
   "cameras": {
    "cameras": [],
    "passwords": {},
    "shares": {},
    "share_port": 57528
   },
   "signage": {
    "port": 57527,
    "alert_screens": "all",
    "alert_groups": [],
    "override_until": "next_change"
   },
   "ai": {
    "tasks": {
     "translation": {
      "provider": "vercel",
      "model": "openai/gpt-6-luna",
      "openai_model": "gpt-6-luna"
     },
     "command_center": {
      "provider": "vercel",
      "model": "anthropic/claude-sonnet-5.5",
      "openai_model": "gpt-6-luna"
     },
     "summaries": {
      "provider": "vercel",
      "model": "openai/gpt-6-luna",
      "openai_model": "gpt-6-luna"
     },
     "speech": {
      "provider": "vercel",
      "model": "openai/tts-1",
      "openai_model": "tts-1"
     }
    }
   },
   "crew": {
    "name": "Relay crew",
    "show_plan": true,
    "geofence": null,
    "embed_hosts": [
     "youtube-nocookie.com",
     "youtube.com",
     "docs.google.com",
     "drive.google.com",
     "player.vimeo.com"
    ],
    "join_port": 8096,
    "remote_app": "off"
   },
   "realtime": {
    "transcribe_model": "gpt-live-transcribe",
    "backend": "scribe",
    "scribe_model": "elevenlabs/scribe-v2-realtime",
    "text_reasoning_effort": "none",
    "segment_idle_s": 1.0,
    "segment_max_idle_s": 10.0,
    "gate_silence": true,
    "noise_reduction": null,
    "offline_fallback": false,
    "offline_after_s": 10.0,
    "offline_model": ""
   },
   "audio_lane": 1,
   "audio_bus": {
    "lanes": [],
    "outputs": [],
    "matrix": []
   },
   "mixreport": {
    "enabled": false,
    "left": 1,
    "right": 2,
    "silence_dbfs": -50.0,
    "target_lufs": -16.0,
    "tolerance_lu": 2.0,
    "peak_limit_dbfs": -1.0,
    "rehearsal": false
   },
   "metering": {
    "meters": []
   },
   "source_language": "ENGLISH",
   "targets": {
    "SPANISH": {
     "enabled": true
    },
    "PORTUGUESE": {
     "enabled": false
    },
    "FRENCH": {
     "enabled": false
    },
    "GERMAN": {
     "enabled": false
    },
    "ITALIAN": {
     "enabled": false
    },
    "RUSSIAN": {
     "enabled": false
    },
    "CHINESE": {
     "enabled": false
    },
    "JAPANESE": {
     "enabled": false
    },
    "KOREAN": {
     "enabled": false
    },
    "HINDI": {
     "enabled": false
    },
    "INDONESIAN": {
     "enabled": false
    },
    "VIETNAMESE": {
     "enabled": false
    },
    "ARABIC": {
     "enabled": false
    },
    "NEPALI": {
     "enabled": false
    },
    "TELUGU": {
     "enabled": false
    },
    "HMONG": {
     "enabled": false
    }
   },
   "default_font_px": 40,
   "speaking_indicator_vad": true,
   "blocklist_file": "blocklist.txt",
   "history_lines": 40,
   "stream_captions": true,
   "recording": {
    "enabled": false,
    "dir": "recordings",
    "keep_runs": 20
   },
   "timezone": "",
   "schedules": [],
   "overlays": [],
   "boards": [],
   "panels": {},
   "alerts": {
    "auto_stop_s": 120,
    "buttons": [],
    "require_signin": false,
    "messages": {
     "presets": [],
     "free": {
      "panels": [],
      "screens": [],
      "level": "info"
     },
     "message_s": 10,
     "banner_s": 300
    },
    "replies": []
   },
   "modules": {
    "remote_access": {
     "enabled": true
    },
    "ndi": {
     "enabled": true
    },
    "signage": {
     "enabled": true
    },
    "signage_web": {
     "enabled": true
    },
    "planning_center": {
     "enabled": true
    },
    "propresenter": {
     "enabled": true
    },
    "obs": {
     "enabled": true
    },
    "dante": {
     "enabled": true
    },
    "cameras": {
     "enabled": true
    },
    "reaper": {
     "enabled": true
    },
    "blackmagic": {
     "enabled": true
    },
    "lighting": {
     "enabled": true
    },
    "unifi": {
     "enabled": true
    },
    "ups": {
     "enabled": true
    },
    "network_discovery": {
     "enabled": true
    },
    "youtube": {
     "enabled": true
    },
    "parent_paging": {
     "enabled": true
    },
    "audio_mixers": {
     "enabled": true
    },
    "signalmap": {
     "enabled": true
    },
    "wireless_mics": {
     "enabled": true
    },
    "rf_monitor": {
     "enabled": true
    },
    "tally_arbiter": {
     "enabled": true
    },
    "crew": {
     "enabled": true
    },
    "intercom": {
     "enabled": true
    },
    "intercom_remote": {
     "enabled": true
    },
    "alert_events": {
     "enabled": true
    },
    "button_surface": {
     "enabled": true
    },
    "open_sound_meter": {
     "enabled": true
    },
    "song_key": {
     "enabled": true
    },
    "prodmesh_rta": {
     "enabled": true
    },
    "talkback": {
     "enabled": true
    },
    "stage_timer": {
     "enabled": true
    },
    "dmx": {
     "enabled": true
    },
    "mcp": {
     "enabled": true
    }
   },
   "network": {
    "routes": {},
    "policy": {}
   },
   "network_map": {
    "names": {},
    "notes": {},
    "places": []
   },
   "host": "127.0.0.1",
   "admin_host": "127.0.0.1",
   "port": 8094,
   "admin_port": 8095,
   "admin_fqdn": "",
   "backup_passphrase_set": false,
   "secret_store": "key file",
   "openai_api_key_set": false,
   "openai_api_key_hint": "",
   "vercel_api_key_set": false,
   "vercel_api_key_hint": "",
   "elevenlabs_api_key_set": false,
   "elevenlabs_api_key_hint": "",
   "engine_schedules": [],
   "engine_cue": "",
   "captions": {},
   "remote_access": {
    "enrolled": false,
    "url": ""
   },
   "ndi": {
    "servers": [],
    "mdns": true,
    "extra_ips": [],
    "groups": [],
    "interval": 15,
    "view_fps": 15,
    "view_quality": 60,
    "view_width": 1280,
    "view_max": 4,
    "view_bandwidth": "high",
    "tally": {},
    "multiviews": [],
    "out_on": [],
    "out_size": "1280x720",
    "out_fps": 30,
    "tests": [],
    "tests_on": [],
    "router_outputs": [],
    "watch": {
     "on": false,
     "auto": true,
     "sources": [],
     "hold": 10,
     "schedule": "",
     "sound": true
    },
    "panel_video": [],
    "bridge": [],
    "routes": [],
    "salvos": []
   },
   "signage_web": {
    "links": []
   },
   "planning_center": {
    "connected": false,
    "service_types": [],
    "show_notes": false,
    "rundown_screen": false
   },
   "propresenter": {
    "enabled": false,
    "computers": [],
    "primary": "",
    "host": "",
    "port": 0,
    "view_only": false,
    "songs_library": "Songs",
    "songs_only": true,
    "lyrics": {
     "viewer": false,
     "screen": true,
     "overlay": false,
     "panels": true
    },
    "macros_mode": "selected",
    "macros_allowed": [],
    "timers": {
     "amber_s": 120,
     "red_s": 30,
     "show": []
    },
    "tags": {
     "enabled": false,
     "settle_s": 1.5
    },
    "lobby": {
     "playlist": "",
     "interval_s": 8.0,
     "loop": true
    },
    "view": {
     "timer": "",
     "public": false
    },
    "signage": {
     "enabled": false,
     "playlist": ""
    },
    "check": {
     "macros": [],
     "looks": [],
     "timers": [],
     "playlist": ""
    },
    "link": {
     "follow": false,
     "drive": false,
     "dwell_s": 10.0,
     "allow_back": false,
     "service_type": "",
     "threshold": 0.8,
     "mapping": [],
     "owned": {}
    }
   },
   "obs": {
    "machines": []
   },
   "dante": {},
   "reaper": {
    "machines": []
   },
   "blackmagic": {
    "devices": []
   },
   "lighting": {
    "programs": [],
    "pages": []
   },
   "unifi": {
    "host": "",
    "port": 443,
    "site": "default",
    "away_s": 300,
    "fingerprint": "",
    "username": "",
    "poll_s": 30,
    "probe_target": "1.1.1.1",
    "api_key_set": false,
    "password_set": false
   },
   "ups": {
    "units": [],
    "button": "Power",
    "interval_s": 15,
    "low_pct": 30
   },
   "network_discovery": {
    "ranges": [],
    "every_min": 30
   },
   "youtube": {
    "idle_s": 600,
    "client_id": "",
    "live_s": 60,
    "client_secret_set": false
   },
   "parent_paging": {
    "mode": "queue",
    "message": "Parent Page",
    "token": "code",
    "timeout_min": 10,
    "rooms": []
   },
   "audio_mixers": {
    "desks": [],
    "watchdog": {
     "on": false,
     "user_id": 0,
     "names": true,
     "scene": true,
     "mutes": []
    },
    "baselines": {},
    "patches": {},
    "names": {
     "style": "first"
    }
   },
   "signalmap": {},
   "wireless_mics": {
    "receivers": [],
    "manual": [],
    "assign": {},
    "low_battery": 20,
    "weak_rf_dbm": -85
   },
   "rf_monitor": {
    "devices": [],
    "mics": [],
    "band": {
     "start_mhz": 470.0,
     "stop_mhz": 608.0
    },
    "alerts_on": true,
    "dropout_s": 5,
    "margin_db": 10,
    "unknown_db": 20,
    "scan_min": 0,
    "button": "RF",
    "notify": [],
    "ignore_mhz": [],
    "baseline": ""
   },
   "tally_arbiter": {
    "host": "",
    "port": 4455
   },
   "intercom": {
    "binary_path": "",
    "node_ip": "",
    "log_days": 30,
    "thresholds": {
     "lag_warn_ms": 50,
     "lag_error_ms": 250,
     "lag_error_s": 15,
     "rss_warn_mb": 1024,
     "db_write_warn_ms": 50,
     "wal_warn_mb": 64,
     "backup_warn_h": 26,
     "bridge_error_s": 120,
     "loss_warn_pct": 2,
     "loss_error_pct": 5,
     "jitter_warn_ms": 30,
     "jitter_error_ms": 60,
     "latency_warn_ms": 150,
     "grant_warn_ms": 100
    }
   },
   "intercom_remote": {
    "feeds": []
   },
   "alert_events": {
    "webhook": {
     "enabled": false,
     "url": ""
    },
    "osc": {
     "enabled": false,
     "host": "",
     "port": 8000
    }
   },
   "button_surface": {
    "buttons": []
   },
   "open_sound_meter": {
    "group": "",
    "port": 9999,
    "weighting": "A",
    "response": "slow",
    "warn_db": 85.0,
    "limit_db": 95.0
   },
   "song_key": {
    "service_type": "",
    "planning_center": true,
    "propresenter": true,
    "osc_host": "",
    "osc_port": 9000,
    "midi_port": "",
    "rtp_host": "",
    "rtp_port": 5004,
    "channel": 1,
    "cc": null
   },
   "prodmesh_rta": {
    "url": "",
    "warn_db": 85.0,
    "limit_db": 95.0
   },
   "talkback": {
    "lanes": [
     {
      "id": "talkback",
      "name": "Talkback",
      "lane": 0,
      "backend": "",
      "source_language": "",
      "shared_ok": false,
      "follow": false,
      "lead_min": 15,
      "stop_min": 0,
      "also_stop": false
     }
    ]
   },
   "stage_timer": {
    "warn_s": 120,
    "alert_s": 30
   },
   "dmx": {
    "universes": [],
    "priority": 150,
    "send_to": "",
    "poll_targets": [],
    "house": "",
    "alert_button": "",
    "snapshots": []
   },
   "mcp": {
    "disabled": [],
    "pipelines": []
   }
  },
  "status": {
   "running": false,
   "started_at": null,
   "captions_running": false,
   "stream": {
    "running": false,
    "started_at": null,
    "captions": true,
    "captions_available": true
   },
   "error": null,
   "backend": null,
   "translation": null,
   "backends": [
    {
     "id": "scribe",
     "label": "ElevenLabs Scribe v2 Realtime (Vercel)",
     "available": false,
     "price_per_hour": 0.39
    },
    {
     "id": "openai",
     "label": "OpenAI",
     "available": false,
     "price_per_hour": null
    },
    {
     "id": "elevenlabs",
     "label": "ElevenLabs Scribe v3 Live (speaker labels)",
     "available": false,
     "price_per_hour": 0.22
    },
    {
     "id": "offline",
     "label": "Offline (runs on this computer)",
     "available": true,
     "price_per_hour": null
    }
   ],
   "audio": {
    "running": false,
    "device": null,
    "native_rate": 48000,
    "target_rate": 24000,
    "channel": 0,
    "error": null,
    "notice": null,
    "reconnecting": false,
    "consumers": 0,
    "dropped_capture": 0,
    "level": 0.0,
    "peak": 0.0,
    "peak_hold": 0.0,
    "rms_dbfs": -60.0,
    "peak_dbfs": -60.0,
    "clipping": false,
    "clipped_samples": 0,
    "speaking": false,
    "last_audio_ts": null
   },
   "sessions": [],
   "viewers": 0,
   "streams": [],
   "blocklist": [],
   "blocklist_file": "/sample/relay/blocklist.txt",
   "blocklist_max": 1000,
   "source_language": "ENGLISH",
   "schedule": {
    "count": 0,
    "enabled": 0,
    "active_schedule": null,
    "started_by_schedule": null,
    "held": false,
    "next_scheduled_start": null,
    "next_scheduled_stop": null
   },
   "targets": [
    {
     "target": "ARABIC",
     "label": "Arabic",
     "language_label": "Arabic",
     "enabled": false,
     "live": false
    },
    {
     "target": "CHINESE",
     "label": "Chinese",
     "language_label": "Chinese",
     "enabled": false,
     "live": false
    },
    {
     "target": "FRENCH",
     "label": "French",
     "language_label": "French",
     "enabled": false,
     "live": false
    },
    {
     "target": "GERMAN",
     "label": "German",
     "language_label": "German",
     "enabled": false,
     "live": false
    },
    {
     "target": "HINDI",
     "label": "Hindi",
     "language_label": "Hindi",
     "enabled": false,
     "live": false
    },
    {
     "target": "HMONG",
     "label": "Hmong",
     "language_label": "Hmong",
     "enabled": false,
     "live": false
    },
    {
     "target": "INDONESIAN",
     "label": "Indonesian",
     "language_label": "Indonesian",
     "enabled": false,
     "live": false
    },
    {
     "target": "ITALIAN",
     "label": "Italian",
     "language_label": "Italian",
     "enabled": false,
     "live": false
    },
    {
     "target": "JAPANESE",
     "label": "Japanese",
     "language_label": "Japanese",
     "enabled": false,
     "live": false
    },
    {
     "target": "KOREAN",
     "label": "Korean",
     "language_label": "Korean",
     "enabled": false,
     "live": false
    },
    {
     "target": "NEPALI",
     "label": "Nepali",
     "language_label": "Nepali",
     "enabled": false,
     "live": false
    },
    {
     "target": "PORTUGUESE",
     "label": "Portuguese",
     "language_label": "Portuguese",
     "enabled": false,
     "live": false
    },
    {
     "target": "RUSSIAN",
     "label": "Russian",
     "language_label": "Russian",
     "enabled": false,
     "live": false
    },
    {
     "target": "SPANISH",
     "label": "Spanish",
     "language_label": "Spanish",
     "enabled": true,
     "live": false
    },
    {
     "target": "TELUGU",
     "label": "Telugu",
     "language_label": "Telugu",
     "enabled": false,
     "live": false
    },
    {
     "target": "VIETNAMESE",
     "label": "Vietnamese",
     "language_label": "Vietnamese",
     "enabled": false,
     "live": false
    }
   ]
  },
  "lanes": [],
  "urls": [
   "http://192.0.2.15:8094",
   "http://192.0.2.16:8094",
   "http://127.0.0.1:8094"
  ],
  "serving": {
   "viewer_port": 8094,
   "admin_port": 8095,
   "notices": [],
   "panel_urls": [
    "https://192.0.2.15:8095/admin",
    "https://192.0.2.16:8095/admin"
   ],
   "certificate": {
    "fingerprint": "Demo certificate",
    "names": [
     "localhost",
     "relay-demo",
     "relay-demo.local",
     "192.0.2.15",
     "192.0.2.16",
     "127.0.0.1"
    ],
    "expires": "2028-01-21T03:24:42.321764Z",
    "changed": null
   }
  },
  "timezones": [
   {
    "id": "America/New_York",
    "label": "Eastern"
   },
   {
    "id": "America/Chicago",
    "label": "Central"
   },
   {
    "id": "America/Denver",
    "label": "Mountain"
   },
   {
    "id": "America/Phoenix",
    "label": "Mountain – Arizona (no DST)"
   },
   {
    "id": "America/Los_Angeles",
    "label": "Pacific"
   },
   {
    "id": "America/Anchorage",
    "label": "Alaska"
   },
   {
    "id": "Pacific/Honolulu",
    "label": "Hawaii"
   }
  ]
 },
 "/api/admin/network/alerts": {
  "settings": {
   "kinds": [],
   "devices": [],
   "after_s": 60,
   "button": "Network"
  },
  "kinds": [
   "port",
   "poe",
   "offline",
   "source",
   "note"
  ],
  "buttons": [],
  "open": []
 },
 "/api/admin/network/snapshots": {
  "snapshots": [],
  "ignore": [],
  "ignore_clients": true
 },
 "/api/admin/network/docs": {
  "cables": [],
  "patch": [
   {
    "device": "This Relay computer",
    "rack": "",
    "place": "",
    "where": "",
    "ports": [
     {
      "port": "en4",
      "key": "mac:02:00:00:00:00:00/en4",
      "kind": "eth",
      "note": "",
      "to": []
     },
     {
      "port": "en5",
      "key": "mac:02:00:00:00:00:00/en5",
      "kind": "eth",
      "note": "",
      "to": []
     },
     {
      "port": "en6",
      "key": "mac:02:00:00:00:00:00/en6",
      "kind": "eth",
      "note": "",
      "to": []
     },
     {
      "port": "en1",
      "key": "mac:02:00:00:00:00:00/en1",
      "kind": "eth",
      "note": "",
      "to": []
     },
     {
      "port": "en2",
      "key": "mac:02:00:00:00:00:00/en2",
      "kind": "eth",
      "note": "",
      "to": []
     },
     {
      "port": "en3",
      "key": "mac:02:00:00:00:00:00/en3",
      "kind": "eth",
      "note": "",
      "to": []
     },
     {
      "port": "en0",
      "key": "mac:02:00:00:00:00:00/en0",
      "kind": "eth",
      "note": "",
      "to": []
     },
     {
      "port": "nan0",
      "key": "mac:02:00:00:00:00:00/nan0",
      "kind": "other",
      "note": "",
      "to": []
     }
    ]
   }
  ]
 },
 "/api/admin/network/checks": {
  "routes": [
   {
    "kind": "dante",
    "label": "Dante subscriptions",
    "presets": [],
    "preset": null,
    "state": "unset",
    "rows": []
   }
  ],
  "modules": [
   {
    "id": "remote_access",
    "name": "Remote access",
    "health": "warn"
   },
   {
    "id": "ndi",
    "name": "NDI",
    "health": "ok"
   },
   {
    "id": "signage",
    "name": "Signage",
    "health": "warn"
   },
   {
    "id": "signage_web",
    "name": "Signage: web pages and YouTube",
    "health": "ok"
   },
   {
    "id": "planning_center",
    "name": "Planning Center",
    "health": "warn"
   },
   {
    "id": "propresenter",
    "name": "ProPresenter",
    "health": "warn"
   },
   {
    "id": "obs",
    "name": "OBS Studio",
    "health": "warn"
   },
   {
    "id": "dante",
    "name": "Dante",
    "health": "warn"
   },
   {
    "id": "cameras",
    "name": "Cameras",
    "health": "idle"
   },
   {
    "id": "reaper",
    "name": "REAPER",
    "health": "idle"
   },
   {
    "id": "blackmagic",
    "name": "Blackmagic",
    "health": "warn"
   },
   {
    "id": "lighting",
    "name": "Lighting cues",
    "health": "warn"
   },
   {
    "id": "unifi",
    "name": "UniFi",
    "health": "idle"
   },
   {
    "id": "ups",
    "name": "UPS monitoring",
    "health": "idle"
   },
   {
    "id": "network_discovery",
    "name": "Network discovery",
    "health": "idle"
   },
   {
    "id": "youtube",
    "name": "YouTube",
    "health": "idle"
   },
   {
    "id": "parent_paging",
    "name": "Parent paging",
    "health": "idle"
   },
   {
    "id": "audio_mixers",
    "name": "Audio Mixers",
    "health": "idle"
   },
   {
    "id": "signalmap",
    "name": "Signal map",
    "health": "idle"
   },
   {
    "id": "wireless_mics",
    "name": "Wireless mics",
    "health": "warn"
   },
   {
    "id": "rf_monitor",
    "name": "RF monitor",
    "health": "idle"
   },
   {
    "id": "tally_arbiter",
    "name": "Tally Arbiter",
    "health": "warn"
   },
   {
    "id": "crew",
    "name": "Crew app",
    "health": "ok"
   },
   {
    "id": "intercom",
    "name": "Intercom",
    "health": "error"
   },
   {
    "id": "intercom_remote",
    "name": "Intercom remote",
    "health": "warn"
   },
   {
    "id": "alert_events",
    "name": "Alert events out",
    "health": "idle"
   },
   {
    "id": "button_surface",
    "name": "Panel buttons",
    "health": "idle"
   },
   {
    "id": "open_sound_meter",
    "name": "Open Sound Meter",
    "health": "warn"
   },
   {
    "id": "song_key",
    "name": "Song key out",
    "health": "warn"
   },
   {
    "id": "prodmesh_rta",
    "name": "ProdMesh RTA",
    "health": "warn"
   },
   {
    "id": "talkback",
    "name": "Talkback",
    "health": "idle"
   },
   {
    "id": "stage_timer",
    "name": "Stage timer",
    "health": "idle"
   },
   {
    "id": "dmx",
    "name": "Art-Net and sACN",
    "health": "warn"
   },
   {
    "id": "mcp",
    "name": "Command Center",
    "health": "idle"
   }
  ]
 },
 "/api/admin/blackmagic": {
  "devices": [],
  "cables": [],
  "warnings": [],
  "configured": false,
  "drawings": {
   "tvs-hd8": "ATEM Television Studio HD8",
   "atem-rack": "ATEM rack switcher",
   "mini-extreme": "ATEM Mini Extreme",
   "mini-pro": "ATEM Mini / Mini Pro",
   "hyperdeck-studio": "HyperDeck Studio",
   "videohub": "Videohub"
  },
  "connected": 0
 },
 "/api/admin/button-surface": {
  "companion": "",
  "buttons": [],
  "last_error": ""
 },
 "/api/admin/cameras": {
  "cameras": [],
  "share_port": 57528,
  "problem": ""
 },
 "/api/admin/crew": {
  "name": "Relay crew",
  "show_plan": true,
  "geofence": null,
  "embed_hosts": [
   "youtube-nocookie.com",
   "youtube.com",
   "docs.google.com",
   "drive.google.com",
   "player.vimeo.com"
  ],
  "join_port": 8096,
  "remote_app": "off"
 },
 "/api/admin/crew/people": {
  "people": [
   {
    "id": 1,
    "username": "owner",
    "name": "Owner",
    "account_role": "owner",
    "disabled": false,
    "crew_role": "",
    "crew_role_set": "",
    "usual_position": "",
    "linked": false,
    "pc_name": "",
    "suggested_name": ""
   }
  ],
  "planning_center": true
 },
 "/api/admin/dante": {
  "devices": [],
  "error": "",
  "scanned": 0.0,
  "running": true,
  "reachable": 0,
  "online": 0,
  "unreachable": 0,
  "problems": [],
  "levels": [],
  "leader": ""
 },
 "/api/admin/dmx": {
  "universes": [],
  "priority": 150,
  "send_to": "",
  "poll_targets": [],
  "house": "",
  "alert_button": "",
  "snapshots": [],
  "nodes": [],
  "polling": false,
  "sending": null,
  "error": "",
  "buttons": []
 },
 "/api/admin/crew/join": {
  "host": "192.0.2.15",
  "crew_url": "https://192.0.2.15:8095/crew",
  "join_url": "http://192.0.2.15:8096/crew-join",
  "app_url": "",
  "fingerprint": ""
 },
 "/api/admin/crew/calltimes": {
  "rules": [],
  "teams": [],
  "schedules": [],
  "planning_center": true
 },
 "/api/admin/dante/routing": {
  "devices": [],
  "locks": [],
  "undo": null,
  "presets": []
 },
 "/api/admin/intercom/production": {
  "label": "",
  "plan_available": true
 },
 "/api/admin/intercom/health": {
  "state": "error",
  "cards": [
   {
    "id": "livekit",
    "title": "LiveKit",
    "state": "error",
    "detail": "livekit-server is not installed. Install it (on a Mac: brew install livekit) and enter its path under Settings.",
    "facts": {
     "rooms": null,
     "participants": null,
     "failed_checks": 0
    }
   },
   {
    "id": "app",
    "title": "Relay app",
    "state": "idle",
    "detail": "Measuring",
    "facts": {
     "lag_ms": null,
     "rss_mb": 101.0,
     "open_files": 31
    }
   },
   {
    "id": "database",
    "title": "Database",
    "state": "warn",
    "detail": "No backup yet",
    "facts": {
     "write_ms": 0.1,
     "wal_mb": 0.9,
     "backup_age_h": null
    }
   },
   {
    "id": "audio",
    "title": "Audio quality",
    "state": "idle",
    "detail": "No phone has reported yet",
    "facts": {
     "phones": 0
    }
   },
   {
    "id": "latency",
    "title": "Local latency",
    "state": "idle",
    "detail": "No phone connected",
    "facts": {
     "p50_ms": null,
     "p95_ms": null,
     "samples": 0
    }
   },
   {
    "id": "grant",
    "title": "Talk grant time",
    "state": "idle",
    "detail": "Nobody has pressed talk in the last 5 min",
    "facts": {
     "p50_ms": null,
     "p95_ms": null,
     "samples": 0
    }
   }
  ],
  "thresholds": {
   "lag_warn_ms": 50,
   "lag_error_ms": 250,
   "lag_error_s": 15,
   "rss_warn_mb": 1024,
   "db_write_warn_ms": 50,
   "wal_warn_mb": 64,
   "backup_warn_h": 26,
   "bridge_error_s": 120,
   "loss_warn_pct": 2,
   "loss_error_pct": 5,
   "jitter_warn_ms": 30,
   "jitter_error_ms": 60,
   "latency_warn_ms": 150,
   "grant_warn_ms": 100
  },
  "defaults": {
   "lag_warn_ms": 50,
   "lag_error_ms": 250,
   "lag_error_s": 15,
   "rss_warn_mb": 1024,
   "db_write_warn_ms": 50,
   "wal_warn_mb": 64,
   "backup_warn_h": 26,
   "bridge_error_s": 120,
   "loss_warn_pct": 2,
   "loss_error_pct": 5,
   "jitter_warn_ms": 30,
   "jitter_error_ms": 60,
   "latency_warn_ms": 150,
   "grant_warn_ms": 100
  },
  "labels": {
   "lag_warn_ms": "Event-loop lag, warn above (ms)",
   "lag_error_ms": "Event-loop lag, error above (ms)",
   "lag_error_s": "… held for (s)",
   "rss_warn_mb": "Relay memory, warn above (MB)",
   "db_write_warn_ms": "Database write, warn above (ms)",
   "wal_warn_mb": "Database WAL file, warn above (MB)",
   "backup_warn_h": "Last backup, warn when older than (h)",
   "bridge_error_s": "Cloudflare bridge down, error after (s)",
   "loss_warn_pct": "Packet loss, warn above (%)",
   "loss_error_pct": "Packet loss, error above (%)",
   "jitter_warn_ms": "Jitter, warn above (ms)",
   "jitter_error_ms": "Jitter, error above (ms)",
   "latency_warn_ms": "Round trip p95, warn above (ms)",
   "grant_warn_ms": "Talk grant p95, warn above (ms)"
  }
 },
 "/crew/api/activity": {
  "entries": [],
  "more": false,
  "people": []
 },
 "/api/admin/crew/notifications": {
  "notifications": [],
  "targets": {
   "people": [
    {
     "id": 1,
     "name": "Owner",
     "role": "",
     "phone": false
    }
   ],
   "teams": []
  },
  "planning_center": true
 },
 "/api/admin/crew/checklist-leads": {
  "leads": [],
  "picks": [],
  "people": [
   {
    "id": 1,
    "name": "Owner"
   }
  ]
 },
 "/api/admin/crew/arrivals": {
  "plan": "day:2026-12-19",
  "people": [],
  "arrived": 0,
  "total": 0
 },
 "/api/admin/intercom/events": {
  "events": [
   {
    "at": "2026-12-20T03:24:42Z",
    "kind": "server_restart",
    "user": "",
    "device": "",
    "channel": "",
    "actor": "",
    "detail": {}
   }
  ],
  "hours": 24
 },
 "/api/admin/crew/checklists": {
  "plan": "day:2026-12-19",
  "today": true,
  "people": [],
  "plans": [],
  "done": 0,
  "total": 0
 },
 "/api/admin/discovery": {
  "ranges": [],
  "every_min": 30,
  "found": [],
  "has_community": false,
  "searching": false,
  "searched_at": null,
  "answered": null,
  "network": ""
 },
 "/api/admin/obs": {
  "machines": [],
  "languages": [
   {
    "id": "source",
    "label": "Source language (the captions)"
   },
   {
    "id": "SPANISH",
    "label": "Spanish"
   },
   {
    "id": "PORTUGUESE",
    "label": "Portuguese"
   },
   {
    "id": "FRENCH",
    "label": "French"
   },
   {
    "id": "GERMAN",
    "label": "German"
   },
   {
    "id": "ITALIAN",
    "label": "Italian"
   },
   {
    "id": "RUSSIAN",
    "label": "Russian"
   },
   {
    "id": "CHINESE",
    "label": "Chinese"
   },
   {
    "id": "JAPANESE",
    "label": "Japanese"
   },
   {
    "id": "KOREAN",
    "label": "Korean"
   },
   {
    "id": "HINDI",
    "label": "Hindi"
   },
   {
    "id": "INDONESIAN",
    "label": "Indonesian"
   },
   {
    "id": "VIETNAMESE",
    "label": "Vietnamese"
   },
   {
    "id": "ARABIC",
    "label": "Arabic"
   },
   {
    "id": "NEPALI",
    "label": "Nepali"
   },
   {
    "id": "TELUGU",
    "label": "Telugu"
   },
   {
    "id": "HMONG",
    "label": "Hmong"
   }
  ],
  "alert_buttons": []
 },
 "/api/admin/open-sound-meter": {
  "group": "",
  "port": 9999,
  "weighting": "A",
  "response": "slow",
  "warn_db": 85.0,
  "limit_db": 95.0,
  "listening": true,
  "error": "",
  "packets": 0,
  "unknown": 0,
  "samples": [],
  "heard": false
 },
 "/api/admin/ndi": {
  "version": 3,
  "available": true,
  "error": "",
  "running": true,
  "scanning": true,
  "last_scan": 0.0,
  "lent": [],
  "sources": [],
  "settings": {
   "servers": [],
   "mdns": true,
   "extra_ips": [],
   "groups": [],
   "interval": 15,
   "view_fps": 15,
   "view_quality": 60,
   "view_width": 1280,
   "view_max": 4,
   "view_bandwidth": "high",
   "tally": {},
   "multiviews": [],
   "out_on": [],
   "out_size": "1280x720",
   "out_fps": 30,
   "tests": [],
   "tests_on": [],
   "router_outputs": [],
   "watch": {
    "on": false,
    "auto": true,
    "sources": [],
    "hold": 10,
    "schedule": "",
    "sound": true
   },
   "panel_video": [],
   "bridge": [],
   "routes": [],
   "salvos": []
  },
  "servers": [],
  "via_server": 0,
  "watch": {
   "on": false,
   "auto": true,
   "sources": [],
   "hold": 10,
   "schedule": "",
   "sound": true,
   "relied": [],
   "active": [],
   "in_service": false
  },
  "schedules": [],
  "outputs": [],
  "pages": [
   {
    "id": "screen:source",
    "name": "Screen (source language)",
    "group": "Screens",
    "url": "/screen?stream=transcription",
    "alpha": false,
    "ndi": "Relay - Screen (source language)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "screen:SPANISH",
    "name": "Screen (Spanish)",
    "group": "Screens",
    "url": "/screen?lang=SPANISH",
    "alpha": false,
    "ndi": "Relay - Screen (Spanish)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "screen:PORTUGUESE",
    "name": "Screen (Portuguese)",
    "group": "Screens",
    "url": "/screen?lang=PORTUGUESE",
    "alpha": false,
    "ndi": "Relay - Screen (Portuguese)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "screen:FRENCH",
    "name": "Screen (French)",
    "group": "Screens",
    "url": "/screen?lang=FRENCH",
    "alpha": false,
    "ndi": "Relay - Screen (French)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "screen:GERMAN",
    "name": "Screen (German)",
    "group": "Screens",
    "url": "/screen?lang=GERMAN",
    "alpha": false,
    "ndi": "Relay - Screen (German)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "screen:ITALIAN",
    "name": "Screen (Italian)",
    "group": "Screens",
    "url": "/screen?lang=ITALIAN",
    "alpha": false,
    "ndi": "Relay - Screen (Italian)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "screen:RUSSIAN",
    "name": "Screen (Russian)",
    "group": "Screens",
    "url": "/screen?lang=RUSSIAN",
    "alpha": false,
    "ndi": "Relay - Screen (Russian)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "screen:CHINESE",
    "name": "Screen (Chinese)",
    "group": "Screens",
    "url": "/screen?lang=CHINESE",
    "alpha": false,
    "ndi": "Relay - Screen (Chinese)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "screen:JAPANESE",
    "name": "Screen (Japanese)",
    "group": "Screens",
    "url": "/screen?lang=JAPANESE",
    "alpha": false,
    "ndi": "Relay - Screen (Japanese)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "screen:KOREAN",
    "name": "Screen (Korean)",
    "group": "Screens",
    "url": "/screen?lang=KOREAN",
    "alpha": false,
    "ndi": "Relay - Screen (Korean)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "screen:HINDI",
    "name": "Screen (Hindi)",
    "group": "Screens",
    "url": "/screen?lang=HINDI",
    "alpha": false,
    "ndi": "Relay - Screen (Hindi)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "screen:INDONESIAN",
    "name": "Screen (Indonesian)",
    "group": "Screens",
    "url": "/screen?lang=INDONESIAN",
    "alpha": false,
    "ndi": "Relay - Screen (Indonesian)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "screen:VIETNAMESE",
    "name": "Screen (Vietnamese)",
    "group": "Screens",
    "url": "/screen?lang=VIETNAMESE",
    "alpha": false,
    "ndi": "Relay - Screen (Vietnamese)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "screen:ARABIC",
    "name": "Screen (Arabic)",
    "group": "Screens",
    "url": "/screen?lang=ARABIC",
    "alpha": false,
    "ndi": "Relay - Screen (Arabic)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "screen:NEPALI",
    "name": "Screen (Nepali)",
    "group": "Screens",
    "url": "/screen?lang=NEPALI",
    "alpha": false,
    "ndi": "Relay - Screen (Nepali)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "screen:TELUGU",
    "name": "Screen (Telugu)",
    "group": "Screens",
    "url": "/screen?lang=TELUGU",
    "alpha": false,
    "ndi": "Relay - Screen (Telugu)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "screen:HMONG",
    "name": "Screen (Hmong)",
    "group": "Screens",
    "url": "/screen?lang=HMONG",
    "alpha": false,
    "ndi": "Relay - Screen (Hmong)",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   },
   {
    "id": "overlay:default",
    "name": "Overlay",
    "group": "Overlays",
    "url": "/overlay",
    "alpha": true,
    "ndi": "Relay - Overlay",
    "on": false,
    "state": "off",
    "error": "",
    "fps": 0.0,
    "cpu": 0.0
   }
  ],
  "tests": [],
  "pages_error": "",
  "bridge": [],
  "restart_needed": false,
  "router": {
   "routes": [],
   "salvos": []
  },
  "inputs": []
 },
 "/api/admin/parent-paging": {
  "settings": {
   "mode": "queue",
   "message": "Parent Page",
   "token": "code",
   "timeout_min": 10,
   "rooms": []
  },
  "pages": [],
  "on_screen": "",
  "error": "",
  "rev": 0,
  "needs": [],
  "panels": []
 },
 "/api/admin/prodmesh-rta": {
  "url": "",
  "warn_db": 85.0,
  "limit_db": 95.0,
  "configured": false,
  "connected": false,
  "error": "",
  "signal": "",
  "lufs": null,
  "messages": 0,
  "unknown": 0,
  "samples": []
 },
 "/api/admin/reaper/projects": {
  "auto": false,
  "days": 7,
  "helper": null,
  "services": [],
  "error": "No Relay Helper with a REAPER project folder is connected. Start relay-helper on the REAPER computer."
 },
 "/api/admin/propresenter/songs/helper": {
  "connected": false,
  "helper": "",
  "paired": 0,
  "can_quit": false
 },
 "/api/admin/reaper": {
  "machines": [],
  "alert_buttons": [],
  "now": 1797737084.121206,
  "tracks_max": 64
 },
 "/api/admin/propresenter": {
  "settings": {
   "enabled": false,
   "computers": [],
   "primary": "",
   "host": "",
   "port": 0,
   "view_only": false,
   "songs_library": "Songs",
   "songs_only": true,
   "lyrics": {
    "viewer": false,
    "screen": true,
    "overlay": false,
    "panels": true
   },
   "macros_mode": "selected",
   "macros_allowed": [],
   "timers": {
    "amber_s": 120,
    "red_s": 30,
    "show": []
   },
   "tags": {
    "enabled": false,
    "settle_s": 1.5
   },
   "lobby": {
    "playlist": "",
    "interval_s": 8.0,
    "loop": true
   },
   "view": {
    "timer": "",
    "public": false
   },
   "signage": {
    "enabled": false,
    "playlist": ""
   },
   "check": {
    "macros": [],
    "looks": [],
    "timers": [],
    "playlist": ""
   },
   "link": {
    "follow": false,
    "drive": false,
    "dwell_s": 10.0,
    "allow_back": false,
    "service_type": "",
    "threshold": 0.8,
    "mapping": [],
    "owned": {}
   }
  },
  "state": {
   "configured": false,
   "connected": false,
   "connecting": false,
   "error": "",
   "view_only": false,
   "version": null,
   "presentation": null,
   "slide_index": null,
   "current": {
    "text": "",
    "notes": ""
   },
   "next": {
    "text": "",
    "notes": ""
   },
   "stage_message": "",
   "layers": null,
   "playlist_active": null,
   "look_id": null,
   "look": null,
   "timers": [],
   "item": null,
   "announcement": null,
   "screens": {
    "audience": null,
    "stage": null,
    "list": []
   }
  },
  "lyrics_readers": 0,
  "tags": {
   "seen": null,
   "fired": [],
   "actions": [
    {
     "name": "capture-start",
     "value": false
    },
    {
     "name": "capture-stop",
     "value": false
    },
    {
     "name": "lyrics",
     "value": false
    },
    {
     "name": "captions",
     "value": false
    },
    {
     "name": "lang",
     "value": true
    },
    {
     "name": "alert",
     "value": true
    },
    {
     "name": "light",
     "value": true
    },
    {
     "name": "obs",
     "value": true
    },
    {
     "name": "reaper",
     "value": true
    },
    {
     "name": "camera",
     "value": true
    },
    {
     "name": "auto",
     "value": true
    },
    {
     "name": "stage",
     "value": true
    },
    {
     "name": "prop",
     "value": true
    },
    {
     "name": "video-input",
     "value": true
    },
    {
     "name": "signage-screen",
     "value": true
    },
    {
     "name": "signage-group",
     "value": true
    },
    {
     "name": "signage-all",
     "value": true
    },
    {
     "name": "signage-push-screen",
     "value": true
    },
    {
     "name": "signage-captions-screen",
     "value": true
    },
    {
     "name": "signage-service-screen",
     "value": true
    },
    {
     "name": "signage-resume-screen",
     "value": true
    },
    {
     "name": "signage-push-group",
     "value": true
    },
    {
     "name": "signage-captions-group",
     "value": true
    },
    {
     "name": "signage-service-group",
     "value": true
    },
    {
     "name": "signage-resume-group",
     "value": true
    },
    {
     "name": "signage-push",
     "value": true
    },
    {
     "name": "signage-captions",
     "value": false
    },
    {
     "name": "signage-service",
     "value": false
    },
    {
     "name": "signage-resume",
     "value": false
    }
   ]
  },
  "lobby": {
   "running": false,
   "paused": "",
   "finished": false,
   "waiting": false,
   "playlist": "",
   "interval_s": 8.0,
   "loop": true,
   "item": "",
   "item_number": null,
   "item_count": 0,
   "cue": null,
   "next_in_s": null,
   "steps": 0,
   "error": "",
   "view_only": false,
   "connected": false
  },
  "signage": {
   "enabled": false,
   "playlist": "",
   "playlist_name": "ProPresenter announcements",
   "slides": 0,
   "synced_at": 0.0,
   "checked_at": 0.0,
   "error": "",
   "signage_on": true,
   "held": {
    "on": true,
    "held": []
   }
  }
 },
 "/api/admin/rf-monitor/people": {
  "people": [
   {
    "id": 1,
    "name": "Owner"
   }
  ]
 },
 "/api/admin/rf-monitor": {
  "devices": [],
  "mics": [],
  "settings": {
   "band": {
    "start_mhz": 470.0,
    "stop_mhz": 608.0
   },
   "alerts_on": true,
   "dropout_s": 5,
   "margin_db": 10,
   "unknown_db": 20,
   "scan_min": 0,
   "button": "RF",
   "notify": [],
   "ignore_mhz": [],
   "baseline": ""
  },
  "events": [],
  "strangers": [],
  "preflight": null,
  "busy": false,
  "gains": [
   0,
   9,
   14,
   27,
   37,
   77,
   87,
   125,
   144,
   157,
   166,
   197,
   207,
   229,
   254,
   280,
   297,
   328,
   338,
   364,
   372,
   386,
   402,
   421,
   434,
   439,
   445,
   480,
   496
  ],
  "network": ""
 },
 "/api/admin/rf-monitor/sweep/last": null,
 "/api/admin/mcp": {
  "ai": {
   "model": "anthropic/claude-sonnet-5.5",
   "ready": false,
   "warning": null
  },
  "rehearsal": true,
  "manage": true,
  "tools": [
   {
    "id": "alerts.cancel",
    "name": "alerts-cancel",
    "group": "alerts",
    "label": "Cancel an alert",
    "description": "Stop an alert that is showing.",
    "risk": "safe",
    "permission": "alerts.send",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "button",
      "about": "Alert button id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "alerts.clear_messages",
    "name": "alerts-clear_messages",
    "group": "alerts",
    "label": "Clear stage messages",
    "description": "Take every stage message off the screens.",
    "risk": "confirm",
    "permission": "alerts.send",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "alerts.history",
    "name": "alerts-history",
    "group": "alerts",
    "label": "Alert history",
    "description": "Who sent which alerts, and when.",
    "risk": "safe",
    "permission": "alerts.history",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "alerts.list",
    "name": "alerts-list",
    "group": "alerts",
    "label": "Alert buttons",
    "description": "The alert buttons and which alerts are showing.",
    "risk": "safe",
    "permission": "alerts.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "alerts.message",
    "name": "alerts-message",
    "group": "alerts",
    "label": "Show a saved stage message",
    "description": "Show one of the saved stage messages on stage screens and panels.",
    "risk": "confirm",
    "permission": "alerts.send",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "message",
      "about": "Saved message",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "alerts.raise",
    "name": "alerts-raise",
    "group": "alerts",
    "label": "Raise an alert",
    "description": "Raise one of the saved alert buttons on panels and screens.",
    "risk": "confirm",
    "permission": "alerts.send",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "button",
      "about": "Alert button",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "alerts.send_text",
    "name": "alerts-send_text",
    "group": "alerts",
    "label": "Send a stage message",
    "description": "Show a typed message on stage screens and panels.",
    "risk": "confirm",
    "permission": "alerts.send",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "text",
      "about": "The message",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "audio_mixers.colour",
    "name": "desk-colour",
    "group": "desk",
    "label": "Colour a channel",
    "description": "Change a channel's colour on a sound desk.",
    "risk": "confirm",
    "permission": "audio_mixers.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "desk",
      "about": "The sound desk",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "strip",
      "about": "The channel or mix on the desk",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "value",
      "about": "The colour",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "audio_mixers.level",
    "name": "desk-level",
    "group": "desk",
    "label": "Move a fader",
    "description": "Set a channel's fader on a sound desk.",
    "risk": "confirm",
    "permission": "audio_mixers.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "desk",
      "about": "The sound desk",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "strip",
      "about": "The channel or mix on the desk",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "value",
      "about": "The level in dB",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "audio_mixers.mute",
    "name": "desk-mute",
    "group": "desk",
    "label": "Mute or unmute a channel",
    "description": "Mute or unmute a channel on a sound desk.",
    "risk": "confirm",
    "permission": "audio_mixers.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "desk",
      "about": "The sound desk",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "strip",
      "about": "The channel or mix on the desk",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "value",
      "about": "Whether it is muted",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "audio_mixers.rename",
    "name": "desk-rename",
    "group": "desk",
    "label": "Rename a channel",
    "description": "Change a channel's name on a sound desk.",
    "risk": "confirm",
    "permission": "audio_mixers.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "desk",
      "about": "The sound desk",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "strip",
      "about": "The channel or mix on the desk",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "value",
      "about": "The new name",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "audio_mixers.scene",
    "name": "desk-scene",
    "group": "desk",
    "label": "Recall a mixer scene",
    "description": "Recall a saved scene on a sound desk by its number.",
    "risk": "confirm",
    "permission": "audio_mixers.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "scene",
      "about": "Scene number, or Desk=number",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "audio_mixers.send",
    "name": "desk-send",
    "group": "desk",
    "label": "Change a send",
    "description": "Turn an input's send to a mix on or off, and set its level.",
    "risk": "confirm",
    "permission": "audio_mixers.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "desk",
      "about": "The sound desk",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "strip",
      "about": "The channel or mix on the desk",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "mix",
      "about": "The mix's number, from 1",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "on",
      "about": "Whether the send is on",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "db",
      "about": "The send's level in dB",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "audio_mixers.status",
    "name": "desk-status",
    "group": "desk",
    "label": "Sound desk status",
    "description": "Each sound desk: connection, channels, mutes, faders, sends and scenes.",
    "risk": "safe",
    "permission": "audio_mixers.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "blackmagic.auto",
    "name": "blackmagic-auto",
    "group": "blackmagic",
    "label": "Auto transition",
    "description": "Take an auto transition on an ATEM.",
    "risk": "confirm",
    "permission": "blackmagic.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "device",
      "about": "The ATEM switcher",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "me",
      "about": "The mix effect, counted from 0",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "blackmagic.cut",
    "name": "blackmagic-cut",
    "group": "blackmagic",
    "label": "Cut",
    "description": "Cut from preview to program on an ATEM.",
    "risk": "confirm",
    "permission": "blackmagic.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "device",
      "about": "The ATEM switcher",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "me",
      "about": "The mix effect, counted from 0",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "blackmagic.downstream_key",
    "name": "blackmagic-downstream_key",
    "group": "blackmagic",
    "label": "Change a downstream key",
    "description": "Turn an ATEM downstream key on, off or auto.",
    "risk": "confirm",
    "permission": "blackmagic.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "device",
      "about": "The ATEM switcher",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "action",
      "about": "What to do",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "keyer",
      "about": "The key, counted from 0",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "blackmagic.fade_to_black",
    "name": "blackmagic-fade_to_black",
    "group": "blackmagic",
    "label": "Fade to black",
    "description": "Fade an ATEM to black, or back.",
    "risk": "confirm",
    "permission": "blackmagic.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "device",
      "about": "The ATEM switcher",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "me",
      "about": "The mix effect, counted from 0",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "blackmagic.hyperdeck_play",
    "name": "blackmagic-hyperdeck_play",
    "group": "blackmagic",
    "label": "HyperDeck: play",
    "description": "Play on a HyperDeck.",
    "risk": "confirm",
    "permission": "blackmagic.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "device",
      "about": "The HyperDeck recorder",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "blackmagic.hyperdeck_record",
    "name": "blackmagic-hyperdeck_record",
    "group": "blackmagic",
    "label": "HyperDeck: record",
    "description": "Start recording on a HyperDeck.",
    "risk": "confirm",
    "permission": "blackmagic.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "device",
      "about": "The HyperDeck recorder",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "blackmagic.hyperdeck_stop",
    "name": "blackmagic-hyperdeck_stop",
    "group": "blackmagic",
    "label": "HyperDeck: stop",
    "description": "Stop a HyperDeck.",
    "risk": "confirm",
    "permission": "blackmagic.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "device",
      "about": "The HyperDeck recorder",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "blackmagic.macro",
    "name": "blackmagic-macro",
    "group": "blackmagic",
    "label": "Run an ATEM macro",
    "description": "Run an ATEM switcher macro by its number.",
    "risk": "confirm",
    "permission": "blackmagic.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "macro",
      "about": "Macro number, or Switcher=number",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "blackmagic.macro_control",
    "name": "blackmagic-macro_control",
    "group": "blackmagic",
    "label": "Run or stop a macro",
    "description": "Run or stop a macro on one ATEM.",
    "risk": "confirm",
    "permission": "blackmagic.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "device",
      "about": "The ATEM switcher",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "slot",
      "about": "The macro, counted from 0",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "action",
      "about": "Run or stop",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "blackmagic.preview",
    "name": "blackmagic-preview",
    "group": "blackmagic",
    "label": "Put an input on preview",
    "description": "Put an input on an ATEM's preview.",
    "risk": "confirm",
    "permission": "blackmagic.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "device",
      "about": "The ATEM switcher",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "source",
      "about": "The input's number on the switcher",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "me",
      "about": "The mix effect, counted from 0",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "blackmagic.program",
    "name": "blackmagic-program",
    "group": "blackmagic",
    "label": "Put an input on program",
    "description": "Put an input on an ATEM's program.",
    "risk": "confirm",
    "permission": "blackmagic.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "device",
      "about": "The ATEM switcher",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "source",
      "about": "The input's number on the switcher",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "me",
      "about": "The mix effect, counted from 0",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "blackmagic.status",
    "name": "blackmagic-status",
    "group": "blackmagic",
    "label": "Blackmagic status",
    "description": "Every ATEM, HyperDeck and Videohub: connection, inputs, tally, recording and routes.",
    "risk": "safe",
    "permission": "blackmagic.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "blackmagic.videohub_preset",
    "name": "blackmagic-videohub_preset",
    "group": "blackmagic",
    "label": "Apply a Videohub preset",
    "description": "Apply a saved set of Videohub routes.",
    "risk": "confirm",
    "permission": "blackmagic.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "device",
      "about": "The Videohub router",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "preset",
      "about": "The preset's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "blackmagic.videohub_route",
    "name": "blackmagic-videohub_route",
    "group": "blackmagic",
    "label": "Change a Videohub route",
    "description": "Send a Videohub input to an output.",
    "risk": "confirm",
    "permission": "blackmagic.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "device",
      "about": "The Videohub router",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "output",
      "about": "The output, counted from 0",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "input",
      "about": "The input, counted from 0",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "boards.list",
    "name": "boards-list",
    "group": "boards",
    "label": "Boards",
    "description": "The boards, their pages and the screens showing them.",
    "risk": "safe",
    "permission": "boards.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "boards.page",
    "name": "boards-page",
    "group": "boards",
    "label": "Show a board page",
    "description": "Show one page of a board on the screens that show it; an empty page goes back to automatic.",
    "risk": "confirm",
    "permission": "boards.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "board",
      "about": "Board id",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "page",
      "about": "Page id",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "boards.reload",
    "name": "boards-reload",
    "group": "boards",
    "label": "Reload a board's screens",
    "description": "Make every screen showing a board load it again.",
    "risk": "confirm",
    "permission": "boards.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "board",
      "about": "Board id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "button_surface.press",
    "name": "button_surface-press",
    "group": "button_surface",
    "label": "Press a surface button",
    "description": "Press one configured button on the button surface.",
    "risk": "confirm",
    "permission": "button_surface.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "button",
      "about": "The button's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "button_surface.status",
    "name": "button_surface-status",
    "group": "button_surface",
    "label": "Surface buttons",
    "description": "The configured panel buttons and their ids.",
    "risk": "safe",
    "permission": "button_surface.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "cameras.move",
    "name": "cameras-move",
    "group": "cameras",
    "label": "Move a camera",
    "description": "Start a PTZ camera panning, tilting or zooming. It keeps going until cameras.stop.",
    "risk": "confirm",
    "permission": "cameras.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "camera",
      "about": "The camera",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "pan",
      "about": "Left (-1) to right (1)",
      "required": false,
      "list": false,
      "choices": []
     },
     {
      "name": "tilt",
      "about": "Down (-1) to up (1)",
      "required": false,
      "list": false,
      "choices": []
     },
     {
      "name": "zoom",
      "about": "Out (-1) to in (1)",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "cameras.preset",
    "name": "cameras-preset",
    "group": "cameras",
    "label": "Move a camera to a preset",
    "description": "Move a PTZ camera to a saved preset.",
    "risk": "confirm",
    "permission": "cameras.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "preset",
      "about": "Camera / preset",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "cameras.status",
    "name": "cameras-status",
    "group": "cameras",
    "label": "Camera status",
    "description": "The PTZ cameras, whether each answers, and their presets.",
    "risk": "safe",
    "permission": "cameras.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "cameras.stop",
    "name": "cameras-stop",
    "group": "cameras",
    "label": "Stop a camera moving",
    "description": "Stop a PTZ camera's movement.",
    "risk": "safe",
    "permission": "cameras.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "camera",
      "about": "The camera",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "captions.font_size",
    "name": "captions-font_size",
    "group": "captions",
    "label": "Set the caption text size",
    "description": "Set the default caption text size on screens.",
    "risk": "confirm",
    "permission": "settings.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "default_font_px",
      "about": "Text size in pixels",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "captions.history_lines",
    "name": "captions-history_lines",
    "group": "captions",
    "label": "Set how many caption lines stay",
    "description": "Set how many finished caption lines a late viewer sees.",
    "risk": "safe",
    "permission": "settings.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "history_lines",
      "about": "Number of lines",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "captions.no_sound",
    "name": "captions-no_sound",
    "group": "captions",
    "label": "Why is there no sound",
    "description": "Walk the reasons no sound may be reaching Relay.",
    "risk": "safe",
    "permission": "session.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "captions.source_language",
    "name": "captions-source_language",
    "group": "captions",
    "label": "Set the spoken language",
    "description": "Set the language being spoken into the microphone; captions restart.",
    "risk": "confirm",
    "permission": "audio.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "source_language",
      "about": "Language code, like en",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "captions.speaking_indicator",
    "name": "captions-speaking_indicator",
    "group": "captions",
    "label": "Set the speaking indicator",
    "description": "Show or hide the sign that someone is speaking.",
    "risk": "safe",
    "permission": "settings.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "speaking_indicator_vad",
      "about": "Whether it is shown",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "captions.start",
    "name": "captions-start",
    "group": "captions",
    "label": "Start captions",
    "description": "Start the captioning engine.",
    "risk": "confirm",
    "permission": "session.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "captions.status",
    "name": "captions-status",
    "group": "captions",
    "label": "Caption status",
    "description": "Whether captions are running, the sound level, and any caption or stream error.",
    "risk": "safe",
    "permission": "session.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "captions.stop",
    "name": "captions-stop",
    "group": "captions",
    "label": "Stop captions",
    "description": "Stop the captioning engine.",
    "risk": "confirm",
    "permission": "session.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "captions.target",
    "name": "captions-target",
    "group": "captions",
    "label": "Turn a translation language on or off",
    "description": "Turn translation into one language on or off.",
    "risk": "confirm",
    "permission": "targets.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "target",
      "about": "Language code, like ES",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "enabled",
      "about": "Whether to translate into it",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "captions.translation",
    "name": "captions-translation",
    "group": "captions",
    "label": "Turn caption translation on or off",
    "description": "Turn the translated caption stream on or off.",
    "risk": "confirm",
    "permission": "settings.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "stream_captions",
      "about": "Whether captions are streamed",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "crew.notify",
    "name": "crew-notify",
    "group": "crew",
    "label": "Message the crew",
    "description": "Send a notification to crew members' phones.",
    "risk": "confirm",
    "permission": "crew.page",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "message",
      "about": "What it says",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "users",
      "about": "The people, by user number or name",
      "required": false,
      "list": true,
      "choices": []
     },
     {
      "name": "teams",
      "about": "The teams, by name",
      "required": false,
      "list": true,
      "choices": []
     }
    ]
   },
   {
    "id": "crew.people",
    "name": "crew-people",
    "group": "crew",
    "label": "Crew people",
    "description": "The crew, their numbers, teams and roles.",
    "risk": "safe",
    "permission": "crew.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "dante.history",
    "name": "dante-history",
    "group": "dante",
    "label": "Dante changes",
    "description": "What changed in the Dante network and when.",
    "risk": "safe",
    "permission": "dante.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "dante.preset",
    "name": "dante-preset",
    "group": "dante",
    "label": "Apply a Dante preset",
    "description": "Apply a saved set of Dante routes.",
    "risk": "confirm",
    "permission": "dante.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "preset",
      "about": "The preset's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "dante.routes",
    "name": "dante-routes",
    "group": "dante",
    "label": "Dante routing",
    "description": "Every Dante receive channel, what feeds it, and the presets.",
    "risk": "safe",
    "permission": "dante.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "dante.status",
    "name": "dante-status",
    "group": "dante",
    "label": "Dante devices",
    "description": "The Dante devices found and whether each answers.",
    "risk": "safe",
    "permission": "dante.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "dante.subscribe",
    "name": "dante-subscribe",
    "group": "dante",
    "label": "Change a Dante route",
    "description": "Send a Dante transmit channel to a receive channel.",
    "risk": "confirm",
    "permission": "dante.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "device",
      "about": "The receiving device's name",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "channel",
      "about": "The receive channel's number",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "source",
      "about": "The source, as channel@device",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "dante.undo",
    "name": "dante-undo",
    "group": "dante",
    "label": "Undo the last Dante change",
    "description": "Put the last routing change back.",
    "risk": "confirm",
    "permission": "dante.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "dante.unsubscribe",
    "name": "dante-unsubscribe",
    "group": "dante",
    "label": "Clear a Dante route",
    "description": "Stop a receive channel listening to anything.",
    "risk": "confirm",
    "permission": "dante.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "device",
      "about": "The receiving device's name",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "channel",
      "about": "The receive channel's number",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "dmx.status",
    "name": "dmx-status",
    "group": "dmx",
    "label": "DMX network",
    "description": "What the lighting network is sending.",
    "risk": "safe",
    "permission": "dmx.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "intercom.health",
    "name": "intercom-health",
    "group": "intercom",
    "label": "Intercom health",
    "description": "Whether the intercom server and links are healthy, and why not.",
    "risk": "safe",
    "permission": "intercom.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "intercom.mute_all",
    "name": "intercom-mute_all",
    "group": "intercom",
    "label": "Mute or unmute everyone",
    "description": "Mute or unmute every intercom user.",
    "risk": "confirm",
    "permission": "intercom.live",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "on",
      "about": "Muted (true) or not (false)",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "intercom.mute_channel",
    "name": "intercom-mute_channel",
    "group": "intercom",
    "label": "Mute or unmute a channel",
    "description": "Mute or unmute one intercom channel.",
    "risk": "confirm",
    "permission": "intercom.live",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "channel",
      "about": "The channel's number",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "on",
      "about": "Muted (true) or not (false)",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "intercom.mute_user",
    "name": "intercom-mute_user",
    "group": "intercom",
    "label": "Mute or unmute a person",
    "description": "Mute or unmute one person on the intercom.",
    "risk": "confirm",
    "permission": "intercom.live",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "user",
      "about": "The user's number",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "on",
      "about": "Muted (true) or not (false)",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "intercom.release_all",
    "name": "intercom-release_all",
    "group": "intercom",
    "label": "Release every talk button",
    "description": "End every held or latched talk.",
    "risk": "confirm",
    "permission": "intercom.live",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "intercom.status",
    "name": "intercom-status",
    "group": "intercom",
    "label": "Intercom now",
    "description": "Who is on the intercom, who is talking and what is muted.",
    "risk": "safe",
    "permission": "intercom.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "intercom_remote.status",
    "name": "intercom_remote-status",
    "group": "intercom_remote",
    "label": "Remote intercom",
    "description": "Who may use the intercom remotely and the link to Cloudflare.",
    "risk": "safe",
    "permission": "intercom_remote.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "lighting.cue",
    "name": "lighting-cue",
    "group": "lighting",
    "label": "Fire a lighting cue",
    "description": "Fire the lighting cue of this name on a cue page.",
    "risk": "confirm",
    "permission": "lighting.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "cue",
      "about": "Cue name",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "lighting.level",
    "name": "lighting-level",
    "group": "lighting",
    "label": "Set a cue's level",
    "description": "Set the level of a fader cue.",
    "risk": "confirm",
    "permission": "lighting.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "cue",
      "about": "The cue",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "level",
      "about": "Per cent",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "lighting.press",
    "name": "lighting-press",
    "group": "lighting",
    "label": "Press a lighting cue",
    "description": "Press one cue on a cue page.",
    "risk": "confirm",
    "permission": "lighting.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "cue",
      "about": "The cue",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "lighting.release",
    "name": "lighting-release",
    "group": "lighting",
    "label": "Release a lighting cue",
    "description": "Let go of a held or toggled cue.",
    "risk": "confirm",
    "permission": "lighting.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "cue",
      "about": "The cue",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "lighting.status",
    "name": "lighting-status",
    "group": "lighting",
    "label": "Lighting status",
    "description": "The lighting program's connection, cue pages and which cues are on.",
    "risk": "safe",
    "permission": "lighting.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "ndi.route",
    "name": "ndi-route",
    "group": "ndi",
    "label": "Route an NDI output",
    "description": "Send an NDI source to a router output; with no source, clear it.",
    "risk": "confirm",
    "permission": "ndi.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "output",
      "about": "The NDI router output's id",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "source",
      "about": "The source's name",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "ndi.route_audio",
    "name": "ndi-route_audio",
    "group": "ndi",
    "label": "Set an NDI output's sound",
    "description": "Take a router output's sound from another source; with no source, its picture's own.",
    "risk": "confirm",
    "permission": "ndi.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "output",
      "about": "The NDI router output's id",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "source",
      "about": "The source's name",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "ndi.salvo",
    "name": "ndi-salvo",
    "group": "ndi",
    "label": "Take an NDI salvo",
    "description": "Apply a saved set of NDI routes.",
    "risk": "confirm",
    "permission": "ndi.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "salvo",
      "about": "The salvo's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "ndi.status",
    "name": "ndi-status",
    "group": "ndi",
    "label": "NDI status",
    "description": "The NDI sources found, the router's outputs and what feeds each.",
    "risk": "safe",
    "permission": "ndi.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "network.trace",
    "name": "network-trace",
    "group": "network",
    "label": "Trace a signal path",
    "description": "What feeds a point and what it feeds, such as a Videohub output. Without `from`, lists the points to pick from.",
    "risk": "safe",
    "permission": "network.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "from",
      "about": "The point's id, from the list this returns without it",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "network_discovery.status",
    "name": "network_discovery-status",
    "group": "network_discovery",
    "label": "Network discovery",
    "description": "The devices discovery found on the network.",
    "risk": "safe",
    "permission": "network_discovery.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "obs.machine_scene",
    "name": "obs-machine_scene",
    "group": "obs",
    "label": "Switch one OBS to a scene",
    "description": "Put a scene on program on one OBS computer.",
    "risk": "confirm",
    "permission": "obs.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The OBS computer",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "scene",
      "about": "The scene's name",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "obs.mute",
    "name": "obs-mute",
    "group": "obs",
    "label": "Mute or unmute an audio input",
    "description": "Mute or unmute one OBS audio input.",
    "risk": "confirm",
    "permission": "obs.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The OBS computer",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "input",
      "about": "The audio input's name",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "muted",
      "about": "Whether it is muted",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "obs.preview_scene",
    "name": "obs-preview_scene",
    "group": "obs",
    "label": "Put a scene in preview",
    "description": "Put a scene in OBS's preview, without showing it.",
    "risk": "confirm",
    "permission": "obs.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The OBS computer",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "scene",
      "about": "The scene's name",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "obs.recording",
    "name": "obs-recording",
    "group": "obs",
    "label": "Control the recording",
    "description": "Start, stop, pause or resume OBS's recording.",
    "risk": "confirm",
    "permission": "obs.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The OBS computer",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "action",
      "about": "What to do",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "obs.replay_buffer",
    "name": "obs-replay_buffer",
    "group": "obs",
    "label": "Control the replay buffer",
    "description": "Start, stop or save OBS's replay buffer.",
    "risk": "confirm",
    "permission": "obs.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The OBS computer",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "action",
      "about": "What to do",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "obs.scene",
    "name": "obs-scene",
    "group": "obs",
    "label": "Switch OBS to a scene",
    "description": "Switch every connected OBS computer that has the scene to it.",
    "risk": "confirm",
    "permission": "obs.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "scene",
      "about": "Scene name",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "obs.source",
    "name": "obs-source",
    "group": "obs",
    "label": "Show or hide a source",
    "description": "Show or hide one source in a scene.",
    "risk": "confirm",
    "permission": "obs.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The OBS computer",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "scene",
      "about": "The scene's name",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "source",
      "about": "The source's name",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "visible",
      "about": "Whether it is shown",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "obs.sources",
    "name": "obs-sources",
    "group": "obs",
    "label": "A scene's sources",
    "description": "The sources of one scene on one OBS computer, and which are shown.",
    "risk": "safe",
    "permission": "obs.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The OBS computer",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "scene",
      "about": "The scene's name",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "obs.status",
    "name": "obs-status",
    "group": "obs",
    "label": "OBS status",
    "description": "Each OBS computer's scene, scene list, outputs, audio inputs and health.",
    "risk": "safe",
    "permission": "obs.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "obs.stream",
    "name": "obs-stream",
    "group": "obs",
    "label": "Start or stop the stream",
    "description": "Start or stop OBS's live stream.",
    "risk": "confirm",
    "permission": "obs.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The OBS computer",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "action",
      "about": "What to do",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "obs.studio_mode",
    "name": "obs-studio_mode",
    "group": "obs",
    "label": "Turn studio mode on or off",
    "description": "Turn OBS studio mode on or off.",
    "risk": "confirm",
    "permission": "obs.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The OBS computer",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "action",
      "about": "On or off",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "obs.take",
    "name": "obs-take",
    "group": "obs",
    "label": "Take the preview to program",
    "description": "Put OBS's preview scene on program.",
    "risk": "confirm",
    "permission": "obs.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The OBS computer",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "obs.volume",
    "name": "obs-volume",
    "group": "obs",
    "label": "Set an input's volume",
    "description": "Set one OBS audio input's volume.",
    "risk": "confirm",
    "permission": "obs.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The OBS computer",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "input",
      "about": "The audio input's name",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "db",
      "about": "The level in dB",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "open_sound_meter.status",
    "name": "open_sound_meter-status",
    "group": "open_sound_meter",
    "label": "Open Sound Meter",
    "description": "What Open Sound Meter reports.",
    "risk": "safe",
    "permission": "open_sound_meter.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "panels.captions",
    "name": "panels-captions",
    "group": "panels",
    "label": "Show captions on the panels",
    "description": "Switch the caption panels back to captions.",
    "risk": "confirm",
    "permission": "panels.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "panels.language",
    "name": "panels-language",
    "group": "panels",
    "label": "Change the panels' language",
    "description": "Change the language the caption panels show.",
    "risk": "confirm",
    "permission": "panels.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "language",
      "about": "Language",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "panels.list",
    "name": "panels-list",
    "group": "panels",
    "label": "Caption panels",
    "description": "Every caption panel, whether it is online and what it shows.",
    "risk": "safe",
    "permission": "panels.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "panels.lyrics",
    "name": "panels-lyrics",
    "group": "panels",
    "label": "Show lyrics on the panels",
    "description": "Switch the caption panels to song lyrics.",
    "risk": "confirm",
    "permission": "panels.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "panels.reboot",
    "name": "panels-reboot",
    "group": "panels",
    "label": "Restart a caption panel",
    "description": "Restart one caption panel; it is blank while it starts.",
    "risk": "confirm",
    "permission": "panels.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "panel",
      "about": "Panel id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "parent_paging.clear",
    "name": "parent_paging-clear",
    "group": "parent_paging",
    "label": "Clear a parent page",
    "description": "Take one parent page down.",
    "risk": "confirm",
    "permission": "parent_paging.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "page",
      "about": "The parent page's number",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "parent_paging.clear_all",
    "name": "parent_paging-clear_all",
    "group": "parent_paging",
    "label": "Clear every parent page",
    "description": "Take every parent page down.",
    "risk": "confirm",
    "permission": "parent_paging.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "parent_paging.show",
    "name": "parent_paging-show",
    "group": "parent_paging",
    "label": "Show a parent page",
    "description": "Put a waiting parent page on the screens.",
    "risk": "confirm",
    "permission": "parent_paging.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "page",
      "about": "The parent page's number",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "parent_paging.status",
    "name": "parent_paging-status",
    "group": "parent_paging",
    "label": "Parent pages",
    "description": "The parent pages waiting and showing, with their numbers.",
    "risk": "safe",
    "permission": "parent_paging.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "planning_center.live",
    "name": "planning_center-live",
    "group": "planning_center",
    "label": "Services LIVE",
    "description": "The current and next item of Services LIVE.",
    "risk": "safe",
    "permission": "planning_center.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "planning_center.live_next",
    "name": "planning_center-live_next",
    "group": "planning_center",
    "label": "Services LIVE: next item",
    "description": "Move Planning Center Services LIVE to the next item.",
    "risk": "confirm",
    "permission": "planning_center.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "type",
      "about": "The service type's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "planning_center.live_previous",
    "name": "planning_center-live_previous",
    "group": "planning_center",
    "label": "Services LIVE: previous item",
    "description": "Move Services LIVE back one item.",
    "risk": "confirm",
    "permission": "planning_center.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "type",
      "about": "The service type's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "planning_center.live_release",
    "name": "planning_center-live_release",
    "group": "planning_center",
    "label": "Services LIVE: release control",
    "description": "Give up control of Services LIVE.",
    "risk": "confirm",
    "permission": "planning_center.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "type",
      "about": "The service type's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "planning_center.live_take_control",
    "name": "planning_center-live_take_control",
    "group": "planning_center",
    "label": "Services LIVE: take control",
    "description": "Take control of Services LIVE.",
    "risk": "confirm",
    "permission": "planning_center.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "type",
      "about": "The service type's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "planning_center.pick_plan",
    "name": "planning_center-pick_plan",
    "group": "planning_center",
    "label": "Choose today's plan",
    "description": "Choose which plan Relay follows today for a service type; with no plan, go back to choosing by itself.",
    "risk": "safe",
    "permission": "planning_center.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "service_type",
      "about": "The service type's id",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "plan",
      "about": "The plan's number; leave out to clear the choice",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "planning_center.redraw_mics",
    "name": "planning_center-redraw_mics",
    "group": "planning_center",
    "label": "Redraw mic assignments",
    "description": "Draw the random mic assignments again for a service time.",
    "risk": "confirm",
    "permission": "planning_center.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "type",
      "about": "The service type's id",
      "required": false,
      "list": false,
      "choices": []
     },
     {
      "name": "time",
      "about": "The service time, as HHMM",
      "required": false,
      "list": false,
      "choices": []
     },
     {
      "name": "team",
      "about": "The team, with position",
      "required": false,
      "list": false,
      "choices": []
     },
     {
      "name": "position",
      "about": "Only this position",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "planning_center.rundown",
    "name": "planning_center-rundown",
    "group": "planning_center",
    "label": "Rundown",
    "description": "The service's items, who is scheduled and which mic each person has.",
    "risk": "safe",
    "permission": "planning_center.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "type",
      "about": "The service type's id",
      "required": false,
      "list": false,
      "choices": []
     },
     {
      "name": "time",
      "about": "The service time, as HHMM",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "prodmesh_rta.status",
    "name": "prodmesh_rta-status",
    "group": "prodmesh_rta",
    "label": "ProdMesh analyser",
    "description": "The analyser's connection and readings.",
    "risk": "safe",
    "permission": "prodmesh_rta.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.clear",
    "name": "propresenter-clear",
    "group": "propresenter",
    "label": "Clear a layer",
    "description": "Take one layer off ProPresenter's screens.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "layer",
      "about": "The layer to clear",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.lobby_resume",
    "name": "propresenter-lobby_resume",
    "group": "propresenter",
    "label": "Resume the lobby loop",
    "description": "Resume a paused lobby rotation.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.lobby_start",
    "name": "propresenter-lobby_start",
    "group": "propresenter",
    "label": "Start the lobby loop",
    "description": "Start rotating the lobby announcements playlist.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.lobby_stop",
    "name": "propresenter-lobby_stop",
    "group": "propresenter",
    "label": "Stop the lobby loop",
    "description": "Stop the lobby rotation.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "clear",
      "about": "Also clear the announcement from the screens",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.look",
    "name": "propresenter-look",
    "group": "propresenter",
    "label": "Change the look",
    "description": "Switch ProPresenter's audience look.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "look",
      "about": "The look's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.looks",
    "name": "propresenter-looks",
    "group": "propresenter",
    "label": "Looks",
    "description": "The audience looks and their ids.",
    "risk": "safe",
    "permission": "propresenter.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.macro",
    "name": "propresenter-macro",
    "group": "propresenter",
    "label": "Run a macro",
    "description": "Run a ProPresenter macro.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "macro",
      "about": "The macro's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.macros",
    "name": "propresenter-macros",
    "group": "propresenter",
    "label": "Macros",
    "description": "The macros and their ids.",
    "risk": "safe",
    "permission": "propresenter.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.message_clear",
    "name": "propresenter-message_clear",
    "group": "propresenter",
    "label": "Clear a message",
    "description": "Take a ProPresenter message off the screens.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "message",
      "about": "The message's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.message_show",
    "name": "propresenter-message_show",
    "group": "propresenter",
    "label": "Show a message",
    "description": "Put a ProPresenter message on the screens, filling its blanks.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "message",
      "about": "The message's id",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "tokens",
      "about": "Words for the message's blanks, each as Name=words",
      "required": false,
      "list": true,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.messages",
    "name": "propresenter-messages",
    "group": "propresenter",
    "label": "Messages",
    "description": "The messages, their ids and blanks.",
    "risk": "safe",
    "permission": "propresenter.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.next_item",
    "name": "propresenter-next_item",
    "group": "propresenter",
    "label": "Next playlist item",
    "description": "Trigger the next item of the active playlist.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.next_presentation",
    "name": "propresenter-next_presentation",
    "group": "propresenter",
    "label": "Next presentation",
    "description": "Move to the next presentation in the playlist.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.next_slide",
    "name": "propresenter-next_slide",
    "group": "propresenter",
    "label": "Next slide",
    "description": "Advance ProPresenter to the next slide.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.playlist",
    "name": "propresenter-playlist",
    "group": "propresenter",
    "label": "A playlist's items",
    "description": "The items of one playlist.",
    "risk": "safe",
    "permission": "propresenter.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "playlist",
      "about": "The playlist's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.playlist_item",
    "name": "propresenter-playlist_item",
    "group": "propresenter",
    "label": "Trigger a playlist item",
    "description": "Trigger one item of a playlist.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "playlist",
      "about": "The playlist's id",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "index",
      "about": "The item, counted from 0",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.playlists",
    "name": "propresenter-playlists",
    "group": "propresenter",
    "label": "Playlists",
    "description": "The playlists and their ids.",
    "risk": "safe",
    "permission": "propresenter.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.previous_item",
    "name": "propresenter-previous_item",
    "group": "propresenter",
    "label": "Previous playlist item",
    "description": "Trigger the previous item of the active playlist.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.previous_slide",
    "name": "propresenter-previous_slide",
    "group": "propresenter",
    "label": "Previous slide",
    "description": "Go back one ProPresenter slide.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.prop_clear",
    "name": "propresenter-prop_clear",
    "group": "propresenter",
    "label": "Clear a prop",
    "description": "Take a prop off the screens.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "prop",
      "about": "The prop's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.prop_show",
    "name": "propresenter-prop_show",
    "group": "propresenter",
    "label": "Show a prop",
    "description": "Put a prop on the screens.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "prop",
      "about": "The prop's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.props",
    "name": "propresenter-props",
    "group": "propresenter",
    "label": "Props",
    "description": "The props and their ids.",
    "risk": "safe",
    "permission": "propresenter.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.screens",
    "name": "propresenter-screens",
    "group": "propresenter",
    "label": "Turn screens on or off",
    "description": "Turn ProPresenter's audience or stage screens on or off.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "kind",
      "about": "Which screens",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "on",
      "about": "Whether they are on",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.seek",
    "name": "propresenter-seek",
    "group": "propresenter",
    "label": "Jump in the video",
    "description": "Move the playing video to a time.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "seconds",
      "about": "Seconds from the start",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.slide",
    "name": "propresenter-slide",
    "group": "propresenter",
    "label": "Show a slide",
    "description": "Show one slide of a presentation by its place in it.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "uuid",
      "about": "The presentation's id",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "index",
      "about": "The slide, counted from 0",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.stage_layout",
    "name": "propresenter-stage_layout",
    "group": "propresenter",
    "label": "Change a stage layout",
    "description": "Put a layout on a stage screen.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "screen",
      "about": "The stage screen's id",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "layout",
      "about": "The layout's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.stage_layouts",
    "name": "propresenter-stage_layouts",
    "group": "propresenter",
    "label": "Stage layouts",
    "description": "The stage screens, layouts and their ids.",
    "risk": "safe",
    "permission": "propresenter.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.stage_message",
    "name": "propresenter-stage_message",
    "group": "propresenter",
    "label": "Send a stage message",
    "description": "Show a message to the people on stage.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "text",
      "about": "The message",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.stage_message_clear",
    "name": "propresenter-stage_message_clear",
    "group": "propresenter",
    "label": "Clear the stage message",
    "description": "Take the message off the stage display.",
    "risk": "safe",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.status",
    "name": "propresenter-status",
    "group": "propresenter",
    "label": "Live slide",
    "description": "The slide, presentation and timers ProPresenter is showing now.",
    "risk": "safe",
    "permission": "propresenter.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.timer_reset",
    "name": "propresenter-timer_reset",
    "group": "propresenter",
    "label": "Reset a timer",
    "description": "Reset a ProPresenter timer.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "timer",
      "about": "The timer's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.timer_start",
    "name": "propresenter-timer_start",
    "group": "propresenter",
    "label": "Start a timer",
    "description": "Start a ProPresenter timer.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "timer",
      "about": "The timer's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.timer_stop",
    "name": "propresenter-timer_stop",
    "group": "propresenter",
    "label": "Stop a timer",
    "description": "Stop a ProPresenter timer.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "timer",
      "about": "The timer's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.timers",
    "name": "propresenter-timers",
    "group": "propresenter",
    "label": "Timers",
    "description": "The timers, their ids and their state.",
    "risk": "safe",
    "permission": "propresenter.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "propresenter.video_input",
    "name": "propresenter-video_input",
    "group": "propresenter",
    "label": "Show a video input",
    "description": "Put a ProPresenter video input on the screens.",
    "risk": "confirm",
    "permission": "propresenter.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "input",
      "about": "The video input's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "propresenter.video_inputs",
    "name": "propresenter-video_inputs",
    "group": "propresenter",
    "label": "Video inputs",
    "description": "The video inputs and their ids.",
    "risk": "safe",
    "permission": "propresenter.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "reaper.action",
    "name": "reaper-action",
    "group": "reaper",
    "label": "Run a REAPER action",
    "description": "Run one action of REAPER's Actions list.",
    "risk": "confirm",
    "permission": "reaper.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The REAPER computer; leave out for every one",
      "required": false,
      "list": false,
      "choices": []
     },
     {
      "name": "action",
      "about": "REAPER's Command ID, like 40157",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "reaper.command",
    "name": "reaper-command",
    "group": "reaper",
    "label": "Tell REAPER",
    "description": "Tell every REAPER computer to record, stop, drop a marker or run an action.",
    "risk": "confirm",
    "permission": "reaper.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "command",
      "about": "record, stop, marker=Name or action=40157",
      "required": true,
      "list": false,
      "choices": [
       [
        "record",
        "record"
       ],
       [
        "stop",
        "stop"
       ],
       [
        "marker",
        "marker"
       ]
      ]
     }
    ]
   },
   {
    "id": "reaper.marker",
    "name": "reaper-marker",
    "group": "reaper",
    "label": "Add a marker",
    "description": "Drop a marker into the REAPER recording.",
    "risk": "confirm",
    "permission": "reaper.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The REAPER computer; leave out for every one",
      "required": false,
      "list": false,
      "choices": []
     },
     {
      "name": "name",
      "about": "The marker's name",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "reaper.pause",
    "name": "reaper-pause",
    "group": "reaper",
    "label": "Pause",
    "description": "Pause REAPER's playback.",
    "risk": "confirm",
    "permission": "reaper.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The REAPER computer; leave out for every one",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "reaper.play",
    "name": "reaper-play",
    "group": "reaper",
    "label": "Play",
    "description": "Start playback in REAPER.",
    "risk": "confirm",
    "permission": "reaper.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The REAPER computer; leave out for every one",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "reaper.project_create",
    "name": "reaper-project_create",
    "group": "reaper",
    "label": "Make a service project",
    "description": "Make the REAPER project for a coming service.",
    "risk": "confirm",
    "permission": "reaper.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "start",
      "about": "When the service starts, as Unix seconds",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "replace",
      "about": "Replace one already made",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "reaper.project_open",
    "name": "reaper-project_open",
    "group": "reaper",
    "label": "Open a service project",
    "description": "Open the REAPER project of a coming service.",
    "risk": "confirm",
    "permission": "reaper.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "start",
      "about": "When the service starts, as Unix seconds",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "reaper.projects",
    "name": "reaper-projects",
    "group": "reaper",
    "label": "Service projects",
    "description": "The service projects made and to make.",
    "risk": "safe",
    "permission": "reaper.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "reaper.record",
    "name": "reaper-record",
    "group": "reaper",
    "label": "Start recording",
    "description": "Start recording in REAPER.",
    "risk": "confirm",
    "permission": "reaper.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The REAPER computer; leave out for every one",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "reaper.status",
    "name": "reaper-status",
    "group": "reaper",
    "label": "REAPER status",
    "description": "Each REAPER computer: whether it is recording, its tracks and alarms.",
    "risk": "safe",
    "permission": "reaper.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "reaper.stop",
    "name": "reaper-stop",
    "group": "reaper",
    "label": "Stop recording",
    "description": "Stop recording in REAPER.",
    "risk": "confirm",
    "permission": "reaper.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The REAPER computer; leave out for every one",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "reaper.track",
    "name": "reaper-track",
    "group": "reaper",
    "label": "Arm or mute a track",
    "description": "Arm or mute one track on a REAPER computer.",
    "risk": "confirm",
    "permission": "reaper.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "machine",
      "about": "The REAPER computer",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "track",
      "about": "The track's number",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "arm",
      "about": "Whether the track is armed",
      "required": false,
      "list": false,
      "choices": []
     },
     {
      "name": "mute",
      "about": "Whether the track is muted",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "rf_monitor.preflight",
    "name": "rf_monitor-preflight",
    "group": "rf_monitor",
    "label": "Pre-service RF check",
    "description": "Reads every mic on the roster now and says which have a good carrier. Only reads; nothing in the room changes.",
    "risk": "safe",
    "permission": "rf_monitor.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "rf_monitor.status",
    "name": "rf_monitor-status",
    "group": "rf_monitor",
    "label": "RF monitor",
    "description": "Each wireless mic's carrier level over the noise floor, and whether it has dropped out.",
    "risk": "safe",
    "permission": "rf_monitor.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "routes.list",
    "name": "routes-list",
    "group": "routes",
    "label": "Audio and video routes",
    "description": "What is routed to what on Relay's channels, and the saved presets.",
    "risk": "safe",
    "permission": "network.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "routes.take_preset",
    "name": "routes-take_preset",
    "group": "routes",
    "label": "Take a route preset",
    "description": "Make every audio and video route saved in a preset.",
    "risk": "confirm",
    "permission": "network.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "preset",
      "about": "Route preset number",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "schedules.enable",
    "name": "schedules-enable",
    "group": "schedules",
    "label": "Turn a schedule on or off",
    "description": "Turn one named schedule on or off.",
    "risk": "confirm",
    "permission": "schedules.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "schedule",
      "about": "Schedule id",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "enabled",
      "about": "Whether it runs",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "schedules.list",
    "name": "schedules-list",
    "group": "schedules",
    "label": "Schedules",
    "description": "The named schedules and whether each is on.",
    "risk": "safe",
    "permission": "schedules.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "screens.flash",
    "name": "screens-flash",
    "group": "screens",
    "label": "Flash a screen",
    "description": "Flash one screen so someone can find it.",
    "risk": "safe",
    "permission": "screens.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "screen",
      "about": "Screen number",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "screens.flash_place",
    "name": "screens-flash_place",
    "group": "screens",
    "label": "Flash a place's screens",
    "description": "Flash every screen in one place.",
    "risk": "safe",
    "permission": "screens.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "place",
      "about": "Place number",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "screens.list",
    "name": "screens-list",
    "group": "screens",
    "label": "Screens and places",
    "description": "Every screen and place, and what each shows.",
    "risk": "safe",
    "permission": "screens.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "signage.live_view",
    "name": "signage-live_view",
    "group": "signage",
    "label": "Put a live view on screens",
    "description": "Take over a screen or group with a live view.",
    "risk": "confirm",
    "permission": "signage.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "target",
      "about": "One screen, a group of screens, or all of them",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "target_id",
      "about": "The screen's or group's number",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "view",
      "about": "The live view",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "signage.playlist",
    "name": "signage-playlist",
    "group": "signage",
    "label": "Put a playlist on screens",
    "description": "Play one playlist on a screen or group instead of what the schedule says.",
    "risk": "confirm",
    "permission": "signage.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "target",
      "about": "One screen, a group of screens, or all of them",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "target_id",
      "about": "The screen's or group's number",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "playlist_id",
      "about": "The playlist's number",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "until",
      "about": "How long it stays",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "signage.playlist_clear",
    "name": "signage-playlist_clear",
    "group": "signage",
    "label": "Return screens to the schedule",
    "description": "Undo a playlist put on by hand.",
    "risk": "confirm",
    "permission": "signage.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "target",
      "about": "One screen, a group of screens, or all of them",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "target_id",
      "about": "The screen's or group's number",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "signage.push",
    "name": "signage-push",
    "group": "signage",
    "label": "Push a picture or video to screens",
    "description": "Take over a screen or group with one file from the signage library.",
    "risk": "confirm",
    "permission": "signage.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "target",
      "about": "One screen, a group of screens, or all of them",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "target_id",
      "about": "The screen's or group's number",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "media_id",
      "about": "The file's id in the library",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "mode",
      "about": "When it goes away",
      "required": false,
      "list": false,
      "choices": []
     },
     {
      "name": "seconds",
      "about": "How long for, in seconds; 0 until cleared",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "signage.status",
    "name": "signage-status",
    "group": "signage",
    "label": "Signage status",
    "description": "The screens, groups, playlists, media and takeovers, with their numbers.",
    "risk": "safe",
    "permission": "signage.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "signage.takeover_clear",
    "name": "signage-takeover_clear",
    "group": "signage",
    "label": "End a takeover",
    "description": "Return screens from a pushed file or live view.",
    "risk": "confirm",
    "permission": "signage.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "target",
      "about": "One screen, a group of screens, or all of them",
      "required": true,
      "list": false,
      "choices": []
     },
     {
      "name": "target_id",
      "about": "The screen's or group's number",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "signage.takeover_clear_all",
    "name": "signage-takeover_clear_all",
    "group": "signage",
    "label": "End every takeover",
    "description": "Return every screen to its playlist.",
    "risk": "confirm",
    "permission": "signage.manage",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "signage_web.status",
    "name": "signage_web-status",
    "group": "signage_web",
    "label": "Signage web pages",
    "description": "The saved web pages and YouTube links for signage.",
    "risk": "safe",
    "permission": "signage_web.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "signalmap.status",
    "name": "signalmap-status",
    "group": "signalmap",
    "label": "Signal map",
    "description": "The patch list checked against the live Dante routing.",
    "risk": "safe",
    "permission": "signalmap.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "song_key.send",
    "name": "song_key-send",
    "group": "song_key",
    "label": "Send a song key",
    "description": "Send a song's key to the pitch correction, or the last one again.",
    "risk": "confirm",
    "permission": "song_key.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "key",
      "about": "The key, such as G, Bb or F#m; leave out to send the last one",
      "required": false,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "song_key.status",
    "name": "song_key-status",
    "group": "song_key",
    "label": "Song keys",
    "description": "Which song keys were sent, and where to.",
    "risk": "safe",
    "permission": "song_key.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "talkback.lane_restart",
    "name": "talkback-lane_restart",
    "group": "talkback",
    "label": "Restart a talkback lane",
    "description": "Restart one talkback lane.",
    "risk": "confirm",
    "permission": "talkback.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "lane",
      "about": "The talkback lane",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "talkback.lane_start",
    "name": "talkback-lane_start",
    "group": "talkback",
    "label": "Start a talkback lane",
    "description": "Start one talkback lane.",
    "risk": "confirm",
    "permission": "talkback.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "lane",
      "about": "The talkback lane",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "talkback.lane_stop",
    "name": "talkback-lane_stop",
    "group": "talkback",
    "label": "Stop a talkback lane",
    "description": "Stop one talkback lane.",
    "risk": "confirm",
    "permission": "talkback.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "lane",
      "about": "The talkback lane",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "talkback.restart",
    "name": "talkback-restart",
    "group": "talkback",
    "label": "Restart talkback",
    "description": "Stop and start talkback again.",
    "risk": "confirm",
    "permission": "talkback.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "talkback.start",
    "name": "talkback-start",
    "group": "talkback",
    "label": "Start talkback",
    "description": "Start writing what is said on talkback.",
    "risk": "confirm",
    "permission": "talkback.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "talkback.stop",
    "name": "talkback-stop",
    "group": "talkback",
    "label": "Stop talkback",
    "description": "Stop talkback captions.",
    "risk": "confirm",
    "permission": "talkback.control",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "tally_arbiter.status",
    "name": "tally_arbiter-status",
    "group": "tally_arbiter",
    "label": "Tally Arbiter",
    "description": "Tally Arbiter's connection and which cameras are live.",
    "risk": "safe",
    "permission": "tally_arbiter.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "unifi.status",
    "name": "unifi-status",
    "group": "unifi",
    "label": "Church network",
    "description": "Who and what is on the UniFi network, and the internet's state.",
    "risk": "safe",
    "permission": "unifi.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "ups.status",
    "name": "ups-status",
    "group": "ups",
    "label": "UPS status",
    "description": "Each UPS: mains or battery, charge and runtime.",
    "risk": "safe",
    "permission": "ups.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "wireless_mics.status",
    "name": "rf-status",
    "group": "rf",
    "label": "Wireless mics",
    "description": "Each wireless mic: who or what position has it, battery and signal.",
    "risk": "safe",
    "permission": "wireless_mics.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   },
   {
    "id": "youtube.send_link",
    "name": "stream-send_link",
    "group": "stream",
    "label": "Publish a video link",
    "description": "Send a service's YouTube link to where it is published.",
    "risk": "confirm",
    "permission": "youtube.publish",
    "reads_only": false,
    "available": true,
    "on": true,
    "mine": true,
    "args": [
     {
      "name": "link",
      "about": "The link's id",
      "required": true,
      "list": false,
      "choices": []
     }
    ]
   },
   {
    "id": "youtube.status",
    "name": "stream-status",
    "group": "stream",
    "label": "YouTube status",
    "description": "Whether the stream is live and healthy, how many are watching, and any warning.",
    "risk": "safe",
    "permission": "youtube.view",
    "reads_only": true,
    "available": true,
    "on": true,
    "mine": true,
    "args": []
   }
  ],
  "pipelines": [],
  "conversations": [],
  "approvals": []
 },
 "/api/admin/rf-monitor/history": {
  "seconds_per_point": 2,
  "lines": {}
 },
 "/api/admin/rf-monitor/baselines": {
  "baselines": []
 },
 "/api/admin/rf-monitor/crosscheck": {
  "available": true,
  "matched": 0,
  "findings": [],
  "offset_db": null
 },
 "/api/admin/rf-monitor/clips": {
  "clips": []
 },
 "/api/admin/signage-web": {
  "links": []
 },
 "/api/admin/stage-timer": {
  "type": "stage",
  "kind": "down",
  "label": "Message",
  "running": false,
  "at": null,
  "held": 1200,
  "total": 1200,
  "warn": 120,
  "alert": 30,
  "message": null,
  "follow": false,
  "server_time": 1797737084.127594,
  "can_follow": true
 },
 "/api/admin/tally-arbiter": {
  "host": "",
  "port": 4455,
  "configured": false,
  "connected": false,
  "error": "",
  "cameras": []
 },
 "/api/admin/talkback/people": {
  "people": [
   {
    "id": 1,
    "name": "Owner"
   }
  ]
 },
 "/api/admin/talkback": {
  "settings": {
   "lane": 0,
   "backend": "",
   "source_language": ""
  },
  "status": {
   "partial_marks": [],
   "id": "talkback",
   "name": "Talkback",
   "running": false,
   "started_at": null,
   "error": null,
   "lane": 0,
   "language": "",
   "backend": null,
   "session": null,
   "audio": {
    "running": false,
    "device": null,
    "native_rate": 48000,
    "target_rate": 24000,
    "channel": 0,
    "error": null,
    "notice": null,
    "reconnecting": false,
    "consumers": 0,
    "dropped_capture": 0,
    "level": 0.0,
    "peak": 0.0,
    "peak_hold": 0.0,
    "rms_dbfs": -60.0,
    "peak_dbfs": -60.0,
    "clipping": false,
    "clipped_samples": 0,
    "speaking": false,
    "last_audio_ts": null
   },
   "billed": {
    "audio_s": 0.0,
    "cost_usd": null
   },
   "main_billed": {
    "running": false,
    "audio_s": -0.0,
    "cost_usd": null
   },
   "partial": ""
  },
  "lines": [],
  "catchup": null,
  "epoch": "1a2917aedbd",
  "last_seq": 0,
  "lanes": [],
  "max_lane": 32,
  "bus_running": true,
  "backends": [
   {
    "id": "scribe",
    "label": "ElevenLabs Scribe v2 Realtime (Vercel)",
    "available": false
   },
   {
    "id": "openai",
    "label": "OpenAI",
    "available": false
   },
   {
    "id": "elevenlabs",
    "label": "ElevenLabs Scribe v3 Live (speaker labels)",
    "available": false
   },
   {
    "id": "offline",
    "label": "Offline (runs on this computer)",
    "available": true
   }
  ],
  "main_backend": "scribe",
  "languages": [
   {
    "id": "ENGLISH",
    "label": "English"
   }
  ],
  "source_language": "ENGLISH",
  "talk_lanes": [
   {
    "id": "talkback",
    "name": "Talkback",
    "settings": {
     "id": "talkback",
     "name": "Talkback",
     "lane": 0,
     "backend": "",
     "source_language": "",
     "shared_ok": false,
     "follow": false,
     "lead_min": 15,
     "stop_min": 0,
     "also_stop": false
    },
    "status": {
     "partial_marks": [],
     "id": "talkback",
     "name": "Talkback",
     "running": false,
     "started_at": null,
     "error": null,
     "lane": 0,
     "language": "",
     "backend": null,
     "session": null,
     "audio": {
      "running": false,
      "device": null,
      "native_rate": 48000,
      "target_rate": 24000,
      "channel": 0,
      "error": null,
      "notice": null,
      "reconnecting": false,
      "consumers": 0,
      "dropped_capture": 0,
      "level": 0.0,
      "peak": 0.0,
      "peak_hold": 0.0,
      "rms_dbfs": -60.0,
      "peak_dbfs": -60.0,
      "clipping": false,
      "clipped_samples": 0,
      "speaking": false,
      "last_audio_ts": null
     },
     "billed": {
      "audio_s": 0.0,
      "cost_usd": null
     },
     "main_billed": {
      "running": false,
      "audio_s": -0.0,
      "cost_usd": null
     },
     "partial": ""
    },
    "lines": [],
    "last_seq": 0,
    "speakers": [],
    "suggestions": [],
    "has_last": false,
    "schedule": {
     "follow": false,
     "missing": false,
     "refused": null
    },
    "members": [],
    "pin_set": false
   }
  ],
  "roster": {
   "people": [],
   "prints": 0,
   "problem": null,
   "fingerprint": {
    "enabled": false,
    "model": "missing",
    "detail": "No voice model is installed. Put the model file at /sample/relay/talkback/voice/model.onnx."
   }
  },
  "totals": {
   "lanes": 1,
   "running": 0,
   "audio_s": 0.0,
   "cost_usd": null
  },
  "limits": {
   "max_lanes": 8,
   "max_sessions": 4,
   "running": 0,
   "cost_per_hour": null
  },
  "pin_set": false,
  "alerts": [],
  "hits": [],
  "choices": {
   "buttons": [],
   "messages": [],
   "actions": [
    "camera",
    "captions",
    "capture-start",
    "capture-stop",
    "lang",
    "light",
    "lyrics",
    "obs",
    "reaper"
   ]
  },
  "now": 1797737084.12868
 },
 "/api/admin/unifi": {
  "settings": {
   "host": "",
   "port": 443,
   "site": "default",
   "away_s": 300,
   "fingerprint": "",
   "username": "",
   "poll_s": 30,
   "probe_target": "1.1.1.1",
   "api_key_set": false,
   "password_set": false
  },
  "configured": false,
  "level": "idle",
  "detail": "Not set up: add the controller's address and a read-only API key.",
  "problem": "",
  "untrusted": "",
  "site": {},
  "api": "",
  "checked_at": null,
  "stream": {
   "state": "off",
   "detail": "",
   "events": 0,
   "since": null
  },
  "warnings": [],
  "clients": [],
  "events": [],
  "internet": null,
  "speedtests": [],
  "gear": [],
  "wifi": null,
  "av": null,
  "changes": [],
  "signins": 0,
  "part_problems": {},
  "part_at": {}
 },
 "/api/admin/ups": {
  "units": [],
  "events": [],
  "interval_s": 15,
  "low_pct": 30,
  "button": "Power",
  "has_community": false,
  "network": ""
 },
 "/api/admin/youtube/account": {
  "state": "disconnected",
  "service": "YouTube",
  "message": ""
 },
 "/api/admin/wireless-mics": {
  "receivers": [],
  "manual": [],
  "low_battery": 20,
  "weak_rf_dbm": -85,
  "cards": [],
  "unproven": true,
  "positions": []
 },
 "/api/admin/youtube": {
  "health": {
   "level": "idle",
   "detail": "Not connected. Press Connect on the YouTube page."
  },
  "broadcasts": [],
  "live": false,
  "checked_at": null,
  "settings": {
   "idle_s": 600,
   "client_id": "",
   "live_s": 60,
   "client_secret_set": false
  },
  "account": {
   "state": "disconnected",
   "service": "YouTube",
   "message": ""
  }
 },
 "/api/admin/youtube/schedule": {
  "schedule": {
   "on": false,
   "privacy": "public",
   "stream_id": "",
   "stream_name": "",
   "title": "{name} · {date}",
   "description": "",
   "days_ahead": 7,
   "plan_types": [],
   "rules": [],
   "days_from": "sunday"
  },
  "links": [],
  "can_write": false,
  "pc": false,
  "zone": "America/New_York",
  "problem": "",
  "checked_at": null,
  "upcoming": [],
  "streams": null,
  "made": []
 },
 "/api/admin/signalmap": {
  "saved": null,
  "problems": [],
  "dante": true,
  "unifi": true,
  "desks": [],
  "rows": [],
  "unpatched": [],
  "counts": {
   "unknown": 0
  }
 },
 "/api/admin/intercom": {
  "state": "missing",
  "detail": "livekit-server is not installed. Install it (on a Mac: brew install livekit) and enter its path under Settings.",
  "uptime_s": 0,
  "node_ip": "192.0.2.15",
  "ports": {
   "signal": 7880,
   "tcp": 7881,
   "udp": 7882
  },
  "version": "1.13.11",
  "binary": false,
  "can_download": false,
  "log": []
 },
 "/api/admin/remote-access": {
  "enrolled": false,
  "url": "",
  "state": "off",
  "connections": 0,
  "detail": "The tunnel is not running.",
  "cloud_error": "",
  "cloudflared": false
 },
 "/api/admin/schedules": {
  "schedules": [],
  "timezone": "America/New_York",
  "timezones": [
   {
    "id": "America/New_York",
    "label": "Eastern"
   },
   {
    "id": "America/Chicago",
    "label": "Central"
   },
   {
    "id": "America/Denver",
    "label": "Mountain"
   },
   {
    "id": "America/Phoenix",
    "label": "Mountain – Arizona (no DST)"
   },
   {
    "id": "America/Los_Angeles",
    "label": "Pacific"
   },
   {
    "id": "America/Anchorage",
    "label": "Alaska"
   },
   {
    "id": "Pacific/Honolulu",
    "label": "Hawaii"
   }
  ],
  "plan_times": true,
  "status": {
   "count": 0,
   "enabled": 0,
   "active_schedule": null,
   "started_by_schedule": null,
   "held": false,
   "next_scheduled_start": null,
   "next_scheduled_stop": null
  },
  "cues": [],
  "cue": ""
 },
 "/api/admin/signage": {
  "settings": {
   "port": 57527,
   "alert_screens": "all",
   "alert_groups": [],
   "override_until": "next_change"
  },
  "port": {
   "configured": 57527,
   "bound": null,
   "restart": true
  },
  "screens": [],
  "groups": [],
  "playlists": [],
  "media": [],
  "storage": {
   "used": 0,
   "free": -1,
   "low": false
  },
  "limits": {
   "image": 26214400,
   "video": 524288000
  },
  "sources": [
   {
    "kind": "media",
    "label": "Uploaded image or video"
   },
   {
    "kind": "countdown",
    "label": "Countdown to a schedule"
   },
   {
    "kind": "camera",
    "label": "Camera (with a share link)"
   },
   {
    "kind": "pc_text",
    "label": "Planning Center plan item"
   },
   {
    "kind": "web_page",
    "label": "Web page"
   },
   {
    "kind": "youtube",
    "label": "YouTube video or playlist"
   }
  ],
  "slots": [],
  "overrides": [],
  "takeovers": [],
  "views": [
   {
    "id": "captions",
    "label": "Live captions (translation)"
   },
   {
    "id": "transcription",
    "label": "Live captions (original language)"
   },
   {
    "id": "service",
    "label": "Live service rundown"
   }
  ],
  "timezone": "America/New_York",
  "timezones": [
   {
    "id": "America/New_York",
    "label": "Eastern"
   },
   {
    "id": "America/Chicago",
    "label": "Central"
   },
   {
    "id": "America/Denver",
    "label": "Mountain"
   },
   {
    "id": "America/Phoenix",
    "label": "Mountain – Arizona (no DST)"
   },
   {
    "id": "America/Los_Angeles",
    "label": "Pacific"
   },
   {
    "id": "America/Anchorage",
    "label": "Alaska"
   },
   {
    "id": "Pacific/Honolulu",
    "label": "Hawaii"
   }
  ],
  "named_schedules": [],
  "today": "2026-12-19"
 },
 "/api/admin/recordings": {
  "enabled": false,
  "keep_runs": 20,
  "dir": "/sample/relay/recordings",
  "runs": []
 },
 "/api/admin/dante/history": {
  "history": []
 },
 "/api/admin/crew/devices": {
  "devices": [],
  "wifi": true
 },
 "/api/targets": {
  "stage": true,
  "source": {
   "lang": "ENGLISH",
   "label": "English",
   "iso": "en",
   "script": "latin"
  },
  "live": [
   {
    "target": "SPANISH",
    "label": "Spanish",
    "iso": "es",
    "script": "latin",
    "state": "demo"
   }
  ],
  "service": [],
  "propresenter": {
   "lyrics": false,
   "timers": false
  },
  "status": true,
  "clock": true,
  "running": true,
  "font_px": 40,
  "pills": [
   {
    "id": "intercom",
    "text": "INTERCOM LIVE",
    "count": 0,
    "href": "#intercom"
   },
   {
    "id": "intercom-health",
    "level": "error",
    "href": "#intercom",
    "text": "INTERCOM 2 PROBLEMS"
   }
  ],
  "module_health": {},
  "remote_url": "",
  "dante": {
   "devices": 0,
   "online": 0,
   "unreachable": 0,
   "broken_subscriptions": 0,
   "scanned": 1797737084.841052
  }
 },
 "/api/admin/intercom/phones": {
  "phones": []
 },
 "/api/admin/intercom/channels": {
  "channels": []
 },
 "/api/admin/audiobus": {
  "config": {
   "lanes": [],
   "outputs": [],
   "matrix": []
  },
  "status": {
   "running": true,
   "lane_rate": 48000,
   "lanes": [
    {
     "lane": 1,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 2,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 3,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 4,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 5,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 6,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 7,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 8,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 9,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 10,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 11,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 12,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 13,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 14,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 15,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 16,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 17,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 18,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 19,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 20,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 21,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 22,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 23,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 24,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 25,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 26,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 27,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 28,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 29,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 30,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 31,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    },
    {
     "lane": 32,
     "name": "",
     "patched": false,
     "source": null,
     "device": null,
     "channel": null,
     "state": "unpatched",
     "error": null,
     "subscribers": 0,
     "rms_dbfs": -120.0,
     "peak_dbfs": -120.0,
     "clipping": false,
     "clipped_samples": 0
    }
   ],
   "inputs": [],
   "outputs": [],
   "matrix": []
  },
  "lanes": 32,
  "setup": {
   "input": true,
   "output": true
  },
  "sources": [
   {
    "id": "portaudio",
    "label": "Sound card"
   }
  ],
  "outputs": [
   {
    "id": "portaudio",
    "label": "Sound card"
   }
  ],
  "input_devices": [
   {
    "index": 0,
    "name": "NDI Audio",
    "label": "NDI Audio",
    "channels": 2,
    "default": false,
    "rate": 44100
   },
   {
    "index": 1,
    "name": "MacBook Pro Microphone",
    "label": "MacBook Pro Microphone",
    "channels": 1,
    "default": true,
    "rate": 48000
   },
   {
    "index": 2,
    "name": "Microsoft Teams Audio",
    "label": "Microsoft Teams Audio",
    "channels": 1,
    "default": false,
    "rate": 48000
   },
   {
    "index": 3,
    "name": "Virgil Virtual Soundcard",
    "label": "Virgil Virtual Soundcard",
    "channels": 8,
    "default": false,
    "rate": 48000
   }
  ],
  "output_devices": [
   {
    "index": 0,
    "name": "MacBook Pro Speakers",
    "label": "MacBook Pro Speakers",
    "channels": 2,
    "default": true,
    "rate": 44100
   },
   {
    "index": 1,
    "name": "Microsoft Teams Audio",
    "label": "Microsoft Teams Audio",
    "channels": 1,
    "default": false,
    "rate": 48000
   },
   {
    "index": 2,
    "name": "NDI Audio",
    "label": "NDI Audio",
    "channels": 6,
    "default": false,
    "rate": 48000
   },
   {
    "index": 3,
    "name": "Virgil Virtual Soundcard",
    "label": "Virgil Virtual Soundcard",
    "channels": 8,
    "default": false,
    "rate": 48000
   }
  ]
 },
 "/api/admin/routes": {
  "routes": [],
  "salvos": []
 },
 "/api/admin/alerts/history": {
  "entries": [],
  "more": false,
  "keep_days": 30
 },
 "/api/admin/overlays": {
  "overlays": [],
  "defaults": {
   "preset": "",
   "stream": "translation",
   "lang": "",
   "lang2": "",
   "lines": 2,
   "font": 54,
   "w": 1920,
   "h": 1080,
   "hold": 4000,
   "safe": 5.0,
   "plate": 0.55,
   "matte": false,
   "bg": "transparent",
   "pos": "bottom",
   "align": "center",
   "maxw": 88,
   "family": "sans",
   "edge": "plate",
   "color": "FFFFFF",
   "platec": "000000",
   "mode": "rollup",
   "finals": false,
   "labels": true
  },
  "presets": {
   "lower": {
    "label": "Lower third",
    "pos": "bottom",
    "align": "center",
    "lines": 2,
    "font": 54,
    "maxw": 80,
    "edge": "plate",
    "plate": 0.6
   },
   "top": {
    "label": "Top strip",
    "pos": "top",
    "align": "center",
    "lines": 1,
    "font": 46,
    "maxw": 100,
    "edge": "plate",
    "plate": 0.75
   },
   "slate": {
    "label": "Accessibility slate",
    "pos": "middle",
    "align": "left",
    "lines": 6,
    "font": 84,
    "maxw": 100,
    "edge": "none",
    "plate": 0.0,
    "family": "hyper",
    "bg": "#000000",
    "hold": 0
   },
   "dual": {
    "label": "Two languages",
    "stream": "both",
    "pos": "bottom",
    "align": "center",
    "lines": 1,
    "font": 44,
    "maxw": 85,
    "edge": "plate",
    "plate": 0.6
   }
  },
  "targets": [
   {
    "target": "SPANISH",
    "label": "Spanish"
   },
   {
    "target": "PORTUGUESE",
    "label": "Portuguese"
   },
   {
    "target": "FRENCH",
    "label": "French"
   },
   {
    "target": "GERMAN",
    "label": "German"
   },
   {
    "target": "ITALIAN",
    "label": "Italian"
   },
   {
    "target": "RUSSIAN",
    "label": "Russian"
   },
   {
    "target": "CHINESE",
    "label": "Chinese"
   },
   {
    "target": "JAPANESE",
    "label": "Japanese"
   },
   {
    "target": "KOREAN",
    "label": "Korean"
   },
   {
    "target": "HINDI",
    "label": "Hindi"
   },
   {
    "target": "INDONESIAN",
    "label": "Indonesian"
   },
   {
    "target": "VIETNAMESE",
    "label": "Vietnamese"
   },
   {
    "target": "ARABIC",
    "label": "Arabic"
   },
   {
    "target": "NEPALI",
    "label": "Nepali"
   },
   {
    "target": "TELUGU",
    "label": "Telugu"
   },
   {
    "target": "HMONG",
    "label": "Hmong"
   }
  ],
  "live": [],
  "source_label": "English"
 },
 "/api/admin/boards": {
  "boards": [],
  "catalogue": [
   {
    "type": "captions",
    "name": "Captions",
    "group": "Captions",
    "kind": "captions",
    "w": 8,
    "h": 3,
    "style": {
     "label": "",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": "cc"
    },
    "fields": [
     {
      "key": "lang",
      "label": "Language",
      "type": "select",
      "options": [
       [
        "SOURCE",
        "English (original speech)"
       ],
       [
        "SPANISH",
        "Spanish"
       ],
       [
        "PORTUGUESE",
        "Portuguese"
       ],
       [
        "FRENCH",
        "French"
       ],
       [
        "GERMAN",
        "German"
       ],
       [
        "ITALIAN",
        "Italian"
       ],
       [
        "RUSSIAN",
        "Russian"
       ],
       [
        "CHINESE",
        "Chinese"
       ],
       [
        "JAPANESE",
        "Japanese"
       ],
       [
        "KOREAN",
        "Korean"
       ],
       [
        "HINDI",
        "Hindi"
       ],
       [
        "INDONESIAN",
        "Indonesian"
       ],
       [
        "VIETNAMESE",
        "Vietnamese"
       ],
       [
        "ENGLISH",
        "English"
       ],
       [
        "ARABIC",
        "Arabic"
       ],
       [
        "NEPALI",
        "Nepali"
       ],
       [
        "TELUGU",
        "Telugu"
       ],
       [
        "HMONG",
        "Hmong"
       ]
      ],
      "max": 200,
      "default": "SOURCE"
     },
     {
      "key": "lines",
      "label": "Lines shown",
      "type": "select",
      "options": [
       [
        "1",
        "1"
       ],
       [
        "2",
        "2"
       ],
       [
        "3",
        "3"
       ],
       [
        "4",
        "4"
       ],
       [
        "5",
        "5"
       ],
       [
        "6",
        "6"
       ]
      ],
      "max": 200,
      "default": "3"
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "",
    "off_note": ""
   },
   {
    "type": "clock",
    "name": "Clock",
    "group": "Clock and text",
    "kind": "clock",
    "w": 3,
    "h": 2,
    "style": {
     "label": "",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": "clock"
    },
    "fields": [
     {
      "key": "h24",
      "label": "24-hour clock",
      "type": "check",
      "options": [],
      "max": 200,
      "default": false
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "",
    "off_note": ""
   },
   {
    "type": "countdown",
    "name": "Countdown",
    "group": "Clock and text",
    "kind": "countdown",
    "w": 3,
    "h": 2,
    "style": {
     "label": "Starts in",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": "clock"
    },
    "fields": [
     {
      "key": "at",
      "label": "Counts down to (time of day)",
      "type": "time",
      "options": [],
      "max": 200,
      "default": "10:30"
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "",
    "off_note": ""
   },
   {
    "type": "text",
    "name": "Text",
    "group": "Clock and text",
    "kind": "text",
    "w": 4,
    "h": 1,
    "style": {
     "label": "",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": ""
    },
    "fields": [
     {
      "key": "text",
      "label": "Text",
      "type": "area",
      "options": [],
      "max": 200,
      "default": "Welcome"
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "",
    "off_note": ""
   },
   {
    "type": "link",
    "name": "Board link",
    "group": "Clock and text",
    "kind": "button",
    "w": 2,
    "h": 1,
    "style": {
     "label": "",
     "shape": "rounded",
     "bg": "#1e3a8a",
     "fg": "#fafafa",
     "pressed": "#3b5bdb",
     "icon": "arrow"
    },
    "fields": [
     {
      "key": "board",
      "label": "Opens board",
      "type": "select",
      "options": [],
      "max": 200,
      "default": ""
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "",
    "off_note": ""
   },
   {
    "type": "route",
    "name": "Route",
    "group": "Routing",
    "kind": "button",
    "w": 3,
    "h": 1,
    "style": {
     "label": "",
     "shape": "rounded",
     "bg": "#14532d",
     "fg": "#fafafa",
     "pressed": "#16a34a",
     "icon": "arrow"
    },
    "fields": [
     {
      "key": "destination",
      "label": "Destination (what takes the signal)",
      "type": "select",
      "options": [],
      "max": 200,
      "default": "",
      "open": true
     },
     {
      "key": "source",
      "label": "Source (what it takes)",
      "type": "select",
      "options": [
       [
        "channel:relay:1",
        "Alert tones"
       ],
       [
        "channel:relay:2",
        "Test tone"
       ],
       [
        "channel:relay:3",
        "Spoken translation: Arabic"
       ],
       [
        "channel:relay:4",
        "Spoken translation: Chinese"
       ],
       [
        "channel:relay:5",
        "Spoken translation: French"
       ],
       [
        "channel:relay:6",
        "Spoken translation: German"
       ],
       [
        "channel:relay:7",
        "Spoken translation: Hindi"
       ],
       [
        "channel:relay:8",
        "Spoken translation: Hmong"
       ],
       [
        "channel:relay:9",
        "Spoken translation: Indonesian"
       ],
       [
        "channel:relay:10",
        "Spoken translation: Italian"
       ],
       [
        "channel:relay:11",
        "Spoken translation: Japanese"
       ],
       [
        "channel:relay:12",
        "Spoken translation: Korean"
       ],
       [
        "channel:relay:13",
        "Spoken translation: Nepali"
       ],
       [
        "channel:relay:14",
        "Spoken translation: Portuguese"
       ],
       [
        "channel:relay:15",
        "Spoken translation: Russian"
       ],
       [
        "channel:relay:16",
        "Spoken translation: Spanish"
       ],
       [
        "channel:relay:17",
        "Spoken translation: Telugu"
       ],
       [
        "channel:relay:18",
        "Spoken translation: Vietnamese"
       ],
       [
        "channel:relay:19",
        "NDI Audio 1"
       ],
       [
        "channel:relay:20",
        "NDI Audio 2"
       ],
       [
        "channel:relay:21",
        "MacBook Pro Microphone 1"
       ],
       [
        "channel:relay:22",
        "Microsoft Teams Audio 1"
       ],
       [
        "channel:relay:23",
        "Virgil Virtual Soundcard 1"
       ],
       [
        "channel:relay:24",
        "Virgil Virtual Soundcard 2"
       ],
       [
        "channel:relay:25",
        "Virgil Virtual Soundcard 3"
       ],
       [
        "channel:relay:26",
        "Virgil Virtual Soundcard 4"
       ],
       [
        "channel:relay:27",
        "Virgil Virtual Soundcard 5"
       ],
       [
        "channel:relay:28",
        "Virgil Virtual Soundcard 6"
       ],
       [
        "channel:relay:29",
        "Virgil Virtual Soundcard 7"
       ],
       [
        "channel:relay:30",
        "Virgil Virtual Soundcard 8"
       ]
      ],
      "max": 200,
      "default": "",
      "open": true
     },
     {
      "key": "_",
      "label": "A press routes the source to the destination, as on the NDI and Blackmagic pages, and is not retried. Pressing needs som",
      "type": "note",
      "options": [],
      "max": 200,
      "default": null
     }
    ],
    "presets": [],
    "press_permission": "network.manage",
    "confirm": "",
    "module": "",
    "off_note": ""
   },
   {
    "type": "stream",
    "name": "Livestream",
    "group": "Status",
    "kind": "status",
    "w": 3,
    "h": 2,
    "style": {
     "label": "",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": "cam"
    },
    "fields": [
     {
      "key": "_",
      "label": "On air when any stream Relay watches is live (OBS, YouTube...).",
      "type": "note",
      "options": [],
      "max": 200,
      "default": null
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "",
    "off_note": ""
   },
   {
    "type": "spl",
    "name": "Sound level",
    "group": "Sound",
    "kind": "spl",
    "w": 3,
    "h": 2,
    "style": {
     "label": "",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": "mic"
    },
    "fields": [
     {
      "key": "weighting",
      "label": "Weighting",
      "type": "select",
      "options": [
       [
        "A",
        "Sound level, A-weighted"
       ],
       [
        "C",
        "Sound level, C-weighted"
       ]
      ],
      "max": 200,
      "default": "A"
     },
     {
      "key": "response",
      "label": "Response",
      "type": "select",
      "options": [
       [
        "slow",
        "Slow (1 s)"
       ],
       [
        "fast",
        "Fast (125 ms)"
       ],
       [
        "leq",
        "Average, last minute (A)"
       ]
      ],
      "max": 200,
      "default": "slow"
     },
     {
      "key": "source",
      "label": "Read from",
      "type": "select",
      "options": [
       [
        "",
        "Relay's first meter"
       ],
       [
        "open_sound_meter",
        "Open Sound Meter"
       ],
       [
        "prodmesh_rta",
        "ProdMesh RTA"
       ]
      ],
      "max": 200,
      "default": "",
      "open": true
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "",
    "off_note": ""
   },
   {
    "type": "rta",
    "name": "Spectrum",
    "group": "Sound",
    "kind": "rta",
    "w": 6,
    "h": 3,
    "style": {
     "label": "",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": "mic"
    },
    "fields": [
     {
      "key": "view",
      "label": "Shown as",
      "type": "select",
      "options": [
       [
        "bars",
        "Room spectrum (RTA)"
       ],
       [
        "waterfall",
        "Spectrogram"
       ]
      ],
      "max": 200,
      "default": "bars"
     },
     {
      "key": "source",
      "label": "Read from",
      "type": "select",
      "options": [
       [
        "",
        "Relay's first meter"
       ],
       [
        "open_sound_meter",
        "Open Sound Meter"
       ],
       [
        "prodmesh_rta",
        "ProdMesh RTA"
       ]
      ],
      "max": 200,
      "default": "",
      "open": true
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "",
    "off_note": ""
   },
   {
    "type": "audio_mixers.faders",
    "name": "Fader bank",
    "group": "Audio Mixers",
    "kind": "fader",
    "w": 6,
    "h": 4,
    "style": {
     "label": "Faders",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": ""
    },
    "fields": [
     {
      "key": "desk",
      "label": "Desk",
      "type": "select",
      "options": [],
      "max": 200,
      "default": ""
     },
     {
      "key": "strips",
      "label": "Strips (like main1, mix1-4, in1-8)",
      "type": "text",
      "options": [],
      "max": 200,
      "default": "main1, in1-8"
     }
    ],
    "presets": [],
    "press_permission": "audio_mixers.control",
    "confirm": "",
    "module": "audio_mixers",
    "off_note": ""
   },
   {
    "type": "audio_mixers.mute",
    "name": "Mute button",
    "group": "Audio Mixers",
    "kind": "button",
    "w": 2,
    "h": 1,
    "style": {
     "label": "Mute",
     "shape": "rounded",
     "bg": "#22252b",
     "fg": "#ffffff",
     "pressed": "#dc2626",
     "icon": "mic"
    },
    "fields": [
     {
      "key": "desk",
      "label": "Desk",
      "type": "select",
      "options": [],
      "max": 200,
      "default": ""
     },
     {
      "key": "strip",
      "label": "Strip (like in3, mix1, main1)",
      "type": "text",
      "options": [],
      "max": 200,
      "default": "in1"
     },
     {
      "key": "_",
      "label": "Lit while muted. A press mutes or unmutes it.",
      "type": "note",
      "options": [],
      "max": 200,
      "default": null
     }
    ],
    "presets": [],
    "press_permission": "audio_mixers.control",
    "confirm": "",
    "module": "audio_mixers",
    "off_note": ""
   },
   {
    "type": "audio_mixers.scene",
    "name": "Recall scene",
    "group": "Audio Mixers",
    "kind": "button",
    "w": 2,
    "h": 1,
    "style": {
     "label": "Scene",
     "shape": "rounded",
     "bg": "#1d2a3a",
     "fg": "#ffffff",
     "pressed": "#2f81f7",
     "icon": "play"
    },
    "fields": [
     {
      "key": "desk",
      "label": "Desk",
      "type": "select",
      "options": [],
      "max": 200,
      "default": ""
     },
     {
      "key": "scene",
      "label": "Scene number",
      "type": "text",
      "options": [],
      "max": 200,
      "default": "1"
     },
     {
      "key": "_",
      "label": "Lit while that scene is the desk's current one.",
      "type": "note",
      "options": [],
      "max": 200,
      "default": null
     }
    ],
    "presets": [],
    "press_permission": "audio_mixers.control",
    "confirm": "",
    "module": "audio_mixers",
    "off_note": ""
   },
   {
    "type": "audio_mixers.wall",
    "name": "Channel wall",
    "group": "Audio Mixers",
    "kind": "list",
    "w": 4,
    "h": 4,
    "style": {
     "label": "Channels",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": ""
    },
    "fields": [
     {
      "key": "desk",
      "label": "Desk",
      "type": "select",
      "options": [],
      "max": 200,
      "default": ""
     },
     {
      "key": "strips",
      "label": "Strips (like in1-12)",
      "type": "text",
      "options": [],
      "max": 200,
      "default": "in1-12"
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "audio_mixers",
    "off_note": ""
   },
   {
    "type": "audio_mixers.mics",
    "name": "Mic states",
    "group": "Audio Mixers",
    "kind": "list",
    "w": 3,
    "h": 4,
    "style": {
     "label": "Mics",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": ""
    },
    "fields": [],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "audio_mixers",
    "off_note": ""
   },
   {
    "type": "audio_mixers.meters",
    "name": "Desk meters",
    "group": "Audio Mixers",
    "kind": "list",
    "w": 4,
    "h": 4,
    "style": {
     "label": "Meters",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": ""
    },
    "fields": [
     {
      "key": "desk",
      "label": "Desk",
      "type": "select",
      "options": [],
      "max": 200,
      "default": ""
     },
     {
      "key": "strips",
      "label": "Strips (like in1-8; X32 and M32 only)",
      "type": "text",
      "options": [],
      "max": 200,
      "default": "in1-8"
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "audio_mixers",
    "off_note": ""
   },
   {
    "type": "cameras.view",
    "name": "Camera picture",
    "group": "Cameras",
    "kind": "frame",
    "w": 4,
    "h": 3,
    "style": {
     "label": "",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": "cam"
    },
    "fields": [
     {
      "key": "camera",
      "label": "Camera",
      "type": "select",
      "options": [],
      "max": 200,
      "default": ""
     },
     {
      "key": "_",
      "label": "Plays the camera live. Only people signed in on this network see it. A red or green border follows the tally when the ca",
      "type": "note",
      "options": [],
      "max": 200,
      "default": null
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "cameras",
    "off_note": ""
   },
   {
    "type": "cameras.preset",
    "name": "Camera preset",
    "group": "Cameras",
    "kind": "button",
    "w": 2,
    "h": 1,
    "style": {
     "label": "Preset",
     "shape": "rounded",
     "bg": "#1d2a3a",
     "fg": "#ffffff",
     "pressed": "#2f81f7",
     "icon": "cam"
    },
    "fields": [
     {
      "key": "shot",
      "label": "Camera and preset",
      "type": "select",
      "options": [],
      "max": 200,
      "default": ""
     },
     {
      "key": "_",
      "label": "Moves a PTZ camera to a saved preset. A camera on Program is not moved unless its interlock allows it.",
      "type": "note",
      "options": [],
      "max": 200,
      "default": null
     }
    ],
    "presets": [],
    "press_permission": "cameras.control",
    "confirm": "",
    "module": "cameras",
    "off_note": ""
   },
   {
    "type": "dmx.button",
    "name": "DMX look",
    "group": "DMX",
    "kind": "button",
    "w": 2,
    "h": 1,
    "style": {
     "label": "DMX look",
     "shape": "rounded",
     "bg": "#374151",
     "fg": "#fafafa",
     "pressed": "#3b5bdb",
     "icon": ""
    },
    "fields": [
     {
      "key": "action",
      "label": "Does",
      "type": "select",
      "options": [
       [
        "house",
        "House lights"
       ],
       [
        "blackout",
        "Blackout"
       ],
       [
        "release",
        "Release to the console"
       ]
      ],
      "max": 200,
      "default": null
     }
    ],
    "presets": [
     {
      "name": "House lights",
      "props": {
       "action": "house"
      },
      "style": {
       "shape": "rounded",
       "bg": "#92400e",
       "pressed": "#3b5bdb",
       "label": "House lights"
      }
     },
     {
      "name": "Blackout",
      "props": {
       "action": "blackout"
      },
      "style": {
       "shape": "rounded",
       "bg": "#7f1d1d",
       "pressed": "#3b5bdb",
       "label": "Blackout"
      }
     },
     {
      "name": "Release lights",
      "props": {
       "action": "release"
      },
      "style": {
       "shape": "rounded",
       "bg": "#374151",
       "pressed": "#3b5bdb",
       "label": "Release lights"
      }
     }
    ],
    "press_permission": "dmx.control",
    "confirm": "Tap again to change the lights.",
    "module": "dmx",
    "off_note": ""
   },
   {
    "type": "lighting.cue",
    "name": "Lighting cue",
    "group": "Lighting",
    "kind": "button",
    "w": 2,
    "h": 1,
    "style": {
     "label": "",
     "shape": "rounded",
     "bg": "#2b5fd9",
     "fg": "#ffffff",
     "pressed": "#5b8bff",
     "icon": ""
    },
    "fields": [
     {
      "key": "cue",
      "label": "Cue (from a cue page)",
      "type": "select",
      "options": [],
      "max": 200,
      "default": null
     },
     {
      "key": "_",
      "label": "A press is sent once and never retried. Pressing needs someone signed in who may fire lighting cues.",
      "type": "note",
      "options": [],
      "max": 200,
      "default": null
     }
    ],
    "presets": [],
    "press_permission": "lighting.control",
    "confirm": "",
    "module": "lighting",
    "off_note": ""
   },
   {
    "type": "ndi.summary",
    "name": "NDI sources",
    "group": "NDI",
    "kind": "lines",
    "w": 3,
    "h": 2,
    "style": {
     "label": "NDI",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": "cam"
    },
    "fields": [
     {
      "key": "_",
      "label": "How many NDI sources are online.",
      "type": "note",
      "options": [],
      "max": 200,
      "default": null
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "ndi",
    "off_note": ""
   },
   {
    "type": "ndi.sources",
    "name": "NDI source list",
    "group": "NDI",
    "kind": "list",
    "w": 4,
    "h": 3,
    "style": {
     "label": "NDI sources",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": "cam"
    },
    "fields": [
     {
      "key": "_",
      "label": "Every NDI source found: its name, size and rate. Offline ones are marked.",
      "type": "note",
      "options": [],
      "max": 200,
      "default": null
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "ndi",
    "off_note": ""
   },
   {
    "type": "ndi.source",
    "name": "NDI source",
    "group": "NDI",
    "kind": "lines",
    "w": 3,
    "h": 2,
    "style": {
     "label": "",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": "cam"
    },
    "fields": [
     {
      "key": "source",
      "label": "Source",
      "type": "select",
      "options": [],
      "max": 200,
      "default": ""
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "ndi",
    "off_note": ""
   },
   {
    "type": "ndi.view",
    "name": "NDI picture",
    "group": "NDI",
    "kind": "frame",
    "w": 4,
    "h": 3,
    "style": {
     "label": "",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": "cam"
    },
    "fields": [
     {
      "key": "source",
      "label": "Source",
      "type": "select",
      "options": [],
      "max": 200,
      "default": ""
     },
     {
      "key": "_",
      "label": "Plays the source live. Only people signed in on this network see it (a public board shows nothing). A red or green borde",
      "type": "note",
      "options": [],
      "max": 200,
      "default": null
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "ndi",
    "off_note": ""
   },
   {
    "type": "reaper.record",
    "name": "Record",
    "group": "REAPER",
    "kind": "button",
    "w": 2,
    "h": 1,
    "style": {
     "label": "Record",
     "shape": "rounded",
     "bg": "#3a1214",
     "fg": "#ffffff",
     "pressed": "#d1242f",
     "icon": ""
    },
    "fields": [
     {
      "key": "_",
      "label": "Starts recording on every REAPER computer that answers; lit while recording. A computer already recording is left alone.",
      "type": "note",
      "options": [],
      "max": 200,
      "default": null
     }
    ],
    "presets": [],
    "press_permission": "reaper.control",
    "confirm": "",
    "module": "reaper",
    "off_note": ""
   },
   {
    "type": "reaper.stop",
    "name": "Stop recording",
    "group": "REAPER",
    "kind": "button",
    "w": 2,
    "h": 1,
    "style": {
     "label": "Stop",
     "shape": "rounded",
     "bg": "#22252b",
     "fg": "#ffffff",
     "pressed": "#5b6070",
     "icon": ""
    },
    "fields": [],
    "presets": [],
    "press_permission": "reaper.control",
    "confirm": "",
    "module": "reaper",
    "off_note": ""
   },
   {
    "type": "reaper.marker",
    "name": "Marker",
    "group": "REAPER",
    "kind": "button",
    "w": 2,
    "h": 1,
    "style": {
     "label": "Marker",
     "shape": "rounded",
     "bg": "#1d2a3a",
     "fg": "#ffffff",
     "pressed": "#2f81f7",
     "icon": ""
    },
    "fields": [
     {
      "key": "name",
      "label": "Marker name (blank: unnamed)",
      "type": "text",
      "options": [],
      "max": 200,
      "default": null
     }
    ],
    "presets": [
     {
      "name": "Sermon",
      "props": {
       "name": "Sermon"
      },
      "style": {
       "bg": "#1d2a3a",
       "fg": "#ffffff",
       "pressed": "#2f81f7",
       "shape": "rounded",
       "icon": "",
       "label": "Sermon"
      }
     },
     {
      "name": "Offering",
      "props": {
       "name": "Offering"
      },
      "style": {
       "bg": "#1d2a3a",
       "fg": "#ffffff",
       "pressed": "#2f81f7",
       "shape": "rounded",
       "icon": "",
       "label": "Offering"
      }
     }
    ],
    "press_permission": "reaper.control",
    "confirm": "",
    "module": "reaper",
    "off_note": ""
   },
   {
    "type": "reaper.action",
    "name": "REAPER action",
    "group": "REAPER",
    "kind": "button",
    "w": 2,
    "h": 1,
    "style": {
     "label": "Action",
     "shape": "rounded",
     "bg": "#22252b",
     "fg": "#ffffff",
     "pressed": "#5b6070",
     "icon": ""
    },
    "fields": [
     {
      "key": "action",
      "label": "Action number (REAPER: Actions list, Command ID)",
      "type": "text",
      "options": [],
      "max": 200,
      "default": null
     }
    ],
    "presets": [],
    "press_permission": "reaper.control",
    "confirm": "",
    "module": "reaper",
    "off_note": ""
   },
   {
    "type": "reaper.status",
    "name": "Recording status",
    "group": "REAPER",
    "kind": "lines",
    "w": 3,
    "h": 2,
    "style": {
     "label": "REAPER",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": ""
    },
    "fields": [],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "reaper",
    "off_note": ""
   },
   {
    "type": "reaper.meters",
    "name": "Armed track meters",
    "group": "REAPER",
    "kind": "lines",
    "w": 3,
    "h": 3,
    "style": {
     "label": "Tracks",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": ""
    },
    "fields": [],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "reaper",
    "off_note": ""
   },
   {
    "type": "signage.takeovers",
    "name": "Signage takeovers",
    "group": "Signage",
    "kind": "list",
    "w": 4,
    "h": 2,
    "style": {
     "label": "Signage",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": "play"
    },
    "fields": [
     {
      "key": "_",
      "label": "Which signage screens or groups are showing an alert push, a pushed picture or video, or a live view instead of their pl",
      "type": "note",
      "options": [],
      "max": 200,
      "default": null
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "signage",
    "off_note": ""
   },
   {
    "type": "signage.return",
    "name": "Return signage to playlist",
    "group": "Signage",
    "kind": "button",
    "w": 3,
    "h": 1,
    "style": {
     "label": "Return to playlist",
     "shape": "rounded",
     "bg": "#1e3a8a",
     "fg": "#fafafa",
     "pressed": "#3b5bdb",
     "icon": "arrow"
    },
    "fields": [
     {
      "key": "_",
      "label": "Ends every takeover. Lit while something is taken over.",
      "type": "note",
      "options": [],
      "max": 200,
      "default": null
     }
    ],
    "presets": [],
    "press_permission": "signage.manage",
    "confirm": "",
    "module": "signage",
    "off_note": ""
   },
   {
    "type": "talkback.heard",
    "name": "Keyword heard",
    "group": "Talkback",
    "kind": "lines",
    "w": 3,
    "h": 2,
    "style": {
     "label": "Heard",
     "shape": "rounded",
     "bg": "#18181b",
     "fg": "#fafafa",
     "pressed": "#3f3f46",
     "icon": ""
    },
    "fields": [
     {
      "key": "alert",
      "label": "Keyword alert (only shared ones are listed)",
      "type": "select",
      "options": [],
      "max": 200,
      "default": null,
      "open": true
     }
    ],
    "presets": [],
    "press_permission": "",
    "confirm": "",
    "module": "talkback",
    "off_note": ""
   }
  ],
  "templates": [
   {
    "id": "lobby",
    "name": "Lobby welcome",
    "about": "Welcome, clock, countdown, captions, livestream",
    "ratio": "16:9",
    "items": [
     {
      "type": "text",
      "x": 0,
      "y": 0,
      "w": 8,
      "h": 2,
      "props": {
       "text": "Welcome"
      },
      "style": {
       "label": "",
       "shape": "rounded",
       "bg": "#18181b",
       "fg": "#fafafa",
       "pressed": "#3f3f46",
       "icon": ""
      }
     },
     {
      "type": "clock",
      "x": 8,
      "y": 0,
      "w": 4,
      "h": 2,
      "props": {
       "h24": false
      },
      "style": {
       "label": "",
       "shape": "rounded",
       "bg": "#18181b",
       "fg": "#fafafa",
       "pressed": "#3f3f46",
       "icon": "clock"
      }
     },
     {
      "type": "stream",
      "x": 8,
      "y": 2,
      "w": 4,
      "h": 2,
      "props": {},
      "style": {
       "label": "",
       "shape": "rounded",
       "bg": "#18181b",
       "fg": "#fafafa",
       "pressed": "#3f3f46",
       "icon": "cam"
      }
     },
     {
      "type": "captions",
      "x": 0,
      "y": 2,
      "w": 8,
      "h": 6,
      "props": {
       "lang": "SOURCE",
       "lines": "3"
      },
      "style": {
       "label": "",
       "shape": "rounded",
       "bg": "#18181b",
       "fg": "#fafafa",
       "pressed": "#3f3f46",
       "icon": "cc"
      }
     },
     {
      "type": "countdown",
      "x": 8,
      "y": 4,
      "w": 4,
      "h": 4,
      "props": {
       "at": "10:30"
      },
      "style": {
       "label": "Starts in",
       "shape": "rounded",
       "bg": "#18181b",
       "fg": "#fafafa",
       "pressed": "#3f3f46",
       "icon": "clock"
      }
     }
    ]
   },
   {
    "id": "stage",
    "name": "Stage confidence",
    "about": "Clock, time left, captions",
    "ratio": "16:9",
    "items": [
     {
      "type": "clock",
      "x": 0,
      "y": 0,
      "w": 6,
      "h": 2,
      "props": {
       "h24": false
      },
      "style": {
       "label": "",
       "shape": "rounded",
       "bg": "#18181b",
       "fg": "#fafafa",
       "pressed": "#3f3f46",
       "icon": "clock"
      }
     },
     {
      "type": "countdown",
      "x": 6,
      "y": 0,
      "w": 6,
      "h": 2,
      "props": {
       "at": "10:30"
      },
      "style": {
       "label": "Time left",
       "shape": "rounded",
       "bg": "#18181b",
       "fg": "#fafafa",
       "pressed": "#3f3f46",
       "icon": "clock"
      }
     },
     {
      "type": "captions",
      "x": 0,
      "y": 2,
      "w": 12,
      "h": 6,
      "props": {
       "lang": "SOURCE",
       "lines": "4"
      },
      "style": {
       "label": "",
       "shape": "rounded",
       "bg": "#18181b",
       "fg": "#fafafa",
       "pressed": "#3f3f46",
       "icon": "cc"
      }
     }
    ]
   },
   {
    "id": "captions",
    "name": "Captions only",
    "about": "Full-screen, one language",
    "ratio": "16:9",
    "items": [
     {
      "type": "captions",
      "x": 0,
      "y": 0,
      "w": 12,
      "h": 8,
      "props": {
       "lang": "SOURCE",
       "lines": "4"
      },
      "style": {
       "label": "",
       "shape": "rounded",
       "bg": "#18181b",
       "fg": "#fafafa",
       "pressed": "#3f3f46",
       "icon": "cc"
      }
     }
    ]
   },
   {
    "id": "buttons",
    "name": "Button panel",
    "about": "Cues and links, tablet",
    "ratio": "4:3",
    "items": [
     {
      "type": "audio_mixers.mute",
      "x": 0,
      "y": 0,
      "w": 2,
      "h": 2,
      "props": {
       "desk": "",
       "strip": "in1"
      },
      "style": {
       "label": "Mute",
       "shape": "rounded",
       "bg": "#22252b",
       "fg": "#ffffff",
       "pressed": "#dc2626",
       "icon": "mic"
      }
     },
     {
      "type": "audio_mixers.scene",
      "x": 2,
      "y": 0,
      "w": 2,
      "h": 2,
      "props": {
       "desk": "",
       "scene": "1"
      },
      "style": {
       "label": "Scene",
       "shape": "rounded",
       "bg": "#1d2a3a",
       "fg": "#ffffff",
       "pressed": "#2f81f7",
       "icon": "play"
      }
     },
     {
      "type": "cameras.preset",
      "x": 4,
      "y": 0,
      "w": 2,
      "h": 2,
      "props": {
       "shot": ""
      },
      "style": {
       "label": "Preset",
       "shape": "rounded",
       "bg": "#1d2a3a",
       "fg": "#ffffff",
       "pressed": "#2f81f7",
       "icon": "cam"
      }
     },
     {
      "type": "dmx.button",
      "x": 6,
      "y": 0,
      "w": 2,
      "h": 2,
      "props": {
       "action": "house"
      },
      "style": {
       "label": "House lights",
       "shape": "rounded",
       "bg": "#92400e",
       "fg": "#fafafa",
       "pressed": "#3b5bdb",
       "icon": ""
      }
     },
     {
      "type": "clock",
      "x": 0,
      "y": 4,
      "w": 8,
      "h": 2,
      "props": {
       "h24": false
      },
      "style": {
       "label": "",
       "shape": "rounded",
       "bg": "#18181b",
       "fg": "#fafafa",
       "pressed": "#3f3f46",
       "icon": "clock"
      }
     }
    ]
   },
   {
    "id": "sound",
    "name": "Sound check",
    "about": "Level, spectrum, clock",
    "ratio": "16:9",
    "items": [
     {
      "type": "spl",
      "x": 0,
      "y": 0,
      "w": 6,
      "h": 4,
      "props": {
       "weighting": "A",
       "response": "slow",
       "source": ""
      },
      "style": {
       "label": "",
       "shape": "rounded",
       "bg": "#18181b",
       "fg": "#fafafa",
       "pressed": "#3f3f46",
       "icon": "mic"
      }
     },
     {
      "type": "clock",
      "x": 6,
      "y": 0,
      "w": 6,
      "h": 4,
      "props": {
       "h24": false
      },
      "style": {
       "label": "",
       "shape": "rounded",
       "bg": "#18181b",
       "fg": "#fafafa",
       "pressed": "#3f3f46",
       "icon": "clock"
      }
     },
     {
      "type": "rta",
      "x": 0,
      "y": 4,
      "w": 12,
      "h": 4,
      "props": {
       "view": "bars",
       "source": ""
      },
      "style": {
       "label": "",
       "shape": "rounded",
       "bg": "#18181b",
       "fg": "#fafafa",
       "pressed": "#3f3f46",
       "icon": "mic"
      }
     }
    ]
   },
   {
    "id": "blank",
    "name": "Blank",
    "about": "Empty grid",
    "ratio": "16:9",
    "items": []
   }
  ],
  "days": {
   "all": "Every day",
   "weekdays": "Weekdays",
   "weekends": "Weekends",
   "mon": "Monday",
   "tue": "Tuesday",
   "wed": "Wednesday",
   "thu": "Thursday",
   "fri": "Friday",
   "sat": "Saturday",
   "sun": "Sunday"
  },
  "matches": {
   "presentation": "Presentation",
   "group": "Slide group",
   "label": "Slide label"
  },
  "max_pages": 12,
  "schedules": [],
  "swatches": [
   "#18181b",
   "#1e3a8a",
   "#14532d",
   "#7f1d1d",
   "#713f12",
   "#3f3f46"
  ],
  "live": {},
  "follow": {
   "propresenter": {
    "name": "ProPresenter",
    "connected": false,
    "now": {
     "presentation": "",
     "group": "",
     "label": ""
    },
    "suggest": {
     "presentation": [],
     "group": [],
     "label": []
    }
   }
  },
  "now": 1797737084.559838
 },
 "/api/admin/automation": {
  "rules": [],
  "rehearsal": true,
  "demo": true,
  "triggers": [
   {
    "kind": "air.off",
    "label": "Every stream is off air",
    "values": []
   },
   {
    "kind": "air.on",
    "label": "A stream goes on air",
    "values": []
   },
   {
    "kind": "alert.cleared",
    "label": "An alert ends",
    "values": []
   },
   {
    "kind": "alert.raised",
    "label": "An alert is raised",
    "values": []
   },
   {
    "kind": "captions.started",
    "label": "Captions start",
    "values": []
   },
   {
    "kind": "captions.stopped",
    "label": "Captions stop",
    "values": []
   },
   {
    "kind": "plan.item",
    "label": "Planning Center LIVE moves to an item",
    "values": []
   },
   {
    "kind": "plan.section",
    "label": "Planning Center LIVE enters a section",
    "values": []
   },
   {
    "kind": "presentation.up",
    "label": "A ProPresenter presentation comes up",
    "values": []
   },
   {
    "kind": "schedule.closed",
    "label": "A schedule closes",
    "values": []
   },
   {
    "kind": "schedule.opened",
    "label": "A schedule opens",
    "values": []
   },
   {
    "kind": "slide.tag",
    "label": "A slide tagged [relay:auto=Name] comes up",
    "values": []
   }
  ],
  "actions": [
   {
    "id": "alerts.cancel",
    "label": "Cancel an alert",
    "takes": "Alert button id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "alerts.clear_messages",
    "label": "Clear stage messages",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "alerts.message",
    "label": "Show a saved stage message",
    "takes": "Saved message",
    "choices": [],
    "allowed": true
   },
   {
    "id": "alerts.raise",
    "label": "Raise an alert",
    "takes": "Alert button",
    "choices": [],
    "allowed": true
   },
   {
    "id": "alerts.send_text",
    "label": "Send a stage message",
    "takes": "The message",
    "choices": [],
    "allowed": true
   },
   {
    "id": "audio_mixers.scene",
    "label": "Recall a mixer scene",
    "takes": "Scene number, or Desk=number",
    "choices": [],
    "allowed": true
   },
   {
    "id": "blackmagic.hyperdeck_play",
    "label": "HyperDeck: play",
    "takes": "The HyperDeck recorder",
    "choices": [],
    "allowed": true
   },
   {
    "id": "blackmagic.hyperdeck_record",
    "label": "HyperDeck: record",
    "takes": "The HyperDeck recorder",
    "choices": [],
    "allowed": true
   },
   {
    "id": "blackmagic.hyperdeck_stop",
    "label": "HyperDeck: stop",
    "takes": "The HyperDeck recorder",
    "choices": [],
    "allowed": true
   },
   {
    "id": "blackmagic.macro",
    "label": "Run an ATEM macro",
    "takes": "Macro number, or Switcher=number",
    "choices": [],
    "allowed": true
   },
   {
    "id": "boards.reload",
    "label": "Reload a board's screens",
    "takes": "Board id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "button_surface.press",
    "label": "Press a surface button",
    "takes": "The button's id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "cameras.preset",
    "label": "Move a camera to a preset",
    "takes": "Camera / preset",
    "choices": [],
    "allowed": true
   },
   {
    "id": "cameras.stop",
    "label": "Stop a camera moving",
    "takes": "The camera",
    "choices": [],
    "allowed": true
   },
   {
    "id": "captions.font_size",
    "label": "Set the caption text size",
    "takes": "Text size in pixels",
    "choices": [],
    "allowed": true
   },
   {
    "id": "captions.history_lines",
    "label": "Set how many caption lines stay",
    "takes": "Number of lines",
    "choices": [],
    "allowed": true
   },
   {
    "id": "captions.source_language",
    "label": "Set the spoken language",
    "takes": "Language code, like en",
    "choices": [],
    "allowed": true
   },
   {
    "id": "captions.speaking_indicator",
    "label": "Set the speaking indicator",
    "takes": "Whether it is shown",
    "choices": [
     "on",
     "off"
    ],
    "allowed": true
   },
   {
    "id": "captions.start",
    "label": "Start captions",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "captions.stop",
    "label": "Stop captions",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "captions.translation",
    "label": "Turn caption translation on or off",
    "takes": "Whether captions are streamed",
    "choices": [
     "on",
     "off"
    ],
    "allowed": true
   },
   {
    "id": "dante.preset",
    "label": "Apply a Dante preset",
    "takes": "The preset's id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "dante.undo",
    "label": "Undo the last Dante change",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "intercom.mute_all",
    "label": "Mute or unmute everyone",
    "takes": "Muted (true) or not (false)",
    "choices": [
     "on",
     "off"
    ],
    "allowed": true
   },
   {
    "id": "intercom.release_all",
    "label": "Release every talk button",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "lighting.cue",
    "label": "Fire a lighting cue",
    "takes": "Cue name",
    "choices": [],
    "allowed": true
   },
   {
    "id": "lighting.press",
    "label": "Press a lighting cue",
    "takes": "The cue",
    "choices": [],
    "allowed": true
   },
   {
    "id": "lighting.release",
    "label": "Release a lighting cue",
    "takes": "The cue",
    "choices": [],
    "allowed": true
   },
   {
    "id": "ndi.salvo",
    "label": "Take an NDI salvo",
    "takes": "The salvo's id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "obs.scene",
    "label": "Switch OBS to a scene",
    "takes": "Scene name",
    "choices": [],
    "allowed": true
   },
   {
    "id": "obs.take",
    "label": "Take the preview to program",
    "takes": "The OBS computer",
    "choices": [],
    "allowed": true
   },
   {
    "id": "panels.captions",
    "label": "Show captions on the panels",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "panels.language",
    "label": "Change the panels' language",
    "takes": "Language",
    "choices": [],
    "allowed": true
   },
   {
    "id": "panels.lyrics",
    "label": "Show lyrics on the panels",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "panels.reboot",
    "label": "Restart a caption panel",
    "takes": "Panel id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "parent_paging.clear",
    "label": "Clear a parent page",
    "takes": "The parent page's number",
    "choices": [],
    "allowed": true
   },
   {
    "id": "parent_paging.clear_all",
    "label": "Clear every parent page",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "parent_paging.show",
    "label": "Show a parent page",
    "takes": "The parent page's number",
    "choices": [],
    "allowed": true
   },
   {
    "id": "planning_center.live_next",
    "label": "Services LIVE: next item",
    "takes": "The service type's id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "planning_center.live_previous",
    "label": "Services LIVE: previous item",
    "takes": "The service type's id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "planning_center.live_release",
    "label": "Services LIVE: release control",
    "takes": "The service type's id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "planning_center.live_take_control",
    "label": "Services LIVE: take control",
    "takes": "The service type's id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.clear",
    "label": "Clear a layer",
    "takes": "The layer to clear",
    "choices": [
     "slide",
     "media",
     "props",
     "messages",
     "audio",
     "video_input",
     "announcements"
    ],
    "allowed": true
   },
   {
    "id": "propresenter.lobby_resume",
    "label": "Resume the lobby loop",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.lobby_start",
    "label": "Start the lobby loop",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.lobby_stop",
    "label": "Stop the lobby loop",
    "takes": "Also clear the announcement from the screens",
    "choices": [
     "on",
     "off"
    ],
    "allowed": true
   },
   {
    "id": "propresenter.look",
    "label": "Change the look",
    "takes": "The look's id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.macro",
    "label": "Run a macro",
    "takes": "The macro's id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.message_clear",
    "label": "Clear a message",
    "takes": "The message's id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.next_item",
    "label": "Next playlist item",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.next_presentation",
    "label": "Next presentation",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.next_slide",
    "label": "Next slide",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.previous_item",
    "label": "Previous playlist item",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.previous_slide",
    "label": "Previous slide",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.prop_clear",
    "label": "Clear a prop",
    "takes": "The prop's id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.prop_show",
    "label": "Show a prop",
    "takes": "The prop's id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.seek",
    "label": "Jump in the video",
    "takes": "Seconds from the start",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.stage_message",
    "label": "Send a stage message",
    "takes": "The message",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.stage_message_clear",
    "label": "Clear the stage message",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.timer_reset",
    "label": "Reset a timer",
    "takes": "The timer's id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.timer_start",
    "label": "Start a timer",
    "takes": "The timer's id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.timer_stop",
    "label": "Stop a timer",
    "takes": "The timer's id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "propresenter.video_input",
    "label": "Show a video input",
    "takes": "The video input's id",
    "choices": [],
    "allowed": true
   },
   {
    "id": "reaper.command",
    "label": "Tell REAPER",
    "takes": "record, stop, marker=Name or action=40157",
    "choices": [
     "record",
     "stop",
     "marker"
    ],
    "allowed": true
   },
   {
    "id": "reaper.pause",
    "label": "Pause",
    "takes": "The REAPER computer; leave out for every one",
    "choices": [],
    "allowed": true
   },
   {
    "id": "reaper.play",
    "label": "Play",
    "takes": "The REAPER computer; leave out for every one",
    "choices": [],
    "allowed": true
   },
   {
    "id": "reaper.project_open",
    "label": "Open a service project",
    "takes": "When the service starts, as Unix seconds",
    "choices": [],
    "allowed": true
   },
   {
    "id": "reaper.record",
    "label": "Start recording",
    "takes": "The REAPER computer; leave out for every one",
    "choices": [],
    "allowed": true
   },
   {
    "id": "reaper.stop",
    "label": "Stop recording",
    "takes": "The REAPER computer; leave out for every one",
    "choices": [],
    "allowed": true
   },
   {
    "id": "rf_monitor.preflight",
    "label": "Pre-service RF check",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "routes.take_preset",
    "label": "Take a route preset",
    "takes": "Route preset number",
    "choices": [],
    "allowed": true
   },
   {
    "id": "screens.flash",
    "label": "Flash a screen",
    "takes": "Screen number",
    "choices": [],
    "allowed": true
   },
   {
    "id": "screens.flash_place",
    "label": "Flash a place's screens",
    "takes": "Place number",
    "choices": [],
    "allowed": true
   },
   {
    "id": "signage.takeover_clear_all",
    "label": "End every takeover",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "song_key.send",
    "label": "Send a song key",
    "takes": "The key, such as G, Bb or F#m; leave out to send the last one",
    "choices": [],
    "allowed": true
   },
   {
    "id": "talkback.lane_restart",
    "label": "Restart a talkback lane",
    "takes": "The talkback lane",
    "choices": [],
    "allowed": true
   },
   {
    "id": "talkback.lane_start",
    "label": "Start a talkback lane",
    "takes": "The talkback lane",
    "choices": [],
    "allowed": true
   },
   {
    "id": "talkback.lane_stop",
    "label": "Stop a talkback lane",
    "takes": "The talkback lane",
    "choices": [],
    "allowed": true
   },
   {
    "id": "talkback.restart",
    "label": "Restart talkback",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "talkback.start",
    "label": "Start talkback",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "talkback.stop",
    "label": "Stop talkback",
    "takes": "",
    "choices": [],
    "allowed": true
   },
   {
    "id": "youtube.send_link",
    "label": "Publish a video link",
    "takes": "The link's id",
    "choices": [],
    "allowed": true
   }
  ],
  "log": []
 },
 "/api/admin/song-key": {
  "settings": {
   "service_type": "",
   "planning_center": true,
   "propresenter": true,
   "osc_host": "",
   "osc_port": 9000,
   "midi_port": "",
   "rtp_host": "",
   "rtp_port": 5004,
   "channel": 1,
   "cc": null
  },
  "running": true,
  "last": null,
  "unread": "",
  "midi": "off",
  "rtp": "off",
  "osc_problem": "",
  "midi_ports": []
 },
 "/api/admin/ai": {
  "tasks": [
   {
    "id": "translation",
    "label": "Translation",
    "kind": "language",
    "note": "Each finished caption line, into every language that is on.",
    "provider": "vercel",
    "model": "openai/gpt-6-luna",
    "openai_model": "gpt-6-luna",
    "running_provider": "vercel",
    "running_model": "openai/gpt-6-luna",
    "has_key": false,
    "warning": null
   },
   {
    "id": "command_center",
    "label": "Command Center chat",
    "kind": "language",
    "note": "The Command Center chat that drives Relay.",
    "provider": "vercel",
    "model": "anthropic/claude-sonnet-5.5",
    "openai_model": "gpt-6-luna",
    "running_provider": "vercel",
    "running_model": "anthropic/claude-sonnet-5.5",
    "has_key": false,
    "warning": null
   },
   {
    "id": "summaries",
    "label": "Summaries and notes",
    "kind": "language",
    "note": "The post-service pack's summary and notes (#143). Not built yet: saved for when it is.",
    "provider": "vercel",
    "model": "openai/gpt-6-luna",
    "openai_model": "gpt-6-luna",
    "running_provider": "vercel",
    "running_model": "openai/gpt-6-luna",
    "has_key": false,
    "warning": null
   },
   {
    "id": "speech",
    "label": "Spoken translation",
    "kind": "speech",
    "note": "Text to speech per language (#256). Not built yet: saved for when it is.",
    "provider": "vercel",
    "model": "openai/tts-1",
    "openai_model": "tts-1",
    "running_provider": "vercel",
    "running_model": "openai/tts-1",
    "has_key": false,
    "warning": null
   }
  ],
  "transcription": {
   "backend": "scribe",
   "scribe_model": "elevenlabs/scribe-v2-realtime",
   "openai_model": "gpt-live-transcribe",
   "running": "scribe",
   "warning": null,
   "offline": {
    "supported": true,
    "models": [
     {
      "id": "parakeet-redux",
      "label": "Parakeet Redux (mid-size computer)",
      "size": 213319296,
      "installed": false
     },
     {
      "id": "parakeet-tdt-ctc-110m",
      "label": "Parakeet TDT-CTC 110M (low-powered computer, English)",
      "size": 177796224,
      "installed": false
     }
    ],
    "speakers": false,
    "speakers_size": 108674112,
    "downloading": null,
    "downloaded": 0,
    "error": null
   },
   "offline_model": "parakeet-redux",
   "offline_fallback": false,
   "offline_after_s": 10.0,
   "backends": [
    {
     "id": "scribe",
     "label": "ElevenLabs Scribe v2 Realtime (Vercel)",
     "available": false,
     "price_per_hour": 0.39
    },
    {
     "id": "openai",
     "label": "OpenAI",
     "available": false,
     "price_per_hour": null
    },
    {
     "id": "elevenlabs",
     "label": "ElevenLabs Scribe v3 Live (speaker labels)",
     "available": false,
     "price_per_hour": 0.22
    },
    {
     "id": "offline",
     "label": "Offline (runs on this computer)",
     "available": true,
     "price_per_hour": null
    }
   ]
  },
  "keys": {
   "vercel": false,
   "openai": false,
   "elevenlabs": false
  }
 },
 "/api/admin/ai/models": {
  "models": [],
  "error": "Vercel's model list could not be read, so only the saved models are offered."
 },
 "/api/admin/network/racks": {
  "racks": [],
  "gear": [
   {
    "id": "relay",
    "name": "This Relay computer",
    "kind": "relay",
    "units": 1,
    "ports": []
   }
  ],
  "cables": [],
  "library": [
   {
    "kind": "Cable Manager",
    "units": 1,
    "ports": 0
   },
   {
    "kind": "Firewall",
    "units": 1,
    "ports": 8
   },
   {
    "kind": "Gateway",
    "units": 1,
    "ports": 8
   },
   {
    "kind": "Miscellaneous",
    "units": 1,
    "ports": 0
   },
   {
    "kind": "Patch Panel",
    "units": 1,
    "ports": 24
   },
   {
    "kind": "Rack Tray",
    "units": 2,
    "ports": 0
   },
   {
    "kind": "Router",
    "units": 1,
    "ports": 8
   },
   {
    "kind": "Server",
    "units": 2,
    "ports": 4
   },
   {
    "kind": "Switch",
    "units": 1,
    "ports": 24
   },
   {
    "kind": "UPS",
    "units": 2,
    "ports": 1
   }
  ],
  "heights": [
   12,
   24,
   42,
   48
  ],
  "places": [],
  "max_units": 10
 },
 "/api/admin/network": {
  "ports": [
   {
    "id": "port:relay:1",
    "name": "en4",
    "friendly_name": "en4",
    "mac": "02:00:00:00:00:00",
    "ipv4": [],
    "default_route": false,
    "up": true,
    "speed_mbps": null,
    "kind": "ethernet",
    "virtual": false,
    "vpn": false,
    "loopback": false,
    "link_local_only": false,
    "index": null,
    "present": true,
    "known": true,
    "note": "",
    "relay_name": "",
    "classes": [],
    "key": "mac:02:00:00:00:00:00/en4"
   },
   {
    "id": "port:relay:2",
    "name": "en5",
    "friendly_name": "en5",
    "mac": "02:00:00:00:00:00",
    "ipv4": [],
    "default_route": false,
    "up": true,
    "speed_mbps": null,
    "kind": "ethernet",
    "virtual": false,
    "vpn": false,
    "loopback": false,
    "link_local_only": false,
    "index": null,
    "present": true,
    "known": true,
    "note": "",
    "relay_name": "",
    "classes": [],
    "key": "mac:02:00:00:00:00:00/en5"
   },
   {
    "id": "port:relay:3",
    "name": "en6",
    "friendly_name": "en6",
    "mac": "02:00:00:00:00:00",
    "ipv4": [],
    "default_route": false,
    "up": true,
    "speed_mbps": null,
    "kind": "ethernet",
    "virtual": false,
    "vpn": false,
    "loopback": false,
    "link_local_only": false,
    "index": null,
    "present": true,
    "known": true,
    "note": "",
    "relay_name": "",
    "classes": [],
    "key": "mac:02:00:00:00:00:00/en6"
   },
   {
    "id": "port:relay:4",
    "name": "en1",
    "friendly_name": "en1",
    "mac": "02:00:00:00:00:00",
    "ipv4": [],
    "default_route": false,
    "up": true,
    "speed_mbps": null,
    "kind": "ethernet",
    "virtual": false,
    "vpn": false,
    "loopback": false,
    "link_local_only": false,
    "index": null,
    "present": true,
    "known": true,
    "note": "",
    "relay_name": "",
    "classes": [],
    "key": "mac:02:00:00:00:00:00/en1"
   },
   {
    "id": "port:relay:5",
    "name": "en2",
    "friendly_name": "en2",
    "mac": "02:00:00:00:00:00",
    "ipv4": [],
    "default_route": false,
    "up": true,
    "speed_mbps": null,
    "kind": "ethernet",
    "virtual": false,
    "vpn": false,
    "loopback": false,
    "link_local_only": false,
    "index": null,
    "present": true,
    "known": true,
    "note": "",
    "relay_name": "",
    "classes": [],
    "key": "mac:02:00:00:00:00:00/en2"
   },
   {
    "id": "port:relay:6",
    "name": "en3",
    "friendly_name": "en3",
    "mac": "02:00:00:00:00:00",
    "ipv4": [],
    "default_route": false,
    "up": true,
    "speed_mbps": null,
    "kind": "ethernet",
    "virtual": false,
    "vpn": false,
    "loopback": false,
    "link_local_only": false,
    "index": null,
    "present": true,
    "known": true,
    "note": "",
    "relay_name": "",
    "classes": [],
    "key": "mac:02:00:00:00:00:00/en3"
   },
   {
    "id": "port:relay:7",
    "name": "en0",
    "friendly_name": "en0",
    "mac": "02:00:00:00:00:00",
    "ipv4": [
     "192.0.2.15/24"
    ],
    "default_route": false,
    "up": true,
    "speed_mbps": null,
    "kind": "ethernet",
    "virtual": false,
    "vpn": false,
    "loopback": false,
    "link_local_only": false,
    "index": null,
    "present": true,
    "known": true,
    "note": "",
    "relay_name": "",
    "classes": [],
    "key": "mac:02:00:00:00:00:00/en0"
   },
   {
    "id": "port:relay:8",
    "name": "nan0",
    "friendly_name": "nan0",
    "mac": "02:00:00:00:00:00",
    "ipv4": [],
    "default_route": false,
    "up": false,
    "speed_mbps": null,
    "kind": "other",
    "virtual": false,
    "vpn": false,
    "loopback": false,
    "link_local_only": false,
    "index": null,
    "present": true,
    "known": true,
    "note": "",
    "relay_name": "",
    "classes": [],
    "key": "mac:02:00:00:00:00:00/nan0"
   },
   {
    "id": "name:utun9",
    "name": "utun9",
    "friendly_name": "utun9",
    "mac": null,
    "ipv4": [
     "192.0.2.16/32"
    ],
    "default_route": false,
    "up": true,
    "speed_mbps": null,
    "kind": "vpn",
    "virtual": true,
    "vpn": true,
    "loopback": false,
    "link_local_only": false,
    "index": null,
    "present": true,
    "known": false,
    "note": "",
    "relay_name": "",
    "classes": [],
    "key": "name:utun9"
   }
  ],
  "classes": [
   {
    "id": "viewers",
    "label": "Caption and translation pages (plain HTTP)",
    "owner": "Relay",
    "module": null,
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": false
   },
   {
    "id": "crew",
    "label": "Operator panel, sign-in and crew pages (HTTPS)",
    "owner": "Relay",
    "module": null,
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": false
   },
   {
    "id": "discovery",
    "label": "Relay's announcement to caption panels (mDNS)",
    "owner": "Relay",
    "module": null,
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": false
   },
   {
    "id": "translation",
    "label": "Translation service (OpenAI, over the internet)",
    "owner": "Relay",
    "module": null,
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": false
   },
   {
    "id": "connections",
    "label": "Serial, Modbus and MQTT connections",
    "owner": "Relay",
    "module": null,
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": false
   },
   {
    "id": "remote_access",
    "label": "Remote access (Relay's cloud and the tunnel, over the internet)",
    "owner": "Remote access",
    "module": "remote_access",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "ndi",
    "label": "NDI discovery (multicast DNS) and video",
    "owner": "NDI",
    "module": "ndi",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": false
   },
   {
    "id": "signage_web",
    "label": "Signage web page checks (over the internet)",
    "owner": "Signage: web pages and YouTube",
    "module": "signage_web",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": false
   },
   {
    "id": "planning_center",
    "label": "Planning Center (over the internet)",
    "owner": "Planning Center",
    "module": "planning_center",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "propresenter",
    "label": "ProPresenter (its network API)",
    "owner": "ProPresenter",
    "module": "propresenter",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "obs",
    "label": "OBS Studio (obs-websocket)",
    "owner": "OBS Studio",
    "module": "obs",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "dante",
    "label": "Dante discovery (multicast DNS), the control-port check (UDP) and the devices' heartbeat (multicast 224.0.0.233, port 8708) and the meter requests to a device's port 8800 (the device then pushes to our UDP port 8751)",
    "owner": "Dante",
    "module": "dante",
    "media": true,
    "exclusive": false,
    "port_id": null,
    "policy": "strict",
    "default_policy": "strict",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "cameras",
    "label": "Network cameras",
    "owner": "Cameras",
    "module": "cameras",
    "media": true,
    "exclusive": false,
    "port_id": null,
    "policy": "strict",
    "default_policy": "strict",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": false
   },
   {
    "id": "reaper",
    "label": "REAPER (OSC)",
    "owner": "REAPER",
    "module": "reaper",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "blackmagic",
    "label": "Blackmagic device control (ATEM over UDP, HyperDeck and Videohub over TCP)",
    "owner": "Blackmagic",
    "module": "blackmagic",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "lighting",
    "label": "Lighting program control (QLC+ web API)",
    "owner": "Lighting cues",
    "module": "lighting",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "unifi",
    "label": "UniFi controller",
    "owner": "UniFi",
    "module": "unifi",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "ups",
    "label": "UPS monitoring (SNMP)",
    "owner": "UPS monitoring",
    "module": "ups",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "network_discovery",
    "label": "Network discovery (SNMP)",
    "owner": "Network discovery",
    "module": "network_discovery",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": false
   },
   {
    "id": "youtube",
    "label": "YouTube (Google sign-in, live status and scheduling)",
    "owner": "YouTube",
    "module": "youtube",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "audio_mixers",
    "label": "Audio mixers (MIDI, OSC, RCP)",
    "owner": "Audio Mixers",
    "module": "audio_mixers",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "wireless_mics",
    "label": "Wireless mic receivers (TCP)",
    "owner": "Wireless mics",
    "module": "wireless_mics",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "rf_monitor",
    "label": "RF monitor (a remote SDR over rtl_tcp)",
    "owner": "RF monitor",
    "module": "rf_monitor",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "tally_arbiter",
    "label": "Tally Arbiter (WebSocket)",
    "owner": "Tally Arbiter",
    "module": "tally_arbiter",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "crew.push",
    "label": "Crew notifications (web push, over the internet)",
    "owner": "Crew app",
    "module": "crew",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": false
   },
   {
    "id": "intercom",
    "label": "Intercom audio (LiveKit media)",
    "owner": "Intercom",
    "module": "intercom",
    "media": true,
    "exclusive": false,
    "port_id": null,
    "policy": "strict",
    "default_policy": "strict",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": false
   },
   {
    "id": "intercom_remote",
    "label": "Remote intercom (audio to Cloudflare, over the internet)",
    "owner": "Intercom remote",
    "module": "intercom_remote",
    "media": true,
    "exclusive": false,
    "port_id": null,
    "policy": "strict",
    "default_policy": "strict",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "alert_events",
    "label": "Alert webhooks and OSC messages",
    "owner": "Alert events out",
    "module": "alert_events",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "button_surface",
    "label": "Companion and webhook button presses",
    "owner": "Panel buttons",
    "module": "button_surface",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": false
   },
   {
    "id": "open_sound_meter",
    "label": "Open Sound Meter (UDP)",
    "owner": "Open Sound Meter",
    "module": "open_sound_meter",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "song_key",
    "label": "Song key out (OSC and rtpMIDI)",
    "owner": "Song key out",
    "module": "song_key",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": false
   },
   {
    "id": "prodmesh_rta",
    "label": "ProdMesh RTA (WebSocket)",
    "owner": "ProdMesh RTA",
    "module": "prodmesh_rta",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "dmx",
    "label": "Lighting network (Art-Net and sACN)",
    "owner": "Art-Net and sACN",
    "module": "dmx",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": true
   },
   {
    "id": "mcp",
    "label": "Command Center (the AI model)",
    "owner": "Command Center",
    "module": "mcp",
    "media": false,
    "exclusive": false,
    "port_id": null,
    "policy": "fallback",
    "default_policy": "fallback",
    "status": "default",
    "detail": "Uses the system's default network.",
    "address": "192.0.2.15",
    "has_module_test": false
   }
  ],
  "warnings": [
   "en4 is connected but has no address.",
   "en5 is connected but has no address.",
   "en6 is connected but has no address.",
   "en1 is connected but has no address.",
   "en2 is connected but has no address.",
   "en3 is connected but has no address."
  ],
  "notices": [],
  "policies": [
   "strict",
   "fallback"
  ],
  "browsing_from": "127.0.0.1"
 },
 "/api/admin/lighting": {
  "programs": [],
  "pages": [],
  "backends": [
   {
    "id": "lightkey",
    "label": "Lightkey (OSC, macOS)",
    "about": "Lightkey on a Mac, with OSC input on.",
    "fields": [
     "host",
     "port",
     "fade"
    ],
    "default_port": 21600
   },
   {
    "id": "qlcplus",
    "label": "QLC+ (web API)",
    "about": "QLC+ started with -w, on any computer.",
    "fields": [
     "host",
     "port",
     "functions"
    ],
    "default_port": 9999
   },
   {
    "id": "thelightingcontroller",
    "label": "ShowXpress / TheLightingController (Live API)",
    "about": "The Live API on, with its password if one is set.",
    "fields": [
     "host",
     "port",
     "password"
    ],
    "default_port": 7348
   },
   {
    "id": "vista",
    "label": "Chroma-Q Vista (OSC)",
    "about": "Vista with OSC on.",
    "fields": [
     "host",
     "port",
     "console"
    ],
    "default_port": 8000
   }
  ],
  "active": false,
  "can_list": false,
  "can_report_state": false,
  "can_set_level": false,
  "cues": [],
  "state": {},
  "levels": {},
  "error": ""
 },
 "/api/admin/propresenter/helpers": {
  "helpers": []
 },
 "/api/admin/propresenter/link": {
  "settings": {
   "follow": false,
   "drive": false,
   "dwell_s": 10.0,
   "allow_back": false,
   "service_type": "",
   "threshold": 0.8,
   "mapping": [],
   "owned": {}
  },
  "service_types": [],
  "service_type": null,
  "plan": null,
  "pc_connected": false,
  "pp_connected": false,
  "view_only": false,
  "rows": [],
  "counts": {},
  "synced_playlist": "",
  "loaded": {
   "at": null,
   "presentations": 0,
   "playlists": 0,
   "error": ""
  },
  "follow": null,
  "drive": {
   "code": "off",
   "text": "ProPresenter does not move Planning Center. This is off.",
   "log": [],
   "dwell_s": 10.0
  },
  "playlist_name": ""
 },
 "/api/admin/mcp/approvals": {
  "approvals": []
 },
 "/api/admin/users": {
  "users": [
   {
    "id": 1,
    "username": "owner",
    "name": "Owner",
    "role": "owner",
    "disabled": false,
    "must_change_password": false,
    "pin_set": false,
    "last_login": "2026-12-20T03:24:42Z",
    "created": "2026-12-20T03:24:42Z"
   }
  ],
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
 },
 "/api/admin/trusted-devices": {
  "devices": [],
  "this": null
 },
 "/api/admin/tokens": {
  "tokens": []
 },
 "/api/admin/phones": {
  "phones": []
 },
 "/api/admin/helpers": {
  "helpers": [],
  "waiting_codes": 0,
  "fingerprint": "Demo certificate"
 },
 "/api/admin/connections": {
  "connections": [],
  "serial_ports": [],
  "kinds": [
   "serial",
   "modbus",
   "mqtt"
  ],
  "traffic": [
   "alert_events",
   "audio_mixers",
   "blackmagic",
   "button_surface",
   "cameras",
   "connections",
   "crew",
   "crew.push",
   "dante",
   "discovery",
   "dmx",
   "intercom",
   "intercom_remote",
   "lighting",
   "mcp",
   "ndi",
   "network_discovery",
   "obs",
   "open_sound_meter",
   "planning_center",
   "prodmesh_rta",
   "propresenter",
   "reaper",
   "remote_access",
   "rf_monitor",
   "signage_web",
   "song_key",
   "tally_arbiter",
   "translation",
   "unifi",
   "ups",
   "viewers",
   "wireless_mics",
   "youtube"
  ]
 },
 "/api/admin/security": {
  "protections": [
   {
    "id": "body",
    "label": "Request body size",
    "on": true,
    "detail": "Counted on the stream, so a chunked body is held to the same cap."
   },
   {
    "id": "timeouts",
    "label": "Header, idle and body timeouts",
    "on": true,
    "detail": "A slow client is dropped."
   },
   {
    "id": "connections",
    "label": "Connections per address and in total",
    "on": true,
    "detail": "One client cannot hold every socket."
   },
   {
    "id": "host",
    "label": "Host allow-list",
    "on": true,
    "detail": "Only the addresses and names Relay knows are answered (stops DNS rebinding)."
   },
   {
    "id": "origin",
    "label": "Cross-site check",
    "on": true,
    "detail": "A write or websocket from another site's page is refused."
   },
   {
    "id": "rate",
    "label": "Rate limits",
    "on": true,
    "detail": "Sign-in, API tokens, pairing and every other route, per address."
   },
   {
    "id": "headers",
    "label": "Security headers",
    "on": true,
    "detail": "The same on every port."
   },
   {
    "id": "csp",
    "label": "Content-Security-Policy",
    "on": true,
    "detail": "Only Relay's own scripts run on its pages."
   }
  ],
  "limits": {
   "body_bytes": 1048576,
   "upload_bytes": 536870912,
   "upload_prefixes": [
    "/api/admin/signage/media",
    "/crew/api/resources/file",
    "/api/admin/audio_mixers",
    "/api/admin/ndi/tests",
    "/api/admin/panels/firmware",
    "/api/admin/panels/flash",
    "/api/intercom",
    "/api/admin/intercom"
   ],
   "header_bytes": 16384,
   "header_timeout_s": 10,
   "body_timeout_s": 30,
   "conns_per_peer": 128,
   "conns_total": 2048,
   "rate": {
    "login": {
     "count": 1000,
     "seconds": 60
    },
    "token": {
     "count": 20,
     "seconds": 60
    },
    "pairing": {
     "count": 20,
     "seconds": 60
    },
    "static": {
     "count": 12000,
     "seconds": 60
    },
    "default": {
     "count": 1200,
     "seconds": 60
    },
    "operator": {
     "count": 4800,
     "seconds": 60
    }
   },
   "allowed_hosts": [],
   "allowed_origins": [],
   "csp": true
  },
  "hosts": [
   "192.0.2.16",
   "127.0.0.1",
   "192.0.2.15",
   "::1",
   "relay-demo",
   "relay-demo.local",
   "localhost",
   "relay-relay-demo.local"
  ],
  "connections": {
   "open": 3
  },
  "lockouts": [],
  "rejections": {
   "total": 0,
   "counts": [
    {
     "kind": "lockout",
     "label": "Sign-in locked out",
     "count": 0
    },
    {
     "kind": "bad_host",
     "label": "Unknown Host header",
     "count": 0
    },
    {
     "kind": "bad_origin",
     "label": "Cross-site request",
     "count": 0
    },
    {
     "kind": "too_large",
     "label": "Body too large",
     "count": 0
    },
    {
     "kind": "rate_limited",
     "label": "Rate limited",
     "count": 0
    },
    {
     "kind": "slow_header",
     "label": "Slow or oversize headers",
     "count": 0
    },
    {
     "kind": "slow_body",
     "label": "Stalled body",
     "count": 0
    },
    {
     "kind": "too_many_connections",
     "label": "Too many connections",
     "count": 0
    }
   ],
   "recent": []
  }
 },
 "/api/admin/audit": {
  "events": []
 },
 "/api/admin/me/tokens": {
  "tokens": [],
  "expiry_days": [
   30,
   90,
   365,
   null
  ],
  "default_days": 90,
  "can_hold": [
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
    "id": "helpers.view",
    "label": "See the helper programs paired with Relay",
    "group": "Helpers",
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
 },
 "/crew/api/checkin": {
  "arrived": false,
  "ts": null,
  "method": "",
  "lan": false,
  "geofence": false
 },
 "/crew/api/devices": {
  "devices": [],
  "wifi": true,
  "this": null
 },
 "/crew/api/plan": {
  "available": true,
  "plan": null
 },
 "/crew/api/checklists": {
  "plan": "day:2026-12-19",
  "lists": [],
  "editor": true,
  "all": true
 },
 "/crew/api/today": {
  "running": false,
  "teams": [
   "Production"
  ],
  "role": "Camera operator",
  "zone": "America/New_York",
  "call": null
 },
 "/crew/api/chat/channels": {
  "me": 1,
  "channels": [
   {
    "id": "team",
    "title": "Team",
    "push": false
   }
  ],
  "moderator": true
 },
 "/crew/api/checklists/templates": {
  "templates": [],
  "picks": [],
  "all": true,
  "leads": []
 },
 "/api/admin/propresenter/live": {
  "configured": true,
  "connected": true,
  "live": true,
  "view_only": false,
  "server_time": 1797737421.089835,
  "title": "Sunday service",
  "part": "Welcome",
  "part_color": "",
  "slide_number": 1,
  "slide_count": 3,
  "current": {
   "text": "Welcome to our community",
   "image": ""
  },
  "next": {
   "text": "Opening instrumental",
   "image": ""
  },
  "timer": null,
  "media": null
 },
 "/crew/api/resources": {
  "resources": [],
  "editor": true,
  "all": true
 },
 "/talkback/member/lanes": {
  "lanes": [
   {
    "id": "stage",
    "name": "Stage manager"
   },
   {
    "id": "audio",
    "name": "Audio"
   }
  ]
 },
 "/api/admin/audio_mixers": {
  "version": 1,
  "desks": [],
  "settings": {
   "desks": [],
   "watchdog": {
    "on": false,
    "user_id": 0,
    "names": true,
    "scene": true,
    "mutes": []
   },
   "baselines": {},
   "patches": {},
   "names": {
    "style": "first"
   }
  },
  "models": [
   {
    "id": "avantis",
    "label": "Allen & Heath Avantis",
    "family": "Allen & Heath (MIDI)",
    "port": 51325,
    "tested": false,
    "names": true,
    "note": "MIDI over TCP. Turn on the console's MIDI and set its base channel (Utility > Control > MIDI).",
    "ahnet": true
   },
   {
    "id": "dlive",
    "label": "Allen & Heath dLive",
    "family": "Allen & Heath (MIDI)",
    "port": 51325,
    "tested": false,
    "names": true,
    "note": "MIDI over TCP to the MixRack (51325). Set the base MIDI channel to match the MixRack.",
    "ahnet": false
   },
   {
    "id": "gld",
    "label": "Allen & Heath GLD",
    "family": "Allen & Heath (MIDI)",
    "port": 51325,
    "tested": false,
    "names": true,
    "note": "MIDI over TCP. Set the MIDI channel to match Setup > Control > MIDI.",
    "ahnet": false
   },
   {
    "id": "qu16",
    "label": "Allen & Heath Qu-16",
    "family": "Allen & Heath (MIDI)",
    "port": 51325,
    "tested": false,
    "names": true,
    "note": "MIDI over TCP. Set the MIDI channel to match Setup > Control > MIDI.",
    "ahnet": false
   },
   {
    "id": "qu24",
    "label": "Allen & Heath Qu-24",
    "family": "Allen & Heath (MIDI)",
    "port": 51325,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "qu32",
    "label": "Allen & Heath Qu-32",
    "family": "Allen & Heath (MIDI)",
    "port": 51325,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "sq5",
    "label": "Allen & Heath SQ-5",
    "family": "Allen & Heath SQ (MIDI)",
    "port": 51325,
    "tested": false,
    "names": false,
    "note": "MIDI over TCP (NRPN). The SQ sends no channel names or colours over MIDI.",
    "ahnet": false
   },
   {
    "id": "sq6",
    "label": "Allen & Heath SQ-6",
    "family": "Allen & Heath SQ (MIDI)",
    "port": 51325,
    "tested": false,
    "names": false,
    "note": "",
    "ahnet": false
   },
   {
    "id": "sq7",
    "label": "Allen & Heath SQ-7",
    "family": "Allen & Heath SQ (MIDI)",
    "port": 51325,
    "tested": false,
    "names": false,
    "note": "",
    "ahnet": false
   },
   {
    "id": "x32",
    "label": "Behringer X32",
    "family": "Behringer X32 / Midas M32 (OSC)",
    "port": 10023,
    "tested": false,
    "names": true,
    "note": "OSC over UDP 10023. Relay asks for updates every few seconds (/xremote).",
    "ahnet": false
   },
   {
    "id": "m32",
    "label": "Midas M32",
    "family": "Behringer X32 / Midas M32 (OSC)",
    "port": 10023,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "wing",
    "label": "Behringer WING",
    "family": "Behringer WING (OSC)",
    "port": 2223,
    "tested": false,
    "names": true,
    "note": "OSC over UDP 2223. Relay renews its subscription every few seconds.",
    "ahnet": false
   },
   {
    "id": "cl1",
    "label": "Yamaha CL1",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "RCP over TCP 49280. Allow remote control from this computer's address on the console.",
    "ahnet": false
   },
   {
    "id": "cl3",
    "label": "Yamaha CL3",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "cl5",
    "label": "Yamaha CL5",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "ql1",
    "label": "Yamaha QL1",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "ql5",
    "label": "Yamaha QL5",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "tf1",
    "label": "Yamaha TF1",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "tf3",
    "label": "Yamaha TF3",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "tf5",
    "label": "Yamaha TF5",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "dm3",
    "label": "Yamaha DM3",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   },
   {
    "id": "dm7",
    "label": "Yamaha DM7",
    "family": "Yamaha (RCP)",
    "port": 49280,
    "tested": false,
    "names": true,
    "note": "",
    "ahnet": false
   }
  ],
  "colours": [
   "off",
   "red",
   "green",
   "yellow",
   "blue",
   "purple",
   "cyan",
   "white",
   "orange",
   "pink"
  ],
  "max_desks": 8
 },
 "/api/admin/intercom-remote": {
  "people": [],
  "channels": [],
  "connections": [],
  "feeds": [],
  "mixer": {
   "lanes_used": 0,
   "lanes_total": 32,
   "outputs": []
  }
 },
 "/crew/api/nosound": {
  "verdict": "off",
  "stopped_at": "capture",
  "steps": [
   {
    "id": "capture",
    "title": "Relay is listening",
    "state": "fail",
    "checked": "Relay is not capturing sound right now.",
    "look": "Ask the operator to start Relay, then check again."
   }
  ]
 },
 "/api/crew/planning-center/chart": {
  "types": [],
  "plan": null,
  "items": [],
  "live": null,
  "item": null
 },
 "/crew/api/chat/history": {
  "messages": [
   {
    "id": 1,
    "author": "Jordan",
    "body": "Camera two is ready for sound check.",
    "ts": 1797737000,
    "channel": "team",
    "user_id": 2
   },
   {
    "id": 2,
    "author": "Sam",
    "body": "Thanks. We’ll start with the lectern mic.",
    "ts": 1797737032,
    "channel": "team",
    "user_id": 3
   }
  ],
  "channel": "team"
 },
 "/crew/api/resources/manage": {
  "resources": [],
  "picks": [],
  "all": true,
  "leads": [],
  "embed_hosts": [
   "youtube-nocookie.com",
   "youtube.com",
   "docs.google.com",
   "drive.google.com",
   "player.vimeo.com"
  ],
  "limit": 26214400
 },
 "/api/admin/propresenter/playlists": {
  "playlists": []
 },
 "/api/admin/propresenter/timers": {
  "timers": []
 }
}
