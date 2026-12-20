// Available triggers and actions from the local Owner rehearsal.
const ruleCatalog={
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
 ]
}
const sampleRules=[
 ['Service opens','schedule.opened','Sunday services',[['captions.start',''],['obs.scene','Welcome']]],
 ['Sermon begins','plan.section','Message',[['lighting.cue','Teaching'],['obs.scene','Pulpit']]],
 ['Call the booth','alert.raised','Audio',[['screens.flash','Booth monitor']]],
 ['Clear the stage','captions.stopped','',[['alerts.clear_messages',''],['reaper.stop','']]],
 ['Lobby welcome','presentation.up','Welcome',[['propresenter.lobby_start','']]]
].map(([name,kind,value,steps],i)=>({id:'rule-'+i,name,enabled:i!==4,trigger:{kind,value},when:{only:'any',days:[]},actions:steps.map(([action,value])=>({action,value})),cooldown_s:5,rehearsal_live:false}))
const weekly=(days,start,stop)=>({days,start,stop,repeat:'weekly',from:'',until:''})
const sampleWindows=[
 ['Sunday services',[weekly([0],'08:30','10:30'),weekly([0],'11:00','12:30')],true],
 ['Band rehearsal',[weekly([3],'18:00','20:30')],true],
 ['Lobby hours',[weekly([0,1,2,3,4,5],'07:00','17:30')],false],
 ['Evening crew',[weekly([5,6],'20:00','01:00')],false]
].map(([name,windows,engine],i)=>({name,windows,engine,ref:'window-'+i,enabled:i!==3,plan:false,before:30,after:120}))
const assigned=(ref='')=>({kind:ref?ref.startsWith('p')?'signage':'board':'',ref})
const sampleScreens=[
 ['Lobby TV',1,'p1','window-0','b2',''],
 ['Welcome desk',1,'p1','window-2','p2','b1'],
 ['West entrance',1,'p2','','',''],
 ['Booth monitor',2,'b3','window-0','b2',''],
 ['Stage left',2,'','','',''],
 ['Green room',3,'b2','window-1','b3','']
].map(([name,place_id,normal,schedule,during,hold],i)=>({id:i+1,name,place_id,normal:assigned(normal),schedule,during:assigned(during),hold:assigned(hold),kind:i===4?'panel':'browser',links:[],address:'192.0.2.'+(41+i),online:i!==2,last_seen:Date.now()-1080000}))
let showState={
 next:20,cue:'',windows:sampleWindows,
 floor:{limits:{name:40},screens:sampleScreens,places:[{id:1,name:'Lobby'},{id:2,name:'Auditorium'},{id:3,name:'Backstage'}],boards:[{id:'b1',name:'Welcome'},{id:'b2',name:'Service times'},{id:'b3',name:'Run of show'}],playlists:[{id:'p1',name:'Announcements'},{id:'p2',name:'Wayfinding'}],signage_on:true},
 automation:{...ruleCatalog,rehearsal:true,demo:false,rules:sampleRules,log:sampleRules.slice(0,3).map((r,i)=>({at:Date.now()/1000-240-i*420,rule:r.name,trigger:r.trigger.kind,value:r.trigger.value,outcome:i===2?'skipped':'preview',detail:i===2?'Cooling down':'Preview · '+r.actions.length+' actions'}))}
}
