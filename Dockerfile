FROM rust:1.89-alpine AS builder

WORKDIR /app

RUN apk add --no-cache musl-dev

COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY public ./public
RUN cargo build --release --locked

FROM alpine:3.19 AS runner

RUN apk add --no-cache ca-certificates

WORKDIR /app
COPY --from=builder /app/target/release/rust-wake-on-the-lan /app/rust-wake-on-the-lan

ARG PORT=3000
EXPOSE ${PORT}
ENTRYPOINT ["/app/rust-wake-on-the-lan"]
