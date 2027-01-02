const assert = require("node:assert/strict");
const vm = require("node:vm");
const fs = require("node:fs");
const ctx = {};
vm.runInNewContext(fs.readFileSync(__dirname + "/src/swim.js", "utf8"), ctx);
const swim = ctx.swimSession;
const pool = {
  activitytype: "lap_swimming",
  t: 1000,
  elapsedduration: 80,
  distance: 50,
};
const data = {
  activitylap: [
    {
      t: 1000,
      elapsed_time: 60,
      distance: 50,
      lengths: [
        {
          distance: 25,
          duration: 25,
          swimStroke: "FREESTYLE",
          totalNumberOfStrokes: 13,
          averageSWOLF: 39,
        },
        { duration: 5 },
        {
          distance: 25,
          duration: 30,
          swimStroke: "BACKSTROKE",
          totalNumberOfStrokes: 15,
        },
      ],
    },
    { t: 61000, elapsed_time: 15, distance: 0 },
  ],
  activitygps: [],
};
const d = swim(pool, data, false);
assert.equal(d.active, 55);
assert.equal(d.rest, 20);
assert.equal(d.gap, 5);
assert.equal(d.pace, 110);
assert.equal(d.intervals[0].stroke, "Mixed");
assert.equal(d.lengths.length, 2);
assert.equal(d.lengths[0].swolf, 39);
assert.equal(d.lengths[1].swolf, 45);
assert.equal(d.lengths[1].derived, true);
assert.equal(d.lengths[1].start, 30);
assert.equal(swim(pool, data, true).pace, 110 * 0.9144);
const legacy = swim(
  pool,
  {
    activitylap: [{ t: 1000, distance: 50, elapsed_time: 60 }],
    activitygps: [],
  },
  false,
);
assert.equal(legacy.lengths.length, 0);
assert.equal(legacy.intervals[0].swolf, null);
const water = {
  activitytype: "open_water_swimming",
  t: 1000,
  elapsedduration: 243,
  distance: 210,
};
const gps = Array.from({ length: 22 }, (_, i) => ({
  t: 1000 + 11000 * i,
  distance: i * 10,
  heartrate: 110,
  SwimCadence: 30,
}));
const open = swim(water, { activitylap: [], activitygps: gps }, false);
assert.equal(open.splits.length, 2);
assert.equal(open.splits[0].pace, 110);
assert.equal(open.splits[0].suspect, false);
assert.equal(open.splits[1].cad, 30);
const laps = [
  { t: 1000, elapsed_time: 110, distance: 100 },
  { t: 111000, elapsed_time: 121, distance: 110 },
];
const leg = swim(
  { ...water, activitytype: "multi_sport" },
  { activitylap: laps, activitygps: gps },
  false,
  laps[1],
);
assert.equal(leg.splits.length, 1);
assert.equal(leg.splits[0].pace, 110);
assert.equal(leg.samples[0][2], 0);
console.log("Swim session tests passed");
