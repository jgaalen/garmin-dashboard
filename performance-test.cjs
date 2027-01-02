const assert = require("node:assert/strict"),
  vm = require("node:vm"),
  fs = require("node:fs");
const ctx = {};
vm.runInNewContext(
  fs.readFileSync(__dirname + "/src/performance.js", "utf8"),
  ctx,
);
const raw = Array.from({ length: 2000 }, (_, i) => [
  i * 1000,
  100 + (i % 2) * 20,
]);
const smoothed = ctx.adaptiveSeries(raw, 200, 2e6);
assert.ok(smoothed[11][1] < 113 && smoothed[11][1] > 107);
assert.equal(raw[11][1], 120);
assert.equal(ctx.adaptiveSeries(raw, 2200, 2e6), raw);
const gap = raw.map(([t], i) => (i < 1000 ? [t, 1] : [t + 500000, 2]));
assert.deepEqual(
  JSON.parse(JSON.stringify(ctx.adaptiveSeries(gap, 200, 2.5e6))),
  gap,
);
assert.equal(
  ctx.correlation([
    { x: 1, y: 5 },
    { x: 2, y: 4 },
    { x: 3, y: 3 },
  ]),
  -1,
);
assert.equal(
  ctx.correlation([
    { x: 1, y: 5 },
    { x: 1, y: 4 },
    { x: 1, y: 3 },
  ]),
  null,
);
assert.equal(ctx.discipline("lap_swimming"), "Swimming");
assert.equal(ctx.discipline("road_biking"), "Cycling");
console.log("Performance and smoothing tests passed");

const runs = [
  { a: { t: 3 }, v: { best: { 5000: 1200 }, curve: { 30: 100, 60: 190 } } },
  { a: { t: 1 }, v: { best: { 5000: 1300 }, curve: { 30: 120 } } },
  { a: { t: 2 }, v: { best: { 5000: 1350 } } },
];
assert.deepEqual(
  Array.from(ctx.bestCurve(runs, 1000), (p) => p.a.t),
  [1, 3],
);
assert.equal(ctx.bestCurve(runs, 1000)[0].y, 250);
assert.deepEqual(
  Array.from(ctx.recordProgression(runs, 5000), (p) => p.y),
  [1300, 1200],
);
const race = {
  activityname: "City Marathon",
  distance: 42586,
  elapsedduration: 14135,
};
const day = 86400000;
const predictions = [
  { t: day, timemarathon: 12807 },
  { t: 2 * day, timemarathon: 12603 },
];
assert.equal(ctx.raceResult(race, null, predictions, 2 * day).forecast, 12807);
assert.equal(
  ctx.raceResult(race, null, predictions, 17 * day).forecast,
  undefined,
);
assert.equal(
  ctx.raceResult(race, { distance: "" }, predictions, 2 * day),
  null,
);
assert.equal(
  ctx.raceResult(
    race,
    { distance: "42195", seconds: 13800 },
    predictions,
    2 * day,
  ).seconds,
  13800,
);
assert.equal(
  ctx.suggestedDistance({ activityname: "Running", distance: 5001 }),
  null,
);
assert.equal(
  ctx.suggestedDistance({ activityname: "5km race", distance: 10010 }),
  null,
);
assert.equal(ctx.parseFinish("1:02:54"), 3774);
assert.equal(ctx.parseFinish("24:15"), 1455);
assert.equal(ctx.parseFinish("21:60"), null);
console.log("Running curves, record progression and prior forecasts passed");
