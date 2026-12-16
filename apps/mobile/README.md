# Relay Crew Mobile

Shared React Native app for iOS and Android, built with Expo development builds. The first milestone establishes the crew app shell and representative local interactions; it is not connected to a Relay server yet.

## Run

```sh
npm install
npm run prebuild
npm run ios   # or npm run android
npm start
```

Requires Node.js 22.13 or newer, Xcode/CocoaPods for iOS, and Android Studio for Android. LiveKit and OP-SQLite require a development build; Expo Go is not supported. Use the sample church entry to explore Home, Chat, Checklist, Files, Talk, and the profile sheet. Server pairing, account sign-in, push, server synchronization, and live audio are not implemented yet. The local sample stores messages and checklist changes in SQLCipher; outgoing sample messages stay marked as pending because no server is connected.

## Structure

- `src/app/` — Expo Router routes for connect and the five crew tabs.
- `src/screens.tsx` — screen-level UI, kept separate from route registration.
- `src/components.tsx` and `src/theme.ts` — shared presentation components and light/dark semantic colors.
- `src/state/crewStore.ts` — Zustand app state and the sample session's local-first orchestration.
- `src/data/localDatabase.ts` — SQLCipher key lifecycle, schema migrations, FTS5 message indexing, 30-day message pruning, and local-message/outbox persistence. The key uses SecureStore.
- OP-SQLite is configured for SQLCipher and FTS5 in this app's `package.json`, which the native iOS and Android builds read.
- `app.json` — generated iOS and Android configuration; native project folders are created through Expo Prebuild.

## Reference approach

The pasted product specification is a framework for product decisions, not a feature-by-feature implementation contract. Work is being phased around the server's existing contracts, the platform limitations, and physical-device validation.

- Obytes is the model for a maintainable Expo project layout and typed app tooling. Its current starter is on an older Expo SDK than this app, so the structure is applied without copying its dependency set wholesale.
- LiveKit's Expo quickstart is the reference for native audio registration and configuration. The native module and Expo development client are configured; audio stays out of the local sample Talk screen until Relay's token and talk-lease flow is connected.
- Expo's local-first guide informs the data boundary: local records and a durable outbox will be added before synchronization. Relay stays authoritative for church data.
- Ignite informs feature boundaries and maintainability practices, not a second competing project scaffold.
- Create Expo Stack and Expo Supabase Starter are alternatives, not additional foundations. This app uses the Relay Rust server rather than Supabase.

Native feature work uses Expo development builds; Expo Go cannot load LiveKit or OP-SQLite. Keep generated `ios/` and `android/` directories out of Git and express native settings through app config and config plugins.
