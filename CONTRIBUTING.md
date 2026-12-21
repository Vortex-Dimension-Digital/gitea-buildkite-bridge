# Contributing

Issues and pull requests are welcome. For anything bigger than a fix, open an issue first so we
can agree on the approach.

## Setup

[mise](https://mise.jdx.dev) installs the pinned toolchain: Rust (a nightly, see below), the
[mold](https://github.com/rui314/mold) linker, cargo-deny and cocogitto.

```sh
mise install
mise run check   # formatting, Clippy, tests and the dependency rules: what CI runs
mise run fmt
```

The linker driver is the system's C compiler (`cc`). On NixOS, the flake's dev shell brings it:
`nix develop -c mise run check`.

### Why nightly

The toolchain is a dated nightly, pinned in `rust-toolchain.toml` and `mise.toml` (a test checks
that both agree), for two things stable doesn't have: the parallel front end (`-Z threads`, set in
`mise.toml` with mold) and rustfmt's unstable options (`rustfmt.toml`). The code itself uses no
unstable feature. Bump the date in both files together, and check that the nightly has `clippy`
and `rustfmt`.

## Code

- Clippy's pedantic lints are on, and CI denies every warning. `unsafe` is forbidden.
- `tests/bridge.rs` runs the bridge against fake Buildkite and Gitea APIs: a change of behaviour
  comes with a test there, or next to the code it changes.
- New dependencies have to pass `cargo deny` (`deny.toml`): permissive licences, crates.io only,
  no known vulnerabilities.

## Commits

[Conventional Commits](https://www.conventionalcommits.org) (`feat:`, `fix:`, `docs:`…): the
release notes and the next version come from them.

## Releases

Maintainers release from an up-to-date, clean `main` with [cocogitto](https://docs.cocogitto.io)
(configured in `cog.toml`; needs the GitHub CLI, signed in):

```sh
cog bump --auto            # or --patch, --minor, --major
cog bump --auto --dry-run  # only prints the next version
```

It pushes the tag `vX.Y.Z` and creates the GitHub release with its notes. Buildkite builds the
tag and, once the checks pass, publishes `ghcr.io/vortex-dimension-digital/gitea-buildkite-bridge`
as `X.Y.Z` and `latest` (`.buildkite/publish.sh`). The image is a static executable for amd64 and
arm64, cross-compiled with [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild)
(`Dockerfile`).
