# syntax=docker/dockerfile:1
# Keep in step with mise.toml.
ARG BUN_VERSION=1.5.0

# Bun cross-compiles, so the build runs on the builder's own platform for every target.
FROM --platform=$BUILDPLATFORM oven/bun:${BUN_VERSION}-slim AS build
ARG TARGETARCH
WORKDIR /app
COPY src ./src
RUN case "$TARGETARCH" in \
		amd64) target=bun-linux-x64-baseline ;; \
		arm64) target=bun-linux-arm64 ;; \
		*) echo "unsupported architecture: $TARGETARCH" >&2; exit 1 ;; \
	esac \
	&& bun build --compile --production --target="$target" \
		--outfile /gitea-buildkite-bridge src/main.ts

# One executable that carries the Bun runtime: it needs glibc and nothing else.
FROM gcr.io/distroless/base-nossl-debian13:nonroot
LABEL org.opencontainers.image.source="https://github.com/Vortex-Dimension-Digital/gitea-buildkite-bridge" \
	org.opencontainers.image.description="Run Buildkite builds for Gitea and Forgejo repositories, and report their status back." \
	org.opencontainers.image.licenses="MIT"
COPY --from=build /gitea-buildkite-bridge /gitea-buildkite-bridge
EXPOSE 8080
ENTRYPOINT ["/gitea-buildkite-bridge"]
