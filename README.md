# Garmin Dashboard

Explore your Garmin Connect data in a self-hosted dashboard. Follow sleep and recovery, compare two runs at the same kilometre and see how your training changes from month to month.

One Docker container runs the Rust sync service, SVG dashboard and embedded [BreakTest DB](https://github.com/Breaking-IT/breaktest-db). One volume holds your history and sign-in session. Each installation supports one Garmin account.

[Install](#install-with-docker) · [Choose a sync method](#choosing-a-sync-method) · [Import history](#importing-history) · [Screenshots](#dashboard-tour) · [Upgrade](#storage-and-upgrades)

![Health overview with steps, resting heart rate, sleep, training readiness and recent activities](docs/overview.png)

*All screenshots use simulated data and a fictional route.*

## Install with Docker

The published image targets Linux amd64. For a native build on Apple Silicon or another architecture, see [Build locally](#build-locally).

```sh
docker pull ghcr.io/jgaalen/garmin-dashboard:latest
docker run -d --name garmin-dashboard --restart unless-stopped \
  -p 127.0.0.1:8095:8080 -v garmin-data:/data \
  ghcr.io/jgaalen/garmin-dashboard:latest
```

If port 8095 is in use, change **8095** in the command and browser address. Leave the container port at 8080.

Open [http://127.0.0.1:8095/](http://127.0.0.1:8095/) on the Docker host. In the connection wizard, leave **Garmin login** selected for the widest data coverage. Choose how much history to import, enter your Garmin credentials and provide the verification code if prompted.

The default **All data** import starts with the latest day. To try the dashboard quickly, choose **30 days** and extend the import later.

> **Privacy** Keep the default localhost binding during setup. Anyone who can reach the dashboard can view health and location data and change settings unless you enable a dashboard key. See [Privacy and configuration](#privacy-and-configuration) before allowing remote access.

Prefer Docker Compose? Download [compose.yaml](compose.yaml) and run `docker compose up -d`. Optional settings in `.env` are `GARMIN_BIND` (defaults to 127.0.0.1) and `GARMIN_IMAGE` (defaults to the latest image).

### Choosing a sync method

- **Garmin login** is the default for new installs. It uses your email, password and verification code if requested. The dashboard keeps the session and discards the password. Existing installations keep their current login.
- **Personal API key** is optional and syncs fewer metrics. The wizard lists the limitations before you connect. [Create a key in Garmin Connect](https://connect.garmin.com/app/settings/personalApiToken) and paste it into the wizard over HTTPS or localhost. Optionally enter the expiry date for a reminder. The server stores the key in the private volume, exchanges it for a temporary access token and renews that token automatically. Replace the key itself before it expires. See the [Garmin Personal API FAQ](https://developer.garmin.com/gc-developer-program/personal/personal-faq/).

The [Personal API](https://developer.garmin.com/gc-developer-program/personal/swagger-docs/) provides daily summaries, heart rate, HRV, Body Battery, sleep totals, weight, fitness age, VO₂ max and activities. The dashboard reads GPS tracks and laps from original FIT files when available. It cannot retrieve the watch upload timestamp, historical zone boundaries, sleep stage timeline, individual step intervals, intraday stress and respiration, race predictions or training readiness using the same endpoints as Garmin login. A missing measurement is different from a zero.

With an existing Garmin login, click the sync status or **Config → Sync → Garmin Connect → Compare sync methods**. Enter a key for the same account, choose a workout date and select **Compare data**. This compares dashboard fields, sample counts and values at matching timestamps and IDs, without saving the comparison key or importing either result. Differences can reflect rounding, timing and original FIT data. A day without samples does not establish that a metric is unsupported.

Use **Change sync method** to explicitly switch. The existing login remains available until you remove it outside the dashboard. Switching back removes the saved Personal API key from the active volume. Revoke unused keys in Garmin Connect. Keep backups private.

### Importing history

The latest upload appears first. **All data** looks for available dates using Garmin’s activity, weight and daily or weekly wellness records, then works backwards through those dates. Coverage depends on what Garmin returns. You can also choose 30 days, 90 days, 1 year, 2 years or a custom number of days ending at the last upload.

The wizard and **Config → Sync** show discovery progress, then completed days, percentage, activity count, the date being imported and an estimated time remaining. You can close the browser. The service saves its place after each day and resumes after a restart. **Pause import** leaves live polling on. Disabling polling pauses both.

To extend a completed import, open **Config → Sync**, choose a longer range and click **Import more history**. No new sign-in is needed. When upgrading from a version without a saved import range, the service can recheck existing dates and merge the results.

## Dashboard tour

### Activities

Filter by sport and search by name or date. Hover over the route to see distance, pace and heart rate at that point. Drag across a chart to zoom.

![Activity route with a pace gradient, heart rate zones and pace chart](docs/activities.png)

Select **Compare** to overlay two workouts. Switch between elapsed time and distance to see who was ahead at the same point. **Swap A/B** preserves the zoom. Hover over overlapping routes to compare samples within 30 metres of each other.

### Trends

Group activity counts and distance by day, week or month. Select **Only** beside a sport to isolate it. **Daily total** includes movement outside recorded workouts. Change the one-year default under **Config → Display → Default Trends range**.

![Light mode with monthly activity counts and distance stacked by sport, heart rate and calorie trends](docs/trends.png)

### Sleep

Choose a date or select a point on a trend chart to open that night. Compare sleep stages with overnight heart rate, HRV, oxygen saturation and movement. Peak HRV is the highest five-minute reading during the sleep session.

![Sleep dashboard with sleep stages, overnight heart rate, HRV and movement](docs/sleep.png)

## Privacy and configuration

**Dashboard access is open by default.** Anyone with access can read health and location data and change container settings, including setting a key. Keep the loopback binding during setup. Use HTTPS for remote access and restrict access to trusted users.

In **Config → Access**, enable **Require a key**, enter your dashboard key twice and save. We recommend 12 or more characters. Shorter keys are accepted. This protects the dashboard, connection settings and data API. The health check stays public. The volume stores a salted key verifier. Browser sessions expire after 24 hours or a container restart. Use **Lock this browser** to sign out. To turn protection off, clear **Require a key** and confirm the current key. If you lose the key, isolate the web port, stop the container, remove only `/data/session/dashboard.key` from the volume and restart privately to set a new key.

The green dot indicates a recent successful poll. With Garmin login, the minutes show the age of the last watch upload. Click the status for sync details and database size.

**Config → Sync → Poll interval** accepts 5 to 1,440 whole minutes. Five minutes is the dashboard's minimum. Garmin does not specify a verified minimum for these endpoints in its public Health API overview. After HTTP 429 the collector waits at least 30 minutes and honors longer Retry-After delays. The interval controls upload checks. It does not change how often your watch records samples.

Street maps request OpenFreeMap or OpenStreetMap tiles for the viewed area. Satellite uses [PDOK aerial imagery](https://www.pdok.nl/) from Samenwerkingsverband Beeldmateriaal for Dutch routes and [EOxCloudless](https://cloudless.eox.at) by EOX IT Services GmbH (contains modified Copernicus Sentinel data 2016 and 2017) elsewhere, under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Satellite coverage and detail vary by location. Viewing a workout may request its heart-rate zone limits from Garmin. The collector uses Europe/Amsterdam calendar days. Config changes the dashboard time zone, date, clock and number formats, default range, chart scale, average lines, speed units, zone bands and map preferences per browser. The middle 95% view clips line charts at the 2.5th and 97.5th percentiles. Use the chart badge to restore the full scale. Raw values stay available in tooltips. The activity picker pages through the full history independently of the range selector.

## Storage and upgrades

The named volume `garmin-data` contains the database under `/data/db` and private session, checkpoint and cached zone limits under `/data/session`. Keep both together. Stop the service before backing up the volume and protect backups like account credentials. Never run two writers against the same directory. Removing the volume deletes the history and login.

To upgrade, back up first. For the Docker run installation, stop and remove only the container with `docker stop garmin-dashboard && docker rm garmin-dashboard`, then repeat the install commands using the same volume. For Compose, run `docker compose pull && docker compose up -d`.

Use a fresh volume for a different Garmin account. Replace an expired Personal API key in the Garmin connection panel. To renew an expired **Garmin login** session, run the interactive login command with the same image and volume as your installation.

```sh
docker stop garmin-dashboard
docker run --rm -it -v garmin-data:/data ghcr.io/jgaalen/garmin-dashboard:latest login
docker start garmin-dashboard
```

For Compose, run `docker compose stop`, `docker compose run --rm garmin-dashboard login` and `docker compose up -d`.

## Build locally

From the repository root, build and run the image for your machine.

```sh
docker build -t garmin-dashboard:local .
docker run -d --name garmin-dashboard \
  -p 127.0.0.1:8095:8080 -v garmin-data:/data \
  garmin-dashboard:local
```

For Compose, set `GARMIN_IMAGE=garmin-dashboard:local` in `.env`. The Docker build runs the Rust tests with Rust 1.100. To run them directly, use `cargo test --locked`.

## Credits

Uses [BreakTest DB](https://github.com/Breaking-IT/breaktest-db) and [MapLibre GL JS](https://maplibre.org/). The Rust login flow follows the mobile sign-in protocol used by [python-garminconnect](https://github.com/cyberjunky/python-garminconnect) and accepts existing dashboard sessions. Garmin may reject unofficial sign-ins or require a browser challenge. MapLibre's bundled license is available at [/map-license](http://127.0.0.1:8095/map-license). This is an independent project with no affiliation with Garmin. Garmin Connect endpoints may change.
