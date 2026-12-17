# Orca Slim

A lean, local-first, high-performance rewrite of Orca built on a **2-tier architecture**:
- **Single Rust Core Daemon (`orca-daemon`)**: Owns 2 WAL-mode SQLite databases (`orca-core.db` + rebuildable `orca-index.db`), Git worktrees & multi-repo `TaskFolder`s, 3-tier materialization, `orca.yaml` hooks, native PTY + VT ring buffers + LZ4 binary checkpoints, single-protocol ACP agent supervisor (`copilot --acp` & `agy acp`), Context Engineering Kernel (`build_sealed_child_env`, 4-tier `ProjectConfig`, Typed Trust-Labeled Prompt IR, turn-ID-keyed warm-cache compaction, CR-cleaned Structured Handoff Packets), fail-closed HMAC-SHA256 dispatch mailbox, server-side AI Vault cursors, and automatic episode distillation.
- **Lean Electron Desktop Shell (`desktop/`) & Slim CLI (`orca-cli`)**: Connect directly to `orca-daemon` over one typed streaming JSON-RPC 2.0 transport (Windows Named Pipe / Unix Domain Socket), with 4 small domain-scoped Zustand stores and visible-only `xterm.js` mounting (zero hidden WebGL contexts).

## Quick Start

```powershell
# 1. Run all 22 Rust invariant & ACP E2E tests and build daemon + CLI
cargo test
cargo build --bins

# 2. Build the Lean Electron renderer bundle
cd desktop
npm install
npm run build

# 3. Launch desktop app (approve Electron binary download if npm allow-scripts prompted)
npm approve-scripts electron
npm start
```
