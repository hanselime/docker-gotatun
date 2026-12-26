FROM docker.io/library/rust:1.95.0-alpine AS build
RUN apk add --no-cache cmake g++ git linux-headers make musl-dev perl

ARG LTO=true
ARG CODEGEN_UNITS=1
ENV CARGO_PROFILE_RELEASE_LTO=$LTO CARGO_PROFILE_RELEASE_CODEGEN_UNITS=$CODEGEN_UNITS

# The official binaries lack `daita-uapi`.
ARG GOTATUN_VERSION=v0.11.0
ARG GOTATUN_COMMIT=5cd41ce414c4bfb805f58f29cebc8f2eac9e73ee
WORKDIR /src/gotatun
RUN git clone --quiet --depth 1 --branch "$GOTATUN_VERSION" https://github.com/mullvad/gotatun . \
 && test "$(git rev-parse HEAD)" = "$GOTATUN_COMMIT" \
 && cargo build --release --locked -p gotatun-cli --features gotatun/daita-uapi

WORKDIR /src/daita
COPY daita/ .
RUN cargo build --release --locked

FROM docker.io/library/alpine:3.25
RUN apk add --no-cache bash iproute2 iptables libqrencode-tools wireguard-tools
COPY --from=build /src/gotatun/target/release/gotatun /src/daita/target/release/daita /usr/local/bin/
COPY --from=build /src/gotatun/LICENSE /src/gotatun/LICENSE-CLOUDFLARE /usr/share/licenses/gotatun/
COPY entrypoint.sh /entrypoint.sh
COPY show-qr /usr/local/bin/show-qr
EXPOSE 51820/udp
VOLUME /config
ENTRYPOINT ["/entrypoint.sh"]
