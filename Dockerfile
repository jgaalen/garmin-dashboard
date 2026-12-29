FROM rust:1.100-slim-trixie AS map
WORKDIR /assets
ADD https://registry.npmjs.org/maplibre-gl/-/maplibre-gl-5.24.2.tgz /tmp/map.tgz
RUN test "$(sha512sum /tmp/map.tgz | cut -d' ' -f1)" = "$(echo 'DDk/s+91kHQ7FTz967meLpVdb1+H0g8Sn6izPaT7Mlm2LUcOk+VqcMjiTxoMuWsnvTnrkcIEgDSx7hIVAcqWWQ==' | base64 -d | od -An -tx1 -v | tr -d ' \n')" \
    && tar -xOzf /tmp/map.tgz package/dist/maplibre-gl.js > map.js \
    && tar -xOzf /tmp/map.tgz package/LICENSE.txt > LICENSE.txt

FROM rust:1.100-slim-trixie AS deps
WORKDIR /app
ENV CARGO_BUILD_JOBS=3
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src && echo 'fn main(){}' >src/main.rs && cargo build --locked --release

FROM deps AS build
COPY schema.json ./
COPY src/ src/
RUN touch src/main.rs && cargo test --release --locked && cargo build --release --locked
RUN <<'RUNTIME'
set -eu
mkdir -p /runtime/data/session /runtime/data/db /runtime/bin /runtime/tmp
chmod 1777 /runtime/tmp
chown -R 1000:1000 /runtime/data
chmod 700 /runtime/data/session /runtime/data/db
cp -L /bin/sh /runtime/bin/sh
cp -a --parents /usr/bin/du /etc/nsswitch.conf /etc/passwd /etc/group /runtime/
ldd /app/target/release/garmin-dashboard /bin/sh /usr/bin/du | awk '/=> \// {print $3} $1 ~ /^\// && $1 !~ /:$/ {print $1}' | sort -u > /tmp/libraries
while read -r lib; do cp -L --parents "$lib" /runtime/; done < /tmp/libraries
for pkg in libc6 libgcc-s1 dash coreutils libselinux1 libpcre2-8-0; do
  cp -L --parents "/usr/share/doc/$pkg/copyright" /runtime/
done
RUNTIME

FROM scratch
LABEL org.opencontainers.image.source="https://github.com/jgaalen/garmin-dashboard"
ENV PATH=/usr/bin:/bin MALLOC_ARENA_MAX=2
COPY --from=build /runtime/ /
WORKDIR /app
COPY --from=build /app/target/release/garmin-dashboard /app/
COPY --from=map /assets /app/assets
COPY --chmod=644 schema.json index.html entrypoint.sh ./
USER 1000:1000
VOLUME ["/data"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s CMD ["/app/garmin-dashboard","healthcheck"]
ENTRYPOINT ["sh","/app/entrypoint.sh"]
