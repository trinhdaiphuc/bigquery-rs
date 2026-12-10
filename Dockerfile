# Stage 1: Builder
FROM rust:slim-trixie AS builder

RUN apt-get update && apt-get install -y \
    build-essential \
    cmake \
    libssl-dev \
    libcurl4-openssl-dev \
    pkg-config \
    protobuf-compiler

WORKDIR /usr/src/bigquery-rs

# Copy project files
COPY Cargo.toml Cargo.lock ./
COPY src ./src

# Build the application
RUN cargo build --release

# Strip the binary
RUN strip target/release/bigquery-rs

# Stage 2: Final
FROM gcr.io/distroless/cc-debian13

# Copy the binary
COPY --from=builder --chmod=0755 /usr/src/bigquery-rs/target/release/bigquery-rs /bigquery-rs

EXPOSE 4588
ENTRYPOINT ["/bigquery-rs"]
