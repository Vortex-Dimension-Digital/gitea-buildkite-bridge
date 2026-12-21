# Contributing

Issues and pull requests are welcome. For anything bigger than a fix, open an issue first so we
can agree on the approach.

## Setup

[mise](https://mise.jdx.dev) installs the pinned toolchain (Bun and cocogitto):

```sh
mise install
bun install
bun run check   # lint, formatting, types and tests: what CI runs
bun run lint:fix
```

The code runs on Bun with no runtime dependencies, and stays that way unless there's a strong
reason. `src/app.test.ts` runs the bridge against fake Buildkite and Gitea APIs: a change of
behaviour comes with a test there or next to the code it changes.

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
as `X.Y.Z` and `latest` (`.buildkite/publish.sh`).

## Keeping versions in step

Bun's version lives in `mise.toml`, `packageManager` and `@types/bun` in `package.json`,
`BUN_VERSION` in the `Dockerfile` and the check's image in `.buildkite/pipeline.yml`. Bump them
together.
