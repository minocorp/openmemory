FROM rust:1.100-alpine AS build
RUN apk add --no-cache ca-certificates cmake g++ linux-headers make musl-dev perl
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
RUN cargo build --release --locked \
 && install -D target/release/openmemory /out/openmemory \
 && install -d /out/data

FROM scratch AS binary
COPY --from=build /out/openmemory /

FROM scratch
COPY --from=build /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --from=build /out/openmemory /
COPY --from=build --chown=10001:10001 /out/data /data
USER 10001:10001
ENV OPENMEMORY_DATA=/data OPENMEMORY_LISTEN=0.0.0.0:6366
VOLUME /data
EXPOSE 6366
HEALTHCHECK --start-period=10s --start-interval=1s CMD ["/openmemory", "health"]
ENTRYPOINT ["/openmemory"]
CMD ["serve"]
