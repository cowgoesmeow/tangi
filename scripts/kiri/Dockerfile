# Rust 1.100.1 slim-trixie. Never copy project sources into the image.
FROM rust@sha256:391b75c3f92c9be38199a8c5b93a4e05394f1b33e288aac99f327706f918a578
RUN apt-get update && apt-get install -y --no-install-recommends \
    gcc libc6-dev \
    gcc-mingw-w64-x86-64-posix wine64 gcc-aarch64-linux-gnu libc6-dev-arm64-cross qemu-user \
    && rm -rf /var/lib/apt/lists/*
