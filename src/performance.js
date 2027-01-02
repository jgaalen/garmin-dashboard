// Only the plotted copy is smoothed. The half-window shrinks with visible
// sample density. Split at recording gaps so stops never borrow values.
function adaptiveSeries(points, width, span, clockAxis = true, pace = false) {
  const n = points.length;
  const radius = Math.min(15, Math.floor((n / Math.max(1, width)) * 0.85));
  if (!radius || n < 5 || span <= 0) return points;
  const stride = span / (n - 1),
    gap = 4 * stride;
  const window = Math.min(
    clockAxis ? (stride > 10000 ? 300000 : 15000) : Infinity,
    stride * radius * 1.25,
  );
  const out = [];
  let start = 0;
  while (start < n) {
    let end = start + 1;
    while (end < n && points[end][0] - points[end - 1][0] <= gap) end++;
    let l = start,
      r = start,
      sum = 0;
    const val = (i) => (pace ? 1 / points[i][1] : points[i][1]);
    for (let i = start; i < end; i++) {
      const x = points[i][0];
      while (r < end && r <= i + radius && points[r][0] - x <= window)
        sum += val(r++);
      while (l < i && (l < i - radius || x - points[l][0] > window))
        sum -= val(l++);
      const v = sum / (r - l);
      out.push([x, pace ? 1 / v : v]);
    }
    start = end;
  }
  return out;
}
// Local training analytics. All raw sample reads come from the dashboard.
const performanceState = {
  sport: "Running",
  calendar: "Sessions",
  selection: null,
  metrics: {},
  band: {},
  stroke: "",
  pool: "",
  rolling: false,
};
function discipline(type = "") {
  if (/(^|_)(run|running)$/.test(type)) return "Running";
  if (/cycl|bik/.test(type)) return "Cycling";
  if (/swim/.test(type)) return "Swimming";
  return type === "hiit"
    ? "HIIT"
    : type.replaceAll("_", " ").replace(/^./, (s) => s.toUpperCase()) ||
        "Other";
}
const perfMean = (a) =>
  a.length ? a.reduce((s, n) => s + n, 0) / a.length : null;
function performanceTime(n) {
  if (!Number.isFinite(n)) return "—";
  const s = Math.round(Math.abs(n)),
    p = (x) => String(x).padStart(2, "0");
  return (
    (s >= 3600
      ? Math.floor(s / 3600) + ":" + p(Math.floor(s / 60) % 60)
      : Math.floor(s / 60)) +
    ":" +
    p(s % 60)
  );
}
function correlation(pairs) {
  if (pairs.length < 3) return null;
  const x = perfMean(pairs.map((p) => p.x)),
    y = perfMean(pairs.map((p) => p.y));
  let xx = 0,
    yy = 0,
    xy = 0;
  for (const p of pairs) {
    xx += (p.x - x) ** 2;
    yy += (p.y - y) ** 2;
    xy += (p.x - x) * (p.y - y);
  }
  return xx > 1e-10 && yy > 1e-10 ? xy / Math.sqrt(xx * yy) : null;
}
function heatRows(a, points) {
  const kind = discipline(a.activitytype),
    run = kind === "Running" || footActivity(a),
    swim = kind === "Swimming";
  const interval = Math.max(60, 60 * Math.ceil(a.elapsedduration / 60 / 300)),
    count = Math.ceil(a.elapsedduration / interval);
  const metrics = [
    ["Heart rate", "--heart", (p) => p.heartrate, (v) => fmt(v) + " bpm"],
    [
      run || swim ? "Pace" : "Speed",
      "--distance",
      (p) => (p.speed > 0 ? p.speed : null),
      (v) =>
        run || swim
          ? performanceTime(
              (swim ? (units.imperial ? 91.44 : 100) : units.length) / v,
            ) +
            (swim
              ? units.imperial
                ? " /100 yd"
                : " /100 m"
              : " " + units.pace)
          : fmt(v * units.factor, 1) + " " + units.speed,
    ],
    [
      "Cadence",
      "--sleep",
      (p) => p.DoubleCadence ?? p.SwimCadence ?? p.cadence,
      (v) => fmt(v) + (run || swim ? " spm" : " rpm"),
    ],
    ["Power", "--effort", (p) => p.power, (v) => fmt(v) + " W"],
    [
      "Elevation",
      "--recovery",
      (p) => p.altitude,
      (v) =>
        fmt(v * (units.imperial ? 3.28084 : 1)) +
        (units.imperial ? " ft" : " m"),
    ],
  ];
  const rows = [];
  for (const [name, col, get, format] of metrics) {
    const sums = Array(count).fill(0),
      ns = Array(count).fill(0);
    for (const p of points) {
      const n = Math.floor((p.t - a.t) / 1000 / interval),
        v = get(p);
      if (n < 0 || n >= count || !Number.isFinite(v)) continue;
      sums[n] += v;
      ns[n]++;
    }
    const values = sums.map((s, i) => (ns[i] ? s / ns[i] : null)),
      valid = values.filter(Number.isFinite).sort((a, b) => a - b);
    if (!valid.length || valid.every((v) => v === 0)) continue;
    const [low, high] = [0.05, 0.95].map(
      (q) => valid[Math.floor((valid.length - 1) * q)],
    );
    rows.push({ name, col, format, values, low, high });
  }
  return { interval, count, rows };
}
function effortHeatmap(el, a, points, hover) {
  const { interval, count, rows } = heatRows(a, points);
  if (!rows.length) {
    el.innerHTML = "<small>No sensor samples for this activity.</small>";
    return;
  }
  el.innerHTML =
    '<div class="effort">' +
    rows
      .map(
        (r) =>
          '<div class="heatrow"><span>' +
          r.name +
          "</span><div>" +
          r.values
            .map((v) => {
              const ratio =
                r.high === r.low
                  ? 0.6
                  : Math.max(0, Math.min(1, (v - r.low) / (r.high - r.low)));
              return (
                '<i style="background:' +
                (v == null ? "var(--surface)" : "var(" + r.col + ")") +
                ";opacity:" +
                (v == null ? 1 : 0.14 + 0.86 * ratio) +
                '"></i>'
              );
            })
            .join("") +
          "</div></div>",
      )
      .join("") +
    '<div class="heatrow"><span>' +
    interval / 60 +
    ' min</span><div class="ticks"><small>0:00</small><small>' +
    performanceTime(interval * Math.floor(count / 2)) +
    "</small><small>" +
    performanceTime(a.elapsedduration) +
    '</small></div></div><div class="float" hidden></div></div><small>Brighter cells show higher values or faster pace within each row. Grey means no reading.</small>';
  const box = el.querySelector(".effort"),
    tip = box.querySelector(".float"),
    cells = [...box.querySelectorAll(".heatrow:not(:last-of-type) div")].filter(
      (e) => e.firstElementChild?.matches("i"),
    );
  let last = null;
  box.onpointermove = (e) => {
    const rect = cells[0].getBoundingClientRect(),
      i = Math.max(
        0,
        Math.min(
          count - 1,
          Math.floor((count * (e.clientX - rect.left)) / rect.width),
        ),
      );
    for (const row of cells) {
      row.children[last]?.classList.remove("focus");
      row.children[i].classList.add("focus");
    }
    last = i;
    tip.innerHTML =
      "<b>" +
      performanceTime(interval * i) +
      " – " +
      performanceTime(Math.min(interval * (i + 1), a.elapsedduration)) +
      "</b>" +
      rows
        .map(
          (r) =>
            '<div style="color:var(' +
            r.col +
            ')">' +
            r.name +
            " · " +
            (r.values[i] == null ? "—" : r.format(r.values[i])) +
            "</div>",
        )
        .join("");
    tip.hidden = false;
    tip.style.left =
      Math.max(
        0,
        Math.min(
          box.clientWidth - tip.offsetWidth,
          e.clientX - box.getBoundingClientRect().left + 10,
        ),
      ) + "px";
    hover?.(a.t + Math.min(a.elapsedduration, interval * (i + 0.5)) * 1000);
  };
  box.onpointerleave = () => {
    tip.hidden = true;
    cells.forEach((row) => row.children[last]?.classList.remove("focus"));
    hover?.(null);
  };
}
const effortStyle = `
.heatrow{display:grid;grid-template-columns:78px 1fr;gap:8px;align-items:center;margin:5px 0;color:var(--muted);font-size:12px}
.heatrow>div{display:flex;justify-content:space-between;gap:1px;min-width:0}
.heatrow i{flex:1;min-width:0;height:22px;border-radius:2px}.heatrow i.focus{outline:1px solid var(--fg);opacity:1!important}
.effort{position:relative;margin:15px 0 10px}.float{position:absolute;top:15px;z-index:3;pointer-events:none;background:var(--header);box-shadow:0 6px 24px #0004;border:1px solid var(--line);border-radius:8px;padding:10px 12px;font-size:12px;line-height:1.55;white-space:nowrap;color:var(--fg)}small{font-size:12px;color:var(--muted)}
@media(max-width:700px){.heatrow>div{gap:0}.heatrow i{border-radius:0}}
`;
function activityEffort(el, act, points) {
  if (!points.length) return;
  const root = el.attachShadow({ mode: "open" });
  root.innerHTML =
    "<style>" +
    effortStyle +
    "article{padding:18px 20px;margin:0 0 20px;border:1px solid var(--line);border-radius:12px;background:var(--card);font-size:15px}</style><article><b>Effort heatmap</b><div></div></article>";
  effortHeatmap(root.querySelector("article div"), act, points, (t) =>
    movePin(t),
  );
}
function performanceSwim(a, v, stroke = "", length = "") {
  const source = swimSession(
    a,
    { activitylap: v.laps || [], activitygps: [] },
    false,
  );
  let rows = source.lengths.length ? source.lengths : source.intervals;
  const types = rows.map((s) => s.stroke).filter(Boolean);
  const pools = source.lengths
    .filter((s) => s.m > 0)
    .map((s) => Math.round(s.m * 100) / 100);
  if (stroke) rows = rows.filter((s) => s.stroke === stroke);
  if (length)
    rows = rows.filter(
      (s) => Math.round(s.m * 100) / 100 === +length && source.lengths.length,
    );
  const valid = rows.filter((s) => s.sec > 0 && s.m > 0);
  const total = (k) => valid.reduce((sum, r) => sum + r[k], 0);
  const pace = valid.length
    ? (100 * total("sec")) / total("m")
    : stroke || length
      ? null
      : source.pace;
  const mean = (k) => perfMean(rows.map((r) => r[k]).filter((n) => n > 0));
  const best = {};
  // Use actual turns for pool records, never prorate a long interval.
  if (source.pool)
    for (const m of [50, 100, 400, 1000]) {
      for (let i = 0; i < valid.length; i++) {
        let distance = 0,
          sec = 0;
        for (let j = i; j < valid.length; j++) {
          const r = valid[j];
          if (
            j > i &&
            (!source.lengths.length ||
              r.parent !== valid[i].parent ||
              r.number !== valid[j - 1].number + 1 ||
              r.start > valid[j - 1].start + valid[j - 1].sec + 2)
          )
            break;
          distance += r.m;
          sec += r.sec;
          if (Math.abs(distance - m) < 0.1)
            best[m] = Math.min(best[m] ?? Infinity, sec);
          if (distance >= m - 0.1) break;
        }
      }
    }
  const whole = !stroke && !length;
  return {
    types,
    pools,
    pace,
    swolf: mean("swolf") ?? (whole ? a.averageSWOLF : null),
    strokes: source.lengths.length ? mean("strokes") : null,
    hr: mean("hr") ?? (whole ? a.averagehr : null),
    best,
    rows,
  };
}
// Distances match the best-effort keys from the local performance API.
const runTargets = {
  1000: ["1 km"],
  5000: ["5 km", "time5k"],
  10000: ["10 km", "time10k"],
  21097: ["Half marathon", "timehalfmarathon"],
  42195: ["Marathon", "timemarathon"],
};
function bestCurve(runs, length) {
  const wins = new Map();
  for (const { a, v } of runs)
    for (const [key, meters] of Object.entries(v.curve || {})) {
      const seconds = Number(key);
      if (!(seconds > 0 && meters > 0)) continue;
      const y = (seconds * length) / meters;
      if (!wins.has(seconds) || wins.get(seconds).y > y)
        wins.set(seconds, { x: seconds, y, a, meters });
    }
  return [...wins.values()].sort((a, b) => a.x - b.x);
}
function recordProgression(runs, distance) {
  const history = [];
  for (const { a, v } of runs.slice().sort((x, y) => x.a.t - y.a.t)) {
    const y = v.best?.[distance];
    if (
      y > 0 &&
      (!history.length || Math.round(y) < Math.round(history.at(-1).y))
    )
      history.push({ a, x: a.t, y });
  }
  return history;
}
function suggestedDistance(a) {
  const title = a.activityname || "";
  const distance = Object.keys(runTargets).find(
    (k) => +k !== 1000 && Math.abs(a.distance / k - 1) <= 0.03,
  );
  if (!distance) return null;
  const explicit = /\b(5|10)\s*k(?:m)?\b/i.exec(title);
  if (explicit && Number(explicit[1]) * 1000 !== Number(distance)) return null;
  return explicit ||
    /\b(race|wedstrijd|parkrun|loop|trimloop|halve|marathon|marat[oó]n|halfmarathon|half marathon)\b/i.test(
      title,
    )
    ? distance
    : null;
}
function raceResult(a, override, predictions, day) {
  const distance = override?.distance ?? suggestedDistance(a);
  const field = runTargets[distance]?.[1];
  if (!field) return null;
  // Garmin forecasts are stamped at UTC midnight for their calendar date.
  const forecast = predictions.findLast(
    (p) => p.t < day && p.t >= day - 14 * 86400000 && p[field] > 0,
  );
  const seconds = override?.seconds || a.elapsedduration;
  return {
    a,
    distance,
    seconds,
    source: override?.seconds ? "Official" : override ? "Watch" : "Suggested",
    forecast: forecast?.[field],
    stamp: forecast?.t,
  };
}
function parseFinish(raw) {
  if (!/^(?:\d{1,2}:)?[0-5]?\d:[0-5]\d$/.test(raw)) return null;
  return raw.split(":").reduce((v, n) => 60 * v + Number(n), 0) || null;
}

function performancePage(
  host,
  activities,
  from,
  until,
  openActivity,
  predictions = [],
) {
  const root = host.attachShadow({ mode: "open" }),
    q = (s) => root.querySelector(s),
    state = performanceState;
  const clean = new AbortController(),
    signal = clean.signal;
  const label = (a) =>
    date(a.t, { day: "numeric", month: "short", year: "numeric" }) +
    " · " +
    (a.activityname || a.activitytype);
  const activitiesById = new Map(
    activities
      .filter(
        (a) =>
          a.activityid &&
          a.elapsedduration > 0 &&
          a.t >= from &&
          a.t < until &&
          !/^no[ _]activity$/i.test(a.activitytype),
      )
      .map((a) => [a.activityid, a]),
  );
  const all = [...activitiesById.values()].sort((a, b) => b.t - a.t);
  const available = new Set(all.map((a) => discipline(a.activitytype)));
  const preferred = ["Running", "Cycling", "Swimming"];
  const sports = [
    ...preferred.filter((s) => available.has(s)),
    ...[...available].filter((s) => !preferred.includes(s)),
  ];
  if (sports.length > 1) sports.push("All sports");
  const rangeStart = from || all.at(-1)?.t || until - D,
    startDay = Date.parse(iso(rangeStart)),
    endDay = Date.parse(iso(until - 1));
  const cached = new Map();
  let list = [],
    kind,
    version = 0,
    graphs = [],
    disposeRoute,
    effortAbort;
  function clearRoute() {
    // Empty sports and pending requests may leave no replacement map.
    // Consume this cleanup once, even if another switch happens immediately.
    const cleanup = disposeRoute;
    disposeRoute = undefined;
    cleanup?.();
  }
  root.innerHTML = `<style>${effortStyle}
 :host{display:block;color:var(--fg);font-size:14px;font-variant-numeric:tabular-nums;container-type:inline-size}
 *{box-sizing:border-box}[hidden]{display:none!important}
 .panel,.stat{background:var(--card);border:1px solid var(--line);border-radius:13px;padding:18px 20px;min-width:0}
 .grid,.stats{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));gap:16px;margin-bottom:16px}
 .stats{grid-template-columns:repeat(4,minmax(0,1fr))}
 .bar,.row,.tabs,.actions,.legend,.stathead{display:flex;align-items:center;gap:10px;flex-wrap:wrap}
 .bar,.row,.stathead{justify-content:space-between}.bar{margin-bottom:18px}
 h2,h3,p{margin:0}h2{font-size:16px;letter-spacing:-.4px}h3{font-size:14px}small,p{color:var(--muted);line-height:1.55}
 .tabs{gap:3px;padding:4px;border-radius:9px;border:1px solid var(--line);background:var(--card)}
 button,select{cursor:pointer;font:inherit;color:var(--muted);border:1px solid transparent;border-radius:6px;padding:7px 12px;background:none;font-weight:600;max-width:100%}
 button:hover{color:var(--fg);background:var(--surface)}button[aria-pressed=true]{color:var(--ink);background:var(--movement)}button:focus-visible,select:focus-visible{outline:2px solid var(--accent)}
 select{font-size:13px;border-color:var(--line);background:var(--surface);color:var(--fg);font-weight:500;min-width:0;padding:7px}
 .stathead{font-size:11px;letter-spacing:1.1px;font-weight:750;text-transform:uppercase}.stathead i{width:7px;height:7px;background:var(--tone);border-radius:50%}
 .stat strong{font-size:32px;display:block;font-weight:800;font-style:italic;letter-spacing:-1px;margin:12px 0 5px}
 .stat strong span{font-size:14px;color:var(--muted);letter-spacing:0;font-weight:550}
 #analysis{margin-bottom:16px}.actions{gap:7px;max-width:100%}.panel>.row{margin-bottom:12px}
 .plotbox{position:relative;min-width:0;cursor:crosshair;margin:10px 0}
 .plotbox svg{width:100%;display:block;overflow:visible}.plotbox text{font:11px system-ui;fill:var(--muted)}
 .plotbox circle{cursor:pointer}.plotbox circle.active{stroke:var(--fg);stroke-width:2px;opacity:1}
 .legend{font-size:12px;color:var(--muted);gap:14px}.legend i{border-radius:2px;width:9px;height:9px;display:inline-block;margin-right:5px}
 .action{background:var(--subtle);color:var(--accent);font-size:12px}.panel+.panel{min-width:0}
 .note{font-size:13px;color:var(--muted);line-height:1.5;padding-top:12px;border-top:1px solid var(--line);margin-top:12px}.note b{color:var(--fg)}
 #calendar{overflow:auto;scrollbar-width:thin;padding:5px 0 12px}.calgrid{display:grid;gap:3px;grid-template-columns:30px repeat(var(--weeks),minmax(7px,1fr));grid-template-rows:16px repeat(7,18px);min-width:calc(34px + 10px * var(--weeks));align-items:center}
 .calgrid span:nth-child(-n+4){position:sticky;left:0;background:var(--card);z-index:1}.calgrid span{font-size:10px;color:var(--muted);white-space:nowrap}.calgrid button{width:100%;height:100%;border-radius:3px;border:0;padding:0;min-width:0}.calgrid button:disabled{cursor:default}
 .calgrid button:hover:enabled,.calgrid button.marked{outline:1.5px solid var(--fg);outline-offset:1px}
 #daylist{display:flex;gap:6px;flex-wrap:wrap;margin-top:8px;max-height:90px;overflow:auto}
 #daylist button{font-size:12px;color:var(--distance);padding:4px 0;text-align:left}
 #map{height:308px;position:relative;isolation:isolate;overflow:hidden;border-radius:9px;background:var(--header);touch-action:none}
 #tiles,#tiles canvas,#density{position:absolute;inset:0;width:100%;height:100%}#tiles{pointer-events:none;opacity:.62;filter:saturate(.6)}#density{cursor:grab}#density:active{cursor:grabbing}
 .maptools{position:absolute;top:10px;left:10px;display:flex;flex-direction:column;background:var(--header);border-radius:7px;box-shadow:0 1px 5px #0004}
 .maptools button{font-size:15px;padding:7px;color:var(--fg)}
 #credit{position:absolute;bottom:0;right:0;font-size:10px;background:#111c;color:white;padding:3px}a{color:inherit}
 .record{display:flex;justify-content:space-between;align-items:center;width:100%;font-size:13px;padding:12px 0;border-radius:0;border-bottom:1px solid var(--line);text-align:left;gap:6px}
 .record b{font-size:17px;color:var(--fg)}.record span{flex:1}.record small{font-weight:400}
 .racePanel{margin-bottom:16px}
 .raceGrid{display:grid;grid-template-columns:minmax(0,1.4fr) minmax(320px,1fr);gap:22px;align-items:start}
 .raceGrid>div{min-width:0}
 #raceList{max-height:320px;overflow:auto}
 #raceList .result{border-bottom:1px solid var(--line);padding:10px 0}
 #raceList .result:first-child{padding-top:0}
 #raceList .row{gap:4px;flex-wrap:nowrap}
 .result .name{color:var(--fg);text-align:left;text-overflow:ellipsis;overflow:hidden;white-space:nowrap;min-width:0;padding:4px 0}
 .result .values{display:flex;flex-wrap:wrap;gap:12px 24px;margin-top:8px}
 .values b{display:block;color:var(--fg);font-size:17px}
 .result .action{white-space:nowrap}
 #raceEditor:not([hidden]){display:flex;align-items:end;gap:10px;flex-wrap:wrap;margin:15px 0;padding:14px;background:var(--surface);border-radius:8px}
 #raceEditor label{display:grid;min-width:0;gap:5px;font-size:12px;color:var(--muted)}
 #raceEditor label:first-child{flex:1 1 270px}
 #raceEditor input,#raceEditor select{font:inherit;font-size:14px;background:var(--card);color:var(--fg);border:1px solid var(--line);padding:7px;border-radius:6px;min-width:0;max-width:100%;height:36px}
 #raceEditor input{width:154px}
 #raceEditor button{height:36px}
 #raceStatus{width:100%}
 #runningResults .float{max-width:100%;overflow-wrap:anywhere;white-space:normal}
 .resultSummary{display:flex;align-items:baseline;gap:8px;flex-wrap:wrap;font-size:12px;color:var(--muted)}
 .resultSummary b{font-size:17px;color:var(--fg)}
 @container(max-width:920px){.raceGrid{grid-template-columns:minmax(0,1fr);gap:16px}}


 #progress{color:var(--muted);font-size:12px}
 #effort{margin-bottom:20px}#workout{max-width:min(100%,380px)}
 @container(max-width:920px){.grid{grid-template-columns:1fr}.stats{grid-template-columns:repeat(2,minmax(0,1fr))}}
 @container(max-width:575px){.panel,.stat{padding:13px}.grid,.stats{gap:10px}.tabs button{padding:6px 7px;font-size:12px}.stat strong{font-size:24px}.stathead{font-size:10px;letter-spacing:.3px}.stat strong span{font-size:11px}.row .actions{width:100%}#map{height:270px}}
 </style>
 <div class="bar"><div class="tabs" id="sports" aria-label="Sport"></div><span id="progress" role="status"></span></div>
 <div id="body">
 <div class="stats"></div>
 <div id="analysis"><div class="bar"><h2>Performance over time</h2><div class="actions"><select id="stroke" aria-label="Stroke"></select><select id="pool" aria-label="Pool length"></select><select id="metric" aria-label="Correlation"></select><select id="viewMode" aria-label="Trend type"><option value="values">Values over time</option><option value="rolling">Rolling correlation</option></select><select id="band" aria-label="Matched effort"></select></div></div>
 <div class="grid"><article class="panel" id="scatter"></article><article class="panel" id="trend"></article></div>
 <section id="efficiency" hidden><div class="bar"><h2>Running efficiency</h2><select id="heartBand" aria-label="Heart rate band"></select></div>
 <div class="grid"><article class="panel" id="fixedPace"></article><article class="panel" id="perBeat"></article></div></section>
 <section id="runningResults" hidden>
 <div class="bar"><h2>Running bests</h2><small id="historyState" role="status"></small></div>
 <div class="grid">
 <article class="panel"><div class="row"><h2>Pace–duration curve</h2><select id="compareYear" aria-label="Compare pace with year"></select></div><div id="runCurve"></div></article>
 <article class="panel"><div class="row"><h2>Personal records</h2><div class="actions"><select id="recordDistance" aria-label="Record distance"></select><select id="recordScope" aria-label="Record timeline"><option value="all">All history</option><option value="window">In range</option></select></div></div><div id="recordPlot"></div></article>
 </div>
 <article class="panel racePanel"><div class="row"><h2>Race predictions vs results</h2><div class="actions"><select id="raceDistance" aria-label="Race distance"></select><button class="action" id="editResults">Manage results</button></div></div>
 <form id="raceEditor" hidden>
 <label>Recorded run<select id="raceRun"></select></label>
 <label>Distance<select id="raceMark"></select></label>
 <label>Official time · optional<input id="raceTime" autocomplete="off" placeholder="h:mm:ss or mm:ss"/></label>
 <button class="action">Save</button><button type="button" id="raceCancel">Cancel</button>
 <small id="raceStatus" role="status">Saved in this browser. Leave the time blank to use elapsed time.</small></form>
 <div class="raceGrid"><div id="predictionPlot"></div><div id="raceList"></div></div>
 </article></section>

 <div class="grid" id="extras"><article class="panel" id="records"></article><article class="panel" id="specific"></article></div></div>
 <div class="grid"><article class="panel"><div class="row"><h2>Training calendar</h2><select id="count" aria-label="Calendar metric"><option>Sessions</option><option>Distance</option><option>Time</option></select></div><div id="calendar"></div><div id="calendarKey"></div><div id="daylist"></div></article>
 <article class="panel"><div class="row"><h2>Route heatmap</h2><div class="actions"><button id="base" class="action">Map</button><button id="fit" class="action">Fit all</button></div></div><div id="map"></div><div id="mapnote" class="note"></div></article></div>
 <article class="panel" id="effort"><div class="row"><h2>Effort heatmap</h2><div class="actions"><select id="workout" aria-label="Activity for effort heatmap"></select><button class="action" id="open">Open activity ↗</button></div></div><div id="matrix"></div></article></div>
 <div id="empty" class="panel" hidden></div>`;
  const color = (t) => "var(--" + t + ")",
    average = perfMean;
  const time = performanceTime;
  const swimFactor = units.imperial ? 0.9144 : 1;
  const dist = (m) =>
    kind === "Swimming"
      ? fmt(m / swimFactor) + " " + (units.imperial ? "yd" : "m")
      : fmt(m / units.length, 1) + " " + units.distance;
  const choices = (el, options, current) => {
    el.replaceChildren(...options.map(([k, v]) => new Option(v, k)));
    if (options.some(([k]) => k === current)) el.value = current;
  };
  const pick = (id) => {
    state.selection = id;
    q("#workout").value = id;
    effort();
  };
  async function effort() {
    const a = activitiesById.get(q("#workout").value);
    if (!a) return;
    effortAbort?.abort();
    effortAbort = new AbortController();
    const target = q("#matrix");
    target.innerHTML = "<small>Loading local samples…</small>";
    try {
      const response = await fetch(
        "/api/track?local=1&id=" +
          encodeURIComponent(a.activityid) +
          "&start=" +
          a.t +
          "&end=" +
          (a.t + Math.min(D, Math.ceil(a.elapsedduration + 60) * 1000)),
        { signal: effortAbort.signal },
      );
      if (!response.ok) throw Error();
      const data = await response.json();
      if (q("#workout").value !== a.activityid || signal.aborted) return;
      normalizeCadence(a, data.activitygps);
      effortHeatmap(target, a, data.activitygps);
    } catch (e) {
      if (e.name !== "AbortError")
        target.innerHTML = "<small>Could not load sensor data.</small>";
    }
  }
  q("#workout").onchange = (e) => pick(e.target.value);
  q("#open").onclick = () => openActivity(q("#workout").value);
  function calendar() {
    const metric = state.calendar;
    const days = new Map();
    for (const a of list) {
      const key = Date.parse(iso(a.t));
      if (!days.has(key)) days.set(key, []);
      days.get(key).push(a);
    }
    const first = startDay - ((new Date(startDay).getUTCDay() + 6) % 7) * D;
    const weeks = Math.ceil((endDay - first + D) / (7 * D));
    const value = (entries) =>
      entries.reduce(
        (n, a) =>
          n +
          (metric === "Time"
            ? a.elapsedduration
            : metric === "Distance"
              ? a.distance || 0
              : 1),
        0,
      );
    const max = Math.max(1, ...Array.from(days.values(), value));
    const grid = document.createElement("div");
    grid.className = "calgrid";
    grid.style.setProperty("--weeks", weeks);
    function text(label, col, row) {
      const s = document.createElement("span");
      s.textContent = label;
      s.style.gridArea = row + " / " + col;
      grid.append(s);
    }
    ["Mon", "Wed", "Fri", "Sun"].forEach((s, i) => text(s, 1, 2 + i * 2));
    let prev = -10;
    for (let t = startDay; t <= endDay; t += D) {
      const col = 2 + Math.floor((t - first) / D / 7),
        row = 2 + (((t - first) / D) % 7),
        dt = new Date(t);
      if (
        (dt.getUTCDate() === 1 || t === startDay) &&
        col - prev >= 3 &&
        col <= weeks
      ) {
        text(
          dt.toLocaleDateString("en", {
            month: "short",
            timeZone: "UTC",
            ...(dt.getUTCMonth() === 0 && weeks > 53
              ? { year: "2-digit" }
              : {}),
          }),
          col,
          1,
        );
        prev = col;
      }
      const items = days.get(t) || [],
        amount = value(items),
        button = document.createElement("button");
      button.style.gridArea = row + " / " + col;
      button.style.background = amount
        ? "color-mix(in srgb,var(--movement) " +
          (25 + 75 * Math.sqrt(amount / max)) +
          "%,var(--surface))"
        : "var(--surface)";
      button.disabled = !items.length;
      button.title =
        date(t, { day: "numeric", month: "short", year: "numeric" }, "UTC") +
        " · " +
        items.length +
        " sessions · " +
        dist(items.reduce((s, a) => s + (a.distance || 0), 0)) +
        " · " +
        time(items.reduce((s, a) => s + a.elapsedduration, 0));
      button.setAttribute("aria-label", button.title);
      button.onclick = () => {
        grid.querySelector(".marked")?.classList.remove("marked");
        button.classList.add("marked");
        q("#daylist").replaceChildren(
          ...items.map((a) => {
            const b = document.createElement("button");
            b.textContent = clock(a.t) + " · " + label(a) + " ↗";
            b.onclick = () => openActivity(a.activityid);
            return b;
          }),
        );
        pick(items[0].activityid);
      };
      grid.append(button);
    }
    const box = q("#calendar");
    box.replaceChildren(grid);
    box.scrollLeft = box.scrollWidth;
    q("#calendarKey").innerHTML =
      '<div class="row"><b>' +
      days.size +
      " active days</b><small>0 &nbsp; " +
      [0.15, 0.35, 0.55, 0.75, 1]
        .map(
          (n) =>
            '<i style="background:var(--movement);opacity:' +
            n +
            ';display:inline-block;width:11px;height:11px;border-radius:2px"></i>',
        )
        .join(" ") +
      " &nbsp; " +
      (metric === "Time"
        ? time(max)
        : metric === "Distance"
          ? dist(max)
          : fmt(max)) +
      '</small></div><div class="note">Select a day to inspect its workouts below.</div>';
    q("#daylist").replaceChildren();
  }
  q("#count").value = state.calendar;
  q("#count").onchange = (e) => {
    state.calendar = e.target.value;
    calendar();
  };
  function plot(
    target,
    points,
    xFormat,
    yFormat,
    {
      timeline = false,
      tint = "distance",
      line = false,
      zero = false,
      rolling = false,
      bounds = null,
      mode = "",
      empty = "No paired readings in this range.",
    } = {},
  ) {
    const el = document.createElement("div");
    el.className = "plotbox";
    target.append(el);
    if (!points.length) {
      el.innerHTML = "<small>" + esc(empty) + "</small>";
      return;
    }
    const draw = () => {
      const w = el.clientWidth,
        h = 213,
        L = mode ? 60 : 49,
        R = w - 26,
        T = 12,
        B = h - 27;
      if (w < 110) return;
      const xs = points.map((p) => p.x),
        ys = points.map((p) => p.y);
      let minX = Math.min(...xs),
        maxX = Math.max(...xs),
        minY = Math.min(...ys),
        maxY = Math.max(...ys);
      if (rolling) {
        minY = -1;
        maxY = 1;
      }
      if (timeline || rolling) {
        minX = rangeStart;
        maxX = until;
      }
      if (bounds) [minX, maxX] = bounds;
      if (minX === maxX) {
        minX -= 1;
        maxX += 1;
      }
      if (zero) minY = 0;
      const tick = Math.max((maxY - minY) / 4 || 1, mode ? 1 : 0.01),
        magnitude = 10 ** Math.floor(Math.log10(tick)),
        inc =
          ([1, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10].find(
            (i) => i * magnitude >= tick,
          ) || 10) * magnitude;
      minY = Math.floor(minY / inc) * inc;
      maxY = Math.ceil(maxY / inc) * inc;
      if (maxY === minY) {
        minY -= inc;
        maxY += inc;
      }
      const scale = mode === "curve" ? Math.log : (n) => n;
      const X = (x) =>
          L +
          ((scale(x) - scale(minX)) / (scale(maxX) - scale(minX))) * (R - L),
        Y = (y) =>
          mode
            ? T + ((y - minY) / (maxY - minY)) * (B - T)
            : B - ((y - minY) / (maxY - minY)) * (B - T);
      let svg = '<svg viewBox="0 0 ' + w + " " + h + '">';
      const text = (x, y, s, anchor = "middle") =>
        '<text text-anchor="' +
        anchor +
        '" x="' +
        x +
        '" y="' +
        y +
        '">' +
        esc(s) +
        "</text>";
      for (let v = minY; v <= maxY + inc * 0.01; v += inc)
        svg +=
          '<path d="M' +
          L +
          " " +
          Y(v) +
          "H" +
          R +
          '" stroke="var(--line)" stroke-dasharray="3 4"/>' +
          text(L - 7, Y(v) + 4, yFormat(v, true), "end");
      const ticks = Math.min(5, Math.max(2, Math.floor(w / 105)));
      if (mode === "curve") {
        let last = -Infinity;
        for (const x of xs
          .filter((x, i) => xs.indexOf(x) === i)
          .sort((a, b) => a - b)) {
          if (X(x) - last < 54 || (x !== maxX && X(maxX) - X(x) < 54)) continue;
          svg += text(
            X(x),
            h - 6,
            xFormat(x, true),
            x === minX ? "start" : x === maxX ? "end" : "middle",
          );
          last = X(x);
        }
      } else
        for (let i = 0; i <= ticks; i++) {
          const v = minX + (i * (maxX - minX)) / ticks;
          svg += text(
            X(v),
            h - 6,
            xFormat(v, true),
            i === 0 ? "start" : i === ticks ? "end" : "middle",
          );
        }
      if (mode) {
        for (const trace of new Set(
          points.map((p) => p.trace).filter(Boolean),
        )) {
          const values = points.filter((p) => p.trace === trace);
          let path = "";
          for (let i = 0; i < values.length; i++) {
            const p = values[i],
              prev = values[i - 1];
            const gap = trace === "prediction" && prev && p.x - prev.x > 2 * D;
            path +=
              !prev || gap
                ? "M" + X(p.x) + " " + Y(p.y)
                : mode === "records"
                  ? "H" + X(p.x) + "V" + Y(p.y)
                  : "L" + X(p.x) + " " + Y(p.y);
          }
          if (mode === "records") path += "H" + R;
          svg +=
            '<path d="' +
            path +
            '" stroke="' +
            color(values[0].tint) +
            '" fill="none" stroke-width="2.2" stroke-linejoin="round"' +
            (trace === "compare" ? ' stroke-dasharray="4 4"' : "") +
            "/>";
        }
      }
      if (line && points.length > 1)
        svg +=
          '<polyline points="' +
          points.map((p) => X(p.x) + "," + Y(p.y)).join(" ") +
          '" fill="none" stroke="' +
          color(tint) +
          '" stroke-width="2"/>';
      if (timeline) {
        const periods = new Map();
        for (const p of points) {
          const day = iso(p.x),
            key = until - rangeStart > 100 * D ? day.slice(0, 7) : day;
          if (!periods.has(key)) periods.set(key, []);
          periods.get(key).push(p);
        }
        const means = Array.from(periods.values(), (a) => [
          X(average(a.map((p) => p.x))),
          Y(average(a.map((p) => p.y))),
        ]).sort((a, b) => a[0] - b[0]);
        svg +=
          '<polyline points="' +
          means.map((x) => x.join(",")).join(" ") +
          '" fill="none" stroke="var(--movement)" stroke-width="2.2" stroke-linejoin="round"/>';
        for (const [x, y] of means)
          svg +=
            '<circle cx="' +
            x +
            '" cy="' +
            y +
            '" r="3" fill="var(--movement)"/>';
      }
      const marks = points.map((p) => ({ ...p, px: X(p.x), py: Y(p.y) }));
      svg += marks
        .map(
          (p, i) =>
            '<circle data-n="' +
            i +
            '" cx="' +
            p.px +
            '" cy="' +
            p.py +
            '" r="' +
            (p.radius ?? (points.length > 120 ? 3 : 4.2)) +
            '" fill="' +
            color(p.tint || tint) +
            '" opacity=".8"/>',
        )
        .join("");
      el.innerHTML = svg + '</svg><div class="float" hidden></div>';
      const tip = el.querySelector(".float");
      function nearest(e) {
        const rect = el.getBoundingClientRect();
        const dist = (p) =>
          Math.hypot(p.px - e.clientX + rect.left, p.py - e.clientY + rect.top);
        const hit = mode === "race" && marks.find((p) => p.a && dist(p) < 10);
        const p = hit || marks.reduce((a, b) => (dist(a) < dist(b) ? a : b));
        return dist(p) < 30 ? p : null;
      }
      function hide() {
        tip.hidden = true;
        el.querySelector(".active")?.classList.remove("active");
      }
      el.onpointerleave = hide;
      el.onpointermove = (e) => {
        hide();
        const p = nearest(e);
        if (!p) return;
        el.querySelector('[data-n="' + marks.indexOf(p) + '"]').classList.add(
          "active",
        );
        tip.innerHTML =
          "<b>" +
          esc(p.title || label(p.a)) +
          "</b><br>" +
          esc(p.desc || xFormat(p.x) + " · " + yFormat(p.y));
        tip.hidden = false;
        tip.style.left =
          Math.max(
            0,
            Math.min(
              w - tip.offsetWidth,
              p.px > w / 2 ? p.px - tip.offsetWidth - 10 : p.px + 10,
            ),
          ) + "px";
        tip.style.top =
          Math.max(0, Math.min(B - tip.offsetHeight, p.py - 20)) + "px";
      };
      el.onclick = (e) => {
        const p = nearest(e);
        if (p?.a) openActivity(p.a.activityid);
      };
    };
    graphs.push(draw);
    draw();
  }
  const observer = new ResizeObserver(() => graphs.forEach((f) => f()));
  observer.observe(host);
  function top(el, title, extra = "") {
    el.innerHTML =
      '<div class="row"><h2>' +
      esc(title) +
      "</h2><small>" +
      esc(extra) +
      "</small></div>";
  }
  function note(el, s) {
    el.insertAdjacentHTML("beforeend", '<div class="note">' + s + "</div>");
  }
  const number =
    (unit, precision = 0) =>
    (v, axis) =>
      fmt(v, axis ? Math.min(1, precision) : precision) +
      (axis ? "" : " " + unit);
  const when = (v, axis) =>
    date(
      Math.min(v, until - 1),
      axis
        ? until - rangeStart > 370 * D
          ? { month: "short", year: "2-digit" }
          : { day: "numeric", month: "short" }
        : { day: "numeric", month: "short", year: "numeric" },
    );
  function stats() {
    const total = (k) => list.reduce((s, a) => s + (a[k] || 0), 0),
      distance = total("distance"),
      duration = total("elapsedduration"),
      h = list.map((a) => a.averagehr).filter((n) => n > 0);
    const x = kind === "Swimming" ? swimFactor : units.length;
    const items = [
      [
        "Sessions",
        fmt(list.length),
        "",
        new Set(list.map((a) => iso(a.t))).size + " active days",
        "movement",
      ],
      [
        "Training time",
        time(duration),
        "",
        time(duration / list.length) + " per session",
        "distance",
      ],
      distance
        ? [
            "Distance",
            fmt(distance / x, kind === "Swimming" ? 0 : 1),
            kind === "Swimming"
              ? units.imperial
                ? "yd"
                : "m"
              : units.distance,
            dist(distance / list.length) + " per session",
            "recovery",
          ]
        : [
            "Energy",
            fmt(total("calories")),
            "kcal",
            "Recorded calories",
            "effort",
          ],
      [
        "Avg heart rate",
        fmt(average(h)),
        "bpm",
        h.length + " sessions with HR",
        "heart",
      ],
    ];
    q(".stats").innerHTML = items
      .map(
        ([name, value, u, detail, tone]) =>
          '<div class="stat"><div class="stathead">' +
          name +
          '<i style="--tone:' +
          color(tone) +
          '"></i></div><strong>' +
          value +
          " <span>" +
          u +
          "</span></strong><small>" +
          detail +
          "</small></div>",
      )
      .join("");
  }
  // The range limits normal charts. Personal records need the best already
  // standing on the first day, including runs outside the current selection.
  const older = activities.filter(
    (a) =>
      a.t < rangeStart &&
      a.elapsedduration > 0 &&
      a.activityid &&
      discipline(a.activitytype) === "Running",
  );
  const historyCache = new Map();
  let historyError = false;
  async function loadEarlier(turn) {
    const missing = older.filter((a) => !historyCache.has(a.activityid));
    historyError = false;
    try {
      for (let i = 0; i < missing.length; i += 20) {
        if (turn !== version || signal.aborted) return;
        const ids = missing.slice(i, i + 20).map((a) => a.activityid);
        const res = await fetch(
          "/api/performance?bests=1&ids=" + encodeURIComponent(ids.join(",")),
          { signal },
        );
        if (!res.ok) throw Error(res.status);
        const results = await res.json();
        for (const id of ids) historyCache.set(id, results[id] || {});
      }
    } catch {
      historyError = true;
    }
    if (turn === version && !signal.aborted) analysis();
  }
  const targets = Object.entries(runTargets).map(([k, [v]]) => [k, v]);
  const raceTargets = targets.slice(1);
  const changes = new Map();
  const resultKey = (a) => "garmin-race-" + a.activityid;
  function override(a) {
    if (!changes.has(a.activityid)) {
      let v = null;
      try {
        v = JSON.parse(localStorage.getItem(resultKey(a)));
      } catch {}
      changes.set(a.activityid, v);
    }
    return changes.get(a.activityid);
  }
  const editor = q("#raceEditor"),
    runPicker = q("#raceRun"),
    mark = q("#raceMark"),
    finish = q("#raceTime");
  const raceOptions = [
    ["auto", "Auto-detect"],
    ["", "Exclude"],
    ...raceTargets,
  ];
  function fillRace() {
    const a = activitiesById.get(runPicker.value);
    const v = override(a);
    choices(mark, raceOptions, v?.distance ?? suggestedDistance(a) ?? "auto");
    finish.value = v?.seconds ? time(v.seconds) : "";
    finish.placeholder = time(a.elapsedduration);
    q("#raceStatus").textContent =
      "Saved in this browser. Leave blank for watch time · " +
      time(a.elapsedduration);
  }
  function editRace(id) {
    choices(
      runPicker,
      list.map((a) => [
        a.activityid,
        label(a) +
          " · " +
          fmt(a.distance / units.length, 2) +
          " " +
          units.distance,
      ]),
      id,
    );
    editor.hidden = false;
    fillRace();
    runPicker.focus({ preventScroll: true });
  }
  runPicker.onchange = fillRace;
  q("#raceCancel").onclick = () => (editor.hidden = true);
  q("#editResults").onclick = () =>
    editor.hidden ? editRace(list[0].activityid) : (editor.hidden = true);
  editor.onsubmit = (e) => {
    e.preventDefault();
    const a = activitiesById.get(runPicker.value),
      raw = finish.value.trim(),
      auto = mark.value === "auto",
      seconds = raw ? parseFinish(raw) : null;
    const warn = (msg) => (q("#raceStatus").textContent = msg);
    if (raw && auto)
      return warn("Select the distance for your official result.");
    if (raw && mark.value && !seconds)
      return warn("Enter a finish time in mm:ss or h:mm:ss.");
    const v = auto
      ? null
      : { distance: mark.value, seconds: mark.value ? seconds : null };
    try {
      if (auto) localStorage.removeItem(resultKey(a));
      else localStorage.setItem(resultKey(a), JSON.stringify(v));
    } catch {
      return warn("Browser storage unavailable. Changes were not saved.");
    }
    changes.set(a.activityid, v);
    state.race = auto ? suggestedDistance(a) : mark.value;
    editor.hidden = true;
    analysis();
  };
  function renderRaces() {
    const results = list
      .map((a) => raceResult(a, override(a), predictions, Date.parse(iso(a.t))))
      .filter(Boolean);
    const selector = q("#raceDistance");
    choices(
      selector,
      raceTargets.map(([k, v]) => [
        k,
        v + " · " + results.filter((r) => r.distance === k).length,
      ]),
      state.race || results[0]?.distance || "5000",
    );
    selector.onchange = () => {
      state.race = selector.value;
      analysis();
    };
    const id = selector.value,
      field = runTargets[id][1],
      matching = results.filter((r) => r.distance === id);
    const target = q("#predictionPlot"),
      rows = q("#raceList");
    target.replaceChildren();
    rows.replaceChildren();
    const lines = predictions
      .filter((p) => p.t >= startDay && p.t <= endDay && p[field] > 0)
      .map((p) => ({
        x: Math.min(
          until,
          Math.max(
            rangeStart,
            midnight(new Date(p.t).toISOString().slice(0, 10)) + 12 * 3600000,
          ),
        ),
        y: p[field],
        title: date(
          p.t,
          { day: "numeric", month: "short", year: "numeric" },
          "UTC",
        ),
        desc: "Garmin · " + time(p[field]),
        tint: "distance",
        trace: "prediction",
        radius: 1.6,
      }));
    const forecastDate = (t) =>
      date(t, { day: "numeric", month: "short" }, "UTC");
    for (const r of matching) {
      const { a, seconds, forecast, source, stamp } = r,
        delta = Math.round(seconds) - Math.round(forecast);
      const difference = !forecast
        ? "—"
        : !delta
          ? "Matched"
          : time(delta) + (delta > 0 ? " slower" : " faster");
      const tint = source === "Suggested" ? "effort" : "movement";
      lines.push({
        x: a.t,
        y: seconds,
        a,
        tint,
        radius: 6,
        desc:
          source + " · " + time(seconds) + (forecast ? " · " + difference : ""),
      });
      const row = document.createElement("div");
      row.className = "result";
      row.innerHTML =
        '<div class="row"><button class="name">' +
        esc(a.activityname || "Running") +
        ' ↗</button><button class="action">' +
        (source === "Suggested" ? "Review" : "Edit") +
        "</button></div><small>" +
        esc(when(a.t, false)) +
        " · " +
        dist(a.distance) +
        '</small><div class="values"><small>Forecast' +
        (stamp ? " · " + esc(forecastDate(stamp)) : "") +
        "<b>" +
        time(forecast) +
        "</b></small><small>" +
        source +
        '<b style="color:' +
        color(tint) +
        '">' +
        time(seconds) +
        "</b></small><small>Difference<b>" +
        difference +
        "</b></small></div>";
      row.querySelector(".name").onclick = () => openActivity(a.activityid);
      row.querySelector(".action").onclick = () => editRace(a.activityid);
      rows.append(row);
    }
    if (!matching.length)
      rows.innerHTML =
        "<p>No race results selected for this distance. Use Manage results to add a recorded run.</p>";
    plot(target, lines, when, time, {
      mode: "race",
      bounds: [rangeStart, until],
      empty: "No predictions or results available for this distance.",
    });
    target.insertAdjacentHTML(
      "beforeend",
      '<div class="legend"><span><i style="background:var(--distance)"></i>Garmin prediction</span><span><i style="background:var(--movement)"></i>Result</span><span><i style="background:var(--effort)"></i>Suggested</span></div>',
    );
    note(
      target,
      "Latest prediction within 14 days before race day. Suggestions use the activity name, distance and full watch time. Review to confirm or enter an official time.",
    );
  }
  function renderRunning(current) {
    const ready =
      older.every((a) => historyCache.has(a.activityid)) &&
      current.length === list.length;
    const allRuns = ready
      ? current.concat(
          older.map((a) => ({ a, v: historyCache.get(a.activityid) })),
        )
      : current;
    const yearOf = (r) => iso(r.a.t).slice(0, 4);
    const years = [
      ...new Set(
        allRuns.filter((r) => Object.keys(r.v.curve || {}).length).map(yearOf),
      ),
    ]
      .sort()
      .reverse();
    const compare = q("#compareYear");
    choices(
      compare,
      [["", "Selected range"], ...years.map((y) => [y, "Compare " + y])],
      state.compareYear,
    );
    compare.onchange = () => {
      state.compareYear = compare.value;
      analysis();
    };
    const curve = q("#runCurve"),
      progress = q("#recordPlot");
    curve.replaceChildren();
    progress.replaceChildren();
    const curveOf = (set, other) =>
      bestCurve(set, units.length).map((p) => ({
        ...p,
        trace: other ? "compare" : "current",
        tint: other ? "distance" : "movement",
        desc:
          time(p.x) +
          " · " +
          time(p.y) +
          " " +
          units.pace +
          " · " +
          dist(p.meters),
      }));
    const effort = curveOf(current, false);
    const other = compare.value
      ? curveOf(
          allRuns.filter((r) => yearOf(r) === compare.value),
          true,
        )
      : [];
    const span = (n) =>
      n < 60
        ? n + "s"
        : n % 3600 === 0
          ? n / 3600 + "h"
          : n % 60 === 0
            ? n / 60 + "m"
            : time(n);
    plot(curve, [...other, ...effort], span, time, {
      mode: "curve",
      empty: "No continuous distance samples lasting 30 seconds or longer.",
    });
    curve.insertAdjacentHTML(
      "beforeend",
      '<div class="legend"><span><i style="background:var(--movement)"></i>Selected range · ' +
        units.pace +
        "</span>" +
        (other.length
          ? '<span><i style="background:var(--distance)"></i>' +
            compare.value +
            " · dashed</span>"
          : "") +
        "</div>",
    );
    note(
      curve,
      "Fastest average pace for each elapsed duration. Stops count. Gaps over 12 seconds break an effort. Select a dot to open the run.",
    );
    const distance = q("#recordDistance"),
      scope = q("#recordScope");
    choices(distance, targets, state.recordDistance || "5000");
    distance.onchange = () => {
      state.recordDistance = distance.value;
      analysis();
    };
    scope.onchange = analysis;
    q("#historyState").textContent = ready
      ? ""
      : historyError
        ? "Earlier runs unavailable · refresh to retry"
        : "Checking earlier runs…";
    if (ready) {
      const prs = recordProgression(allRuns, distance.value);
      const left =
        scope.value === "all"
          ? Math.min(rangeStart, ...allRuns.map((r) => r.a.t))
          : rangeStart;
      const previous = prs.findLast((p) => p.x < left);
      const visible = prs.filter((p) => p.x >= left);
      const points = (previous ? [{ ...previous, x: left, prior: true }] : [])
        .concat(visible)
        .map((p) => ({
          ...p,
          trace: "record",
          tint: p.prior ? "distance" : "recovery",
          desc:
            (p.prior ? "Standing record" : "Personal record") +
            " · " +
            time(p.y),
        }));
      const stamp = (t, axis) =>
        axis && until - left > 370 * D
          ? date(t, { month: "short", year: "2-digit" })
          : when(t, axis);
      plot(progress, points, stamp, time, {
        mode: "records",
        bounds: [left, until],
        empty: "No recorded effort covers this distance yet.",
      });
      const best = prs.at(-1),
        first = prs[0];
      if (best)
        progress.insertAdjacentHTML(
          "beforeend",
          '<div class="resultSummary"><b>' +
            time(best.y) +
            "</b> " +
            esc(when(best.a.t, false)) +
            " · " +
            (prs.length > 1
              ? time(first.y - best.y) + " gained since first effort"
              : "First recorded effort") +
            "</div>",
        );
      note(
        progress,
        "Best elapsed splits across recorded runs, including training. " +
          (previous ? "Blue marks the record entering this range. " : "") +
          "Faster times are higher.",
      );
    } else
      progress.innerHTML =
        "<small>" + q("#historyState").textContent + "</small>";
    renderRaces();
  }

  function analysis() {
    graphs = [];
    const run = kind === "Running",
      bike = kind === "Cycling",
      swim = kind === "Swimming";
    const loaded = list.filter((a) => cached.has(a.activityid));
    const records = q("#records"),
      specific = q("#specific");
    q("#extras").hidden = !(run || bike || swim);
    q("#pool").hidden = q("#stroke").hidden = true;
    const data = loaded.map((a) => {
      const v = cached.get(a.activityid);
      const speed =
        a.averagespeed > 0 ? a.averagespeed : a.distance / a.elapsedduration;
      return {
        a,
        v,
        cad: v.cad,
        hr: a.averagehr || v.hr,
        stride: v.stride > 0 ? v.stride / (units.imperial ? 2.54 : 1) : null,
        w: v.power,
        speed: speed > 0 ? speed * units.factor : null,
        p: speed > 0 ? units.length / speed : null,
        duration: a.elapsedduration / 60,
        drift: v.drift,
        climb:
          (a.elevationgain ?? v.ascent) >= 0
            ? ((a.elevationgain ?? v.ascent) * units.height * 3600) /
              a.elapsedduration
            : null,
        swim: swim ? performanceSwim(a, v) : null,
      };
    });
    if (swim) {
      const filters = [
        ["stroke", "types", "All strokes", (s) => s],
        [
          "pool",
          "pools",
          "All pool lengths",
          (m) => fmt(m / swimFactor, 1) + (units.imperial ? " yd" : " m"),
        ],
      ];
      for (const [key, field, name, display] of filters) {
        const el = q("#" + key),
          values = [...new Set(data.flatMap((r) => r.swim[field]))];
        el.hidden = !values.length;
        if (!values.some((v) => String(v) === state[key])) state[key] = "";
        choices(
          el,
          [["", name], ...values.map((v) => [String(v), display(v)])],
          state[key],
        );
        el.onchange = () => {
          state[key] = el.value;
          analysis();
        };
      }
      for (const r of data) {
        const s = performanceSwim(r.a, r.v, state.stroke, state.pool);
        Object.assign(r, {
          swim: s,
          sp: s.pace ? s.pace * swimFactor : null,
          swolf: s.swolf,
          strokes: s.strokes,
          hr: s.hr,
        });
      }
    }
    const paceLabel = swim
      ? units.imperial
        ? " /100 yd"
        : " /100 m"
      : " " + units.pace;
    const metrics = {
      p: ["Pace", time],
      sp: ["Pace", time],
      speed: ["Speed", number(units.speed, 1)],
      w: ["Power", number("W")],
      cad: ["Cadence", number(run ? "spm" : "rpm", 1)],
      hr: ["Heart rate", number("bpm", 1)],
      stride: ["Stride length", number(units.imperial ? "in" : "cm", 1)],
      drift: ["HR drift", number("%", 1)],
      climb: ["Climbing rate", number(units.imperial ? "ft/h" : "m/h")],
      swolf: ["SWOLF", number("", 1)],
      strokes: ["Strokes", number("/length", 1)],
      duration: ["Duration", number("min", 1)],
    };
    const specs = (
      run
        ? ["p cad", "p hr", "p stride", "duration drift"]
        : bike
          ? ["w hr", "w cad", "speed hr", "speed cad", "speed climb"]
          : swim
            ? ["sp swolf", "sp strokes", "sp hr"]
            : []
    ).concat("duration hr");
    const valid = specs.filter((spec) =>
      data.some((r) => spec.split(" ").every((k) => Number.isFinite(r[k]))),
    );
    const select = q("#metric");
    choices(
      select,
      valid.map((s) => {
        const [x, y] = s.split(" ");
        return [s, metrics[y][0] + " vs " + metrics[x][0].toLowerCase()];
      }),
      state.metrics[kind],
    );
    select.hidden = !valid.length;
    select.onchange = () => {
      state.metrics[kind] = select.value;
      analysis();
    };
    const [x, y] = (select.value || "duration hr").split(" ");
    const [xTitle, xf] = metrics[x],
      [yTitle, yf] = metrics[y];
    const prefix = { p: "p", w: "w", speed: "v" }[x];
    const bands = new Map();
    if (prefix && y !== "climb")
      for (const r of data)
        for (const [k, v] of Object.entries(r.v.bands || {}))
          if (k.startsWith(prefix) && Number.isFinite(v[y]))
            bands.set(k, (bands.get(k) || 0) + 1);
    function bandLabel(key) {
      const n = +key.slice(1);
      return prefix === "p"
        ? time((n * units.length) / 1000) +
            "–" +
            time(((n + 15) * units.length) / 1000) +
            " " +
            units.pace
        : prefix === "w"
          ? n + "–" + (n + 25) + " W"
          : fmt((n * units.factor) / 3.6, 1) +
            "–" +
            fmt(((n + 2) * units.factor) / 3.6, 1) +
            " " +
            units.speed;
    }
    const band = q("#band"),
      id = kind + x + y;
    const ordered = [...bands]
      .filter(([, n]) => n >= 2)
      .sort(([a], [b]) => +a.slice(1) - +b.slice(1));
    choices(
      band,
      [
        ["", "Session averages"],
        ...ordered.map(([k, n]) => [k, bandLabel(k) + " · " + n]),
      ],
      state.band[id] ?? ordered.slice().sort((a, b) => b[1] - a[1])[0]?.[0],
    );
    band.hidden = !ordered.length;
    band.onchange = () => {
      state.band[id] = band.value;
      analysis();
    };
    const key = band.value;
    const paired = data.filter(
      (r) => Number.isFinite(r[x]) && Number.isFinite(r[y]),
    );
    const split = (rangeStart + until) / 2;
    const dots = paired.map((r) => ({
      x: r[x],
      y: r[y],
      a: r.a,
      tint: r.a.t < split ? "distance" : "movement",
      desc:
        xf(r[x]) +
        (x === "p" || x === "sp" ? paceLabel : "") +
        " · " +
        yf(r[y]),
    }));
    const corr = correlation(dots);
    const scatter = q("#scatter"),
      trend = q("#trend");
    top(
      scatter,
      yTitle + " vs " + xTitle.toLowerCase(),
      dots.length + " sessions · r " + (corr == null ? "—" : fmt(corr, 2)),
    );
    plot(scatter, dots, xf, yf);
    scatter.insertAdjacentHTML(
      "beforeend",
      '<div class="legend"><span><i style="background:var(--distance)"></i>First half</span><span><i style="background:var(--movement)"></i>Second half</span><span>' +
        xTitle +
        (x === "p" || x === "sp" ? paceLabel : " " + xf(1).split(" ").at(-1)) +
        " →</span></div>",
    );
    note(
      scatter,
      "Each point is one workout. Select a point to open it. Pearson r measures the linear relationship." +
        (x === "p" || x === "sp" ? " Lower pace times are faster." : ""),
    );
    const rolling = q("#viewMode");
    rolling.hidden = dots.length < 10;
    rolling.value = state.rolling && !rolling.hidden ? "rolling" : "values";
    rolling.onchange = () => {
      state.rolling = rolling.value === "rolling";
      analysis();
    };
    if (rolling.value === "rolling") {
      band.hidden = true;
      const windows = [];
      const chronological = dots.slice().reverse();
      for (let i = 9; i < chronological.length; i++) {
        const set = chronological.slice(i - 9, i + 1),
          r = correlation(set);
        if (r != null)
          windows.push({
            x: set.at(-1).a.t,
            y: r,
            title:
              when(set[0].a.t, false) + " – " + when(set.at(-1).a.t, false),
            desc: "10 workouts · r " + fmt(r, 2),
          });
      }
      top(trend, "Rolling correlation", "10 sessions · Pearson r");
      plot(trend, windows, when, (v) => fmt(v, 2), {
        rolling: true,
        line: true,
        tint: "recovery",
      });
      note(
        trend,
        "Each point uses the last 10 paired workouts. Positive values mean both measures tend to rise together. Negative values mean they move in opposite directions.",
      );
    } else {
      const series = data
        .map((r) => ({
          a: r.a,
          x: r.a.t,
          y: key ? r.v.bands?.[key]?.[y] : r[y],
        }))
        .filter((p) => Number.isFinite(p.y));
      const halves = [
        series.filter((p) => p.x < split),
        series.filter((p) => p.x >= split),
      ];
      const delta = halves.every((h) => h.length >= 3)
        ? average(halves[1].map((p) => p.y)) -
          average(halves[0].map((p) => p.y))
        : null;
      top(
        trend,
        yTitle + (key ? " at " + bandLabel(key) : " over time"),
        series.length + " sessions",
      );
      plot(trend, series, when, yf, { timeline: true, tint: "recovery" });
      trend.insertAdjacentHTML(
        "beforeend",
        '<div class="legend"><span><i style="background:var(--recovery)"></i>Workout</span><span><i style="background:var(--movement)"></i>' +
          (until - rangeStart > 100 * D ? "Monthly" : "Daily") +
          " mean</span></div>",
      );
      note(
        trend,
        (delta === null
          ? "At least three sessions in each half needed for a change."
          : "<b>" +
            (delta > 0 ? "+" : "") +
            yf(delta) +
            "</b> in the second half (" +
            halves[0].length +
            " vs " +
            halves[1].length +
            ").") +
          (key ? " At least 30 paired readings per workout in this band." : ""),
      );
    }
    const efficiency = q("#efficiency");
    efficiency.hidden = true;
    if (run) {
      const byHeart = new Map();
      for (const { a, v } of data) {
        for (const [low, m] of Object.entries(v.efficiency || {})) {
          if (!byHeart.has(low)) byHeart.set(low, []);
          byHeart.get(low).push({ a, ...m });
        }
      }
      if (byHeart.size) {
        efficiency.hidden = false;
        const picker = q("#heartBand"),
          keys = [...byHeart.keys()].sort((a, b) => a - b);
        const common = keys.reduce((a, b) =>
          byHeart.get(a).length >= byHeart.get(b).length ? a : b,
        );
        choices(
          picker,
          keys.map((k) => [
            k,
            k + "–" + (+k + 4) + " bpm · " + byHeart.get(k).length + " runs",
          ]),
          byHeart.has(state.heartBand) ? state.heartBand : common,
        );
        picker.onchange = () => {
          state.heartBand = picker.value;
          analysis();
        };
        const rows = byHeart.get(picker.value);
        for (const isPace of [true, false]) {
          const el = q(isPace ? "#fixedPace" : "#perBeat");
          const unit = isPace
            ? units.pace
            : units.imperial
              ? "ft/beat"
              : "m/beat";
          const format = (n, axis) =>
            (isPace ? performanceTime(n) : fmt(n, 2)) +
            (axis ? "" : " " + unit);
          const series = rows.map(({ a, speed, perBeat, seconds }) => {
            const y = isPace ? units.length / speed : perBeat * units.height;
            return {
              a,
              x: a.t,
              y,
              desc: format(y) + " · " + performanceTime(seconds) + " in band",
            };
          });
          top(
            el,
            isPace ? "Pace at matched heart rate" : "Distance per heartbeat",
            unit,
          );
          plot(el, series, when, format, {
            timeline: true,
            tint: isPace ? "distance" : "recovery",
          });
          note(
            el,
            isPace
              ? "Lower is faster. Each dot is a run with at least one minute in this band."
              : "Distance divided by estimated beats in the same band. Terrain and conditions can affect both charts.",
          );
        }
      }
    }
    q("#runningResults").hidden = !run;
    if (run) renderRunning(data);
    if (!run && !bike && !swim) return;
    records.replaceChildren();
    const watts = bike && data.some((r) => r.v.watts?.[60] > 0);
    const durations = watts
      ? [60, 300, 1200, 3600]
      : bike
        ? [5000, 10000, 20000, 40000]
        : run
          ? [1000, 5000, 10000, 21097, 42195]
          : [50, 100, 400, 1000];
    const wins = [];
    top(
      records,
      watts ? "Best sustained power" : "Fastest recorded efforts",
      "Selected period",
    );
    for (const n of durations) {
      const scores = data
        .map((r) => ({
          a: r.a,
          y: (swim ? r.swim.best : watts ? r.v.watts : r.v.best)?.[n],
        }))
        .filter((p) => p.y > 0)
        .sort((a, b) => (watts ? b.y - a.y : a.y - b.y));
      const win = scores[0];
      const btn = document.createElement("button");
      btn.className = "record";
      btn.disabled = !win;
      btn.innerHTML =
        "<span>" +
        (watts
          ? n / 60 + " min"
          : swim
            ? n + " m"
            : n === 42195
              ? "Marathon"
              : n === 21097
                ? "Half marathon"
                : n / 1000 + " km") +
        "</span><small>" +
        (win ? when(win.a.t, false) : "") +
        "</small><b>" +
        (win ? (watts ? fmt(win.y) + " W" : time(win.y)) : "—") +
        "</b>";
      if (win) {
        wins.push({ ...win, x: n / 60 });
        btn.onclick = () => openActivity(win.a.activityid);
      }
      records.append(btn);
    }
    note(
      records,
      watts
        ? "Continuous power samples only. Recorded zeros count. Gaps over 12 seconds break an effort."
        : swim
          ? "Pool lengths within one interval or exact recorded intervals. No estimates across rests."
          : "Elapsed time over recorded distance, including stops. Interpolated at distance crossings.",
    );
    if (watts && wins.length) {
      top(specific, "Power–duration curve", "Best watts · minutes");
      plot(specific, wins, number("min"), number("W"), {
        line: true,
        tint: "effort",
        zero: true,
      });
      note(specific, "Best recorded average power for each duration.");
    } else if (swim) {
      top(specific, "Stroke mix", "Recorded distance");
      const mix = new Map();
      for (const r of data)
        for (const s of r.swim.rows)
          if (s.m && s.stroke)
            mix.set(s.stroke, (mix.get(s.stroke) || 0) + s.m);
      const total = Array.from(mix.values()).reduce((a, b) => a + b, 0);
      for (const [type, m] of mix)
        specific.insertAdjacentHTML(
          "beforeend",
          '<div class="record"><span>' +
            esc(type) +
            "</span><small>" +
            dist(m) +
            "</small><b>" +
            fmt((m * 100) / total) +
            "%</b></div>",
        );
      note(
        specific,
        total
          ? "Only distances with a recorded stroke count toward this breakdown. Filter to one stroke and pool length for comparable SWOLF."
          : "Stroke breakdown needs recorded swim lengths or lap stroke types.",
      );
    } else {
      const useDrift = run && data.some((r) => Number.isFinite(r.drift));
      const k = useDrift
        ? "drift"
        : bike
          ? data.some((r) => r.climb > 0)
            ? "climb"
            : "speed"
          : data.some((r) => r.stride > 0)
            ? "stride"
            : "p";
      const subset = data
        .filter((r) => Number.isFinite(r[k]))
        .map((r) => ({ x: r.a.t, y: r[k], a: r.a }));
      top(
        specific,
        metrics[k][0] + " over time",
        useDrift
          ? "%"
          : k === "speed"
            ? units.speed
            : k === "p"
              ? units.pace
              : bike
                ? units.imperial
                  ? "ft/h"
                  : "m/h"
                : units.imperial
                  ? "in"
                  : "cm",
      );
      plot(specific, subset, when, metrics[k][1], { timeline: true });
      note(
        specific,
        useDrift
          ? "Change in mean heart rate per unit of speed from the first to second half. Hills, intervals and pauses can affect it."
          : k === "speed"
            ? "Average speed by ride. Power and climbing charts appear when recorded."
            : k === "p"
              ? "Average pace per run."
              : bike
                ? "Ascent per elapsed hour. Missing ascent totals are estimated from altitude with a 2 m threshold."
                : "Recorded stride length. Cadence and stride data depend on the device.",
      );
    }
  }
  async function switchSport(sport) {
    const turn = ++version;
    editor.hidden = true;
    kind = state.sport = sport;
    effortAbort?.abort();
    clearRoute();
    graphs = [];
    q("#sports")
      .querySelectorAll("button")
      .forEach((b) => b.setAttribute("aria-pressed", b.textContent === kind));
    list = all.filter(
      (a) => kind === "All sports" || discipline(a.activitytype) === kind,
    );
    q("#progress").textContent = "";
    stats();
    calendar();
    choices(
      q("#workout"),
      list.map((a) => [a.activityid, label(a)]),
      state.selection,
    );
    effort();
    q("#analysis").hidden = true;
    q("#map").replaceChildren();
    q("#mapnote").textContent = "Reading recorded routes…";
    const missing = list.filter((a) => !cached.has(a.activityid));
    try {
      for (let i = 0; i < missing.length; i += 16) {
        q("#progress").textContent =
          "Analysing " +
          (list.length - missing.length + i) +
          " of " +
          list.length +
          " workouts…";
        const ids = missing.slice(i, i + 16).map((a) => a.activityid);
        const response = await fetch(
          "/api/performance?ids=" + encodeURIComponent(ids.join(",")),
          { signal },
        );
        if (!response.ok) throw Error(response.status);
        const values = await response.json();
        for (const [id, v] of Object.entries(values)) cached.set(id, v);
        if (signal.aborted || turn !== version) return;
        if (i === 0 && kind !== "All sports") {
          q("#analysis").hidden = false;
          analysis();
        }
      }
      q("#progress").textContent =
        list.length +
        " sessions · " +
        date(list.at(-1).t, {
          day: "numeric",
          month: "short",
          year: "numeric",
        }) +
        " – " +
        date(list[0].t, { day: "numeric", month: "short", year: "numeric" });
      q("#analysis").hidden = kind === "All sports";
      if (kind !== "All sports") analysis();
      if (
        kind === "Running" &&
        older.some((a) => !historyCache.has(a.activityid))
      )
        loadEarlier(turn);
      disposeRoute = routeDensity(
        q,
        list
          .map((a) => cached.get(a.activityid)?.route)
          .filter((r) => r?.length >= 4),
      );
    } catch (e) {
      if (signal.aborted || turn !== version) return;
      console.error(e);
      q("#progress").textContent = "Incomplete data · refresh to retry";
      q("#mapnote").textContent = "Could not load all local tracks.";
    }
  }
  for (const s of sports) {
    const btn = document.createElement("button");
    btn.textContent = s;
    btn.onclick = () => switchSport(s);
    q("#sports").append(btn);
  }
  if (sports.length) {
    switchSport(sports.includes(state.sport) ? state.sport : sports[0]);
  } else {
    q("#sports").parentElement.hidden = true;
    q("#body").hidden = true;
    q("#empty").textContent = "No activities in this period. Try a longer range.";
    q("#empty").hidden = false;
  }
  return () => {
    clean.abort();
    effortAbort?.abort();
    observer.disconnect();
    clearRoute();
  };
}

// A pixel accumulates at most one visit per activity, independent of recording
// frequency, movement speed, stops or repeated laps on the same route.
function routeDensity(q, tracks) {
  const box = q("#map"),
    base = q("#base"),
    fit = q("#fit"),
    note = q("#mapnote");
  base.hidden = fit.hidden = !tracks.length;
  if (!tracks.length) {
    note.textContent = "No GPS routes for these activities.";
    box.hidden = true;
    return () => {};
  }
  box.hidden = false;
  box.innerHTML =
    '<div id="tiles"></div><canvas id="density" aria-label="Route frequency map"></canvas><div class="maptools"><button aria-label="Zoom in">+</button><button aria-label="Zoom out">−</button><button aria-label="Most frequent area">⌖</button></div><div id="credit" hidden><a href="https://openfreemap.org/" target="_blank" rel="noopener">OpenFreeMap</a> · © OpenMapTiles · <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noopener">© OpenStreetMap contributors</a></div>';
  const canvas = q("#density"),
    ctx = canvas.getContext("2d"),
    layer = q("#tiles");
  const lines = tracks.map((data) => {
    let x = 0,
      y = 0;
    const line = [];
    for (let i = 0; i < data.length; i += 2) {
      if (!data[i] && !data[i + 1]) {
        line.push(null);
        continue;
      }
      x += data[i];
      y += data[i + 1];
      line.push([
        0.5 + x / 36000000,
        0.5 - Math.asinh(Math.tan((y * Math.PI) / 18000000)) / (2 * Math.PI),
      ]);
    }
    return line;
  });
  const starts = lines.map((l) => l.find(Boolean)).filter(Boolean);
  const anchor = starts.reduce(
    (best, p) => {
      const n = starts.filter(
        (a) => Math.abs(p[0] - a[0]) < 0.0005 && Math.abs(p[1] - a[1]) < 0.0005,
      ).length;
      return n > best.n ? { p, n } : best;
    },
    { n: 0 },
  ).p;
  let cx = 0.5,
    cy = 0.5,
    z = 1,
    vector,
    disposed = false,
    frame,
    drag,
    on = prefs.maps && localStorage.getItem("pulse-map") !== "off";
  const palette = [
    [73, 152, 239],
    [72, 204, 205],
    [252, 205, 74],
    [255, 124, 39],
    [255, 53, 84],
  ];
  function paint() {
    const w = box.clientWidth,
      h = box.clientHeight;
    if (!w || !h || disposed) return;
    const ratio = Math.min(devicePixelRatio, 2),
      W = (canvas.width = Math.round(w * ratio)),
      H = (canvas.height = Math.round(h * ratio));
    const scale = 512 * 2 ** z * ratio;
    if (vector) {
      vector.resize();
      vector.jumpTo({
        center: [
          360 * cx - 180,
          (Math.atan(Math.sinh(Math.PI * (1 - 2 * cy))) * 180) / Math.PI,
        ],
        zoom: z,
      });
    }
    const pixels = new Uint16Array(W * H),
      last = new Uint32Array(W * H);
    let max = 0;
    const radius = Math.ceil(1.7 * ratio),
      offsets = [];
    for (let dx = -radius; dx <= radius; dx++)
      for (let dy = -radius; dy <= radius; dy++)
        if (dx * dx + dy * dy <= radius * radius) offsets.push(dy * W + dx);
    lines.forEach((line, i) => {
      let a, b;
      for (const p of line) {
        if (!p) {
          a = b = null;
          continue;
        }
        const x = (p[0] - cx) * scale + W / 2,
          y = (p[1] - cy) * scale + H / 2;
        if (
          a != null &&
          Math.min(a, x) <= W &&
          Math.min(b, y) <= H &&
          Math.max(a, x) >= 0 &&
          Math.max(b, y) >= 0
        ) {
          const n = Math.max(
            1,
            Math.min(
              W + H,
              Math.ceil(Math.max(Math.abs(x - a), Math.abs(y - b))),
            ),
          );
          for (let j = 0; j <= n; j++) {
            const u = Math.round(a + ((x - a) * j) / n),
              v = Math.round(b + ((y - b) * j) / n);
            if (u < radius || u >= W - radius || v < radius || v >= H - radius)
              continue;
            for (const off of offsets) {
              const key = v * W + u + off;
              if (last[key] !== i + 1) {
                last[key] = i + 1;
                max = Math.max(max, ++pixels[key]);
              }
            }
          }
        }
        a = x;
        b = y;
      }
    });
    const image = ctx.createImageData(W, H);
    for (let i = 0; i < pixels.length; i++) {
      if (!pixels[i]) continue;
      const value = max === 1 ? 0 : Math.log(pixels[i]) / Math.log(max),
        f = value * 4,
        index = Math.min(3, Math.floor(f));
      for (let k = 0; k < 3; k++)
        image.data[i * 4 + k] =
          palette[index][k] +
          (palette[index + 1][k] - palette[index][k]) * (f - index);
      image.data[i * 4 + 3] = 185 + 70 * value;
    }
    ctx.putImageData(image, 0, 0);
    note.innerHTML =
      lines.length +
      " GPS activities · visits per location &nbsp; " +
      (max
        ? '1 <i style="display:inline-block;width:90px;height:8px;border-radius:4px;background:linear-gradient(to right,#4998ef,#48cccd,#fccd4a,#ff7c27,#ff3554)"></i> ' +
          max
        : "Pan or fit all to see routes");
  }
  function draw() {
    cancelAnimationFrame(frame);
    frame = requestAnimationFrame(paint);
  }
  function center(local) {
    let x1 = 1,
      x2 = 0,
      y1 = 1,
      y2 = 0;
    for (const l of lines)
      for (const p of l) {
        if (
          !p ||
          (local &&
            (Math.abs(p[0] - anchor[0]) > 0.00065 ||
              Math.abs(p[1] - anchor[1]) > 0.00065))
        )
          continue;
        x1 = Math.min(x1, p[0]);
        y1 = Math.min(y1, p[1]);
        x2 = Math.max(x2, p[0]);
        y2 = Math.max(y2, p[1]);
      }
    cx = (x1 + x2) / 2;
    cy = (y1 + y2) / 2;
    z = Math.max(
      0,
      Math.min(
        17,
        Math.log2(
          Math.min(
            (box.clientWidth - 48) / (x2 - x1 || 1e-6),
            (box.clientHeight - 48) / (y2 - y1 || 1e-6),
          ) / 512,
        ),
      ),
    );
    draw();
  }
  async function toggle() {
    base.textContent = on ? "Hide map" : "Show map";
    layer.hidden = q("#credit").hidden = !on;
    if (!on || vector) return;
    try {
      const lib = await loadVector();
      if (disposed || !on || vector) return;
      vector = new lib.Map({
        container: layer,
        style: "https://tiles.openfreemap.org/styles/liberty",
        interactive: false,
        attributionControl: false,
        trackResize: false,
        fadeDuration: 0,
      });
      vector.on("error", () => {
        if (!disposed && !vector?.getStyle()?.layers?.length)
          base.textContent = "GPS only";
      });
      draw();
    } catch {
      if (!disposed) {
        base.textContent = "GPS only";
        q("#credit").hidden = true;
      }
    }
  }
  function zoom(amount, dx = 0, dy = 0) {
    const newZ = Math.min(18, Math.max(0, z + amount)),
      factor = (2 ** -z - 2 ** -newZ) / 512;
    cx += dx * factor;
    cy += dy * factor;
    z = newZ;
    draw();
  }
  const buttons = box.querySelectorAll("button");
  buttons[0].onclick = () => zoom(1);
  buttons[1].onclick = () => zoom(-1);
  buttons[2].onclick = () => center(true);
  fit.onclick = () => center(false);
  base.onclick = () => {
    on = !on;
    toggle();
  };
  canvas.onwheel = (e) => {
    if (!e.ctrlKey && !e.metaKey) return;
    e.preventDefault();
    zoom(
      -Math.sign(e.deltaY) * 0.45,
      e.offsetX - box.clientWidth / 2,
      e.offsetY - box.clientHeight / 2,
    );
  };
  canvas.onpointerdown = (e) => {
    drag = [e.clientX, e.clientY, cx, cy];
    canvas.setPointerCapture(e.pointerId);
  };
  canvas.onpointermove = (e) => {
    if (!drag) return;
    const s = 512 * 2 ** z;
    cx = drag[2] + (drag[0] - e.clientX) / s;
    cy = Math.max(0, Math.min(1, drag[3] + (drag[1] - e.clientY) / s));
    draw();
  };
  canvas.onlostpointercapture = () => (drag = null);
  const observer = new ResizeObserver(draw);
  observer.observe(box);
  center(true);
  toggle();
  return () => {
    disposed = true;
    observer.disconnect();
    cancelAnimationFrame(frame);
    vector?.remove();
    fit.onclick = base.onclick = null;
    box.replaceChildren();
  };
}
