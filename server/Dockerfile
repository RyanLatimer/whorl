FROM rust:1-slim-bookworm AS builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked \
    && cp target/release/whorl-server /whorl-server

FROM debian:bookworm-slim
RUN useradd --system --home-directory /var/lib/whorl whorl \
    && mkdir -p /data \
    && chown whorl /data
COPY --from=builder /whorl-server /usr/local/bin/whorl-server

ENV WHORL_DATA=/data \
    WHORL_PORT=8080 \
    WHORL_LISTEN=0.0.0.0
VOLUME ["/data"]
EXPOSE 8080
USER whorl
CMD ["whorl-server"]
