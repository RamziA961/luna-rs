ARG BUILD_PROFILE="release"
# Cargo features to enable, e.g. "o11y" for the Prometheus exporter
ARG FEATURES=""

# Stage 1: Build the binary
# The newest Alpine for Rust 1.100. The binary is static, so this needn't match
# the runtime's Alpine.
FROM rust:1.100-alpine3.24 AS builder
ARG BUILD_PROFILE
ARG FEATURES
ARG TARGETARCH

WORKDIR /volume
RUN apk add --no-cache musl-dev pkgconfig cmake make g++ gcc

# Cache dependencies 
RUN mkdir src && echo "fn main() {}" > src/main.rs
COPY Cargo.toml Cargo.lock ./

RUN if [ "$BUILD_PROFILE" = "release" ]; then \
  cargo build --release --features "$FEATURES" --target-dir /volume/target/output; \
  else \
  cargo build --features "$FEATURES" --target-dir /volume/target/output; \
  fi

# Copy source code
COPY src ./src

RUN touch src/main.rs && \
  if [ "$BUILD_PROFILE" = "release" ]; then \
  cargo build --release --features "$FEATURES" --target-dir /volume/target/output; \
  else \
  cargo build --features "$FEATURES" --target-dir /volume/target/output; \
  fi


# Stage 2: the runtime tools (ffmpeg, yt-dlp, deno), without the bot
FROM alpine:3.25 AS runtime
WORKDIR /app

SHELL ["/bin/ash", "-o", "pipefail", "-c"]

RUN apk add --no-cache \
  ca-certificates \
  openssl \
  ffmpeg \
  python3 \
  curl \
  deno

RUN curl -L https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp -o /usr/local/bin/yt-dlp \
  && chmod a+rx /usr/local/bin/yt-dlp

# yt-dlp solves YouTube's JavaScript challenges with deno, its default runtime,
# so it needs no configuration.
RUN yt-dlp --version && deno --version

CMD ["./luna-rs"]

# A binary compiled outside Docker, e.g. cross-compiled for the Raspberry Pi by
# scripts/deploy.sh. Build with `--target prebuilt` from a context holding only
# the `luna-rs` binary.
FROM runtime AS prebuilt
COPY luna-rs .

# The default: the binary from the builder stage.
FROM runtime
ARG BUILD_PROFILE
COPY --from=builder /volume/target/output/${BUILD_PROFILE}/luna-rs .
