#!/usr/bin/env bash
# Publishes the image of the tag being built (vX.Y.Z → X.Y.Z and latest) for amd64 and
# arm64. GHCR_USERNAME and GHCR_TOKEN are Buildkite secrets: a GitHub user and a token of
# theirs that can write the organization's packages.
set -euo pipefail

image=ghcr.io/vortex-dimension-digital/gitea-buildkite-bridge
version=${BUILDKITE_TAG#v}

echo "$GHCR_TOKEN" | docker login ghcr.io --username "$GHCR_USERNAME" --password-stdin
# Docker's default builder can't produce a multi-platform image.
docker buildx create --use --driver docker-container >/dev/null
docker buildx build --platform linux/amd64,linux/arm64 \
	--tag "$image:$version" --tag "$image:latest" --push .
