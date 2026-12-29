# Garmin Dashboard

A self-hosted dashboard for one Garmin Connect account. The Rust service polls Garmin every five minutes and serves SVG charts from an embedded BreakTest DB database. One container, one persistent volume, no separate database service. Python is used for interactive sign-in and the container health check.

Explore daily metrics, sleep, training and activities. Compare workouts by elapsed time, zoom into charts, and follow the route on a map. Trends can stack distance by sport or show the Garmin daily total. Sport statistics use recorded days, including days with no matching workout.

## Start with Docker Compose

Download [compose.yaml](https://raw.githubusercontent.com/jgaalen/garmin-dashboard/main/compose.yaml) into an empty directory. Run these commands there with Docker Compose v2 on Linux amd64.

```sh
docker compose pull
docker compose up -d
```

Open [the dashboard](http://127.0.0.1:8095/). Follow the first-run wizard to enter your Garmin email, password and any verification code. Click the watch status in the top right to check the connection. Only allow trusted users to access the initial setup. Use HTTPS if accessing the wizard remotely. The login helper saves the Garmin session in the volume. It does not save the password. Once connected, the browser cannot replace the account. To renew an expired session, run `docker compose stop`, `docker compose run --rm garmin-dashboard login` and `docker compose up -d`. Use a new volume for a different account.

The first sync imports 14 days ending with the last device upload. Larger imports take longer and may encounter Garmin rate limits. Subsequent syncs check for a new upload before fetching changes. See progress with `docker compose logs -f`. A healthy container means HTTP is available. The watch indicator reports sync status separately.

## Configuration

Set these variables in a local `.env` file before starting.

| Variable | Default | Purpose |
| --- | --- | --- |
| GARMIN_BIND | 127.0.0.1 | Host interface to publish port 8095 on |
| GARMIN_HISTORY_DAYS | 14 | Initial import, from 1 through 3650 days |
| GARMIN_POLL | on | Set to off to view stored data without polling |
| GARMIN_IMAGE | ghcr.io/jgaalen/garmin-dashboard:latest | Image or pinned tag |

**The dashboard and its read API have no access control.** Keep the default loopback binding or use a trusted network and an authenticated proxy. Anyone who can reach the web port can read health and location data. Maps request public OpenFreeMap or OpenStreetMap tiles for the viewed area. Viewing a workout may request its heart-rate zone limits from Garmin. Calendar dates currently use Europe/Amsterdam.

## Storage and upgrades

The named volume `garmin-data` contains the database under `/data/db` and private session, checkpoint and cached zone limits under `/data/session`. Keep both together. Stop the service before backing up the volume and protect backups like account credentials. Never run two writers against the same directory. Removing the volume deletes the history and login.

To upgrade, back up first and run `docker compose pull && docker compose up -d`. For local builds run `docker build -t garmin-dashboard:local .` and set `GARMIN_IMAGE=garmin-dashboard:local` in `.env`. Run the Rust tests with `cargo test --locked`.

Uses [BreakTest DB](https://github.com/Breaking-IT/breaktest-db), [python-garminconnect](https://github.com/cyberjunky/python-garminconnect) and [MapLibre GL JS](https://maplibre.org/). MapLibre's bundled license is available at [/map-license](http://127.0.0.1:8095/map-license). This is an independent project with no affiliation with Garmin. Garmin Connect endpoints may change.
