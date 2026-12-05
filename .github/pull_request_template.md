## What and why

## Checklist
- [ ] Any new integration is a module (`native/modules/<id>/`) that can be switched on and off ([docs/modules.md](../docs/modules.md)); core names no module
- [ ] `tests/test_rust_modules.py` passes
- [ ] A per-user preference is checked (type, range, expected choice) before use and shown as text, never with `innerHTML` or `|safe` ([docs/modules.md](../docs/modules.md#per-user-preferences))
- [ ] Tests added or updated
