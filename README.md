# Safir Pack Converter

> A local **Minecraft Java Edition → Minecraft Bedrock Edition** resource-pack converter written in Rust.

Safir Pack Converter accepts Java `.zip` resource packs and extracted directories, then analyzes, normalizes, and packages their resources into a `.mcpack` that Bedrock can consume. It is designed for vanilla packs and common server-pack layouts built with CraftEngine, BetterModels, CustomNameplates, Geyser, and related plugins.

The application runs locally: packs are read, processed, and written on the user's machine. No account, backend, or remote conversion service is required.

> **Project status:** an early functional development release. Conversion is tolerant and preserves diagnostics, but it does not promise perfect equivalence for every Minecraft version, plugin format, or custom resource.

---

## Table of contents

- [What it does](#what-it-does)
- [What it can convert](#what-it-can-convert)
- [What it cannot do](#what-it-cannot-do)
- [Available interfaces](#available-interfaces)
- [Architecture](#architecture)
- [Installation and requirements](#installation-and-requirements)
- [Quick start](#quick-start)
- [CLI](#cli)
- [TUI](#tui)
- [GUI](#gui)
- [Conversion pipeline](#conversion-pipeline)
- [Quality profiles](#quality-profiles)
- [Platform compatibility](#platform-compatibility)
- [Releases and CI](#releases-and-ci)
- [Development](#development)
- [Known limitations](#known-limitations)
- [Roadmap](#roadmap)
- [Contributing](#contributing)
- [License](#license)

---

## What it does

Safir converts the structural content of accepted Java packs into artifacts that Bedrock can consume:

- Reads `.zip` packs.
- Reads extracted pack directories.
- Detects vanilla layouts and signatures from known plugins.
- Analyzes textures, models, animations, sounds, fonts, glyphs, languages, and configuration files.
- Normalizes discovered data into a dedicated intermediate representation.
- Converts Java models with elements and faces into Bedrock geometries.
- Preserves and processes UVs, model hierarchies, and texture references where the source format allows it.
- Inspects texture dimensions, alpha channels, and vertical animation frames.
- Processes animations with sampling and conservative optimization.
- Generates Bedrock geometry, texture, model, font, and supporting resource definitions.
- Generates optional Geyser support resources.
- Validates the output structure before writing it.
- Produces a `.mcpack` ready for Bedrock testing or manual review.
- Reports warnings and diagnostics without aborting an entire conversion because of one defective resource.

---

## What it can convert

### Input formats

| Input | Status |
|---|---:|
| Java resource pack in `.zip` format | Supported |
| Bedrock `.mcpack` file | Not supported as input |
| Extracted resource-pack directory | Supported |
| Pack containing `pack.mcmeta` | Detected |
| Pack containing `assets/<namespace>/...` | Detected |

### Main resource types

| Resource | Handling |
|---|---|
| PNG/JPEG textures | Reading, dimensions, alpha, and references |
| Animated textures | Frame detection and available metadata |
| Java JSON models | Normalization and conversion of models with elements |
| Item models | Detection and conversion through standard references |
| `.geo.json` geometries | Detection and adaptation when the structure is recognized |
| `.bbmodel` models | Detection; conversion depends on content and the applicable adapter |
| JSON animations | Reading, normalization, sampling, and safe reduction |
| Bitmap fonts | Provider reading and glyph-range expansion |
| Nameplates and glyphs | Adaptation of recognized CustomNameplates resources |
| Sounds | Reading `sounds.json`, references, and included audio files |
| Language files | Detection of files under `lang/` |
| Armor textures | Detection of equipment texture groups |
| YAML configuration | Reading structures supported by integration adapters |
| Geyser resources | Optional mappings and supporting metadata |

### Compatibility levels

Safir uses independent adapters so the engine is not coupled to one plugin. Compatibility is intentionally split into two levels:

#### Fully supported targets

These are the primary conversion targets and are covered by the main conversion pipeline:

- Vanilla resource packs.
- CraftEngine.
- BetterModels.
- CustomNameplates.

These formats are the safest choices when you need a reliable Java-to-Bedrock conversion. Individual malformed, private, or version-specific resources can still produce warnings and may require manual review.

#### Experimental and not fully guaranteed

The following layouts can be detected or partially parsed, but their conversion result is **not guaranteed to work correctly** for every pack, plugin version, or resource:

- ModelEngine and related formats.
- ItemsAdder.
- Oraxen/Nexo.
- EcoItems.
- Other secondary or proprietary plugin formats.

For these formats, Safir may preserve recognized data, generate partial output, or report unsupported features. Always inspect the diagnostics and test the resulting pack in Bedrock before considering it production-ready.

Detection is heuristic: finding a plugin signature does not guarantee that every definition in the pack is compatible. Analysis reports show the evidence and confidence level for each finding.

---

## What it cannot do

Safir is not a Minecraft server and is not a replacement for Geyser. It cannot:

- Run Minecraft Java or Bedrock.
- Automatically install output on a remote server.
- Connect to servers, download plugins, or query online APIs.
- Convert worlds, regions, chunks, saved entities, or player databases.
- Convert complete Java plugins, Java code, scripts, or gameplay logic to Bedrock.
- Guarantee that a complex model looks exactly identical on every Bedrock client.
- Automatically convert every shader, post-processing effect, graphics mod, or Java-only resource.
- Reproduce behavior that depends on server code, dynamic NBT, or runtime logic.
- Guarantee compatibility with every Minecraft version, plugin version, or private format.
- Automatically repair incomplete, encrypted, corrupted, or ambiguous packs.
- Guarantee that proprietary sounds, fonts, or animations work without manual review.
- Sign, publish, or distribute packs through marketplaces.
- Currently produce final native installers (`.msi`, `.dmg`, `.deb`, `.AppImage`) for every platform.

When a resource cannot be converted safely, Safir attempts to continue and records a diagnostic. The resulting `.mcpack` must be validated and tested in the target Bedrock environment.

---

## Available interfaces

### Desktop GUI

`safir-app` is a native desktop interface built with egui/eframe:

- Java `.zip` and extracted-directory input picker.
- `.mcpack` output picker for the converted result.
- Drag and drop.
- Pre-conversion pack analysis.
- Progress reporting during conversion.
- Optimization profile selection.
- Optional Geyser mapping generation.
- Asset inventory and analysis metrics.
- Activity log and error reporting.
- Local rendering without an embedded browser.

### Terminal TUI

`safir-cli` opens a Ratatui TUI when run without arguments:

- Operation menu.
- Interactive folder and pack browser.
- Analysis, conversion, and validation from the terminal.
- Detailed operation status.
- Keyboard navigation.
- Terminal restoration after exit or cancellation.

### Automation-friendly CLI

When arguments are provided, the binary behaves as a traditional CLI. This makes Safir suitable for scripts, CI jobs, and local pipelines without opening the TUI.

---

## Architecture

The workspace is divided by responsibility:

```text
safir-pack-converter/
├── Cargo.toml
├── Cargo.lock
├── README.md
└── crates/
    ├── safir-core/
    │   ├── analyzer        # Asset inventory and layout detection
    │   ├── bedrock         # Bedrock file generation
    │   ├── engine          # Pipeline orchestration
    │   ├── ir/             # Intermediate resource representation
    │   ├── pack            # ZIP and directory loading
    │   ├── validator       # Structural validation
    │   ├── optimizer       # Profile-based optimization
    │   └── texture/animation pipelines
    ├── safir-integrations/
    │   └── adapters        # Vanilla and plugin adapters
    ├── safir-cli/
    │   ├── main.rs         # CLI and subcommands
    │   └── tui.rs           # Ratatui interface
    └── safir-app/
        └── main.rs         # egui/eframe GUI
```

The engine does not know plugin-specific details. Adapters implement a shared contract, contribute resources to the intermediate representation, and record non-fatal diagnostics.

### Component architecture

![Safir component architecture](docs/diagrams/architecture.svg)

### Conversion pipeline

![Safir conversion pipeline](docs/diagrams/conversion-pipeline.svg)

The pipeline keeps detection, conversion, optimization, and validation separate so diagnostics remain inspectable and unsupported resources can be reported without aborting the entire conversion.

---

## Installation and requirements

### Common requirements

- Stable Rust compatible with `rust-version = 1.85`.
- Cargo.
- Enough disk space for the input pack and output archive.
- A terminal compatible with Crossterm for the TUI.

Clone the repository and enter its directory:

```bash
git clone <REPOSITORY_URL>
cd safir-pack-converter
```

> Replace `<REPOSITORY_URL>` with the actual repository URL once it is published.

---

## Quick start

### GUI

```bash
cargo run --release -p safir-app
```

### TUI

```bash
cargo run --release -p safir-cli
```

### Direct conversion

```bash
cargo run --release -p safir-cli -- convert pack.zip --output converted.mcpack
```

### Analysis

```bash
cargo run --release -p safir-cli -- analyze pack.zip
```

### Validation

```bash
cargo run --release -p safir-cli -- validate converted.mcpack
```

---

## CLI

The generated binary is named `safir` (`safir.exe` on Windows).

### Analyze a pack

```bash
safir analyze pack.zip
safir analyze pack.zip --json
safir analyze pack.zip --verbose
```

Analysis reports include:

- Detected integrations.
- Detection confidence.
- Evidence for each finding.
- File count.
- Textures, models, animations, sounds, fonts, glyphs, and geometries.
- Read and format warnings.

### Convert a pack

```bash
safir convert pack.zip --output converted.mcpack
```

Example with options:

```bash
safir convert pack.zip \
  --output converted.mcpack \
  --quality balanced \
  --geyser \
  --plugin craftengine \
  --plugin bettermodels \
  --verbose
```

- `--output`: output `.mcpack` path. If omitted, the file is created beside the source.
- `--quality`: `none`, `safe`, `balanced`, or `aggressive`.
- `--geyser`: generates supporting mappings and metadata.
- `--plugin`: limits active adapters; repeat the option to select multiple adapters.
- `--verbose`: enables more detailed runtime diagnostics.

### Validate a pack

```bash
safir validate converted.mcpack
```

Validation checks the structure and reports errors and warnings found inside the files.

### Inspect the structure

```bash
safir inspect pack.zip
```

This groups files by their top-level directories and prints the loaded total.

### Clear the local cache

```bash
safir cache-clear
```

### Print the version

```bash
safir version
```

---

## TUI

Run the binary without arguments:

```bash
safir
```

General controls:

```text
↑ / ↓       Move the selection
ENTER       Open an operation or confirm
BACKSPACE   Go to the parent directory
ESC         Cancel the current operation
Q           Exit
```

The TUI includes a file browser. It shows directories and Java `.zip` files only. Press `ENTER` on a directory to open it; press `ENTER` on a `.zip` pack to select it. Bedrock `.mcpack` files are rejected as input.

Available operations:

- Analyze pack.
- Convert to Bedrock.
- Validate pack.
- Clear cache.
- Exit.

The TUI restores the terminal state when it finishes, is cancelled, or encounters an error. If the terminal is visually altered by an external interruption, run `reset` on Linux/macOS or open a new console on Windows.

---

## GUI

Run:

```bash
cargo run --release -p safir-app
```

Recommended workflow:

1. Select or drop the Java pack into **Source Pack**.
2. Choose an output path in **Output**, or let Safir determine it.
3. Select an optimization profile.
4. Enable or disable optional Geyser resources.
5. Click **Analyze Pack** to inspect the inventory.
6. Click **Convert to Bedrock**.
7. Review the result, warnings, and activity log.
8. Test the `.mcpack` in a separate Bedrock test installation.

The GUI does not accept Bedrock `.mcpack` files as input. It does not automatically install packs into Minecraft or modify servers.

---

## Conversion pipeline

Safir separates detection, conversion, and validation so results remain inspectable:

1. **Load:** open a Java ZIP archive or walk an extracted directory.
2. **Analyze:** inventory resources and detect known layouts.
3. **Parse:** each adapter extracts only the resources it recognizes.
4. **Normalize:** resources enter the Safir intermediate representation.
5. **Models:** rebuild compatible geometries and transformations.
6. **Textures:** inspect dimensions, alpha, and animation frames.
7. **Animations:** normalize and optimize while preserving endpoints.
8. **Fonts:** process recognized providers and glyphs.
9. **Generate:** write Bedrock files.
10. **Geyser:** add supporting mappings when enabled.
11. **Optimize:** apply reductions according to the selected profile.
12. **Validate:** check structural files and important references.
13. **Output:** package everything into an `.mcpack`.

A completed conversion does not mean the result is visually identical. Structural validation and testing in Bedrock are still required.

---

## Quality profiles

| Profile | Goal | Recommended use |
|---|---|---|
| `none` | Avoid deliberate reductions | Diagnostics and comparisons |
| `safe` | Apply only demonstrably safe reductions | Sensitive packs and first tests |
| `balanced` | Balance size, performance, and fidelity | Recommended default |
| `aggressive` | Reduce further while accepting possible visual differences | Large packs or strict size limits |

Start with `safe` or `balanced`. Use `aggressive` only after reviewing the result.

---

## Platform compatibility

| Component | Windows | Linux | macOS |
|---|:---:|:---:|:---:|
| `safir-core` engine | Yes | Yes | Yes |
| `safir-integrations` adapters | Yes | Yes | Yes |
| Traditional CLI | Yes | Yes | Yes |
| Ratatui TUI | Yes | Yes | Yes |
| egui/eframe GUI | Yes | Yes, X11/Wayland | Yes |
| Distribution installer included | No | No | No |

Binaries should be built on the target operating system or with a correctly configured cross-compilation toolchain. Building on Windows does not automatically create a signed macOS `.app`.

### Windows

```powershell
cargo build --release -p safir-app
cargo build --release -p safir-cli
```

Artifacts:

```text
target/release/safir-app.exe
target/release/safir.exe
```

### Linux

Debian/Ubuntu may require development packages for X11, Wayland, OpenGL, and `pkg-config`:

```bash
sudo apt install pkg-config libx11-dev libxcb1-dev libxkbcommon-dev libwayland-dev libgl-dev
```

Then build:

```bash
cargo build --release -p safir-app
cargo build --release -p safir-cli
```

Exact package names vary by distribution and compositor.

### macOS

Install the Xcode Command Line Tools:

```bash
xcode-select --install
```

Build:

```bash
cargo build --release -p safir-app
cargo build --release -p safir-cli
```

Distributing the application as an `.app` or `.dmg` still requires macOS-specific packaging, signing, and notarization.

---

## Releases and CI

The repository includes a GitHub Actions release workflow at `.github/workflows/release.yml`.

On every push to `main`, the workflow reads the workspace version from `Cargo.toml` and publishes or updates the corresponding release using the tag `v<version>`. On every push to `dev`, it publishes or updates the development release using the fixed tag `dev`. Manual runs only build and upload workflow artifacts.

It builds both release binaries for the following targets:

| Platform | Target | Artifact |
|---|---|---|
| Windows x86_64 | `x86_64-pc-windows-msvc` | `.zip` |
| Linux x86_64 | `x86_64-unknown-linux-gnu` | `.tar.gz` |
| macOS Apple Silicon | `aarch64-apple-darwin` | `.tar.gz` |

Each archive contains:

- `safir-app` — desktop GUI.
- `safir` — CLI and TUI.
- `README.md` — usage and compatibility documentation.

The workflow runs formatting-independent compilation, workspace tests, and creates SHA-256 checksums for every release asset.

### Creating a release

For a production release, update `version` in the root `Cargo.toml` and push to `main`:

```toml
version = "0.1.0"
```

```bash
git push origin main
```

This creates or updates the GitHub Release tagged `v0.1.0`. To publish a development build, push to `dev`; it always uses the fixed tag `dev`:

```bash
git push origin dev
```

GitHub Actions builds every platform in parallel and publishes all archives and `SHA256SUMS` to the corresponding GitHub Release. The repository must have Actions enabled and the workflow token must be allowed to write repository contents.

The workflow can also be started manually from the GitHub Actions tab, but manual runs only build and upload workflow artifacts.

### Release workflow

![Safir release workflow](docs/diagrams/release-workflow.svg)

The `main` and `dev` releases are updated by their fixed tag strategy: changing the version in `Cargo.toml` changes the next production release tag, while development builds always reuse `dev`.

## Development

### Local checks

```bash
cargo fmt --all -- --check
cargo check --workspace
cargo test --workspace
cargo clippy --workspace --all-targets --all-features -- -D warnings
```

### Release builds

```bash
cargo build --release -p safir-app
cargo build --release -p safir-cli
```

### Workspace targets

```bash
cargo check -p safir-core
cargo test -p safir-core
cargo test -p safir-integrations
cargo check -p safir-cli
cargo check -p safir-app
```

### Project conventions

- Keep processing offline.
- Do not add network dependencies for pack conversion.
- Prefer non-fatal diagnostics for individual resources.
- Keep plugin logic in separate adapters.
- Add tests for every new format or conversion rule.
- Do not claim compatibility for an uncovered format.

---

## Known limitations

- Plugin detection is heuristic and can produce medium- or low-confidence matches.
- Private or version-specific plugin variants may change their paths and schemas.
- Java models and Bedrock geometries do not have a universal one-to-one mapping.
- Complex transformations, pivots, rotations, and hierarchies require visual verification.
- Resources that depend on server logic require an equivalent Bedrock/Geyser implementation.
- Audio formats are inspected and preserved only when their structure permits; final compatibility depends on Bedrock.
- Syntactically valid files can still be semantically incompatible.
- Current validation is structural; it is not a full Minecraft renderer.
- Final performance depends on pack size, file count, image dimensions, and selected profile.
- The GUI and binaries are currently distributed as build artifacts rather than signed installers.

---

## Roadmap

### High priority

- Add real sample-pack coverage by plugin and version.
- Improve hierarchy, pivot, rotation, and complex UV conversion.
- Add a complete HTML/JSON report with diagnostics, statistics, and affected files.
- Add safe cancellation for long-running conversions.
- Show per-file warnings in both the GUI and TUI.
- Improve broken-reference and duplicate-resource handling.
- Add stricter Bedrock manifest and reference validation.

### User experience

- Remember recent paths and preferences locally.
- Add an output picker and advanced settings to the TUI.
- Allow adapter selection from the GUI.
- Add texture and converted-model previews.
- Add exportable custom profiles.
- Improve accessibility, scaling, and translations.

### Distribution

- Automate cross-platform builds in CI.
- Publish binaries for Windows, Linux, and macOS.
- Generate an installable Windows `.msi`/`.exe` package.
- Generate a signed and notarized macOS `.app`/`.dmg`.
- Generate Linux `.deb`, `.rpm`, and/or `.AppImage` packages.
- Publish checksums and release notes.

### Conversion engine

- Expand CraftEngine and BetterModels coverage by version.
- Improve CustomNameplates and font-resource adapters.
- Add more animation and geometry formats.
- Make Geyser mappings configurable per server.
- Add result caching with invalidation based on input and configuration fingerprints.
- Add pack-specific, configurable conversion rules.

The roadmap does not mean a feature is available in the current version. Each release should clearly identify implemented, experimental, and planned functionality.

---

## Contributing

Contributions are welcome. Before opening a change:

1. Add a test whenever the behavior can be tested.
2. Keep code platform-independent unless it belongs in a clearly isolated module.
3. Do not introduce network connections or telemetry.
4. Preserve explanatory diagnostics for partially supported formats.
5. Run all workspace checks.
6. Document limitations for every new adapter or converter.

When reporting an issue, include:

- Operating system and version.
- Rust version.
- Command used or GUI/TUI workflow.
- Relevant pack structure.
- Complete error message.
- If possible, a minimal reproducible pack without proprietary content.

---

## License

This project is distributed under the **MIT License**. See `LICENSE` when it is included in the repository distribution.

Minecraft is a trademark of Mojang Studios/Microsoft. Safir Pack Converter is not affiliated with, endorsed by, or sponsored by Mojang Studios, Microsoft, GeyserMC, or the authors of the mentioned plugins.
