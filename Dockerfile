FROM rust:1-slim-bookworm AS build
WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY assets ./assets
COPY data/quotes.json ./data/quotes.json
COPY data/labels.json ./data/labels.json
COPY data/model-accuracy.json ./data/model-accuracy.json

RUN cargo build --release

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 rackcite \
    && useradd --system --uid 10001 --gid rackcite --no-create-home rackcite

WORKDIR /app

COPY --from=build /app/target/release/rackcite /app/rackcite
COPY data/quotes.json /app/data/quotes.json

RUN chown -R rackcite:rackcite /app/data

ENV PORT=4020
EXPOSE 4020

USER rackcite

CMD ["/app/rackcite"]
