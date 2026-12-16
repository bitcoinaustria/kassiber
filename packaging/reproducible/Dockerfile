# The pinned build environment for Kassiber's Linux release binaries.
#
# Release CI and scripts/reproduce.sh build inside this image through
# scripts/release-container.sh, which mounts the checkout at /kassiber and
# Cargo's registry at /cargo. Every input is pinned, so anyone can rebuild a
# release and get the same bytes:
#   - the base image by digest (Ubuntu 22.04 is the glibc 2.35 floor the deb,
#     rpm and AppImage declare);
#   - the system packages (the C compiler that builds SQLCipher and OpenSSL)
#     by an Ubuntu archive snapshot;
#   - rustup by version and checksum; the Rust toolchain comes from
#     rust-toolchain.toml (the RUST_VERSION build argument).
# See docs/reference/rust-packaging.md#reproducibility.
FROM ubuntu:22.04@sha256:bac26e1aea1b05d776ee5ea7e107282e40418d3c44270a0e736f12554c5213a1

ARG SNAPSHOT=20261215T000000Z
ARG RUSTUP_VERSION=1.29.3
ARG RUSTUP_SHA256=b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55
ARG RUST_VERSION

SHELL ["/bin/bash", "-o", "pipefail", "-c"]

# apt checks every package against Ubuntu's signing key, so fetching
# ca-certificates before TLS can be verified is safe; everything after uses
# verified TLS. Old snapshots outlive their Release files' Valid-Until.
RUN set -eux; \
    test -n "$RUST_VERSION"; \
    for suite in jammy jammy-updates jammy-security; do \
      echo "deb https://snapshot.ubuntu.com/ubuntu/$SNAPSHOT $suite main universe"; \
    done > /etc/apt/sources.list; \
    apt_opts=(-o Acquire::Check-Valid-Until=false); \
    apt-get "${apt_opts[@]}" -o Acquire::https::Verify-Peer=false update; \
    DEBIAN_FRONTEND=noninteractive apt-get "${apt_opts[@]}" -o Acquire::https::Verify-Peer=false \
      install -y --no-install-recommends ca-certificates; \
    apt-get "${apt_opts[@]}" update; \
    DEBIAN_FRONTEND=noninteractive apt-get "${apt_opts[@]}" install -y --no-install-recommends \
      curl file gcc g++ libc6-dev libfontconfig1-dev libwayland-dev libxkbcommon-dev \
      make perl pkg-config; \
    rm -rf /var/lib/apt/lists/*

ENV RUSTUP_HOME=/opt/rustup \
    PATH=/opt/cargo/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
RUN set -eux; \
    curl -fsSL -o /tmp/rustup-init \
      "https://static.rust-lang.org/rustup/archive/$RUSTUP_VERSION/x86_64-unknown-linux-gnu/rustup-init"; \
    echo "$RUSTUP_SHA256  /tmp/rustup-init" | sha256sum -c -; \
    chmod 755 /tmp/rustup-init; \
    CARGO_HOME=/opt/cargo /tmp/rustup-init -y --no-modify-path --profile minimal \
      --default-toolchain "$RUST_VERSION" --component rustfmt --component clippy; \
    rm /tmp/rustup-init; \
    chmod -R a+rX /opt/rustup /opt/cargo
