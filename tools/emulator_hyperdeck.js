// A HyperDeck on port 9993 made from the hyperdeck-server-connection library (#967). Started by tools/emulators.py in
// that library's clone, after it is built. It plays, stops and records, and prints each command it is sent.
'use strict';

const path = require('path');
const { HyperdeckServer } = require(path.join(process.cwd(), 'dist', 'server'));

// The library waits for a blank line after a command with parameters whenever more lines came in the same packet, so
// Relay's first message would get no answer. A HyperDeck ends such a command at its line: give them over one by one.
const { MultilineParser } = require(path.join(process.cwd(), 'dist', 'parser'));
const read = MultilineParser.prototype.receivedString;
MultilineParser.prototype.receivedString = function (data) {
  return data.split('\r\n').filter(Boolean).flatMap((line) => read.call(this, line + '\r\n'));
};

const server = new HyperdeckServer('127.0.0.1');
let status = 'stopped';

function transport() {
  return { status: status, speed: status === 'play' ? '100' : '0', 'slot id': '1', 'clip id': '1', 'single clip': 'false',
    'display timecode': '00:00:00:00', timecode: '00:00:00:00', 'video format': '1080p30', loop: 'false' };
}

function set(next) {
  return async function (command) {
    console.log(command.raw.trim());
    status = next;
    server.notifyTransport(transport());
  };
}

server.onPlay = set('play');
server.onStop = set('stopped');
server.onRecord = set('record');
server.onDeviceInfo = async function () {
  return { 'protocol version': '1.11', model: 'HyperDeck Studio Emulator', 'slot count': '1' };
};
server.onTransportInfo = async function () { return transport(); };
server.onSlotInfo = async function () {
  return { 'slot id': '1', status: 'mounted', 'volume name': 'Emulated', 'recording time': '3600', 'video format': '1080p30' };
};
server.onClipsCount = async function () { return { 'clip count': '0' }; };
server.onRemote = async function () { return { enabled: 'true', override: 'false' }; };
server.onConfiguration = async function () { return { 'video input': 'SDI', 'audio input': 'embedded', 'file format': 'QuickTimeProRes' }; };
