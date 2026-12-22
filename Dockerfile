# syntax=docker/dockerfile:1

# A static executable: Alpine's Rust links musl. The toolchain is rust-toolchain.toml's nightly.
FROM rust:1.100.1-alpine AS build
WORKDIR /src
COPY rust-toolchain.toml ./
RUN rustup toolchain install
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN --mount=type=cache,target=/usr/local/cargo/registry \
	--mount=type=cache,target=/src/target \
	cargo build --release --locked \
	&& cp target/release/gitea-buildkite-bridge /

# Nothing but the executable, the CA certificates and a user that isn't root.
FROM gcr.io/distroless/static-debian13:nonroot
LABEL org.opencontainers.image.source="https://github.com/Vortex-Dimension-Digital/gitea-buildkite-bridge" \
	org.opencontainers.image.description="Run Buildkite builds for Gitea and Forgejo repositories, and report their status back." \
	org.opencontainers.image.licenses="MIT"
COPY --from=build /gitea-buildkite-bridge /
EXPOSE 8080
ENTRYPOINT ["/gitea-buildkite-bridge"]
