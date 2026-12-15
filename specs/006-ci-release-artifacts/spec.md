---
id: 006
name: ci-release-artifacts
description: Add GitHub Actions CI and cross-platform release builds (Linux x86_64/ARM64, macOS ARM64)
---

# 006 ci-release-artifacts

**Depends on:** 005.

## Goal
Add GitHub Actions workflows for continuous integration (`fmt`, `clippy`, `test`) and tagged release builds producing downloadable archives + SHA256 checksums for **Linux `x86_64`**, **Linux `aarch64`**, and **macOS `aarch64`** on GitHub Releases.

## Background
- Downstream package installers need predictable, versioned GitHub Release tarballs (e.g. `inference-manager-v0.1.0-x86_64-unknown-linux-gnu.tar.gz`, `inference-manager-v0.1.0-aarch64-unknown-linux-gnu.tar.gz`, `inference-manager-v0.1.0-aarch64-apple-darwin.tar.gz`) plus `SHA256SUMS.txt` so they can fetch, verify, and install `inference-manager` cleanly across x86_64 Linux, ARM64 Linux (e.g. DGX Spark / Raspberry Pi), and Apple Silicon Macs.

## Approach
1. **CI workflow (`.github/workflows/ci.yml`):**
   - Triggers on push to `main` and pull requests.
   - Runs `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` on `ubuntu-latest` and `macos-latest`.
2. **Release workflow (`.github/workflows/release.yml`):**
   - Triggers on version tags `v*` (and `workflow_dispatch`).
   - Matrix build:
     - `x86_64-unknown-linux-gnu` on `ubuntu-24.04`
     - `aarch64-unknown-linux-gnu` on `ubuntu-24.04-arm` (native ARM64 GitHub-hosted runner, or cross-compile fallback via `gcc-aarch64-linux-gnu` if needed)
     - `aarch64-apple-darwin` on `macos-15` (Apple Silicon)
   - Packages `inference-manager` binary + `inference.schema.json` + `LICENSE` + `README.md` into `inference-manager-${TAG}-${TARGET}.tar.gz`.
   - Generates `SHA256SUMS.txt` and publishes all artifacts to a GitHub Release via `softprops/action-gh-release` (or `gh release create`).
3. **Update `README.md`:** Document downloading release tarballs and verifying checksums.

## Verification
- Push workflow files to `main` and confirm CI workflow runs green on both Linux and macOS.
- Tag `v0.1.0` (with user OK) and verify the Release workflow produces all three platform tarballs (`x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, `aarch64-apple-darwin`) and `SHA256SUMS.txt` on GitHub Releases.

## Out of scope
- Homebrew tap or Debian `.deb` packaging (tarball + SHA256SUMS is sufficient for downstream package managers).

## Result
(Filled in when the spec moves to done or dropped: what was built, decisions, numbers, follow-ups.)
