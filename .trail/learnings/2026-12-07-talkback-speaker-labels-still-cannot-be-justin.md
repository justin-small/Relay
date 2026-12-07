---
title: "Talkback speaker labels still cannot be turned on: no live model on Vercel is documented to tell voices apart (checked Dec 7)"
author: Justin
date: 2026-12-07
branch: talkback-chat-channel-716
cost: { minutes: 1, tokens: 1651 }
id: l-3d3ba5c6
scope: repo
status: active
src: agent
touches:
  - native/relay-server/src/modcaps.rs
---

## Decided
Issue 876 was left unchanged on 2026-12-07. Vercel AI Gateway does not list Scribe v3 Live. Waiting versus adding a direct ElevenLabs key was put to Justin and is not yet answered; issue 495 records the earlier choice of no ElevenLabs key.

## Tried and ruled out
Other streaming models on the gateway (grok-stt, mai-transcribe-2-streaming, gemini-3.5-transcribe-live): the Vercel pages read say nothing about live speaker labels; speaker labels are shown for batch models only. Not tested against the live API.

## Watch out
ElevenLabs' own docs list scribe_v3_live with diarize=true, sending draft labels in partials and a separate diarized transcript after each committed one.
In the code: `open` in native/relay-server/src/modcaps.rs never calls `SessionRequest::on_turn`. Recheck with https://ai-gateway.vercel.sh/v1/models
