# Contributing

## Setup

- Rust via `rustup` (the toolchain is pinned in `rust-toolchain.toml`)
- [`just`](https://just.systems), [`cargo-deny`](https://github.com/EmbarkStudios/cargo-deny), [`zola`](https://www.getzola.org)
- Node 26 or later for the desk
- Docker for the demo stack

`just setup` installs the desk's packages and the Chromium its tests drive; `just doctor` checks
everything and names what is missing. `just install` puts the `flexpool` command on your path.

## The gate

`just ci` is the definition of done: formatting, clippy with every warning an error, tests, the
repository guards, the dependency policy, API docs, the site build, the OpenAPI drift check, the
desk checks and the desk's end-to-end tests with axe in light and dark.
A change is ready for review when it is green.

By opening a pull request, you license your contribution under the [Platform Contributor License Agreement](CLA.md).

## Rules the guards enforce

| Guard | Rule |
|---|---|
| `check-purity` | `flexpool-core`, `-portfolio`, `-rules`, `-sim`, `-telemetry`, `-alarms`, `-forecast` and `-plan` read no clock, perform no I/O and spawn no task |
| `check-conversions` | Only `flexpool_core::quantize` turns a float into a `Decimal` |
| `check-publication` | READMEs, site pages and doc comments link only to published material and state rules instead of citing internal notes |
| `check-layering` | The `flexpool` CLI never depends on `flexpoold` or `flexpool-service` |
| `check-pins` | CI actions pinned by commit hash, base images by digest |
| `check-docs` | Every problem code has an English and a German page |
| `check-citations` | Every rule cites a registered source; unverified or undigested sources are listed |
| `check-notes` | Internal notes are consistent (skipped where they are not checked out) |
| `npm run guards` (desk) | No raw HTML, exact package pins, de/en catalogues with the same keys, no literal UI text outside the catalogues |

Every lint suppression states its reason (`#[expect(…, reason = "…")]`). Money and energy are
exact decimals; business time is the Europe/Berlin quarter-hour.

## Testing against devices

No hardware is needed: `cargo test -p flexpool-adapters` runs the SunSpec adapter against a small
Modbus fake and the IEC 104 adapter against the iec60870 kit's own station, both recording
everything the adapters send.

## Adding an alarm type

Alarm types are rules: add a `[[rule]]` with a `[rule.alarm]` table to `rules/alarms.toml` (priority,
`respond_minutes`, delays, title/cause/consequence/action in German and English, `{subject}` in the
title), cite a registered source, name the rule in a test, and teach `services/flexpoold/src/alarms.rs`
the condition. An indication without an operator action is not an alarm.

## Changing the API

The OpenAPI document is generated from the code and committed. After changing a route, run
`just openapi` and commit `schemas/openapi/flexpoold.json`.

## Changelog

Every user-visible change adds a line to `CHANGELOG.md` under *Unreleased*.

## Releasing

A person releases. Set `version` in `[workspace.package]`, turn *Unreleased* into
`## [X.Y.Z] - date`, commit, and push the tag `vX.Y.Z`. `.github/workflows/release.yml` then
publishes:

- every crate with `publish = true` to crates.io, through Trusted Publishing (no stored token);
- the binaries, the OpenAPI document and the checksums as a GitHub release;
- the `flexpoold` and `flexrtd` images to GHCR.

A manual run of the workflow rehearses every step without publishing anything.

**A new published crate** has to exist on crates.io before crates.io can trust the workflow
for it, so its first version goes up once by hand:

1. `cargo publish -p <crate> --locked`, with a short-lived token scoped to `publish-new`.
2. On crates.io, under the crate's *Settings → Trusted Publishing*, add GitHub:
   - owner `hupe1980`, repository `flexpool`;
   - workflow `release.yml`, environment `crates-io`.
3. In the same settings, turn on *Require Trusted Publishing*, so no token can publish the
   crate again.
4. Revoke the token.

From then on, the tag publishes the crate like every other one.
