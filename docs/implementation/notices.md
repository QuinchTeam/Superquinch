# Release notices

Run `cargo xtask setup` on a trusted checkout to populate Cargo's registry
cache and the frozen pnpm installation, including development tools. Then run
these commands at the repository root with Python 3.11 or newer.

```sh
python3 -I -B tools/test_notices.py
python3 -I -B tools/notices.py --output THIRD-PARTY-NOTICES.txt
```

Generation is offline. Use a new filename under an existing, trusted local
directory with hard-link support. The script stages, syncs and links a complete
file without overwriting the destination. Errors stop packaging. Include this
file alongside the project's own `LICENSE` in each CLI and desktop archive.
The UTF-8 report is sorted, uses LF line endings, preserves upstream
attributions and deduplicates identical texts by numbered reference. It omits
build paths, local account information and timestamps. The limit is 10 MB.

## Coverage

- **Rust** includes every registry package in either lockfile, even tools, tests,
  alternate targets and optional dependencies. Each gzip archive must match its
  lockfile checksum. The reader checks the [Cargo cache](https://doc.rust-lang.org/cargo/guide/cargo-home.html)
  directly, without extracting or executing package code. It keeps root and
  nested license, copyright, authorship and notice documents. This includes
  vendored D-Bus notices and the [SQLite dedication](https://www.sqlite.org/copyright.html)
  from the bundled amalgamation.
- **JavaScript** follows production roots, transitive dependencies, optional
  dependencies and peers through the isolated pnpm installation. Vite and
  Rolldown can supply runtime helpers, including module preload code. Their
  published notice bundles are included. Other development-only packages
  stay outside the JS inventory. The installed lock must match the checkout.
  A reviewed SHA-256 binds the lock, direct versions, consumed package manifests
  and notice texts. This check covers attribution inputs. Build integrity
  additionally depends on the [frozen installation](https://pnpm.io/cli/install#--frozen-lockfile).
- **License alternatives** retain upstream expressions and all supplied terms.
  Checks cover the current conjunctions, Unicode notices and LLVM exception.
  They are limited to known forms of [SPDX expressions](https://spdx.github.io/spdx-spec/v2.3.1/SPDX-license-expressions/).
  Run the usual dependency policy gate separately. A notice inventory alone
  cannot establish which alternative a distributor may use.

### Reviewed source supplements

Some archives omit their project license. The generator permits specific
versions only. Generic Apache 2.0 terms and MIT permission text come from the
verified `anstyle` 1.0.15 archive. Only the MIT grant and disclaimer are reused.
The native dialog dependency adds [objc2-uniform-type-identifiers 0.3.2](https://docs.rs/crate/objc2-uniform-type-identifiers/0.3.2).
Its locked archive and [upstream terms](https://github.com/madsmtm/objc2/blob/7b1abfd750a2cacaea71d6a56ecfb83cb7de560b/LICENSE.md) list Apache 2.0 among the available options and omits a license file.
The generator includes the same Apache text as for the other reviewed framework crates.

The upstream [dlopen2](https://github.com/OpenByteDev/dlopen2/blob/cc80e4a0a90d499b677fdf7743699b4b3a43a989/LICENSE)
and [webview2-rs](https://github.com/wravery/webview2-rs/blob/edc2caf886175ccaebe86078c9cfe1ae2a187328/LICENSE)
copyright notices accompany them. For [objc2](https://github.com/madsmtm/objc2/blob/d7d2fa23ceaa5e6096c923b081040e5d81b3b9df/LICENSE.md),
[is-reference](https://github.com/Rich-Harris/is-reference) and
[locate-character](https://gitlab.com/Rich-Harris/locate-character), the
supplement names the project or published author without inferring a year.
`alloc-stdlib` uses the [parent project's BSD terms](https://github.com/dropbox/rust-alloc-no-stdlib/blob/0a81fd6928ea3b33c8cd484aa4575d50ffb98012/LICENSE)
from `alloc-no-stdlib` 3.0.0. `selectors` uses MPL 2.0 from `cssparser` 0.38.0.
The report links each crate's corresponding source. Preserve access to
[covered source, including any modifications](https://www.mozilla.org/en-US/MPL/2.0/#distribution-of-executable-form)
before distributing binaries.

### Microsoft WebView2

The Rust wrapper's MIT notice and the loader SDK's [redistribution terms](https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3800.47/License)
are separate. The release inputs under [tools/webview2](../../tools/webview2/)
are the original root documents from the
[Microsoft.Web.WebView2 1.0.3800.47 NuGet package](https://api.nuget.org/v3-flatcontainer/microsoft.web.webview2/1.0.3800.47/microsoft.web.webview2.1.0.3800.47.nupkg).
The NuGet manifest names `LICENSE.txt`. All nine DLLs, import libraries and
static loaders under `build/native/{arm64,x64,x86}` matched the corresponding
files in the locked `webview2-com-sys` 0.39.1 archive byte for byte during the
2026-12-30 review. Only the two text documents are vendored.

| Input | SHA-256 |
| --- | --- |
| Microsoft NuGet archive | `56c9f26bdd07916a2d1949fb58a5c7e434dfa1173577dca879206050c4e718db` |
| `LICENSE.txt` | `0af8f1b807512aae39c2ac1aa4d0cae65cabecb6fd554b8439a5162a0d6eca55` |
| `NOTICE.txt` | `106423785c5b7eba0a8e61d1837f2132e9c828e20ad530f565d981c1df60dd90` |

## Release review and maintenance

1. For lock changes, inspect both dependency graphs and application imports.
   Check runtime code, generated helpers, embedded assets and native libraries.
   For JS, compare the changed licenses and metadata to a clean frozen install
   before updating `FRONTEND_SHA256`. A reported digest is only a candidate.
2. Review missing terms against the exact upstream revision. Keep supplements
   version-specific and preserve copyright, exception and notice text. For
   loader upgrades, compare the new SDK binaries to the checksum-verified
   crate before replacing documents or pins.
3. Run the fixture suite and generate twice in fresh locations. Compare bytes,
   inspect package and source links, then check the actual archives. Review
   compiler runtimes, system libraries, Apple SDKs and any separately bundled
   [WebView2 runtime](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution)
   against the target distribution. The generator does not inspect compiled
   binaries or provide legal or release approval.
