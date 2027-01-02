# Garmin Dashboard

Explore your Garmin Connect data in a self-hosted dashboard. Follow sleep and recovery, compare two runs at the same kilometre and see how your training changes from month to month.

One Docker container runs the Rust sync service, SVG dashboard and embedded [BreakTest DB](https://github.com/Breaking-IT/breaktest-db). One volume holds your history and sign-in session. Each installation supports one Garmin account. Optional built-in chat and a read-only MCP server let you explore your history in plain language.

[Install](#install-with-docker) · [Choose a sync method](#choosing-a-sync-method) · [Import history](#importing-history) · [AI and MCP](#ai-chat-and-mcp) · [Screenshots](#dashboard-tour) · [Upgrade](#storage-and-upgrades)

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

For older installations with missing training metrics, select an import range under **Config → Sync → History** and click **Fill missing training days**. This uses Garmin login to check only dates missing a training record, newest first. All data checks each calendar date back to the earliest local activity, wellness or training record, including days without a wellness summary. It skips workouts and leaves the regular import range unchanged. Some devices or dates may have no scores.

To extend a completed import, open **Config → Sync**, choose a longer range and click **Import more history**. No new sign-in is needed. When upgrading from a version without a saved import range, the service can recheck existing dates and merge the results.

## Dashboard tour

### Activities

Filter by sport and search by name or date. Hover over the route to see distance, pace and heart rate at that point. Drag across a chart to zoom.

Choose a route colour in the map header or set a default in **Config → Maps**. The selector offers the measurements available on that route. The scale normally spans the workout's 10th to 90th percentiles. Grey segments indicate missing measurements. Comparing two activities uses separate A/B colours.

The **Heart rate histogram** and **Power distribution** show recorded time in each interval. Adjust the bin width and hover over a bar for its duration and share. Colours show Garmin heart rate zones when available. The charts follow activity zoom and include measured zero watts. Intervals longer than 12 seconds and missing samples are excluded.

**Config → Charts → Adaptive smoothing** smooths dense sensor traces as you zoom out. Zoom in to see individual readings. Tooltips and statistics use the original samples.

Use **Import FIT** to select one or more uncompressed activity files from one athlete (up to 16 MiB and 24 hours each). The dashboard processes them in order and reports duplicates and errors. Stop finishes the current file. Imports stay on this server.

- **Guest athlete** is the default. Guest workouts are available in Activities and Compare, stored separately under `/data/guest-activities`, and excluded from personal statistics and AI tools. Anyone with dashboard access can see the workouts and recorded GPS locations.
- Choose **My activities** to include the workouts in your own history. Existing activities with the same start time (within one second) are skipped.

![Activity route with a pace gradient, heart rate zones and pace chart](docs/activities.png)

Select **Compare** to overlay two workouts. Switch between elapsed time and distance to see who was ahead at the same point. **Swap A/B** preserves the zoom. Hover over overlapping routes to compare samples within 30 metres of each other.

### Performance

The sport tabs show only workouts recorded in the selected range. If your selected sport has no workouts in the new range, the first available sport opens. **All sports** appears when two or more sports are available.

In **Running efficiency**, select a 5 bpm band to compare pace and distance per heartbeat over time. Each point needs at least 60 seconds of paired readings in that band. The calculation uses elapsed sampling intervals up to 12 seconds and running paces from 2:00 to under 12:00 min/km. The orange line shows the daily or monthly mean. Select a point to open its run.

Under **Running bests**, select a point to open the run behind it.

- **Pace–duration curve** shows the best sustained pace in the selected range, from 30 seconds up to six hours where recorded. Choose a calendar year for a dashed comparison. The calculation uses elapsed time and interpolated distance. Stops count. Distance resets and recording gaps over 12 seconds break a continuous effort.
- **Personal records** tracks improvements in the fastest elapsed splits over 1 km, 5 km, 10 km, half marathon and marathon distances. Training runs count. **In range** carries forward the record that stood at the start of the selected period.
- **Race predictions vs results** compares the complete elapsed time of a race with Garmin’s last prediction in the 14 days before race day. A suggested match requires a race-like name and a distance within 3% of the target. Use **Review** or **Manage results** to confirm, exclude or add a run and optionally enter an official finish time. These edits stay in this browser and leave the original activity and split records unchanged.

Select a sport and date range to explore the training calendar, route heatmap and individual workout effort heatmaps. Select a calendar date to inspect its sessions. Use the pace or power bands to compare similar efforts across workouts. The rolling correlation uses ten qualifying workouts per point and shows association, not causation.

Available views depend on the recording. Running supports cadence, stride length and heart rate at comparable paces. Cycling supports speed, climbing and sustained power when recorded. Swimming supports pace per 100 m or 100 yd, SWOLF and strokes per length, with stroke and pool filters when available.

### Recovery

Compare daily Body Battery charge and drain with the sleep schedule. Bedtime is estimated from wake time, sleep duration and awake time. Longer ranges use medians over seven or thirty days. Hover over either chart to inspect both.

Choose overnight recharge, HRV, resting heart rate or restless moments per hour to group nights by sleep metrics and the previous calendar day's recorded sport. Dots show medians, bars show the middle 50%, and the dashed line shows the overall median for the included nights. Days with no recorded workout may include unrecorded exercise. These comparisons show associations and cannot establish causes.

### Trends

Group activity counts and distance by day, week or month. Select **Only** beside a sport to isolate it. **Daily total** includes movement outside recorded workouts. Change the one-year default under **Config → Display → Default Trends range**.

![Light mode with monthly activity counts and distance stacked by sport, heart rate and calorie trends](docs/trends.png)

### Sleep

Choose a date or select a point on a trend chart to open that night. Compare sleep stages with overnight heart rate, HRV, oxygen saturation and movement. Peak HRV is the highest five-minute reading during the sleep session.

![Sleep dashboard with sleep stages, overnight heart rate, HRV and movement](docs/sleep.png)

## AI chat and MCP

Ask a question beside your charts or connect an assistant you already use. Both options read the embedded database and start disabled. You can enable either one independently under **Config → AI**.

| Choose | What you need | What you can do |
| --- | --- | --- |
| **Built-in AI** | A cloud or local model with tool calling | Ask follow-up questions in the dashboard, inspect data queries and enlarge SVG charts. |
| **MCP** | An MCP client and a dashboard-issued bearer token | Query the same records from Claude Code, Codex or another compatible client without configuring a built-in model. |

![Garmin overview beside a docked chat showing an SVG bar chart of seven daily step totals with the busiest day highlighted](docs/ai-chat.png)

*The example uses simulated records and a scripted reply. Try asking “Chart my daily steps for the last seven days as an SVG and highlight my busiest day.”*

Both interfaces use the five read-only tools below. They cannot change Garmin records, start a sync or run arbitrary commands.

**Before enabling either option**, restrict access to the dashboard. Anyone who can access Config can manage AI connections and issue MCP tokens. Use localhost or HTTPS. Treat the volume and backups as sensitive. The server encrypts the provider credential and stores its encryption key separately in the same private session directory.

### Built-in AI

1. In **Built-in AI**, choose OpenAI, Anthropic, Google Gemini, OpenRouter, Azure OpenAI or an OpenAI-compatible endpoint. The link next to **API key** opens the selected provider’s key management page. Enter the provider key and select **Find models**.
2. Type in **Model** to search or enter an exact ID. Dated suggestions appear newest first. Direct OpenAI connections use the Responses API with storage disabled. Choose a model with tool calling. Adjust reasoning effort and fast mode where available. Provider support and costs vary.
3. Choose **Review connection → Test and save**. The test requests a tool call without sending health records. A failed test leaves the previous connection active.
4. Close Config and open the chat bubble at the bottom right. Try “Compare my last two rides” or ask about the selected workout on **Activities**. Expand **Data queries** under an answer to check which records the model used.

Chat displays Markdown tables, lists and code. Models can also return static SVG charts. Select a chart to enlarge it. For best results, ask for a fenced `svg` block with a title, labelled axes and units. The viewer supports basic shapes and text and blocks scripts, external images and embedded HTML.

Use **Dock to right** in the chat header to place chat beside the charts on screens at least 960 pixels wide. Drag the divider to adjust the width, or drag the upper-left corner of the floating window to resize it. Double-click the handle to reset its size. Your browser remembers the layout.

To switch models, select **Change model** on the current connection. Choose a model and select **Test and save**. The server reuses the saved key and keeps the previous model if the test fails.

The configured model receives questions, recent conversation context, the selected workout ID when applicable, and requested tool results. The conversation lives in the current page until you reload or choose **New chat**. The provider may retain messages and charge for usage. Verify important conclusions against the charts. **Disable chat** removes the saved provider connection.

For **Azure OpenAI**, open your resource in the Azure portal and choose **Keys and Endpoint**. Enter the resource URL and key, then use your deployment name as the model ID.

For a local model, choose **OpenAI-compatible**. The default endpoint is `http://host.docker.internal:11434/v1`. Its server must be reachable from Docker and support tool calls. The provider key is optional for compatible endpoints. For another trusted endpoint, set `AI_ALLOWED_BASE_URLS` to an exact base URL or comma-separated list in the Compose `.env` file and recreate the container. Docker run users on Linux can add `--add-host host.docker.internal:host-gateway` and pass the variable with `-e`.

### External MCP clients

Open **Config → AI → MCP → Enable MCP**. Configure a native Streamable HTTP client with the displayed `/api/mcp` URL and the `Authorization: Bearer <token>` header. The dashboard shows the token once. Save it in your client's credential store. It lasts 90 days. Rotating or revoking the token blocks the old token immediately. This endpoint accepts server-to-server POST requests and rejects browser Origin headers. No provider connection is required.

For a private dashboard, expand **Claude Code**, **Codex CLI and desktop** or **ChatGPT** under **Config → AI → MCP**. The first two provide Bash commands for the current host. Use a URL reachable from the client over HTTPS, a VPN or localhost with SSH forwarding. [Claude Code](https://code.claude.com/docs/en/mcp) saves the bearer header in user settings. [Codex](https://developers.openai.com/codex/mcp) reads `GARMIN_MCP_TOKEN` from its launch environment. Start a fresh session and check `/mcp`.

[ChatGPT](https://help.openai.com/en/articles/12584461) needs a [Secure MCP Tunnel](https://developers.openai.com/api/docs/guides/secure-mcp-tunnels) for private hosts on supported workspaces. Use a restricted proxy to supply the Garmin authorization header on the private side. Limit the connector to the intended user and keep the dashboard private.

### Read-only tools

| Tool | Purpose |
| --- | --- |
| `list_metrics` | Find available series, metric names, time zone and units. |
| `list_activities` | Filter activity history by sport or ID. Get totals by day, week, month or year, or page through sessions. |
| `compare_activities` | Compare two IDs and calculate differences. |
| `running_cadence_trend` | Compare running cadence at similar paces across two halves of a date range. Defaults to 365 days, up to 366 days. |
| `get_metrics` | Read summaries, time buckets or raw samples, including laps and workout measurements. |

Dates are inclusive Europe/Amsterdam dates. Daily metrics and activities can span the full history. Request continuous readings in windows of up to 31 days and workout readings in windows of up to three days. Follow the returned offset for longer result lists. The tools omit GPS coordinates, activity names, free-text notes and credentials. Individual readings and workout times can still be sensitive.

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

Run the chart and swimming tests with `node --test performance-test.cjs insights-test.cjs swim-test.cjs`. With Playwright and Google Chrome installed, run `node sport-switch-test.cjs` to check sport changes and date filtering using simulated workouts.

## Credits

Uses [BreakTest DB](https://github.com/Breaking-IT/breaktest-db) and [MapLibre GL JS](https://maplibre.org/). The Rust login flow follows the mobile sign-in protocol used by [python-garminconnect](https://github.com/cyberjunky/python-garminconnect) and accepts existing dashboard sessions. Garmin may reject unofficial sign-ins or require a browser challenge. MapLibre's bundled license is available at [/map-license](http://127.0.0.1:8095/map-license). This is an independent project with no affiliation with Garmin. Garmin Connect endpoints may change.
