# The image build-release.sh runs in for Linux: Ubuntu 22.04, whose glibc 2.35 is the oldest the
# archive supports, with Rust and what the C libraries of its programs need. No Swift.
#
#   docker build -t compote-release -f scripts/release.Dockerfile scripts
FROM ubuntu:22.04

RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        ca-certificates curl g++ cmake ninja-build pkg-config libclang-dev python3 \
    && rm -rf /var/lib/apt/lists/*

# rustup checks the toolchain it downloads against the hashes of Rust's release.
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.95.0 --no-modify-path \
    && chmod -R a+rwX /opt/rustup /opt/cargo
