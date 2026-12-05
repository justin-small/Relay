# Rust modules

One crate per integration, `native/modules/<id>/`, named `relay-module-<id>`. The server compiles them all in
(`relay-server/src/modules.rs`) and each is switched on and off at run time. Read `docs/rust-server.md` ("Modules") before
adding one; `tests/test_rust_modules.py` enforces the rules in CI.
