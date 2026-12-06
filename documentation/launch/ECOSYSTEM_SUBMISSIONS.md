# ocloc v2.0 — Ecosystem Distribution & Community Submissions

Ready-to-use PR snippets, submission templates, and packaging specs for Rust & CLI discovery channels.

---

## 1. This Week in Rust (TWiR)

Repository: `https://github.com/rust-lang/this-week-in-rust`

### A. Project/Tooling Update PR

Submit a PR adding the link below under `### Project/Tooling Updates` in the current week's draft file (`draft/YYYY-MM-DD-this-week-in-rust.md`):

```markdown
* [ocloc v2.0: The fastest Rust SIMD lines-of-code, Git churn/CI gates, and LLM context-budget CLI](https://github.com/adhishthite/ocloc)
```

*(If you publish `documentation/launch/BLOG_POST.md` to your blog or Dev.to, you can also submit the blog post URL under `### Observations/Thoughts` or `### Rust Walkthroughs`!)*

**PR Title:** `Add ocloc v2.0.0 release to Project/Tooling Updates`

### B. Crate of the Week Nomination (Optional — community thread)

Nominate in the active TWiR *"Crate of the Week"* thread on `users.rust-lang.org`:

> I'd like to nominate [`ocloc`](https://crates.io/crates/ocloc) (and its pure-Rust scanner crate [`ocloc-core`](https://crates.io/crates/ocloc-core)) — a zero-C-dep CLI & library for 196-language SIMD lines-of-code counting, read-only `gix` + `imara-diff` Git churn/hotspots/CI gates, and 100M+ tokens/sec LLM context budgeting.

---

## 2. `awesome-rust` PR

Repository: `https://github.com/rust-unofficial/awesome-rust`

**Section:** `Applications` → `Development tools` (or `Command-line utilities`, check alphabetical order in `README.md`)

**Entry:**
```markdown
* [ocloc](https://github.com/adhishthite/ocloc) — The fastest Rust lines-of-code, pure-Rust Git churn/CI gates, and LLM context-budget CLI supporting 196 languages.
```

**PR Title:** `Add ocloc to Development tools`

**PR Description:**
```markdown
Adds [ocloc](https://github.com/adhishthite/ocloc) (`v2.0.0`, MIT licensed, published on [crates.io](https://crates.io/crates/ocloc)):

- 3-crate pure-Rust workspace (`ocloc-core`, `ocloc-git`, `ocloc`) with zero C/OpenSSL dependencies
- 196 built-in languages compiled into static PHF tables + SIMD nibble-LUT streaming scanner
- Read-only `gix` + `imara-diff` Git diff churn, history, hotspots, and CI policy gates
- Built-in LLM token counting, context-budget packing (`ocloc context`), and repo briefing (`ocloc brief`)
```

---

## 3. `awesome-cli-apps` PR

Repository: `https://github.com/agarrharr/awesome-cli-apps`

**Section:** `Development` → `Code` (or alongside `tokei` / `scc` / `onefetch`)

**Entry:**
```markdown
- [ocloc](https://github.com/adhishthite/ocloc) - The fastest Rust lines-of-code, pure-Rust Git churn/CI gates, and LLM context-budget CLI.
```

**PR Title:** `Add ocloc`

---

## 4. `cargo-binstall` Support (Configured in `Cargo.toml`)

`[package.metadata.binstall]` is now configured in `Cargo.toml` matching `.github/workflows/release.yml` artifact names (`ocloc-{version}-{target}.tar.gz` on Unix, `.zip` on Windows, binary at archive root):

```toml
[package.metadata.binstall]
pkg-url = "{ repo }/releases/download/v{ version }/{ name }-{ version }-{ target }.{ archive-format }"
bin-dir = "{ bin }{ binary-ext }"
pkg-fmt = "tgz"

[package.metadata.binstall.overrides.x86_64-pc-windows-msvc]
pkg-fmt = "zip"
```

> **Note:** Because `v2.0.0` was already published to crates.io before this metadata was added, `cargo-binstall` will use its built-in GitHub release heuristic for `2.0.0` and will use the explicit manifest metadata automatically from `v2.0.1` onward.

---

## 5. Additional Package Managers (High-ROI Next Steps)

### A. Scoop (Windows)

Create `bucket/ocloc.json` in a `scoop-ocloc` bucket (or submit to `ScoopInstaller/Main` once star threshold is met):

```json
{
    "version": "2.0.0",
    "description": "Fast, accurate lines-of-code, Git churn, and LLM context-budget CLI in pure Rust",
    "homepage": "https://github.com/adhishthite/ocloc",
    "license": "MIT",
    "architecture": {
        "64bit": {
            "url": "https://github.com/adhishthite/ocloc/releases/download/v2.0.0/ocloc-2.0.0-x86_64-pc-windows-msvc.zip",
            "hash": "<sha256 from SHA256SUMS.txt>"
        }
    },
    "bin": "ocloc.exe",
    "checkver": "github",
    "autoupdate": {
        "architecture": {
            "64bit": {
                "url": "https://github.com/adhishthite/ocloc/releases/download/v$version/ocloc-$version-x86_64-pc-windows-msvc.zip"
            }
        },
        "hash": {
            "url": "$baseurl/SHA256SUMS.txt"
        }
    }
}
```

### B. Arch Linux AUR (`ocloc-bin` `PKGBUILD`)

```bash
pkgname=ocloc-bin
pkgver=2.0.0
pkgrel=1
pkgdesc="Fast, accurate lines-of-code, Git churn, and LLM context-budget CLI in pure Rust"
arch=('x86_64' 'aarch64')
url="https://github.com/adhishthite/ocloc"
license=('MIT')
provides=('ocloc')
conflicts=('ocloc')
source_x86_64=("https://github.com/adhishthite/ocloc/releases/download/v${pkgver}/ocloc-${pkgver}-x86_64-unknown-linux-gnu.tar.gz")
source_aarch64=("https://github.com/adhishthite/ocloc/releases/download/v${pkgver}/ocloc-${pkgver}-aarch64-unknown-linux-gnu.tar.gz")
sha256sums_x86_64=('<sha256 from SHA256SUMS.txt>')
sha256sums_aarch64=('<sha256 from SHA256SUMS.txt>')

package() {
    install -Dm755 "${srcdir}/ocloc" "${pkgdir}/usr/bin/ocloc"
}
```

### C. GitHub Actions Marketplace (Future Growth Lever)

A tiny composite GitHub Action (`adhishthite/ocloc-action`) that downloads the release binary and runs `ocloc diff --merge-base ... --format github >> "$GITHUB_STEP_SUMMARY"` gives zero-friction CI adoption (and every repo adopting the Action becomes organic word-of-mouth on every PR).
