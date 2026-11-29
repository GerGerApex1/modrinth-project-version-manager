# Modrinth Project Version Manager (`mr-cli`)

[![CI](https://github.com/GerGerApex1/modrinth-project-version-manager/actions/workflows/ci.yml/badge.svg)](https://github.com/GerGerApex1/modrinth-project-version-manager/actions/workflows/ci.yml)
[![Release](https://github.com/GerGerApex1/modrinth-project-version-manager/actions/workflows/release.yml/badge.svg)](https://github.com/GerGerApex1/modrinth-project-version-manager/releases)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)

A lightweight, fast, interactive CLI (`mr-cli`) for inspecting, updating, pruning, and deleting [Modrinth](https://modrinth.com) project versions via Modrinth API v2.

Run `mr-cli` with no arguments for a guided interactive terminal workflow, or pass subcommands and flags for scripting and automation.

## Features

- **Interactive TUI & Scripting Modes**: Fuzzy-searchable project/version pickers (`inquire`) alongside non-interactive CLI flags (`--yes`, `--dry-run`).
- **Browse & Inspect**: View release channels, loaders, game versions, download counts, and file SHA-512 / SHA-1 hashes.
- **Metadata Updates**: Edit version display names, version numbers, release channels (`release`, `beta`, `alpha`), and featured status.
- **Bulk Delete & Smart Prune**: Multi-select versions to remove, or keep the `N` most recent matching versions (`alpha`, `beta`, `release`) with dry-run previews.
- **Rate-Limit Aware**: Automatically respects `X-Ratelimit-*` headers and retries `429 Too Many Requests` gracefully.

## Installation

### Prebuilt Binaries

Download the latest archive for Linux, macOS, or Windows from [GitHub Releases](https://github.com/GerGerApex1/modrinth-project-version-manager/releases).

### Build from Source

Requires Rust `1.85+` (Rust 2024 edition):

```bash
git clone https://github.com/GerGerApex1/modrinth-project-version-manager.git
cd modrinth-project-version-manager
cargo install --path .
```

## Authentication

Create a Modrinth Personal Access Token (`mrp_...`) in your [Modrinth Account Settings](https://modrinth.com/settings/pats) with project/version read & write scopes (`PROJECT_READ`, `VERSION_READ`, `VERSION_WRITE`, `VERSION_DELETE`).

```bash
# Interactive masked prompt
mr-cli auth login

# Or pass token directly / via environment variable
mr-cli auth login --token mrp_...
export MODRINTH_TOKEN="mrp_..."

# Check current auth status
mr-cli auth status
```

## Usage

```bash
# Launch interactive mode
mr-cli

# List project versions filtered by release type, loader, or game version
mr-cli versions list --project my-mod --type release --loader fabric --game-version 1.21.1

# Update version metadata
mr-cli versions update <VERSION_ID> --version-type release --featured true --yes

# Prune older alpha/beta builds, keeping the 5 newest (preview first with --dry-run)
mr-cli versions prune --project my-mod --keep 5 --type alpha,beta --dry-run

# Delete specific version IDs
mr-cli versions delete <VERSION_ID_1> <VERSION_ID_2>
```

## Releasing

Pushing a version tag matching `v*` triggers the [Release workflow](.github/workflows/release.yml) to build cross-platform archives and SHA-256 checksums:

```bash
git tag v0.1.0
git push origin v0.1.0
```

## License

Licensed under the [MIT License](LICENSE).
