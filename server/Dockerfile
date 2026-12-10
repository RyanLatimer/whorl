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
# The program and the web app live in /opt/whorl, writable by the server, so it
# can update itself in place (POST /api/update); the update lasts as long as
# the container does, and a rebuilt image brings its own copies.
RUN useradd --system --home-dir /var/lib/whorl whorl \
    && mkdir -p /data /opt/whorl \
    && chown whorl /data /opt/whorl
COPY --from=builder /whorl-server /opt/whorl/whorl-server
COPY --from=web /src/server/web /opt/whorl/web
RUN ln -s /opt/whorl/whorl-server /usr/local/bin/whorl-server \
    && chown -R whorl:whorl /opt/whorl

ENV WHORL_DATA=/data \
    WHORL_PORT=8080 \
    WHORL_LISTEN=0.0.0.0 \
    WHORL_WEB=/opt/whorl/web
VOLUME ["/data"]
EXPOSE 8080
USER whorl
CMD ["whorl-server"]
