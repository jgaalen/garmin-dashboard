const assert = require("node:assert/strict"),
  vm = require("node:vm"),
  fs = require("node:fs");
const ctx = { calendarDay: (t) => Math.floor(t / 86400000) };
for (const name of ["performance", "insights"])
  vm.runInNewContext(
    fs.readFileSync(__dirname + "/src/" + name + ".js", "utf8"),
    ctx,
  );
const raw = [
  { t: 0, heartrate: 142, power: 0 },
  { t: 2000, heartrate: 143, power: 218 },
  { t: 5000, heartrate: 143, power: 300 },
  { t: 19000, heartrate: null, power: null },
  { t: 21000, heartrate: 155, power: 200 },
];
let hr = ctx.timedBins(
  raw,
  "heartrate",
  2,
  [500, 4500],
  [90, 107, 125, 143, 161],
);
assert.equal(hr.total, 4);
assert.equal(hr.bins.get(142).zones.get(2), 1.5);
assert.equal(hr.bins.get(142).zones.get(3), 2.5);
let power = ctx.timedBins(raw, "power", 25, null, null);
assert.equal(power.total, 5);
assert.equal(power.bins.get(0).seconds, 2);
assert.equal(power.bins.get(200).seconds, 3);
assert.deepEqual([...ctx.routeScale([-5, 0, null, 5]).bins], [0, 4, 9, 8]);
assert.equal(ctx.routeScale([undefined]), null);
assert.deepEqual([...ctx.routeScale([0, 0]).bins], [3, 3]);
assert.equal(ctx.recoveryQuantile([null, 6, 3, 7, 5]), 5.5);
const D = 86400000;
const sleep = [1, 2, 3, 4].map((i) => ({
  t: D * i + 7200000,
  sleeptimeseconds: 21600,
  awakesleepseconds: 600,
  restlessmomentscount: 36,
}));
const sessions = [
  "running",
  "running",
  "hiit",
  "cycling",
  "no_activity",
  "swimming",
].map((activitytype, i) => ({
  t: Math.floor(i / 2) * D,
  elapsedduration: 1000,
  activitytype,
  guest: i === 5,
}));
const nights = ctx.recoveryNights(sleep, sessions, D, 4 * D);
assert.deepEqual(
  Array.from(nights, (n) => n.sport),
  ["Running", "Mixed sports", "No workout"],
);
assert.equal(nights[0].restless, 6);
assert.equal(nights[0].start, sleep[0].t - 22200000);
console.log("Time bins, route colours and recovery grouping passed");
