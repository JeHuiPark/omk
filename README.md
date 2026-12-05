# omk (oh my knowledge)

**English** | [한국어](README.ko.md)

A standalone local knowledge vault skill with an MCP Vault Server and Session Proxy for AI agents.

## Overview

`omk` lets AI agents save, search, and reuse persistent knowledge across sessions (**Proactive Grounding**). It compiles to one standalone Rust binary with zero third-party Rust dependencies and links only the OS system `libsqlite3` library. Notes live as plain Markdown files (Single Source of Truth) indexed by SQLite FTS5.

## Supported platforms

- **macOS:** Apple Silicon (`aarch64-apple-darwin`) and Intel (`x86_64-apple-darwin`).
- **Linux:** x86_64 (`x86_64-unknown-linux-gnu`) and ARM64 (`aarch64-unknown-linux-gnu`).
- **Windows (WSL):** Supported inside WSL using the Linux binary or source build. Native Windows is not supported.

## Quick start

### Option 1: Prebuilt binary (recommended)

Download the archive for your platform from the [latest GitHub Release](https://github.com/JeHuiPark/omk/releases/latest).

Release archives follow the naming format `omk-vX.Y.Z-<target>.tar.gz` with one of four targets:

- `aarch64-apple-darwin` (macOS Apple Silicon)
- `x86_64-apple-darwin` (macOS Intel)
- `x86_64-unknown-linux-gnu` (Linux x86_64)
- `aarch64-unknown-linux-gnu` (Linux ARM64)

Move the extracted `omk` binary to its permanent directory before running `omk install`, because `omk install` records that binary path in your MCP configuration.

```bash
tar -xzf omk-vX.Y.Z-<target>.tar.gz
chmod +x ./omk
mkdir -p ~/.local/bin
mv ./omk ~/.local/bin/omk
~/.local/bin/omk install
```

### Option 2: Build from source

Install the required build tools first:

- Rust and Cargo `>= 1.78` (`Cargo.lock` v4 requires Cargo 1.78 or later)
- `make`
- **macOS:** Xcode Command Line Tools (`xcode-select --install`)
- **Linux:** C compiler and system `libsqlite3` development library (`build-essential`, `libsqlite3-dev`, and `pkg-config` on Debian or Ubuntu, or `gcc` and `sqlite-devel` on Fedora or RHEL)

Clone the repository, build the release binary, and run `omk install`. `make build` runs `make doctor` automatically before compiling.

```bash
git clone https://github.com/JeHuiPark/omk.git
cd omk
make build
./target/release/omk install
```

### Verify installation

Run `omk install` with `--harness` to target specific AI harnesses, then verify the Vault, daemon, and search invariants:

```bash
# Optional: target specific harnesses explicitly
# (claude-code, claude-desktop, cursor, gemini/antigravity, codex, opencode, windsurf, all)
omk install --harness claude-code,cursor

# Verify the local Vault, Vault Server (omk daemon), and harness config
omk status
omk stats
omk bench --docs 3000 --turns 80
```

If you built from source without adding `omk` to `PATH`, prefix each command with `./target/release/`.

### Troubleshooting `make build`

Run `make doctor` to check your OS, Cargo version, C linker, and system `libsqlite3` library. Common build errors and fixes:

- **Cargo.lock v4 or outdated Rust (`cargo < 1.78`):** Upgrade Rust with `rustup update stable` or `brew upgrade rust`.
- **`cargo` not found:** Install Rust from [rustup.rs](https://rustup.rs) with `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh`, or run `brew install rust` on macOS.
- **macOS missing linker or broken Xcode Command Line Tools SDK:** Run `xcode-select --install`. If the error started after a macOS update, run `sudo xcode-select --reset`.
- **Linux missing `cc` or `libsqlite3`:** Run `sudo apt-get install -y build-essential libsqlite3-dev pkg-config` on Debian or Ubuntu, or `sudo dnf install gcc sqlite-devel` on Fedora or RHEL.

### How it works in daily use

1. **Install once (`omk install`).** Detects your installed AI harnesses, merges the `omk` MCP server into existing configuration files without overwriting other servers, and installs `SKILL.md`.
2. **Talk to your agent normally.** After installation, you do not need manual `omk` CLI calls to save or search notes. Your agent searches prior context and writes new decisions to `~/.omk/vault` (override with `OMK_VAULT_DIR` or `--vault <dir>`).
3. **Inspect and maintain anytime.** Run `omk status` to check health, `omk stats` to inspect latency and search metrics, `omk bench` to verify static invariants (`MET-STATIC-01..09`) and workload SLAs, or `omk reconcile` after editing Markdown files directly. Run `omk --help` for all CLI flags. See [`EPIC-CLI-01`](docs/requirements/features/EPIC-CLI-01.md), [`EPIC-OBS-01`](docs/requirements/features/EPIC-OBS-01.md), and [`EPIC-PERF-01`](docs/requirements/features/EPIC-PERF-01.md) for the full CLI specification.

## Documentation

Read the Single Source of Truth (SSOT) documents indexed in [`AGENTS.md`](AGENTS.md) for architecture, protocol schemas, and requirements:

- [`CONSTITUTION.md`](CONSTITUTION.md): Core design principles and project governance
- [`docs/architecture.md`](docs/architecture.md): Vault Server and Session Proxy IPC, CQRS pipeline, and storage isolation design
- [`docs/protocol_spec.json`](docs/protocol_spec.json): MCP and JSON-RPC 2.0 tool schemas and error codes
- [`docs/requirements/index.md`](docs/requirements/index.md): Vision, scope, and feature specifications (`EPIC-*`)

## Acknowledgments

This project draws inspiration from [Andrej Karpathy's LLM Wiki](https://gist.github.com/karpathy/442a6bf555914893e9891c11519de94f).
