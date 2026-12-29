FROM rust:1-trixie AS build
# Tashkilot sertifikatlari (bo'lsa); docker/sertifikat.ps1 ga qarang.
COPY docker/certs/ /usr/local/share/ca-certificates/
RUN update-ca-certificates
RUN rustup target add wasm32-unknown-unknown
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo xtask build && cp target/release/yergis /yergis

FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=build /yergis /yergis
ENV YERGIS_LISTEN=0.0.0.0:8080
EXPOSE 8080
ENTRYPOINT ["/yergis"]
CMD ["serve"]
