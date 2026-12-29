# Garmin Dashboard

A self-hosted dashboard for one Garmin Connect account. The Rust service polls Garmin every five minutes by default and serves SVG charts from an embedded BreakTest DB database. One container, one persistent volume, no separate database service. Python is used for interactive sign-in and the container health check.

Explore daily metrics, sleep, training and activities. Compare workouts by elapsed time, zoom into charts, and follow the route on a map. Trends stacks activity counts and distance by sport, with day, week and month totals. Choose Only to isolate one sport. Daily total switches distance to all Garmin movement. Sport statistics use recorded days, including days with no matching workout.

## Install with Docker

On Linux amd64, pull the image and start the dashboard.

```sh
docker pull ghcr.io/jgaalen/garmin-dashboard:latest
docker run -d --name garmin-dashboard --restart unless-stopped \
  -p 127.0.0.1:8095:8080 -v garmin-data:/data \
  ghcr.io/jgaalen/garmin-dashboard:latest
```

If port 8095 is in use, change **8095** in the command and browser address. Leave the container port at 8080.

Open [the dashboard](http://127.0.0.1:8095/) on the Docker host. In the **Garmin Connect wizard**, choose your initial history (14 days by default), enter your Garmin email and password, and provide a verification code if prompted. The session is saved in the volume. The password is discarded. Larger imports take longer and may encounter Garmin rate limits.

The green dot means polling recently succeeded. The minutes show how long ago the watch uploaded data. Click the status for exact timestamps and the disk space used by the embedded database. Use the gear in the top right to pause or resume polling, choose metric or imperial units, and customize the dashboard. Polling and initial history are shared across browsers. History can be changed until the first import completes.

For Docker Compose, download [compose.yaml](https://raw.githubusercontent.com/jgaalen/garmin-dashboard/main/compose.yaml) and run `docker compose up -d`. Optional settings in `.env` are `GARMIN_BIND` (defaults to 127.0.0.1) and `GARMIN_IMAGE` (defaults to the latest image).

## Dashboard tour

Screenshots use simulated data and a fictional route.

![Overview with daily health metrics and charts](docs/overview.png)

Hover over a route for pace, distance and heart rate. The optional gradient shows relative speed within the workout. In Compare, the solid orange route is A and the dashed blue route is B. Hover to match the other route within 30 metres of the selected location. Graphs align by elapsed time by default. Choose **Distance** when both activities have recorded distance samples. Hover to see the elapsed time gap at the same kilometre or mile. **Swap A/B** exchanges the activities and preserves the current zoom. The zone bars show each activity's own limits and share of recorded zone time.

![Activities with route and heart rate zones](docs/activities.png)

Overnight heart rate and HRV cover the selected sleep session. Peak HRV is the highest five-minute reading during that night. On Sleep, choose the date the night ended or click a point in a sleep trend. On Trends, toggle individual lines in the chart header to isolate a measurement.

![Sleep stages and overnight measurements](docs/sleep.png)

## Privacy and configuration

**Dashboard access is open by default.** Anyone with access can read health and location data and change container settings, including setting a key. Keep the loopback binding during setup. Use HTTPS for remote access and restrict access to trusted users.

In **Config → Dashboard access**, enable **Require a key**, enter a separate key of at least 12 characters twice and save. This protects the dashboard, connection settings and data API. The health check stays public. The volume stores a salted key verifier. Browser sessions expire after 24 hours or a container restart. Use **Lock this browser** to sign out. To turn protection off, clear **Require a key** and confirm the current key. If you lose the key, isolate the web port, stop the container, remove only `/data/session/dashboard.key` from the volume and restart privately to set a new key.

**Config → Poll interval** accepts 5 to 1,440 whole minutes. Five minutes is the dashboard's minimum. Garmin does not specify a verified minimum for these endpoints in its public Health API overview. After HTTP 429 the collector waits at least 30 minutes and honors longer Retry-After delays. The interval controls upload checks. It does not change how often your watch records samples.

Street maps request OpenFreeMap or OpenStreetMap tiles for the viewed area. Satellite uses [PDOK aerial imagery](https://www.pdok.nl/) from Samenwerkingsverband Beeldmateriaal for Dutch routes and [EOxCloudless](https://cloudless.eox.at) by EOX IT Services GmbH (contains modified Copernicus Sentinel data 2016 and 2017) elsewhere, under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Satellite coverage and detail vary by location. Viewing a workout may request its heart-rate zone limits from Garmin. The collector uses Europe/Amsterdam calendar days. Config changes the dashboard time zone, date, clock and number formats, default range, chart scale, average lines, speed units, zone bands and map preferences per browser. The middle 95% view clips line charts at the 2.5th and 97.5th percentiles. Use the chart badge to restore the full scale. Raw values stay available in tooltips. The activity picker pages through the full history independently of the range selector.

## Storage and upgrades

The named volume `garmin-data` contains the database under `/data/db` and private session, checkpoint and cached zone limits under `/data/session`. Keep both together. Stop the service before backing up the volume and protect backups like account credentials. Never run two writers against the same directory. Removing the volume deletes the history and login.

To upgrade, back up first. For the Docker run installation, stop and remove only the container with `docker stop garmin-dashboard && docker rm garmin-dashboard`, then repeat the install commands using the same volume. For Compose, run `docker compose pull && docker compose up -d`.

The browser wizard only connects a new installation. Use a fresh volume for a different account. To renew an expired session for the Docker run installation, use the same image and volume as your running dashboard.

```sh
docker stop garmin-dashboard
docker run --rm -it -v garmin-data:/data ghcr.io/jgaalen/garmin-dashboard:latest login
docker start garmin-dashboard
```

For Compose, run `docker compose stop`, `docker compose run --rm garmin-dashboard login` and `docker compose up -d`.

For local builds run `docker build -t garmin-dashboard:local .` and set `GARMIN_IMAGE=garmin-dashboard:local` in `.env`. Run the Rust tests with `cargo test --locked`.

Uses [BreakTest DB](https://github.com/Breaking-IT/breaktest-db), [python-garminconnect](https://github.com/cyberjunky/python-garminconnect) and [MapLibre GL JS](https://maplibre.org/). MapLibre's bundled license is available at [/map-license](http://127.0.0.1:8095/map-license). This is an independent project with no affiliation with Garmin. Garmin Connect endpoints may change.
