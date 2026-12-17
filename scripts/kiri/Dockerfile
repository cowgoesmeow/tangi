# cargo-zigbuild 0.25, Zig 0.16 and the macOS 11.3 SDK. Never copy project sources into the image.
FROM ghcr.io/rust-cross/cargo-zigbuild@sha256:ea4ead607c097ff56803a672b2c6516ae231fa104fe75002b21c44865e4756b5
RUN apt-get update && apt-get install -y --no-install-recommends \
    gcc-mingw-w64-x86-64-posix wine64 qemu-user libc6-arm64-cross libgcc-s1-arm64-cross \
    && rm -rf /var/lib/apt/lists/*
