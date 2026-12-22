# gitea-buildkite-bridge

Run [Buildkite](https://buildkite.com) builds for [Gitea](https://about.gitea.com) and
[Forgejo](https://forgejo.org) repositories, and see how they went in Gitea as commit statuses.

Buildkite starts builds from GitHub, GitLab and Bitbucket by itself. For any other Git server
the wiring is yours: something has to call Buildkite's API when code is pushed, and something has
to tell the Git server how the build went. This bridge does both for Gitea and Forgejo. It is one
small, stateless program, a static executable of a few megabytes: no database, and no list of
repositories to keep.

```
                 push, tag, pull request                       create build
  Gitea  ──────────────────────────────────▶  bridge  ──────────────────────────────▶  Buildkite
         ◀──────────────────────────────────          ◀──────────────────────────────
                    commit status                           build webhooks
```

- **Gitea → Buildkite.** Gitea sends its webhooks to `POST /gitea`. The bridge checks their
  signature, finds the Buildkite pipelines whose repository is that Gitea repository (by its HTTPS
  or SSH URL) and creates a build in each one.
- **Buildkite → Gitea.** Buildkite sends its build webhooks to `POST /buildkite`. The bridge checks
  their signature, finds the Gitea repository the pipeline builds and sets the commit status
  `buildkite/<pipeline>` on the build's commit, linked to the build.

A pipeline is wired as soon as its repository URL is a Gitea repository's: there is nothing to
configure per repository in the bridge.

## What gets built

| Gitea event                                   | Buildkite build                                                                                                                                                                                                                                |
| --------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Push to a branch                              | The pushed commit, on that branch, with its message and author.                                                                                                                                                                                |
| Push of a tag                                 | The tagged commit (annotated tags included), with `branch` set to the tag's name and `BUILDKITE_TAG` in the build's environment.                                                                                                               |
| Pull request opened, reopened or synchronized | The head commit, on the head branch, with the pull request's number, base branch and labels, if that branch is the repository's own. `BUILDKITE_REFSPEC=refs/pull/<number>/head` in the build's environment tells the agent where to fetch it. |
| Deletion of a branch or tag, any other event  | Nothing.                                                                                                                                                                                                                                       |

Pull requests from forks, or opened with [AGit](https://docs.gitea.com/usage/issues-prs/agit/), aren't built:
anyone who can read the repository can open one, and a build would run their code on your agents,
within reach of your secrets. To build one, push its branch to the repository.

Builds still go through the pipeline's own rules: when Buildkite turns one down (a branch filter,
`[skip ci]` in the message, a build conditional…), the bridge answers with Buildkite's reason,
not an error.

A push to a branch with an open pull request starts two builds: one for the push, one for the pull
request. The Gitea webhook's branch filter decides which branches get built on push (see
[Gitea webhook](#4-gitea-webhook)).

## Commit statuses

| Buildkite build                   | Gitea commit status |
| --------------------------------- | ------------------- |
| Scheduled, running                | `pending`           |
| Blocked (waiting on a block step) | `pending`           |
| Passed                            | `success`           |
| Failing, failed                   | `failure`           |
| Canceled                          | `error`             |
| Skipped, not run                  | `skipped`           |

The status's context is `buildkite/<pipeline slug>`, its description says how the build went
(`Build #12 passed`) and it links to the build. Builds started in Buildkite itself, such as
scheduled builds or the **New Build** button, get statuses too, once their commit is known.

## Setup

### 1. Tokens and secrets

- **A Buildkite API access token** for your organization, with the scopes `read_pipelines` and
  `write_builds` (_Personal Settings → API Access Tokens_).
- **A Gitea access token** of a user that can write to the repositories, with the scope
  `write:repository` (_Settings → Applications_). A bot user of its own is a good fit.
- **Two random secrets**, one for each webhook: `openssl rand -hex 32`.

### 2. Run the bridge

The image is `ghcr.io/vortex-dimension-digital/gitea-buildkite-bridge`: one static executable on
[distroless](https://github.com/GoogleContainerTools/distroless), under 10 MB, for x86-64 (on arm64,
build it from the `Dockerfile`). It is tagged with every release (`0.1.0`) and `latest`:

```sh
docker run -d --name gitea-buildkite-bridge -p 8080:8080 \
  -e GITEA_URL=https://gitea.example.com \
  -e GITEA_TOKEN=<gitea token> \
  -e GITEA_WEBHOOK_SECRET=<first secret> \
  -e BUILDKITE_ORGANIZATION=<organization slug> \
  -e BUILDKITE_API_TOKEN=<buildkite token> \
  -e BUILDKITE_WEBHOOK_TOKEN=<second secret> \
  ghcr.io/vortex-dimension-digital/gitea-buildkite-bridge:latest
```

Gitea has to reach `/gitea`, and Buildkite has to reach `/buildkite` from the internet, over HTTPS:
put the bridge behind your reverse proxy. `GET /health` answers `ok` for health checks.

### 3. Buildkite pipeline

Create the pipeline, or edit it, with the Gitea repository's URL as its repository, HTTPS or SSH
(_Pipeline Settings → General → Repository_). Its steps upload the pipeline from the repository,
as usual: `buildkite-agent pipeline upload`.

Your agents need read access to the repository to check it out, for example with a deploy key.

### 4. Gitea webhook

In the repository's settings, or the organization's to cover all its repositories at once, add a
webhook (_Webhooks → Add webhook → Gitea_; on Forgejo, _Forgejo_):

- **Target URL:** `https://bridge.example.com/gitea`
- **HTTP method:** `POST`, **content type:** `application/json`
- **Secret:** the first secret (`GITEA_WEBHOOK_SECRET`)
- **Trigger on:** _Custom events_: _Push_, _Pull Request_ and _Pull Request Synchronized_
- **Branch filter:** the pushes to build. Gitea matches branches by name and tags by their full ref,
  so `{main,refs/tags/v*}` builds pushes to `main` and `v*` tags. Pull requests aren't filtered.

Gitea and Forgejo don't deliver webhooks to private addresses unless told to. If the bridge has one,
allow it in the server's `app.ini`: `ALLOWED_HOST_LIST`, under `[webhook]` or, since Gitea 28,
under `[security]`. It takes `private`, `loopback` or a CIDR range.

### 5. Buildkite webhook

In _Organization Settings → Notification Services_, add a **Webhook**:

- **Webhook URL:** `https://bridge.example.com/buildkite`
- **Token:** the second secret (`BUILDKITE_WEBHOOK_TOKEN`), sent as an **HMAC signature**. By
  default Buildkite sends the token itself, which the bridge refuses
- **Events:** `build.scheduled`, `build.running`, `build.failing`, `build.finished` and
  `build.skipped`
- **Pipelines:** all, or the ones that build Gitea repositories

### Checking it works

The bridge answers every delivery with what it did, or why it did nothing:

```json
{
	"event": "push",
	"repository": "acme/app",
	"commit": "9fceb02d0ae598e95dc970b74767f19372d61af8",
	"builds": [{ "pipeline": "app", "number": 12, "url": "https://buildkite.com/acme/app/builds/12" }]
}
```

Gitea shows those answers under the webhook's _Recent Deliveries_, and Buildkite under the
webhook's _Request logs_. The bridge logs them too, one line each. When Buildkite or Gitea
fails, the bridge answers `502` with the error, and the delivery shows as failed: redeliver it
from Gitea once fixed.

## Configuration

Environment variables, or the matching flags (`gitea-buildkite-bridge --help`). All are required
except `PORT`:

| Variable                  | Value                                                                          |
| ------------------------- | ------------------------------------------------------------------------------ |
| `GITEA_URL`               | Base URL of the Gitea or Forgejo instance, such as `https://gitea.example.com` |
| `GITEA_TOKEN`             | Gitea access token with `write:repository`                                     |
| `GITEA_WEBHOOK_SECRET`    | Secret of the Gitea webhooks                                                   |
| `BUILDKITE_ORGANIZATION`  | Slug of the Buildkite organization, as in `buildkite.com/<slug>`               |
| `BUILDKITE_API_TOKEN`     | Buildkite API access token with `read_pipelines` and `write_builds`            |
| `BUILDKITE_WEBHOOK_TOKEN` | Token of the Buildkite webhook notification service                            |
| `PORT`                    | Port to listen on. Default `8080`                                              |

One bridge serves one Gitea instance and one Buildkite organization. `RUST_LOG` filters the logs
(`info` by default).

The bridge trusts the CA certificates of the system, which the image carries. For a Gitea behind a
private CA, set `SSL_CERT_FILE` to a PEM bundle with your CA and the public ones: it replaces the
system's certificates, and Buildkite's API needs a public one.

## Security

- Every delivery's HMAC-SHA256 signature is verified before it's read; without a valid one, it gets
  `401`. A Buildkite signature older than five minutes is refused, so a captured delivery can't be
  replayed.
- Only code from people who can push to the repository is built: see
  [What gets built](#what-gets-built).
- Whoever holds the Gitea webhook secret can start builds of any commit, branch or tag in the
  pipelines that build Gitea repositories, release builds included. Guard it like the
  Buildkite token: set on an organization webhook, repository admins never see it.
- The tokens only go to `GITEA_URL` and `api.buildkite.com`: the bridge follows no redirects. Set
  `GITEA_URL` to the address that answers, with `https://` if Gitea redirects to it.
- Give each token only the scopes above, and pass the secrets as environment variables rather than
  flags, which other users of the machine can read in the process list.
- Only `/buildkite` has to be reachable from the internet; keep `/gitea` reachable from Gitea only
  if you can.

Report vulnerabilities privately: see [SECURITY.md](SECURITY.md).

## Development

The bridge is written in Rust, on a pinned nightly toolchain, and links with
[mold](https://github.com/rui314/mold). [mise](https://mise.jdx.dev) brings all of it:

```sh
mise install     # Rust, mold, cargo-deny and cocogitto, as mise.toml and mise.lock pin them
mise run check   # formatting, Clippy, tests and the dependency rules: what CI runs
mise run dev     # runs the bridge; it needs the environment variables above
```

The linker driver is the system's C compiler. On NixOS, run the tasks in the flake's dev shell,
which brings it: `nix develop -c mise run check`.

See [CONTRIBUTING.md](CONTRIBUTING.md) for the conventions and releases.

## License

[MIT](LICENSE)
