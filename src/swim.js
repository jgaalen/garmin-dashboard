// The same interval model drives the swim chart, table and linked cursor.
// Distances stay in metres and times in seconds until display.
function swimSession(act, track, imperial, leg) {
  const unit = imperial ? "yd" : "m",
    scale = imperial ? 0.9144 : 1,
    step = 100 * scale;
  const origin = leg?.t ?? act.t,
    distance = leg?.distance ?? act.distance,
    duration = leg?.elapsed_time ?? act.elapsedduration;
  const laps = leg ? [leg] : track.activitylap;
  const points = track.activitygps.filter(
    (p) => p.t >= origin && p.t <= origin + duration * 1000 + 500,
  );
  const pool =
    (!leg || leg.lengths?.length > 0) &&
    (/lap_swim|pool|indoor/.test(act.activitytype) ||
      laps.some((l) => l.lengths?.length) ||
      (!/open_water/.test(act.activitytype) &&
        !points.some((p) => Number.isFinite(p.latitude))));
  // A later multisport leg may continue the previous leg's distance counter.
  const base =
    leg && leg !== track.activitylap[0]
      ? points.find((p) => p.distance >= 0)?.distance || 0
      : 0;
  const samples = points.map((p) => [
    (p.t - origin) / 1000,
    p.heartrate > 0 ? p.heartrate : null,
    Number.isFinite(p.distance) ? p.distance - base : null,
    p.SwimCadence ?? p.cadence,
  ]);
  const mean = (arr) =>
    arr.length ? arr.reduce((s, n) => s + n, 0) / arr.length : null;
  const hr = leg ? leg.avg_hr : act.averagehr,
    max = leg ? leg.maxHR : act.maxhr;
  const stroke = (s) =>
    typeof s === "string" && /^[a-z _-]{1,48}$/i.test(s)
      ? s
          .toLowerCase()
          .replace(/[_-]/g, " ")
          .replace(/^./, (c) => c.toUpperCase())
      : null;
  const intervals = [],
    lengths = [],
    splits = [],
    spans = [];
  function row(start, sec, m, a) {
    return {
      start,
      sec,
      m,
      pace: m > 0 && sec > 0 ? (step * sec) / m : null,
      hr: a.avg_hr || a.averageHR || null,
      max: a.maxHR || null,
      stroke: stroke(a.swimStroke),
      strokes: a.totalNumberOfStrokes || null,
      swolf: a.averageSWOLF || null,
      cad: a.averageSwimCadence || null,
    };
  }
  let active = 0,
    rest = 0;
  for (const lap of laps) {
    const start = (lap.t - origin) / 1000,
      elapsed = lap.elapsed_time,
      sec = lap.swimDuration > 0 ? lap.swimDuration : elapsed;
    if (!(elapsed > 0)) continue;
    const parts = lap.lengths || [];
    const moving = new Set(
      parts.filter(
        (l) =>
          l.active ||
          l.distance > 0 ||
          l.totalNumberOfStrokes > 0 ||
          l.averageSWOLF > 0,
      ),
    );
    if (
      (lap.distance === 0 ||
        (parts.length && parts.every((l) => l.distance === 0))) &&
      !moving.size
    ) {
      rest += elapsed;
      spans.push({ start, sec: elapsed, rest: true });
      if (intervals.length) intervals.at(-1).rest += elapsed;
      continue;
    }
    if (!(lap.distance > 0 || moving.size)) continue;
    const set = row(start, sec, lap.distance, lap);
    set.rest = 0;
    set.number = intervals.length + 1;
    let t = start;
    const children = [];
    for (const l of parts) {
      if (l.t > 0) t = (l.t - origin) / 1000;
      const len = l.duration;
      if (moving.has(l)) {
        const m =
          l.distance > 0
            ? l.distance
            : lap.poolLength ||
              act.poolLength ||
              (lap.distance > 0 ? lap.distance / moving.size : null);
        const child = row(t, len, m, l);
        child.parent = set.number;
        child.number = lengths.length + 1;
        if (!child.swolf && len > 0 && child.strokes > 0) {
          child.swolf = Math.round(len + child.strokes);
          child.derived = true;
        }
        children.push(child);
        lengths.push(child);
      }
      if (len > 0) t += len;
    }
    if (children.length) {
      const types = [...new Set(children.map((c) => c.stroke).filter(Boolean))];
      if (!set.stroke && children.every((c) => c.stroke))
        set.stroke = types.length === 1 ? types[0] : "Mixed";
      if (!set.strokes && children.every((c) => c.strokes))
        set.strokes = children.reduce((sum, c) => sum + c.strokes, 0);
      if (!set.swolf && children.every((c) => c.swolf)) {
        set.swolf = Math.round(mean(children.map((c) => c.swolf)));
        set.derived = true;
      }
      if (!set.m && children.every((c) => c.m))
        set.m = children.reduce((sum, c) => sum + c.m, 0);
      if (parts.every((l) => l.duration > 0)) {
        const swim = children.reduce((sum, c) => sum + c.sec, 0);
        const idle = parts.reduce(
          (s, l) => s + (moving.has(l) ? 0 : l.duration),
          0,
        );
        if (
          swim > 0 &&
          swim + idle <= elapsed + 1 &&
          (!lap.numberOfActiveLengths ||
            lap.numberOfActiveLengths === children.length)
        ) {
          set.sec = swim;
          set.rest = idle;
          rest += idle;
          let pos = start;
          for (const l of parts) {
            if (l.t > 0) pos = (l.t - origin) / 1000;
            spans.push({
              start: pos,
              sec: l.duration,
              rest: !moving.has(l),
            });
            pos += l.duration;
          }
        }
      }
    }
    if (!spans.length || spans.at(-1).start < start)
      spans.push({ start, sec: set.sec, rest: false });
    set.pace = set.m > 0 ? (step * set.sec) / set.m : null;
    active += set.sec;
    intervals.push(set);
  }
  // Interpolate complete distance crossings only. A multi-sport transition
  // can introduce a jump in cumulative GPS distance, so flag such splits.
  if (!pool && distance > 0) {
    let prev,
      last = 0,
      next = step,
      hrs = [],
      cad = [];
    for (const p of samples) {
      if (p[1] > 0) hrs.push(p[1]);
      if (p[3] > 0) cad.push(p[3]);
      if (
        !Number.isFinite(p[2]) ||
        p[2] < 0 ||
        p[2] > distance + step ||
        (prev && p[2] < prev[2])
      )
        continue;
      if (!prev && p[2] >= next) break;
      while (
        prev &&
        p[2] >= next &&
        next <= distance + 0.01 &&
        p[2] > prev[2]
      ) {
        const end =
          prev[0] + ((p[0] - prev[0]) * (next - prev[2])) / (p[2] - prev[2]);
        splits.push({
          start: last,
          sec: end - last,
          pace: end - last,
          m: step,
          number: splits.length + 1,
          hr: mean(hrs),
          max: hrs.length ? Math.max(...hrs) : null,
          cad: mean(cad),
          suspect:
            p[2] - prev[2] > step / 2 ||
            p[0] - prev[0] > 30 ||
            end - last < step / 3,
        });
        next += step;
        last = end;
        hrs = [];
        cad = [];
      }
      prev = p;
    }
  }
  const timed = pool && active > 0;
  const pace =
    timed && intervals.every((s) => s.m > 0)
      ? (step * active) / intervals.reduce((sum, s) => sum + s.m, 0)
      : distance > 0
        ? (step * duration) / distance
        : null;
  return {
    pool,
    points,
    samples,
    origin,
    unit,
    scale,
    distance,
    duration,
    hr,
    max,
    pace,
    active,
    rest,
    gap: Math.max(0, duration - active - rest),
    intervals,
    lengths,
    splits,
    spans,
    swolf: leg ? leg.averageSWOLF : act.averageSWOLF,
    stroke: stroke(leg ? leg.swimStroke : act.swimStroke),
    strokes: leg ? leg.totalNumberOfStrokes : act.totalNumberOfStrokes,
  };
}
function mountSwim(host, d, move, refresh) {
  const root = host.attachShadow({ mode: "open" }),
    $ = (q) => root.querySelector(q),
    $$ = (q) => [...root.querySelectorAll(q)];
  root.innerHTML = `<style>* {
  box-sizing: border-box;
}
:host {
  display: block;
  color: var(--fg);
  font-size: 14px;
  line-height: 1.45;
  font-variant-numeric: tabular-nums;
  --sub: var(--surface);
  --grid: var(--line);
  --mute: var(--muted);
  --blue: var(--distance);
  --green: var(--recovery);
  --red: var(--heart);
  --gold: var(--effort);
  --grey: #777781;
  --dim: var(--header);
  --on: var(--movement);
}
.row,
.seg,
button,
.klabel,
.legend,
.legend span,
.center,
summary {
  display: flex;
  align-items: center;
}
.row {
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}
svg {
  display: block;
  max-width: 100%;
}
.icon {
  width: 18px;
  height: 18px;
  flex-shrink: 0;
}
small {
  color: var(--mute);
  font-size: 13px;
}
button {
  cursor: pointer;
  background: none;
  color: var(--mute);
  font: inherit;
  border: 0;
  gap: 8px;
  justify-content: center;
  padding: 8px 13px;
  border-radius: 6px;
  font-weight: 600;
  white-space: nowrap;
}
button:hover {
  color: var(--fg);
  background: var(--line);
}
button:focus-visible,
summary:focus-visible {
  outline: 2px solid var(--blue);
}
.seg {
  background: var(--sub);
  padding: 4px;
  gap: 2px;
  border-radius: 9px;
  border: 1px solid var(--line);
  font-size: 13px;
}
.seg button.active {
  background: var(--on);
  color: #201209;
}
.kpis,
.grid,
.traces {
  display: grid;
  gap: 16px;
}
.kpis {
  grid-template-columns: repeat(4, 1fr);
}
article,
details {
  min-width: 0;
  background: var(--card);
  border-radius: 13px;
  border: 1px solid var(--line);
  padding: 19px 21px;
}
.kpis article {
  position: relative;
  overflow: hidden;
  padding: 18px 19px 20px;
}
.klabel {
  gap: 9px;
  font-size: 12px;
  letter-spacing: 1.1px;
  text-transform: uppercase;
  font-weight: 750;
}
.klabel svg {
  color: var(--tint);
}
.stat {
  font-size: 34px;
  font-weight: 780;
  letter-spacing: -1.2px;
  font-style: italic;
  line-height: 1.2;
  margin: 13px 0 6px;
}
.stat em {
  font-size: 15px;
  letter-spacing: -0.3px;
  color: var(--mute);
  font-weight: 550;
}
.spark {
  position: absolute;
  bottom: 0;
  right: 0;
  width: 38%;
  height: 43px;
  opacity: 0.8;
  pointer-events: none;
}
.grid {
  grid-template-columns: 1.85fr 1fr;
}
.grid,
.traces,
.table,
details {
  margin-top: 16px;
}
h2 {
  font-size: 16px;
  letter-spacing: -0.38px;
  margin: 0;
  font-weight: 680;
}
.mini {
  font-size: 12px;
  padding: 3px;
  background: var(--dim);
}
.mini button {
  padding: 5px 10px;
}
.mini button.active {
  color: var(--accent);
  background: color-mix(in srgb, var(--accent) 15%, transparent);
}
.legend {
  gap: 16px;
  font-size: 12px;
  color: var(--mute);
  flex-wrap: wrap;
}
.legend span {
  gap: 6px;
}
.dot {
  display: inline-block;
  width: 9px;
  height: 9px;
  background: var(--color);
  border-radius: 3px;
}
.dash {
  width: 20px;
  border-top: 2px dashed var(--mute);
}
.axis {
  fill: var(--mute);
  font:
    11px -apple-system,
    BlinkMacSystemFont,
    "Segoe UI",
    sans-serif;
}
#bars {
  height: 201px;
  margin: 8px 0 4px;
  position: relative;
}
.interactive {
  position: relative;
  touch-action: pan-y;
}
.interactive svg {
  overflow: visible;
}
.interactive {
  cursor: crosshair;
}
.note {
  display: flex;
  gap: 9px;
  align-items: center;
  font-size: 13px;
  color: var(--mute);
  padding-top: 13px;
  margin-top: 13px;
  border-top: 1px solid var(--line);
}
.note b {
  color: var(--fg);
  font-weight: 650;
}
.note svg {
  color: var(--accent);
  width: 16px;
}
.ringbox {
  display: flex;
  align-items: center;
  gap: 7%;
  min-height: 189px;
  margin: 5px 0;
}
.ring {
  width: 42%;
  max-width: 168px;
  position: relative;
}
.ring svg {
  width: 100%;
}
.center {
  position: absolute;
  inset: 0;
  flex-direction: column;
  justify-content: center;
  font-size: 12px;
  color: var(--mute);
}
.center strong {
  font-size: 23px;
  font-weight: 740;
  color: var(--fg);
  letter-spacing: -1px;
}
.keys {
  flex: 1;
  min-width: 0;
}
.key {
  display: grid;
  grid-template-columns: auto 1fr auto;
  align-items: center;
  gap: 9px;
  font-size: 13px;
  padding: 12px 0;
  color: var(--mute);
}
.key + .key {
  border-top: 1px solid var(--line);
}
.key strong {
  color: var(--fg);
  font-size: 14px;
}
.strip {
  display: flex;
  gap: 0;
  overflow: hidden;
  height: 13px;
  border-radius: 4px;
  margin: 10px 0 6px;
  background: var(--line);
}
.strip i {
  height: 100%;
  border-right: 1px solid var(--card);
}
.strip .lit {
  background: var(--accent) !important;
}
.side {
  display: flex;
  flex-direction: column;
  justify-content: space-between;
}
.side .row {
  min-height: 31px;
}
.side small {
  font-size: 12px;
}
.trace {
  height: 159px;
  margin-top: 10px;
}
.traces.pair {
  grid-template-columns: 1fr 1fr;
}
.traces b {
  font-weight: 650;
  color: var(--fg);
}
table {
  width: 100%;
  text-align: right;
  font-size: 13px;
  border-spacing: 0;
  border-collapse: collapse;
  white-space: nowrap;
}
td,
th {
  padding: 11px 9px;
  border-bottom: 1px solid var(--line);
}
th {
  font-size: 12px;
  color: var(--mute);
  font-weight: 550;
}
td:first-child,
th:first-child {
  text-align: left;
}
td:nth-child(4) {
  color: var(--blue);
  font-weight: 630;
}
tr:last-child td {
  border: none;
}
tbody tr:is(:hover, .lit) {
  background: var(--sub);
}
.scroll {
  overflow: auto;
  margin-top: 10px;
}
.tip {
  position: absolute;
  top: 0;
  left: 0;
  z-index: 3;
  pointer-events: none;
  background: var(--header);
  box-shadow: 0 4px 18px #0003;
  border: 1px solid var(--line);
  border-radius: 9px;
  padding: 9px 12px;
  font-size: 12px;
  line-height: 1.65;
}
.tip b {
  display: block;
  color: var(--blue);
}
details {
  font-size: 13px;
  color: var(--mute);
  margin-bottom: 26px;
}
summary {
  cursor: pointer;
  color: var(--fg);
  font-weight: 640;
  gap: 10px;
}
summary:after {
  content: "+";
  margin-left: auto;
  color: var(--accent);
  font-size: 18px;
}
details[open] summary:after {
  content: "−";
}
details p {
  max-width: 100ch;
}
.hint {
  font-size: 12px;
  color: var(--mute);
  margin: 14px 0 0;
  display: flex;
  align-items: center;
  gap: 8px;
}
.hint svg {
  width: 16px;
  color: var(--blue);
}
@media (max-width: 1090px) {
  .grid {
    grid-template-columns: 1.55fr 1fr;
  }
  .ringbox {
    gap: 4%;
  }
  .center strong {
    font-size: 19px;
  }
  .spark {
    height: 29px;
    width: 27%;
  }
  article {
    padding: 16px;
  }
  .key {
    gap: 6px;
  }
  .stat {
    font-size: 30px;
  }
}
@media (max-width: 920px) {
  .grid,
  .traces.pair {
    grid-template-columns: 1fr;
  }
  .ringbox {
    justify-content: center;
    gap: 8%;
  }
  .keys {
    max-width: 320px;
  }
  .kpis {
    grid-template-columns: 1fr 1fr;
  }
  .spark {
    width: 33%;
  }
}
@media (max-width: 650px) {
  .kpis,
  .grid,
  .traces {
    gap: 10px;
  }
  .kpis article {
    padding: 13px;
  }
  .klabel {
    letter-spacing: 0.4px;
    font-size: 10px;
    gap: 5px;
  }
  .klabel svg {
    width: 15px;
  }
  .stat {
    font-size: 26px;
    margin: 9px 0 5px;
  }
  .stat em {
    font-size: 12px;
  }
  .muted,
  small {
    font-size: 12px;
  }
  .spark {
    display: none;
  }
  .row {
    flex-wrap: wrap;
    gap: 8px;
  }
  .grid,
  .traces,
  .table,
  details {
    margin-top: 10px;
  }
  article,
  details {
    padding: 13px;
  }
  h2 {
    font-size: 15px;
  }
  .note {
    font-size: 12px;
  }
  .legend {
    gap: 10px;
  }
  .mini button {
    padding: 5px 7px;
  }
  .charthead {
    align-items: flex-start;
  }
  .ringbox {
    min-height: 152px;
  }
  .key {
    font-size: 12px;
  }
  .center strong {
    font-size: 18px;
  }
  .key strong {
    font-size: 13px;
  }
  .ring {
    max-width: 143px;
  }
  .seg .icon {
    width: 15px;
  }
}
@media (max-width: 375px) {
  .seg .icon {
    display: none;
  }
  .kpis article {
    padding: 10px;
  }
  .stat {
    font-size: 23px;
  }
  .center strong {
    font-size: 16px;
  }
  .legend {
    font-size: 11px;
  }
}
.seg,
.hint {
  flex-wrap: wrap;
}
.hint:empty,
.note:empty,
.traces:empty,
[hidden] {
  display: none;
}
.hint button {
  background: var(--subtle);
  color: var(--accent);
  padding: 5px 9px;
}
.grid.water {
  grid-template-columns: repeat(2, minmax(0, 1fr));
}
.grid.single {
  grid-template-columns: minmax(0, 1fr);
}
select {
  font: inherit;
  background: var(--sub);
  color: var(--fg);
  border: 1px solid var(--line);
  border-radius: 7px;
  padding: 6px;
}
.tools {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}
.strip {
  position: relative;
  background: var(--grey);
}
.strip i {
  position: absolute;
}
.scroll {
  max-height: 520px;
}
thead {
  position: sticky;
  top: 0;
  background: var(--card);
}
#scatter {
  height: 180px;
  margin-top: 8px;
}
.kpis small {
  position: relative;
  z-index: 1;
}
@media (max-width: 980px) {
  .grid.water {
    grid-template-columns: 1fr;
  }
}
</style><section class="kpis"></section>
<div class="row" style="margin-top:16px"><div class="tools"><div id="groups" class="seg mini"></div><select id="stroke" aria-label="Filter by stroke"></select></div><small id="summary"></small></div><section class="grid"><article><div class="row charthead"><h2 id="chartTitle"></h2><div class="seg mini" id="modes" role="group" aria-label="Chart metric"></div></div><div class="interactive" id="bars"></div><div class="legend" id="legend"></div><div class="note" id="insight"></div></article><article class="side"></article><slot></slot></section>
<section class="traces"></section>
<div class="hint" id="missing"></div><article class="table"><div class="row"><h2 id="tableTitle"></h2><div class="seg mini" id="filters" role="group" aria-label="Interval selection"></div></div><div class="scroll"><table><thead></thead><tbody></tbody></table></div></article>
<details><summary>About these swim metrics</summary><div id="info"></div></details>`;
  const paths = {
    clock: "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M12 6v6l4 2",
    pace: "M3 18a10 10 0 1 1 18 0M12 14l5-6M3 18h18",
    heart: "M2 12h5l3-8 4 16 3-8h5",
    distance: "M4 3v18M4 6h16M4 18h16M20 3v18M8 9v6m4-6v6m4-6v6",
    flag: "M5 21V4q4-3 8 0t8 0v10q-4 3-8 0t-8 0",
    info: "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M12 16v-5m0-4v.5",
  };
  function icon(k) {
    return (
      '<svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="' +
      paths[k] +
      '"/></svg>'
    );
  }
  const num = (x) => x.toLocaleString("en-US", { maximumFractionDigits: 2 }),
    pad = (n) => String(n).padStart(2, "0"),
    clock = (n) => {
      const t = Math.round(n);
      return (
        (t >= 3600
          ? Math.floor(t / 3600) + ":" + pad(Math.floor(t / 60) % 60)
          : Math.floor(t / 60)) +
        ":" +
        pad(t % 60)
      );
    },
    avg = (a) => a.reduce((s, v) => s + v, 0) / a.length;
  const color = (k) => "var(--" + k + ")",
    dot = (k) => '<i class="dot" style="--color:' + color(k) + '"></i>',
    legend = (k, l) => "<span>" + dot(k) + l + "</span>";
  function buttons(sel, items, active, fn) {
    $(sel).innerHTML = items
      .map(
        (s, i) =>
          '<button aria-pressed="' +
          (i === active) +
          '" class="' +
          (i === active ? "active" : "") +
          '">' +
          s +
          "</button>",
      )
      .join("");
    $$(sel + " button").forEach(
      (el, i) =>
        (el.onclick = () => {
          fn(i);
          $(sel).children[i]?.focus({ preventScroll: true });
        }),
    );
  }
  function spark(arr, key) {
    arr = arr.filter(Number.isFinite);
    if (arr.length < 2) return "";
    const min = Math.min(...arr),
      span = Math.max(...arr) - min || 1;
    const path = arr
      .map(
        (x, i) =>
          (i ? "L" : "M") +
          ((i * 120) / (arr.length - 1)).toFixed(1) +
          " " +
          (37 - ((x - min) * 31) / span).toFixed(1),
      )
      .join("");
    return (
      '<svg class="spark" viewBox="0 0 120 44" preserveAspectRatio="none" aria-hidden="true"><defs><linearGradient id="sp' +
      key +
      '" x2="0" y2="1"><stop stop-color="' +
      color(key) +
      '" stop-opacity=".24"/><stop offset="1" stop-color="' +
      color(key) +
      '" stop-opacity="0"/></linearGradient></defs><path d="' +
      path +
      'V44H0Z" fill="url(#sp' +
      key +
      ')"/><path d="' +
      path +
      '" stroke="' +
      color(key) +
      '" stroke-width="1.5" fill="none"/></svg>'
    );
  }
  function card(k, label, v, u, desc, tint, arr) {
    return (
      '<article style="--tint:' +
      color(tint) +
      '"><div class="klabel">' +
      icon(k) +
      label +
      '</div><div class="stat">' +
      v +
      " <em>" +
      u +
      "</em></div><small>" +
      desc +
      "</small>" +
      spark(arr, tint) +
      "</article>"
    );
  }
  const txt = (x, y, s, anchor = "middle") =>
    '<text class="axis" x="' +
    x +
    '" y="' +
    y +
    '" text-anchor="' +
    anchor +
    '">' +
    s +
    "</text>";
  const line = (x, y, x2, y2, c = "grid", a = "4 4") =>
    '<path d="M' +
    x +
    " " +
    y +
    "L" +
    x2 +
    " " +
    y2 +
    '" stroke="' +
    color(c) +
    '" stroke-dasharray="' +
    a +
    '"/>';
  const svg = (w, h, s) =>
    '<svg width="100%" height="' +
    h +
    '" viewBox="0 0 ' +
    w +
    " " +
    h +
    '">' +
    s +
    "</svg>";
  function tip(el, x, s) {
    let div = document.createElement("div");
    div.className = "tip";
    div.innerHTML = s;
    el.append(div);
    div.style.left =
      Math.max(
        0,
        Math.min(
          el.clientWidth - div.offsetWidth,
          x + div.offsetWidth + 15 > el.clientWidth
            ? x - div.offsetWidth - 9
            : x + 9,
        ),
      ) + "px";
  }
  const {
    unit,
    scale,
    pool,
    intervals,
    lengths,
    splits,
    active,
    rest,
    gap,
    pace,
  } = d;
  const dist = (m) => (m > 0 ? num(Math.round(m / scale)) + " " + unit : "—"),
    round = (n) => (Number.isFinite(n) ? num(Math.round(n)) : "—"),
    time = (t) => (Number.isFinite(t) ? clock(t) : "—"),
    per = " / 100 " + unit;
  let cum = 0;
  const groups = [
    ["Splits", splits],
    [pool ? "Intervals" : "Laps", intervals],
    ["Lengths", lengths],
  ].filter(([, rows]) => rows.length);
  let group = 0,
    mode = "pace",
    rows = [],
    filter = "",
    distanceFilter = 0;
  const primary = groups[0]?.[1] || [],
    recorded = pool && active > 0;
  const best = primary
    .filter((s) => s.pace && !s.suspect)
    .sort((a, b) => a.pace - b.pace)[0];
  $(".kpis").innerHTML =
    card(
      "distance",
      "Distance",
      d.distance > 0 ? round(d.distance / scale) : "—",
      unit,
      pool
        ? [
            intervals.length ? intervals.length + " intervals" : "",
            lengths.length ? lengths.length + " lengths" : "",
          ]
            .filter(Boolean)
            .join(" · ") || "Pool swim"
        : splits.length + " complete splits",
      "blue",
      primary.map((s) => (cum += s.m)),
    ) +
    card(
      "pace",
      recorded ? "Avg swim pace" : "Elapsed pace",
      time(pace),
      per,
      best
        ? "Best " + time(best.pace) + (pool ? " interval" : " split")
        : "Session average",
      "accent",
      primary.map((s) => (s.pace ? -s.pace : null)),
    ) +
    card(
      "clock",
      recorded ? "Swim time" : "Elapsed time",
      clock(recorded ? active : d.duration),
      "",
      recorded
        ? clock(rest) + " rest"
        : intervals.length
          ? intervals.length + " recorded laps"
          : "Session duration",
      "green",
      primary.map((s) => s.sec),
    ) +
    card(
      "heart",
      "Avg heart rate",
      round(d.hr),
      "bpm",
      d.max ? "Peak " + round(d.max) + " bpm" : "Peak unavailable",
      "red",
      d.samples.map((s) => s[1]).filter((v, i) => i % 5 === 0),
    );
  const all = [...intervals, ...lengths],
    hasSwolf = all.some((s) => s.swolf) || d.swolf;
  const labels = [
    d.stroke,
    d.strokes ? round(d.strokes) + " strokes" : "",
    d.swolf ? "Avg SWOLF " + round(d.swolf) : "",
  ].filter(Boolean);
  $("#summary").textContent =
    labels.join(" · ") || (pool ? "" : "GPS splits · estimated");
  $("#summary").parentElement.hidden =
    groups.length < 2 &&
    !$("#summary").textContent &&
    new Set(primary.map((s) => s.stroke).filter(Boolean)).size < 2;
  $("#info").innerHTML =
    "<p>" +
    (pool
      ? "Intervals are recorded swim laps. Swim pace uses active time and distance. Zero-distance rest laps are shown separately. Grey marks time outside the recorded intervals."
      : "Splits are estimated from recorded distance and elapsed time. Only complete 100 " +
        unit +
        " splits are included. Large distance jumps, long gaps or implausibly fast splits are flagged and excluded from best pace.") +
    "</p><p>SWOLF combines seconds and strokes for one length. Compare the same stroke and pool length. An asterisk marks a calculated value. Missing stroke types and scores are left blank.</p>";
  const hasStroke = d.stroke || all.some((r) => r.stroke);
  if (pool && (!hasSwolf || !lengths.length || !hasStroke)) {
    const missing = [
      !hasSwolf ? "SWOLF" : "",
      !lengths.length ? "individual lengths" : "",
      !hasStroke ? "stroke type" : "",
    ].filter(Boolean);
    $("#missing").innerHTML =
      icon("info") +
      "<span>Missing from saved laps · " +
      missing.join(" · ") +
      "</span>" +
      (refresh
        ? '<button>Refresh swim details</button><span role="status"></span>'
        : "");
    const b = $("#missing button");
    if (b)
      b.onclick = async () => {
        b.disabled = true;
        const status = $("[role=status]");
        status.textContent = "Checking Garmin…";
        try {
          status.textContent = await refresh();
        } catch {
          status.textContent = "Could not refresh this swim.";
        } finally {
          b.disabled = false;
        }
      };
  }
  const side = $(".side");
  side.hidden = !recorded;
  $(".grid").classList.toggle("water", !!host.childElementCount);
  $(".grid").classList.toggle("single", !recorded && !host.childElementCount);
  if (recorded) {
    const items = [
      ["blue", "Swimming", active],
      ["green", "Rest", rest],
      ["grey", "Other", gap],
    ];
    let pos = 0;
    $(".side").innerHTML =
      '<div class="row"><h2>Time breakdown</h2><small>' +
      clock(d.duration) +
      ' elapsed</small></div><div class="ringbox"><div class="ring"><svg viewBox="0 0 120 120">' +
      items
        .map(([c, l, v]) => {
          let part = (v / d.duration) * 100,
            off = pos;
          pos += part;
          return (
            '<circle cx="60" cy="60" r="52" pathLength="100" fill="none" stroke="' +
            color(c) +
            '" stroke-width="11" stroke-dasharray="' +
            Math.max(0, part - 0.6) +
            ' 100" stroke-dashoffset="' +
            -off +
            '" transform="rotate(-90 60 60)"/>'
          );
        })
        .join("") +
      '</svg><div class="center"><strong>' +
      Math.round((active * 100) / d.duration) +
      '%</strong>Swimming</div></div><div class="keys">' +
      items
        .map(
          ([c, l, v]) =>
            '<div class="key">' +
            dot(c) +
            l +
            "<strong>" +
            clock(v) +
            "</strong></div>",
        )
        .join("") +
      '</div></div><div><small>Session timeline</small><div class="strip interactive">' +
      d.spans
        .map(
          (r, i) =>
            '<i style="left:' +
            (100 * r.start) / d.duration +
            "%;width:" +
            (100 * r.sec) / d.duration +
            "%;background:" +
            color(r.rest ? "green" : "blue") +
            '"></i>',
        )
        .join("") +
      '</div><div class="row"><small>0:00</small><small>' +
      clock(d.duration) +
      "</small></div></div>";
    const el = $(".strip");
    el.onpointermove = (e) =>
      hoverTime(
        ((e.clientX - el.getBoundingClientRect().left) / el.clientWidth) *
          d.duration,
      );
    el.onpointerleave = clearHover;
  }
  const available = [
    [1, "Heart rate", "bpm"],
    [3, "Stroke cadence", "spm"],
  ].filter(([key]) => d.samples.some((s) => s[key] > 0));
  $(".traces").innerHTML =
    available
      .map(([key, title, u]) => {
        const values = d.samples.map((x) => x[key]).filter((n) => n > 0);
        return (
          '<article><div class="row"><h2>' +
          title +
          "</h2><small>Avg <b>" +
          round(key === 1 && d.hr ? d.hr : avg(values)) +
          " " +
          u +
          '</b></small></div><div class="trace interactive" data-key="' +
          key +
          '"></div></article>'
        );
      })
      .join("") +
    '<article id="relation" hidden><div class="row"><h2>SWOLF vs pace</h2><small>Pace' +
    per +
    ' · SWOLF ↑</small></div><div id="scatter" class="interactive"></div></article>';
  function selectGroup(i) {
    group = i;
    filter = "";
    distanceFilter = 0;
    const source = groups[group]?.[1] || [];
    $("#groups").hidden = groups.length < 2;
    buttons(
      "#groups",
      groups.map((g) => g[0]),
      group,
      selectGroup,
    );
    const strokes = [...new Set(source.map((r) => r.stroke).filter(Boolean))];
    const select = $("#stroke");
    select.hidden = strokes.length < 2;
    select.replaceChildren(
      new Option("All strokes", ""),
      ...strokes.map((s) => new Option(s, s)),
    );
    select.onchange = () => {
      filter = select.value;
      distanceFilter = 0;
      update();
    };
    update();
  }
  const metrics = {
    pace: ["Pace", "Pace" + per, time, "blue"],
    swolf: ["SWOLF", "SWOLF", round, "green"],
    strokes: ["Strokes", "Stroke count", round, "gold"],
    m: ["Distance", "Distance (" + unit + ")", (v) => round(v / scale), "blue"],
    rest: ["Rest", "Rest after interval", time, "green"],
    hr: ["HR", "Heart rate (bpm)", round, "red"],
    cad: ["Cadence", "Stroke cadence (spm)", round, "green"],
  };
  function update() {
    clearHover();
    const [title, source] = groups[group] || ["Intervals", []];
    const selected = source.filter((s) => !filter || s.stroke === filter);
    const options = [
      ...new Set(
        selected.map((s) => Math.round(s.m / scale)).filter((m) => m > 0),
      ),
    ].sort((a, b) => a - b);
    const showDistances = pool && options.length > 1;
    if (options.length > 5) {
      const count = (n) =>
        selected.filter((s) => Math.round(s.m / scale) === n).length;
      const popular = options
        .filter((n) => count(n) > 1)
        .sort((a, b) => count(b) - count(a))
        .slice(0, 5);
      if (popular.length)
        options.splice(0, options.length, ...popular.sort((a, b) => a - b));
    }
    $("#filters").hidden = !showDistances;
    if (showDistances)
      buttons(
        "#filters",
        ["All", ...options.map((n) => n + " " + unit)],
        distanceFilter,
        (i) => {
          distanceFilter = i;
          update();
        },
      );
    rows = selected.filter(
      (s) =>
        !distanceFilter ||
        Math.round(s.m / scale) === options[distanceFilter - 1],
    );
    $("#chartTitle").textContent =
      title === "Splits"
        ? "100 " + unit + " splits"
        : title === "Intervals"
          ? "Swim intervals"
          : title === "Lengths"
            ? "Pool lengths"
            : "Garmin laps";
    $("#tableTitle").textContent = title.slice(0, -1) + " details";
    const keys = Object.keys(metrics).filter(
      (k) => rows.some((s) => s[k] > 0) && (k !== "m" || options.length > 1),
    );
    if (!keys.includes(mode)) mode = keys[0];
    buttons(
      "#modes",
      keys.map((k) => metrics[k][0]),
      keys.indexOf(mode),
      (i) => {
        mode = keys[i];
        update();
      },
    );
    $("#modes").hidden = keys.length < 2;
    const cols = [
      [title.slice(0, -1), (s) => pad(s.number)],
      ["Distance", (s) => dist(s.m)],
      ["Time", (s) => time(s.sec)],
      ["Pace" + per, (s) => time(s.pace) + (s.suspect ? " *" : "")],
    ];
    if (title === "Lengths") cols.push(["Interval", (s) => s.parent]);
    for (const [k, l, f] of [
      ["stroke", "Stroke", (v) => v],
      ["strokes", "Strokes", round],
      ["swolf", "SWOLF", round],
      ["hr", "Avg HR", round],
      ["max", "Peak HR", round],
      ["cad", "spm", round],
      ["rest", "Rest", time],
    ]) {
      if (rows.some((r) => r[k]))
        cols.push([
          l,
          (r) =>
            r[k] ? f(r[k]) + (k === "swolf" && r.derived ? " *" : "") : "—",
        ]);
    }
    $(".table").hidden = !rows.length;
    $("thead").innerHTML =
      "<tr>" + cols.map(([l]) => "<th>" + l + "</th>").join("") + "</tr>";
    $("tbody").innerHTML = rows
      .map(
        (r, i) =>
          '<tr data-i="' +
          i +
          '">' +
          cols.map(([, f]) => "<td>" + f(r) + "</td>").join("") +
          "</tr>",
      )
      .join("");
    $$("tbody tr").forEach((el, i) => {
      el.onpointerenter = () => hoverRow(i);
      el.onpointerleave = clearHover;
    });
    const bad = rows.filter((s) => s.suspect).length;
    const scores = rows.filter((s) => s.swolf > 0);
    const total = rows.reduce((s, r) => s + (r.m || 0), 0);
    const notes = [
      rows.length + " " + title.toLowerCase(),
      total ? dist(total) : "",
      scores.length
        ? "Avg SWOLF <b>" + round(avg(scores.map((s) => s.swolf))) + "</b>"
        : "",
      bad ? bad + " flagged GPS splits *" : "",
      rows.some((r) => r.derived) ? "* Calculated SWOLF" : "",
    ].filter(Boolean);
    // Show the longest run of equal-distance repeats, excluding rests.
    if (
      title === "Intervals" &&
      !filter &&
      !distanceFilter &&
      rows.length >= 3
    ) {
      let run = [],
        longest = [];
      for (const row of rows) {
        if (!row.pace || Math.abs(row.m - run.at(-1)?.m) > 0.5) run = [];
        if (row.pace) run.push(row);
        if (run.length > longest.length) longest = run;
      }
      if (longest.length >= 3) {
        const avgPace = avg(longest.map((s) => s.pace));
        notes.splice(
          0,
          2,
          "<b>" + longest.length + " × " + dist(longest[0].m) + "</b>",
          "Intervals " + longest[0].number + "–" + longest.at(-1).number,
          "Avg " + clock(avgPace) + per,
        );
      }
    }
    $("#insight").innerHTML =
      icon("flag") +
      "<div>" +
      (rows.length
        ? notes.join(" &nbsp;·&nbsp; ")
        : "No timed intervals available") +
      "</div>";
    $("#relation").hidden = scores.filter((s) => s.pace > 0).length < 2;
    $(".traces").classList.toggle(
      "pair",
      available.length + Number(!$("#relation").hidden) > 1,
    );
    redraw();
  }
  function drawBars() {
    const el = $("#bars");
    el.hidden = !mode;
    $("#legend").innerHTML = "";
    if (!mode) return;
    const w = el.clientWidth,
      h = el.clientHeight,
      x0 = 45,
      b = h - 26,
      top = 16,
      step = (w - 50) / rows.length;
    const [, label, format, tint] = metrics[mode],
      reverse = mode === "pace";
    const vals = rows.map((s) => s[mode]).filter(Number.isFinite);
    let min = reverse
      ? Math.max(0, Math.floor(Math.min(...vals) / 10) * 10 - 10)
      : 0;
    const raw = (Math.max(...vals) - min + 1) / 4;
    const power = 10 ** Math.floor(Math.log10(raw));
    const tick = reverse
      ? [1, 2, 5, 10, 15, 20, 30, 45, 60, 90, 120, 180, 300].find(
          (n) => n >= raw,
        )
      : null;
    const max =
      min +
      4 *
        (tick ||
          Math.max(
            1,
            power *
              [1, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10].find((n) => n * power >= raw),
          ));
    const Y = (v) =>
      top +
      (b - top) * (reverse ? (v - min) / (max - min) : (max - v) / (max - min));
    let s = "";
    for (let i = 0; i < 5; i++) {
      let v = min + ((max - min) * i) / 4,
        y = Y(v);
      s += line(x0, y, w - 5, y) + txt(x0 - 8, y + 4, format(v), "end");
    }
    const bw = Math.min(66, step * 0.73);
    const fastest = reverse
      ? rows
          .filter((r) => r.pace && !r.suspect)
          .sort((a, b) => a.pace - b.pace)[0]
      : null;
    const ref =
      reverse && rows.every((r) => r.pace > 0)
        ? (rows.reduce((a, r) => a + r.sec, 0) * 100 * scale) /
          rows.reduce((a, r) => a + r.m, 0)
        : avg(vals);
    rows.forEach((r, i) => {
      const v = r[mode],
        x = x0 + (i + 0.5) * step,
        y = Y(v);
      if (Number.isFinite(v))
        s +=
          '<rect class="bar" data-i="' +
          i +
          '" x="' +
          (x - bw / 2) +
          '" y="' +
          y +
          '" width="' +
          bw +
          '" height="' +
          Math.max(0, b - y) +
          '" rx="' +
          Math.min(4, bw / 4) +
          '" fill="' +
          color(r.suspect ? "grey" : fastest === r ? "accent" : tint) +
          '"/>';
      if (i % Math.max(1, Math.ceil(25 / step)) === 0)
        s += txt(x, b + 18, r.number);
      if (step > 58 && Number.isFinite(v))
        s += txt(
          x,
          mode !== "m" && Math.abs(Y(ref) - (y - 10)) < 10
            ? Math.max(11, y - 22)
            : y - 6,
          format(v),
        );
    });
    if (mode !== "m") s += line(x0, Y(ref), w - 5, Y(ref), "mute", "5 4");
    el.innerHTML = svg(w, h, s);
    $("#legend").innerHTML =
      legend(tint, label) +
      (fastest ? legend("accent", "Best " + time(fastest.pace)) : "") +
      (mode === "m"
        ? ""
        : '<span><i class="dash"></i>Avg ' + format(ref) + "</span>");
    el.onpointermove = (e) =>
      hoverRow(
        Math.max(
          0,
          Math.min(
            rows.length - 1,
            Math.floor(
              (e.clientX - el.getBoundingClientRect().left - x0) / step,
            ),
          ),
        ),
      );
    el.onpointerleave = clearHover;
  }
  function drawScatter() {
    if ($("#relation").hidden) return;
    const el = $("#scatter"),
      w = el.clientWidth,
      h = el.clientHeight;
    const ps = rows
      .map((s, i) => ({ ...s, i }))
      .filter((s) => s.swolf > 0 && s.pace > 0);
    const axis = (key, lo, hi) => {
      const a = ps.map((p) => p[key]),
        min = Math.floor(Math.min(...a)) - 1,
        max = Math.ceil(Math.max(...a)) + 1;
      return {
        min,
        range: max - min,
        v: (n) => lo + ((n - min) / (max - min)) * (hi - lo),
      };
    };
    const x = axis("pace", 39, w - 22),
      y = axis("swolf", h - 26, 10);
    let s = "";
    for (let i = 0; i <= 4; i++) {
      let n = Math.round(y.min + (y.range * i) / 4),
        t = x.min + (x.range * i) / 4;
      s +=
        line(37, y.v(n), w - 17, y.v(n)) +
        txt(28, y.v(n) + 4, n, "end") +
        txt(x.v(t), h - 6, clock(t));
    }
    el.innerHTML = svg(
      w,
      h,
      s +
        ps
          .map(
            (p) =>
              '<circle data-i="' +
              p.i +
              '" cx="' +
              x.v(p.pace) +
              '" cy="' +
              y.v(p.swolf) +
              '" r="4.5" fill="var(--green)" opacity=".8"/>',
          )
          .join(""),
    );
    el.onpointermove = (e) => {
      const box = el.getBoundingClientRect(),
        D = (p) =>
          Math.hypot(
            x.v(p.pace) + box.left - e.clientX,
            y.v(p.swolf) + box.top - e.clientY,
          );
      hoverRow(ps.reduce((a, b) => (D(a) < D(b) ? a : b)).i);
    };
    el.onpointerleave = clearHover;
  }
  function drawLines() {
    $$(".trace").forEach((el) => {
      const w = el.clientWidth,
        h = el.clientHeight,
        b = h - 24,
        x0 = 37,
        end = w - 9,
        X = (t) => x0 + ((end - x0) * t) / d.duration;
      const key = Number(el.dataset.key),
        values = d.samples.map((r) => r[key]).filter((n) => n != null),
        min = Math.max(0, Math.floor((Math.min(...values) - 1) / 10) * 10),
        max = min + Math.ceil((Math.max(...values) + 2 - min) / 20) * 20,
        Y = (n) => b - ((b - 10) * (n - min)) / (max - min),
        tint = key === 3 ? "green" : "red";
      let s = "";
      if (recorded) {
        const lastSpan = d.spans.at(-1),
          stop = lastSpan.start + lastSpan.sec;
        if (stop < d.duration - 1)
          s +=
            '<rect x="' +
            X(stop) +
            '" y="10" width="' +
            (end - X(stop)) +
            '" height="' +
            (b - 10) +
            '" fill="var(--grey)" opacity=".15"/>';
        for (const { start, sec: len, rest } of d.spans)
          if (rest)
            s +=
              '<rect x="' +
              X(start) +
              '" width="' +
              (X(start + len) - X(start)) +
              '" height="' +
              (b - 10) +
              '" y="10" fill="var(--green)" opacity=".10"/>';
      }
      for (let i = 0; i <= 4; i++) {
        let v = min + ((max - min) * i) / 4;
        s += line(x0, Y(v), end, Y(v)) + txt(x0 - 8, Y(v) + 4, num(v), "end");
      }
      const n = w > 800 ? 6 : w > 450 ? 4 : 3;
      for (let i = 0; i <= n; i++) {
        const t = (i * d.duration) / n;
        s += txt(
          X(t),
          b + 18,
          clock(t),
          !i ? "start" : i === n ? "end" : "middle",
        );
      }
      let path = "",
        prev = -100;
      const raw = d.samples
        .map((r) => [r[0] * 1000, r[key]])
        .filter((r) => r[1] != null);
      const trace = prefs.smoothing
        ? adaptiveSeries(raw, w, d.duration * 1000, true, false)
        : raw;
      for (const [ms, value] of trace) {
        const r = { 0: ms / 1000, [key]: value };
        if (r[key] == null) continue;
        path +=
          (r[0] - prev > 15 ? "M" : "L") +
          X(r[0]).toFixed(1) +
          " " +
          Y(r[key]).toFixed(1);
        prev = r[0];
      }
      s +=
        line(
          x0,
          Y(avg(values)),
          X(d.samples.at(-1)[0]),
          Y(avg(values)),
          "mute",
          "5 5",
        ) +
        '<path d="' +
        path +
        '" stroke="' +
        color(tint) +
        '" stroke-width="1.65" stroke-linejoin="round" fill="none"/><g class="cursor"></g>';
      el.innerHTML = svg(w, h, s);
      el.plot = { X, Y, key, tint };
      el.onpointermove = (e) =>
        hoverTime(
          Math.max(
            0,
            Math.min(
              d.duration,
              ((e.clientX - el.getBoundingClientRect().left - x0) *
                d.duration) /
                (end - x0),
            ),
          ),
        );
      el.onpointerleave = clearHover;
    });
  }
  function clearHover() {
    $$(".tip").forEach((e) => e.remove());
    $$(".lit").forEach((e) => e.classList.remove("lit"));
    $$(".bar").forEach((e) => (e.style.opacity = ""));
    $$(".cursor").forEach((e) => e.replaceChildren());
    $$("#scatter circle[stroke]").forEach((e) => e.removeAttribute("stroke"));
    move(null);
  }
  function hoverRow(i) {
    const r = rows[i];
    if (r) hoverTime(r.start + (r.sec || 0) / 2, i);
  }
  function hoverTime(t, i) {
    clearHover();
    const j = d.spans.findIndex((l) => l.start <= t && t < l.start + l.sec);
    $$(".strip i")[j]?.classList.add("lit");
    if (i == null)
      i = rows.findIndex(
        (s) => t >= s.start && t < s.start + s.sec + (s.rest || 0),
      );
    const r = rows[i];
    if (r) {
      $$(".bar").forEach(
        (e) => (e.style.opacity = +e.dataset.i === i ? 1 : 0.4),
      );
      const bar = $('.bar[data-i="' + i + '"]');
      const desc =
        "<b>#" +
        r.number +
        " · " +
        dist(r.m) +
        (r.stroke ? " · " + r.stroke : "") +
        "</b>" +
        [
          r.pace ? time(r.pace) + per : "",
          r.hr ? round(r.hr) + " bpm" : "",
          r.swolf ? "SWOLF " + round(r.swolf) : "",
          r.strokes ? round(r.strokes) + " strokes" : "",
          r.rest ? time(r.rest) + " rest" : "",
          r.cad ? round(r.cad) + " spm" : "",
        ]
          .filter(Boolean)
          .join("<br>");
      if (bar)
        tip(
          $("#bars"),
          +bar.getAttribute("x") + Number(bar.getAttribute("width")) / 2,
          desc,
        );
      $('tr[data-i="' + i + '"]')?.classList.add("lit");
      const point = $('#scatter circle[data-i="' + i + '"]');
      if (point && !$("#relation").hidden) {
        point.setAttribute("stroke", "var(--fg)");
        tip($("#scatter"), +point.getAttribute("cx"), desc);
      }
    }
    move(d.origin + t * 1000);
    if (!d.samples.length) return;
    let n = d.samples.findIndex((x) => x[0] >= t);
    if (n < 0) n = d.samples.length - 1;
    if (n && Math.abs(t - d.samples[n - 1][0]) < Math.abs(t - d.samples[n][0]))
      n--;
    const row = d.samples[n];
    $$(".trace").forEach((el) => {
      const { X, Y, key, tint } = el.plot,
        x = X(t),
        v = row[key],
        ok = Math.abs(row[0] - t) < 5 && v != null;
      el.querySelector(".cursor").innerHTML =
        line(x, 9, x, el.clientHeight - 24, "fg", "3 3") +
        (ok
          ? '<circle cx="' +
            x +
            '" cy="' +
            Y(v) +
            '" r="4" fill="' +
            color(tint) +
            '"/>'
          : "");
      tip(
        el,
        x,
        "<b>" +
          clock(t) +
          (d.spans[j]?.rest ? " · Rest" : "") +
          "</b>" +
          (ok ? round(v) + (key === 1 ? " bpm" : " spm") : "—"),
      );
    });
  }
  function redraw() {
    clearHover();
    drawBars();
    drawLines();
    drawScatter();
  }
  selectGroup(0);
  const observer = new ResizeObserver(redraw);
  observer.observe(host);
  return () => observer.disconnect();
}
