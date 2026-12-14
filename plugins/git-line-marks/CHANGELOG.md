# Changelog

## 2.0.0

- Ported from LuaJIT to a Rust WebAssembly (`wasm32-wasip2`) component with full feature and test parity.

## 1.0.1

- The README no longer names a minimum HikariSub version.

## 1.0.0

- Marks the Grid's Lines added, changed or removed since a git branch, tag or commit, with a tooltip naming the change.
- Matches Lines as ASS Events, so a moved or retimed Line reads as changed, not as removed and added.
- Refreshes after each save and on demand; never writes into the file.
