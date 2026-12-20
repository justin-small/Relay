// Ordered groups reference the original sections without copying their controls.
// Each group contains one task, or two panels that need to be seen together.
const studyGroups={
 audio:{'Caption input':[0,1],'Meters':[2],'Stream mix':[3],'Sound log':[4]},
 audiobus:{'Bus setup':[0,1],'Lanes & outputs':[2,3],'Crosspoints':[4]},
 panels:{'Paired panels':[0],'Firmware':[1],'Panel guide':[2]},
 alerts:{'Routing':[0],'Settings':[1],'History':[2]},
 credentials:{'Provider keys':[0],'Backup passphrase':[1]},
 aimodels:{'Transcription':[0],'Text & speech':[1]},
 dmx:{'Live control':[0,1],'Nodes':[2],'Snapshots':[3],'Sending & alerts':[4]},
 commandcenter:{'Chat':[1],'Tools':[2],'Pipelines':[3],'AI connection':[4]},
 pplive:{'Slide view':[0],'Lobby rotation':[1],'Signage copy':[2]},
 propresenter:{'Connection':[0],'Safety':[1],'Lyrics feed':[2],'Timers':[3],'Stage message':[4],'Slide notes':[5],'Planning Center':[6]},
 stagetimer:{'Clock & message':[0,1],'Warnings':[2]},
 youtube:{'Live & account':[0],'Scheduled streams':[1],'Settings':[2]},
 alertevents:{'Webhook':[0],'OSC':[1],'Talkback keywords':[2],'Companion':[3]},
 intercom:{'Live & health':[0,1],'LiveKit':[2],'Channels':[3],'Log':[4]},
 'intercom-remote':{'People':[0],'Program feed':[1],'Mixer':[2],'Connections':[3]},
 parentpaging:{'Active pages':[0],'ProPresenter':[1],'Rooms & panels':[2,3]},
 audio_mixers:{'Desks':[0,4],'Mic names':[1],'Watchdog':[2],'I/O patch':[3]},
 dante:{'Devices':[0],'Routing':[1,2],'Problems':[3],'Levels':[4,5],'History':[6]},
 rf_monitor:{'Monitor':[0,1],'Baseline':[2,3],'Clips & events':[4,5],'Receivers':[6,7],'Alerts':[8]},
 signalmap:{'Patch list':[0],'Check patch':[1],'Network':[2]},
 songkey:{'Last sent':[0,1],'OSC':[2],'MIDI':[3]},
 talkback:{'Lanes':[0],'Keywords':[1],'Speakers':[2],'Access':[3],'Cost':[4]},
 wirelessmics:{'Mics':[3],'Receivers':[0],'Manual mics':[1],'Warnings':[2]},
 ups:{'Live status':[0],'Watched units':[1],'History':[2]},
 helpers:{'Computers':[2],'Install & pair':[0,1]},
 security:{'Protections':[0,1],'Lockouts':[2],'Refused requests':[3]},
 account:{'Sign-in':[0,1],'Phones':[2],'API tokens':[3],'Browser':[4]}
}
const gridStudies=new Set([...Object.keys(studyGroups),'health','network','users','overlay','appearance',
 'blackmagic','lighting','ndi','planningcenter','crew','signage'])
function studyLayout(id){
 return gridStudies.has(id)||id==='_crew'||id.startsWith('_crew-')?3:1
}
