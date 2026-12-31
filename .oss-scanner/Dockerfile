# Build image for an offline security audit of Kassiber, in the layout
# Anthropic's OSS Scanner expects (https://red.anthropic.com/oss-scanner/):
# the checkout, with its git history, at /src and everything built. The build
# has network access; whatever runs in the image afterwards has none.
#
# Build it from a fresh clone, not a worktree: fetching the locked test data
# needs the .git directory and an `origin` remote. A shallow clone is enough
# and skips several gigabytes of recorded test data history.
#
#   git clone --depth 1 https://github.com/bitcoinaustria/kassiber /tmp/kassiber-audit
#   docker build -f /tmp/kassiber-audit/.oss-scanner/Dockerfile -t kassiber-audit /tmp/kassiber-audit
#   docker run --rm -it --network none kassiber-audit bash
FROM rust:1-trixie

ENV DEBIAN_FRONTEND=noninteractive \
    RUST_BACKTRACE=1 \
    CARGO_INCREMENTAL=0 \
    CARGO_PROFILE_DEV_DEBUG=0 \
    CARGO_PROFILE_TEST_DEBUG=0

# SQLCipher and OpenSSL are compiled from source (cc, make, perl). Poppler and
# Bubblewrap are the document readers' runtime tools; the -dev packages are the
# desktop app's Linux build libraries.
RUN apt-get update && apt-get install -y --no-install-recommends \
      bubblewrap build-essential ca-certificates git jq perl pkg-config poppler-utils python3 \
      libfontconfig1-dev libudev-dev libwayland-dev libxkbcommon-dev \
    && rm -rf /var/lib/apt/lists/*

COPY . /src
WORKDIR /src

# The toolchain rust-toolchain.toml pins, so a bump there needs no change here.
RUN rustup toolchain install "$(sed -n 's/^channel *= *"\([^"]*\)".*/\1/p' rust-toolchain.toml)" \
      --profile minimal --component rustfmt --component clippy

RUN git config --global --add safe.directory /src && scripts/fetch-test-data.sh

RUN cargo fetch --locked \
    && cargo fetch --locked --manifest-path crates/kassiber-desktop/Cargo.toml

# Same feature sets as scripts/quality-gate.sh, so its test commands reuse
# these builds. The test-harness binary comes last and stays at
# target/debug/kassiber; the release binary is the product as shipped.
RUN cargo build --locked --release -p kassiber
RUN cargo test --locked --workspace --features kassiber-journals/test-harness --no-run \
    && cargo test --locked -p kassiber --features test-harness --no-run \
    && cargo build --locked -p kassiber --features test-harness
RUN cargo test --locked --manifest-path crates/kassiber-desktop/Cargo.toml --no-run

ENV CARGO_NET_OFFLINE=true \
    KASSIBER_NO_EGRESS=1 \
    KASSIBER_DISABLE_UPDATE_CHECK=1

# A quick check that the image works. The full suites take far longer.
RUN timeout 10m cargo test --locked -p kassiber-envelope -p kassiber-imports -p kassiber-secrets \
    || echo "WARNING: tests reported failures; the image is still usable offline"
