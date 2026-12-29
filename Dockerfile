FROM python:3.13-slim AS map
WORKDIR /assets
RUN python - <<'PYMAP'
import urllib.request, tarfile, hashlib, base64, io, pathlib
data = urllib.request.urlopen("https://registry.npmjs.org/maplibre-gl/-/maplibre-gl-5.24.2.tgz",timeout=60).read()
if base64.b64encode(hashlib.sha512(data).digest()).decode() != "DDk/s+91kHQ7FTz967meLpVdb1+H0g8Sn6izPaT7Mlm2LUcOk+VqcMjiTxoMuWsnvTnrkcIEgDSx7hIVAcqWWQ==":
    raise ValueError("Invalid MapLibre archive")
with tarfile.open(fileobj=io.BytesIO(data)) as archive:
    for source,name in [("dist/maplibre-gl.js","map.js"),("LICENSE.txt","LICENSE.txt")]:
        pathlib.Path(name).write_bytes(archive.extractfile("package/"+source).read())
PYMAP
FROM rust:1.98-slim-trixie AS build
WORKDIR /app
ENV CARGO_BUILD_JOBS=3
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src && echo 'fn main(){}' >src/main.rs && cargo build --locked --release
COPY src/ src/
RUN touch src/main.rs && cargo test --release --locked && cargo build --release --locked
FROM python:3.13-slim-trixie
LABEL org.opencontainers.image.source="https://github.com/jgaalen/garmin-dashboard"
ENV PYTHONDONTWRITEBYTECODE=1 MALLOC_ARENA_MAX=2
RUN pip install --no-cache-dir garminconnect==0.3.21 && python -c "from garminconnect import Garmin" && mkdir -p /data/session /data/db && chown -R 1000:1000 /data && chmod 700 /data/session /data/db
WORKDIR /app
COPY --from=build /app/target/release/garmin-dashboard /app/
COPY --from=map /assets /app/assets
COPY --chmod=644 schema.json index.html login.py entrypoint.sh ./
USER 1000:1000
VOLUME ["/data"]
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s CMD ["python","-c","import urllib.request; urllib.request.urlopen('http://127.0.0.1:8080/health',timeout=3)"]
ENTRYPOINT ["sh","/app/entrypoint.sh"]
