# syntax=docker/dockerfile:1

# A static (musl) executable for each platform, built on the builder's own: zig compiles
# aws-lc's C and links, for any target. Rust is the nightly of rust-toolchain.toml.
FROM --platform=$BUILDPLATFORM rust:1.100.1-slim-trixie AS build
ARG BUILDARCH
# Bumping either one: their checksums for x86_64 and aarch64 go below too. Zig comes from one of
# its community mirrors, as ziglang.org asks of CI (and is slow), and from there if that fails.
ARG ZIG_VERSION=0.17.1
ARG CARGO_ZIGBUILD_VERSION=0.25.1
RUN apt-get update \
	&& apt-get install --yes --no-install-recommends curl xz-utils \
	&& rm -rf /var/lib/apt/lists/* \
	&& case "$BUILDARCH" in \
		amd64) arch=x86_64 \
			zig_sha256=3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a \
			zigbuild_sha256=58b40e7992d49d967f0f024577d608524ef10dc125ea6edc5aa9ab5828c80ecd ;; \
		arm64) arch=aarch64 \
			zig_sha256=a1546d5646eb184437918d6635ca6b762a0e889eac09cef720ee7a1ed3fe7795 \
			zigbuild_sha256=87ebabb438bd71cc31c1a8602dd9e1d7c227f84aa120f85d57b3477d3bab9c38 ;; \
		*) echo "no zig for a $BUILDARCH builder" >&2; exit 1 ;; \
	esac \
	&& zig="zig-$arch-linux-$ZIG_VERSION.tar.xz" \
	&& { curl --fail --silent --show-error --location --output /tmp/zig.tar.xz "https://zig.linus.dev/zig/$zig" \
		|| curl --fail --silent --show-error --location --output /tmp/zig.tar.xz "https://ziglang.org/download/$ZIG_VERSION/$zig"; } \
	&& echo "$zig_sha256  /tmp/zig.tar.xz" | sha256sum --check --quiet \
	&& mkdir /opt/zig \
	&& tar --extract --file /tmp/zig.tar.xz --directory /opt/zig --strip-components 1 \
	&& curl --fail --silent --show-error --location --output /tmp/zigbuild.tar.xz \
		"https://github.com/rust-cross/cargo-zigbuild/releases/download/v$CARGO_ZIGBUILD_VERSION/cargo-zigbuild-$arch-unknown-linux-gnu.tar.xz" \
	&& echo "$zigbuild_sha256  /tmp/zigbuild.tar.xz" | sha256sum --check --quiet \
	&& tar --extract --file /tmp/zigbuild.tar.xz --directory /usr/local/bin --strip-components 1 \
		"cargo-zigbuild-$arch-unknown-linux-gnu/cargo-zigbuild" \
	&& rm /tmp/zig.tar.xz /tmp/zigbuild.tar.xz
ENV PATH=/opt/zig:$PATH

WORKDIR /src
COPY rust-toolchain.toml ./
RUN rustup toolchain install
COPY Cargo.toml Cargo.lock ./
COPY src ./src
ARG TARGETARCH
RUN --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
	--mount=type=cache,target=/src/target,sharing=locked \
	case "$TARGETARCH" in \
		amd64) target=x86_64-unknown-linux-musl ;; \
		arm64) target=aarch64-unknown-linux-musl ;; \
		*) echo "unsupported architecture: $TARGETARCH" >&2; exit 1 ;; \
	esac \
	&& cargo zigbuild --release --locked --target "$target" \
	&& cp "target/$target/release/gitea-buildkite-bridge" /gitea-buildkite-bridge

# Nothing but the executable, the CA certificates and a user that isn't root.
FROM gcr.io/distroless/static-debian13:nonroot
LABEL org.opencontainers.image.source="https://github.com/Vortex-Dimension-Digital/gitea-buildkite-bridge" \
	org.opencontainers.image.description="Run Buildkite builds for Gitea and Forgejo repositories, and report their status back." \
	org.opencontainers.image.licenses="MIT"
COPY --from=build /gitea-buildkite-bridge /gitea-buildkite-bridge
EXPOSE 8080
ENTRYPOINT ["/gitea-buildkite-bridge"]
