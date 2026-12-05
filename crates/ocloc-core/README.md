# ocloc-core

Pure-Rust, zero-allocation, SIMD-accelerated byte-level lines-of-code scanner and 196-language registry powering [`ocloc`](https://github.com/adhishthite/ocloc).

- **Zero filesystem, Git, or CLI dependencies**: operates directly on `&[u8]` slices or streaming chunks.
- **196 built-in languages** compiled at build time into static `.rodata` tables, `phf` maps, and SIMD nibble lookup tables (`const fn Syntax::build`).
- **3-tier scanning**: plain newline/whitespace tier, line-comment tier, and full structural state machine (strings, raw strings, nested block comments, heredocs, Python/Elixir docstrings, embedded HTML/Vue/Svelte/Astro/Markdown, UTF-8/UTF-16 BOM, binary detection).
- **Constant-memory streaming**: `StreamingScanner` matches whole-buffer `scan_bytes` byte-for-byte while capping memory on arbitrarily large inputs.
- **Safety**: `#![deny(unsafe_code)]` crate-wide with one isolated, differentially-tested `src/scanner/simd.rs` module (NEON + AVX2/SSSE3 + scalar fallback).

## Quick Example

```rust
use std::path::Path;
use ocloc_core::{Registry, ScanOptions, scan_bytes};

let reg = Registry::builtin();
let src = b"// greeting\nfn main() { println!(\"/* not a comment */\"); }\n";
let lang = reg.detect(Path::new("main.rs"), src).unwrap();
let report = scan_bytes(reg, lang, src, &ScanOptions::default());

assert_eq!(report.counts.code, 1);
assert_eq!(report.counts.comment, 1);
assert_eq!(report.counts.blank, 0);
```
