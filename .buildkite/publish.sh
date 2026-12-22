#!/usr/bin/env bash
# Publishes the image of the tag being built (vX.Y.Z → X.Y.Z and latest). GHCR_USERNAME and
# GHCR_TOKEN are Buildkite secrets: a GitHub user and a token of theirs that can write the
# organization's packages.
set -euo pipefail

image=ghcr.io/vortex-dimension-digital/gitea-buildkite-bridge
version=${BUILDKITE_TAG#v}

echo "$GHCR_TOKEN" | docker login ghcr.io --username "$GHCR_USERNAME" --password-stdin
docker build --tag "$image:$version" --tag "$image:latest" --push .
