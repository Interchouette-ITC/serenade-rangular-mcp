# Changelog

All notable changes to Serenade and Rangular MCP are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and the project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.1.1]

### Changed

- Refresh the embedded corpus from current Serenade and rangular `dev` trees.
- Pin template validation to crates.io `rangular-parser` **1.2.1**.

## [1.1.0]

### Added

- Embed rangular GPUI guides (`docs/GPUI.md`, `docs/GPUI-SCSS.md`), `demo-gpui`
  sources, and a `rangular_gpui` coding guide.
- Page oversized heading-less corpus sources so large examples stay readable.

### Changed

- Refresh the embedded corpus from current Serenade and rangular `dev` trees.
- Pin template validation to crates.io `rangular-parser` **1.2.0**.

## [1.0.1]

### Changed

- Move the Streamable HTTP endpoint from `/mcp` to `/`.

## [1.0.0]

### Added

- Source-backed, embedded Serenade and Rangular documentation with browsing,
  search, section retrieval, coding guides and MCP resources.
- Rangular template diagnostics and Cargo manifest inspection.
- Stdio and Streamable HTTP transports with `serenade`, `rangular` and `all`
  profiles; local project scaffolding and Cargo tasks are limited to stdio.
- Corpus refresh and provenance checks, including Windows-safe content hashes.
- CI, coverage reporting, package verification, Docker image and release workflows.
