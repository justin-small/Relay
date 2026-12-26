---
title: "OpenRouter is a third AI provider beside Vercel and OpenAI, and runs Scribe v3 Live with speaker labels on its key"
author: Justin
date: 2026-12-26
branch: openrouter-provider
cost: { minutes: 27, tokens: 406802 }
id: l-99c7c98d
scope: repo
status: active
src: agent
touches:
  - openrouter-test.env
  - tests/js/fe_findings.test.mjs
  - native/relay-captions/tests/live.rs
  - native/relay-captions/src/transcribe.rs
  - native/relay-captions/src/session.rs
  - native/relay-captions/src/transcript.rs
  - native/relay-captions/src/engine.rs
  - native/relay-server/src/modcaps.rs
  - native/relay-server/src/settings_routes.rs
  - native/relay-config/src/settings.rs
---

## Decided
Justin asked on 2026-12-26 for OpenRouter to be supported like Vercel. It is picked per AI task and as a way to transcribe. Vercel stays the default, and a missing key falls back only to the OpenAI key, never to the other gateway, so words go only to a provider that was picked.
OpenRouter relays ElevenLabs' own realtime frames, so it shares the direct ElevenLabs session and events.
In the code: openrouter_session in native/relay-captions/src/transcribe.rs; provider_of in aimodels.rs; key openrouter_api_key.
The find-a-tool workaround for OpenAI's 128-tool limit stays only for the direct OpenAI key. Checked live on 2026-12-26: OpenRouter answered 200 to 129 dummy tools for both openai/gpt-6-luna and anthropic/claude-sonnet-5.5.
In the code: specs() and OPENAI_TOOLS in native/modules/mcp/src/chat.rs.

## Tried and ruled out
The earlier finding that OpenRouter has no live transcription is out of date: its realtime API (alpha) has it.

## Watch out
OpenRouter charges Scribe for the time connected, silence included, so its cost is counted from the connection and not the audio (bills_connection). It ends a session after 30 minutes; Relay reconnects, and speakers are numbered afresh. Only an 11.7 second live run was made, so that reconnect is proven only against a scripted server.
Live check: openrouter-test.env (git-ignored) and tests/live.rs.
Only 129 trivial tools were tried, not a much larger set or other models. The live chat test used 33 tools and Claude Sonnet 5.5: a read, a no, a yes and a refused key all behaved.
After a caption text size change the chat says it cannot confirm the value, because the captions status it reads back has no text size. The change does apply.
