# Changelog

## 2.0.0

- Ported from LuaJIT to a Rust WebAssembly (`wasm32-wasip2`) component with full feature and test parity.

## 1.0.0

- Exports EBU STL (Tech 3264) teletext files: Latin character table, 25 or 30 frames a second, up to 2 rows of 40 characters per subtitle.
- Names each Line cut to fit, and each Line with characters EBU STL can't hold.
