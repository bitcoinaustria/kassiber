# The pinned build environment for Kassiber's Linux release binaries.
#
# Release CI and scripts/reproduce.sh build inside this image through
# scripts/release-container.sh, which mounts the checkout at /kassiber and
# Cargo's registry at /cargo. The pinned inputs for Linux x86-64 are:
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

# The base image lacks TLS roots. Before installing anything, bind APT's
# signature-checked indexes to this snapshot. Refresh all three InRelease
# hashes over verified HTTPS when moving SNAPSHOT. Reuse these lists for
# both installs so the package hashes come from the same signed indexes.
RUN set -eux; \
    test -n "$RUST_VERSION"; \
    for suite in jammy jammy-updates jammy-security; do \
      echo "deb https://snapshot.ubuntu.com/ubuntu/$SNAPSHOT $suite main universe"; \
    done > /etc/apt/sources.list; \
    apt_opts=(-o Acquire::Check-Valid-Until=false); \
    apt-get "${apt_opts[@]}" -o Acquire::https::Verify-Peer=false --error-on=any update; \
    lists="/var/lib/apt/lists/snapshot.ubuntu.com_ubuntu_${SNAPSHOT}_dists"; \
    printf '%s  %s\n' \
      c14060cd8c6d625874dfcb9523a35a395bf4865c28b6b6a82569ef326fe92dc6 "${lists}_jammy_InRelease" \
      493abdc02ec0b0deaacc650d69b5f45aea7c866c2016cc2c27e62405252ffb10 "${lists}_jammy-updates_InRelease" \
      7e2f2a7836a0bcc1e7d62f8eeba3bf9c6224f37b53a6eabf57fa2015dcd816a0 "${lists}_jammy-security_InRelease" \
      | sha256sum --strict -c -; \
    DEBIAN_FRONTEND=noninteractive apt-get "${apt_opts[@]}" -o Acquire::https::Verify-Peer=false \
      install -y --no-install-recommends ca-certificates; \
    DEBIAN_FRONTEND=noninteractive apt-get "${apt_opts[@]}" install -y --no-install-recommends \
      curl file gcc g++ libc6-dev libfontconfig1-dev libwayland-dev libxkbcommon-dev \
      libudev-dev libusb-1.0-0-dev libclang-dev linux-libc-dev \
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
