// Route colours are relative to the selected workout. The grey bin is
// reserved for missing samples, so gaps never look like slow segments.
function routeScale(values) {
  const valid = values.filter(Number.isFinite).sort((a, b) => a - b);
  if (!valid.length) return null;
  let low = valid[Math.floor(valid.length * 0.1)],
    high = valid[Math.floor(valid.length * 0.9)];
  if (low === high) {
    low = valid[0];
    high = valid.at(-1);
  }
  const bins = values.map((v) =>
    !Number.isFinite(v)
      ? 9
      : high === low
        ? 3
        : Math.min(8, Math.max(0, Math.round(((v - low) * 8) / (high - low)))),
  );
  return { low, high, bins };
}
function routeColour(track, gps, speeds, swimming, compare, redraw) {
  const picker = $("#routeMetric"),
    ink = track.querySelector("#ink");
  if (compare) {
    picker.hidden = true;
    return { reading: () => "" };
  }
  const colors = [
    "#3756ce",
    "#1976d4",
    "#008fbc",
    "#009d84",
    "#d49405",
    "#ef9c0a",
    "#f66c16",
    "#f54613",
    "#cb124e",
    "#858996",
  ];
  const paths = colors.map((color) => {
    const p = ink.cloneNode(false);
    p.removeAttribute("id");
    p.setAttribute("stroke", color);
    ink.before(p);
    return p;
  });
  const legend = document.createElement("div");
  legend.className = "paceKey";
  track.append(legend);
  const fields = {
    speed: [
      "Speed",
      (_, i) => speeds[i],
      (v) => fmt(v * units.factor, 1) + " " + units.speed,
    ],
    pace: [
      "Pace",
      (_, i) => (speeds[i] > 0.1 ? speeds[i] : null),
      (v) =>
        paceText(
          (swimming ? (units.imperial ? 91.44 : 100) : units.length) / v / 60,
        ) +
        (swimming
          ? units.imperial
            ? " /100 yd"
            : " /100 m"
          : " " + units.pace),
    ],
    heartrate: [
      "Heart rate",
      (p) => (p.heartrate > 0 ? p.heartrate : null),
      (v) => fmt(v) + " bpm",
    ],
    power: [
      "Power",
      (p) => (p.power >= 0 ? p.power : null),
      (v) => fmt(v) + " W",
    ],
    cadence: [
      "Cadence",
      (p) => p.DoubleCadence ?? p.SwimCadence ?? p.cadence,
      (v) =>
        fmt(v) +
        (swimming || gps.some((p) => p.DoubleCadence != null)
          ? " spm"
          : " rpm"),
    ],
    altitude: [
      "Elevation",
      (p) => p.altitude,
      (v) => fmt(v * units.height, 1) + (units.imperial ? " ft" : " m"),
    ],
    temperature: [
      "Temperature",
      (p) => p.temperature,
      (v) =>
        fmt(units.imperial ? 32 + v * 1.8 : v, 1) +
        (units.imperial ? " °F" : " °C"),
    ],
  };
  picker.replaceChildren(new Option("Solid", "solid"));
  for (const [k, [label, read]] of Object.entries(fields))
    if (gps.some((p, i) => Number.isFinite(read(p, i))))
      picker.add(new Option(label, k));
  const options = Array.from(picker.options, (o) => o.value);
  picker.value = [prefs.routeMetric, "pace", "solid"].find((k) =>
    options.includes(k),
  );
  const state = { paths, reading: () => "" };
  function apply() {
    const key = picker.value;
    const field = fields[key];
    ink.setAttribute("visibility", field ? "hidden" : "visible");
    paths.forEach((p) => p.removeAttribute("d"));
    legend.hidden = !field;
    state.bins = null;
    state.reading = () => "";
    if (!field) return;
    const [label, read, format] = field,
      values = gps.map(read);
    // Keep speed colours legible at GPS jitter scale, retaining raw tooltip values.
    const scaled =
      key === "pace" || key === "speed"
        ? values.map((v, i) => {
            if (!Number.isFinite(v)) return null;
            let sum = 0,
              n = 0;
            for (
              let j = Math.max(0, i - 4);
              j <= Math.min(i + 4, values.length - 1);
              j++
            )
              if (
                Number.isFinite(values[j]) &&
                Math.abs(gps[j].t - gps[i].t) <= 5000
              ) {
                sum += values[j];
                n++;
              }
            return sum / n;
          })
        : values;
    const { low, high, bins } = routeScale(scaled);
    state.bins = bins;
    legend.textContent = format(low);
    if (high !== low) {
      const ramp = document.createElement("i");
      ramp.style.background =
        "linear-gradient(90deg," + colors.slice(0, 9).join(",") + ")";
      legend.append(ramp, format(high));
      legend.title =
        "10th to 90th percentiles. Values outside this range use the end colours. Grey indicates missing readings.";
    }
    state.reading = (i) =>
      key === "heartrate" || key === (showSpeed && !swimming ? "speed" : "pace")
        ? ""
        : "<br>" +
          label +
          " · " +
          (Number.isFinite(values[i]) ? format(values[i]) : "—");
  }
  picker.onchange = () => {
    apply();
    redraw();
  };
  apply();
  return state;
}

// Integrate actual time intervals, not a count of observations. Don't assign
// sensor gaps or a trailing unknown interval to the last observed value.
function timedBins(points, key, step, range, limits) {
  const [start, end] = range ?? [-Infinity, Infinity],
    bins = new Map();
  let total = 0;
  for (let i = 1; i < points.length; i++) {
    const p = points[i - 1],
      next = points[i].t,
      v = p[key];
    if (
      !Number.isFinite(v) ||
      next - p.t > 12000 ||
      (key === "heartrate" ? v <= 0 || v > 255 : v < 0 || v >= 4000)
    )
      continue;
    const dt = (Math.min(end, next) - Math.max(start, p.t)) / 1000;
    if (!(dt > 0)) continue;
    const low = Math.floor(v / step) * step;
    if (!bins.has(low)) bins.set(low, { low, seconds: 0, zones: new Map() });
    const b = bins.get(low),
      zone = limits?.findLastIndex((l) => l <= v) ?? -1;
    b.zones.set(zone, (b.zones.get(zone) || 0) + dt);
    b.seconds += dt;
    total += dt;
  }
  return { bins, total };
}

function addDistributions(points, limits, swim = false) {
  const host = document.createElement("section");
  host.id = "distributions";
  host.className = "grid";
  const parts = [];
  for (const key of ["heartrate", "power"]) {
    const hr = key === "heartrate",
      unit = hr ? "bpm" : "W",
      name = hr ? "Heart rate histogram" : "Power distribution";
    const bounds = hr && limits?.length === 5 ? limits : null;
    const steps = hr ? [1, 2, 5, 10] : [10, 25, 50, 100];
    if (!timedBins(points, key, steps[1], null, bounds).total) continue;
    const card = document.createElement("article");
    card.dataset.metric = key;
    card.innerHTML = `<div class="row"><h3>${name}</h3><select class="insightSelect" aria-label="${name} bin width">${steps.map((v, i) => '<option value="' + v + '" ' + (i === 1 ? "selected" : "") + ">" + v + " " + unit + "</option>").join("")}</select></div><div class="sensorBins" role="group" aria-label="${name}" tabindex="0"></div><div class="insightNote"></div>`;
    const plot = card.querySelector(".sensorBins"),
      note = card.querySelector(".insightNote"),
      sel = card.querySelector("select");
    let last;
    function draw(range) {
      const step = Number(sel.value);
      const state = JSON.stringify([step, range]);
      if (state === last) return;
      last = state;
      const { bins, total } = timedBins(points, key, step, range, bounds);
      plot.onpointermove =
        plot.onkeydown =
        plot.onpointerleave =
        plot.onblur =
          null;
      note.textContent = "";
      if (!total) {
        plot.textContent = "No timed samples in this interval.";
        return;
      }
      const lows = [...bins.keys()],
        lo = Math.min(...lows),
        hi = Math.max(...lows);
      const n = (hi - lo) / step + 1,
        peak = Math.max(...Array.from(bins.values(), (b) => b.seconds));
      const most = Array.from(bins.values()).find(
        (b) => b.seconds === peak,
      ).low;
      const height = 160;
      const width = 100 / n;
      let paths = "";
      for (const b of bins.values()) {
        const x = ((b.low - lo) / step) * width;
        let y = height;
        for (const [zone, time] of [...b.zones].sort(([a], [b]) => a - b)) {
          const h = (height * time) / peak;
          y -= h;
          const fill =
            zone >= 0
              ? zoneColors[zone]
              : bounds
                ? "var(--line)"
                : hr
                  ? red
                  : orange;
          paths += `<rect x="${x + width * 0.06}%" y="${y}" width="${width * 0.88}%" height="${h}" fill="${fill}"/>`;
        }
      }
      plot.innerHTML = `<div class="binScale"><span>${performanceTime(peak)}</span><span>${performanceTime(peak / 2)}</span><span>0:00</span></div><div class="binGraph"><svg width="100%" height="160" role="img" aria-label="${name}, ${performanceTime(total)} recorded"><path stroke="var(--line)" stroke-dasharray="3 4" d="M0 1H2500M0 80H2500M0 159H2500"/>${paths}<rect class="binMark" y="0" height="160" width="${width}%" fill="var(--fg)" opacity=".13"/></svg><div class="row"><span>${lo}</span>${n > 3 ? "<span>" + (lo + Math.floor(n / 2) * step) + "</span>" : ""}<span>${hi + step} ${unit}</span></div></div>`;
      const svg = plot.querySelector("svg"),
        mark = plot.querySelector(".binMark");
      let active;
      function inspect(i) {
        active = Math.min(n - 1, Math.max(0, i));
        const l = lo + active * step,
          b = bins.get(l),
          seconds = b?.seconds || 0;
        mark.setAttribute("x", active * width + "%");
        const zones =
          bounds && b
            ? " · " +
              [...b.zones.keys()]
                .sort((a, b) => a - b)
                .map((k) => (k < 0 ? "Below Z1" : "Z" + (k + 1)))
                .join(" / ")
            : "";
        note.innerHTML =
          "<b>" +
          l +
          (step === 1 ? "" : "–" + (l + step - 1)) +
          " " +
          unit +
          "</b>" +
          zones +
          " · " +
          performanceTime(seconds) +
          " (" +
          fmt((100 * seconds) / total, 1) +
          "%) · " +
          performanceTime(total) +
          " recorded";
      }
      const reset = () => inspect((most - lo) / step);
      reset();
      plot.onpointermove = (e) => {
        const r = svg.getBoundingClientRect();
        inspect(Math.floor((n * (e.clientX - r.left)) / r.width));
      };
      plot.onpointerleave = plot.onblur = reset;
      plot.onkeydown = (e) => {
        if (["ArrowLeft", "ArrowRight"].includes(e.key)) {
          e.preventDefault();
          inspect(active + (e.key === "ArrowLeft" ? -1 : 1));
        }
      };
    }
    sel.onchange = () => draw(swim ? null : zoomRange);
    host.append(card);
    parts.push(draw);
  }
  if (!parts.length) return;
  if (parts.length === 1) host.firstElementChild.className = "s12";
  if (swim) $("#swimView").after(host);
  else $("#sessionEffort").after(host);
  host.redraw = (range) => parts.forEach((f) => f(range));
  host.redraw(null);
}

function recoveryQuantile(input, p = 0.5) {
  const values = input.filter(Number.isFinite).sort((a, b) => a - b);
  if (!values.length) return null;
  const x = (values.length - 1) * p,
    i = Math.floor(x);
  return values[i] + (values[Math.ceil(x)] - values[i]) * (x - i);
}
function recoveryNights(sleep, activities, from, end) {
  const workouts = new Map();
  for (const a of activities) {
    if (
      !(a.elapsedduration > 0) ||
      !a.activitytype ||
      /^no[ _]activity$/i.test(a.activitytype) ||
      a.guest
    )
      continue;
    const day = calendarDay(a.t);
    if (!workouts.has(day)) workouts.set(day, new Set());
    workouts.get(day).add(discipline(a.activitytype));
  }
  return sleep
    .filter((n) => n.t >= from && n.t < end && n.sleeptimeseconds > 0)
    .map((n) => {
      const d = calendarDay(n.t),
        sports = workouts.get(d - 1);
      const hours = n.sleeptimeseconds / 3600;
      const start =
        n.t - (n.sleeptimeseconds + (n.awakesleepseconds || 0)) * 1000;
      return {
        ...n,
        d,
        start,
        hours,
        sport: !sports
          ? "No workout"
          : sports.size > 1
            ? "Mixed sports"
            : [...sports][0],
        hrv: n.avgovernighthrv > 0 ? n.avgovernighthrv : null,
        rest: n.restingheartrate > 0 ? n.restingheartrate : null,
        stress: n.avgsleepstress >= 0 ? n.avgsleepstress : null,
        restless: Number.isFinite(n.restlessmomentscount)
          ? n.restlessmomentscount / hours
          : null,
      };
    });
}
function recoveryView(o, from, end) {
  const nights = recoveryNights(o.sleepsummary, o.activitysummary, from, end);
  const daily = o.dailystats.filter((d) => d.t >= from && d.t < end);
  if (!nights.length && !daily.length)
    return {
      html: '<article class="empty">No recovery data in this period.</article>',
      bind() {},
    };
  const outcomes = {
    bodybatterychange: ["Overnight recharge", "pts", teal, "battery"],
    hrv: ["Overnight HRV", "ms", indigo, "pulse"],
    rest: ["Resting heart rate", "bpm", red, "heart"],
    restless: ["Restless moments", "/ h", orange, "Sleep"],
  };
  const features = {
    hours: [
      "Sleep duration",
      (v) =>
        v < 5.5
          ? "Under 5h30"
          : v >= 7.5
            ? "7h30+"
            : duration(Math.floor(v * 2) * 1800).replace(" ", "") +
              "–" +
              duration(Math.floor(v * 2) * 1800 + 1740).replace(" ", ""),
    ],
    stress: [
      "Sleep stress",
      (v) =>
        v < 12
          ? "Under 12"
          : v >= 20
            ? "20+"
            : 2 * Math.floor(v / 2) + "–" + (2 * Math.floor(v / 2) + 1),
    ],
    hrv: [
      "Overnight HRV",
      (v) =>
        Math.floor(v / 10) * 10 + "–" + (Math.floor(v / 10) * 10 + 9) + " ms",
    ],
    rest: [
      "Resting heart rate",
      (v) => Math.floor(v / 3) * 3 + "–" + (Math.floor(v / 3) * 3 + 2) + " bpm",
    ],
    restless: [
      "Restlessness",
      (v) => Math.floor(v / 2) * 2 + "–" + (Math.floor(v / 2) * 2 + 1) + " / h",
    ],
  };
  const kpis = Object.entries(outcomes).map(
    ([key, [name, unit, color, icon]]) => {
      const pts = line(nights, key),
        median = recoveryQuantile(pts.map((p) => p[1]));
      return kpi(
        name,
        fmt(median, key === "restless" ? 1 : 0),
        unit,
        "Median · " + fmt(pts.length) + " nights",
        pts,
        color,
        icon,
      );
    },
  );
  const control = (id, label, options) =>
    `<select class="insightSelect" id="${id}" aria-label="${label}">${Object.entries(
      options,
    )
      .map(([k, [v]]) => '<option value="' + k + '">' + v + "</option>")
      .join("")}</select>`;
  const timeline = (id, title, legend) =>
    `<article class="recoveryCard"><div class="row"><h3>${title}</h3><small>${legend}</small></div><div class="recoveryTimeline" id="${id}" tabindex="0" role="group" aria-label="${title}"></div><div class="insightNote"></div></article>`;
  const groups = (id, title, select) =>
    `<article class="recoveryCard"><div class="row"><h3>${title}</h3>${select}</div><div id="${id}"></div></article>`;
  const html =
    grid(...kpis) +
    grid(
      timeline(
        "batteryBalance",
        "Body Battery balance",
        '<span style="color:var(--recovery)">+ Charged</span> &nbsp; <span style="color:var(--effort)">− Drained</span>',
      ),
      timeline("sleepClock", "Sleep schedule", "Estimated bedtime to wake-up"),
    ) +
    (nights.length
      ? `<div class="row recoveryTitle"><h2>Recovery by night</h2>${control("nightMetric", "Recovery metric", outcomes)}</div>` +
        grid(
          groups(
            "nightFactors",
            "By sleep metric",
            control("nightFactor", "Group nights by", features),
          ),
          groups(
            "nightSports",
            "By previous day’s training",
            "<small>Median · middle 50%</small>",
          ),
        ) +
        grid(
          one("Overnight recharge", nights, "bodybatterychange", teal, "pts"),
          one(
            "Restless moments per hour",
            nights,
            "restless",
            orange,
            "/ h",
            1,
            "",
            1,
          ),
          one("Overnight HRV", nights, "hrv", indigo, "ms"),
          one("Resting heart rate", nights, "rest", red, "bpm"),
        )
      : "");
  function bind() {
    const first = from
      ? calendarDay(from)
      : Math.min(
          nights[0]?.d ?? Infinity,
          daily.length ? calendarDay(daily[0].t) : Infinity,
        );
    const count = calendarDay(end - 1) - first + 1;
    const step = count > 1000 ? 30 : count > 100 ? 7 : 1;
    const slots = Math.ceil(count / step);
    // Align the most recent bucket to the end of the selected date range.
    const pad = slots * step - count;
    const at = (i) => (first + Math.max(0, i * step - pad)) * D + 12 * 3600000;
    const timeLabel = (t) =>
      date(
        t,
        {
          day: "numeric",
          month: "short",
          ...(count > 365 ? { year: "2-digit" } : {}),
        },
        "UTC",
      );
    const wall = new Intl.DateTimeFormat("en-GB", {
      timeZone: prefs.zone,
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    });
    const hour = (t) => {
      const [h, m] = wall.format(t).split(":").map(Number);
      return h + m / 60;
    };
    const series = [];
    for (const sleep of [false, true]) {
      const el = $(sleep ? "#sleepClock" : "#batteryBalance"),
        data = new Map();
      for (const row of sleep ? nights : daily) {
        const d = sleep ? row.d : calendarDay(row.t);
        const i = Math.floor((d - first + pad) / step);
        if (i < 0 || i >= slots) continue;
        if (!data.has(i)) data.set(i, []);
        const top = sleep
          ? hour(row.start) + 24 * (calendarDay(row.start) - d)
          : row.bodybatterychargedvalue;
        const bottom = sleep
          ? hour(row.t)
          : Number.isFinite(row.bodybatterydrainedvalue)
            ? -Math.abs(row.bodybatterydrainedvalue)
            : null;
        data.get(i).push({ top, bottom, row });
      }
      const values = Array.from(data, ([i, a]) => ({
        i,
        top: recoveryQuantile(a.map((x) => x.top)),
        bottom: recoveryQuantile(a.map((x) => x.bottom)),
        n: a.length,
        row: a[0].row,
      })).filter((d) => Number.isFinite(d.top) || Number.isFinite(d.bottom));
      if (!values.length) {
        el.textContent = "No measurements in this period.";
        continue;
      }
      const min = sleep
        ? Math.floor(Math.min(-2, ...values.map((v) => v.top)) / 2) * 2
        : -100;
      const max = sleep
        ? Math.ceil(Math.max(8, ...values.map((v) => v.bottom)) / 2) * 2
        : 100;
      const y = (v) =>
        Math.max(
          0,
          Math.min(170, (170 * (sleep ? v - min : max - v)) / (max - min)),
        );
      const width = 100 / slots;
      const time = (v) =>
        new Date(Math.round(v * 60) * 60000).toLocaleTimeString("en-GB", {
          timeZone: "UTC",
          hour: "2-digit",
          minute: "2-digit",
          hour12: prefs.clock === "12",
        });
      const tick = (v) => (sleep ? time(v) : fmt(v));
      let axis = "",
        svg = "";
      const gap = sleep ? Math.ceil((max - min) / 5) : 50;
      for (let v = min; v <= max; v += gap) {
        axis += '<span style="top:' + y(v) + 'px">' + tick(v) + "</span>";
        svg +=
          '<path d="M0 ' +
          y(v) +
          'H3000" stroke="var(--line)" stroke-dasharray="3 4"/>';
      }
      const rect = (i, a, b, c) =>
        `<rect x="${(i + 0.11) * width}%" width="${width * 0.78}%" y="${Math.min(y(a), y(b))}" height="${Math.abs(y(a) - y(b))}" rx="${slots < 70 ? 2 : 0}" fill="${c}" opacity=".88"/>`;
      for (const { i, top, bottom } of values) {
        if (sleep) svg += rect(i, top, bottom, indigo);
        else {
          if (Number.isFinite(top)) svg += rect(i, top, 0, teal);
          if (Number.isFinite(bottom)) svg += rect(i, 0, bottom, orange);
        }
      }
      const label = (i) => timeLabel(at(i));
      el.innerHTML = `<div class="timeLabels">${axis}</div><div style="min-width:0"><svg width="100%" height="170">${svg}<rect class="marker" width="${width}%" height="170" fill="var(--fg)" opacity=".14"/></svg><div class="row"><span>${label(0)}</span><span>${label(Math.floor(slots / 2))}</span><span>${timeLabel(at(0) + (count - 1) * D)}</span></div></div>`;
      const svgEl = el.querySelector("svg"),
        lookup = new Map(values.map((v) => [v.i, v]));
      series.push((i) => {
        const item = lookup.get(i);
        const head =
          label(i) +
          (step > 1 && at(i + 1) - D !== at(i)
            ? " – " + timeLabel(at(i + 1) - D) + " · Median"
            : "");
        let text = "No readings";
        if (item) {
          const { top, bottom, row } = item;
          text = sleep
            ? step === 1
              ? clock(row.start) +
                " – " +
                clock(row.t) +
                " · " +
                duration(row.sleeptimeseconds) +
                " asleep"
              : time(top) + " – " + time(bottom)
            : (Number.isFinite(top) ? "+" + fmt(top) : "—") +
              " charged · " +
              fmt(bottom) +
              " drained";
        }
        el.nextElementSibling.innerHTML = "<b>" + head + "</b> · " + text;
        el.querySelector(".marker").setAttribute("x", width * i + "%");
      });
      el.onpointermove = (e) => {
        const r = svgEl.getBoundingClientRect();
        show(Math.floor((slots * (e.clientX - r.left)) / r.width));
      };
      el.onkeydown = (e) => {
        if (["ArrowLeft", "ArrowRight"].includes(e.key)) {
          e.preventDefault();
          show(selected + (e.key === "ArrowLeft" ? -1 : 1));
        }
      };
    }
    let selected;
    function show(i) {
      selected = Math.max(0, Math.min(slots - 1, i));
      series.forEach((fn) => fn(selected));
    }
    show(slots - 1);
    if (!nights.length) return;
    const metric = $("#nightMetric"),
      factor = $("#nightFactor");
    function compare() {
      const key = metric.value,
        [title, unit, color] = outcomes[key];
      for (const opt of factor.options) opt.disabled = opt.value === key;
      if (factor.value === key) factor.value = "hours";
      const field = factor.value;
      for (const sport of [true, false]) {
        const rows = nights.filter(
          (n) =>
            Number.isFinite(n[key]) && (sport || Number.isFinite(n[field])),
        );
        const target = $(sport ? "#nightSports" : "#nightFactors");
        if (!rows.length) {
          target.innerHTML = '<p class="insightNote">No paired readings.</p>';
          continue;
        }
        const sets = new Map();
        for (const n of rows
          .slice()
          .sort((a, b) => (sport ? 0 : a[field] - b[field]))) {
          const label = sport ? n.sport : features[field][1](n[field]);
          if (!sets.has(label)) sets.set(label, []);
          sets.get(label).push(n[key]);
        }
        const bands = Array.from(sets, ([name, a]) => ({
          name,
          n: a.length,
          lo: recoveryQuantile(a, 0.25),
          mid: recoveryQuantile(a),
          hi: recoveryQuantile(a, 0.75),
        }));
        if (sport) bands.sort((a, b) => b.n - a.n);
        const min = Math.min(...bands.map((b) => b.lo)) - 1,
          max = Math.max(...bands.map((b) => b.hi)) + 1;
        const pos = (x) => (100 * (x - min)) / (max - min);
        const overall = recoveryQuantile(rows.map((r) => r[key]));
        const num = (v) => fmt(v, Number.isInteger(v) ? 0 : 1);
        target.innerHTML =
          `<div class="bandRow bandHead"><span>${sport ? "Previous day" : features[field][0]}</span><span>${title} · ${unit}</span><span>Median</span><span>Nights</span></div>` +
          bands
            .map(
              (b) =>
                `<div class="bandRow" title="${esc(b.name)} · middle 50% from ${num(b.lo)} to ${num(b.hi)} ${unit}"><span>${esc(b.name)}</span><svg height="24" width="100%"><line x1="${pos(overall)}%" x2="${pos(overall)}%" y2="24" stroke="var(--muted)" stroke-dasharray="2 3"/><rect x="${pos(b.lo)}%" y="7" width="${pos(b.hi) - pos(b.lo)}%" height="10" rx="5" fill="${color}" opacity=".33"/><circle cx="${pos(b.mid)}%" cy="12" r="4" fill="${color}"/></svg><b>${num(b.mid)}</b><span>${b.n}</span></div>`,
            )
            .join("");
        const r = sport
          ? null
          : correlation(rows.map((n) => ({ x: n[field], y: n[key] })));
        target.innerHTML +=
          '<div class="insightNote">Dashed line · ' +
          num(overall) +
          " " +
          unit +
          " overall" +
          (sport
            ? " · No workout means none recorded."
            : " · Middle 50% by group" +
              (r === null ? "" : " · Pearson r " + fmt(r, 2))) +
          "</div>";
      }
    }
    metric.onchange = factor.onchange = compare;
    compare();
  }
  return { html, bind };
}
