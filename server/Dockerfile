# Build from the repo root, so the web app (Whorl itself, for the browser) can be built too:
#   docker build -f server/Dockerfile .
FROM rust:1-slim-bookworm AS builder
WORKDIR /src/server
COPY server/Cargo.toml server/Cargo.lock ./
COPY server/src ./src
RUN cargo build --release --locked \
    && cp target/release/whorl-server /whorl-server

FROM rust:1-slim-bookworm AS web
RUN apt-get update && apt-get install -y --no-install-recommends python3 brotli binaryen \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs ./
COPY src ./src
COPY assets ./assets
COPY tools/web.sh tools/index.html tools/sw.js ./tools/
RUN rustup target add wasm32-unknown-unknown \
    && version=$(python3 -c 'import tomllib; print(next(p["version"] for p in tomllib.load(open("Cargo.lock","rb"))["package"] if p["name"]=="wasm-bindgen"))') \
    && cargo install wasm-bindgen-cli --version "$version" --locked \
    && ./tools/web.sh

FROM debian:bookworm-slim
RUN useradd --system --home-directory /var/lib/whorl whorl \
    && mkdir -p /data \
    && chown whorl /data
COPY --from=builder /whorl-server /usr/local/bin/whorl-server
COPY --from=web /src/server/web /web

ENV WHORL_DATA=/data \
    WHORL_PORT=8080 \
    WHORL_LISTEN=0.0.0.0 \
    WHORL_WEB=/web
VOLUME ["/data"]
EXPOSE 8080
USER whorl
CMD ["whorl-server"]
