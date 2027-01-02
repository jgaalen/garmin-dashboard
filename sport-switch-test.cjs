// Exercise date-filtered sport switches with map rendering enabled and synthetic data.
const { chromium } = require(process.env.PLAYWRIGHT || "playwright");
const assert = require("node:assert/strict");
const path = require("node:path");
(async () => {
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const page = await browser.newPage();
    const errors = [];
    page.on("pageerror", (error) => errors.push(error.message));
    page.setDefaultTimeout(5000);
    const t = Date.now();
    const activitysummary = [
      "running",
      "cycling",
      "lap_swimming",
      "no_activity",
      "hiit",
    ].map((activitytype, i) => ({
      activitytype,
      activityid: String(i + 1),
      activityname: activitytype,
      t: t - [45, 15, 110, 1, 2][i] * 86400000,
      elapsedduration: i === 4 ? 0 : 1200,
      distance: 5000,
      averagehr: 145,
    }));
    const connection = {
      connected: true,
      polling: true,
      status: { ok: true },
      interval: 300,
    };
    const track = { route: [500000, 5200000, 100, 100] };
    await page.route("**/*", (route) => {
      const url = new URL(route.request().url()),
        p = url.pathname;
      if (url.host !== "demo.invalid") return route.abort();
      if (["/", "/insights.js", "/swim.js", "/performance.js"].includes(p))
        return route.fulfill({
          path: path.join(__dirname, p === "/" ? "index.html" : "src" + p),
          contentType: p === "/" ? "text/html" : "text/javascript",
        });
      if (p === "/map.js")
        return route.fulfill({
          contentType: "text/javascript",
          body: `
        window.liveMaps=0;
        window.maplibregl={Map: class {
          constructor({container}){container.dataset.ready="yes";window.liveMaps++}
          on(){}
          resize(){}
          jumpTo(){}
          remove(){
            if(this.removed) throw Error("map removed twice");
            this.removed=true;
            window.liveMaps--;
          }
        }};
      `,
        });
      const json = {
        "/connection": connection,
        "/api/ai": { enabled: false },
        "/api/activities": { activitysummary, status: connection.status },
        "/api/performance": { 1: track, 2: track, 3: {} },
        "/api/track": { activitygps: [], activitylap: [] },
      }[p];
      return json ? route.fulfill({ json }) : route.abort();
    });
    await page.goto("http://demo.invalid/#Performance");
    const sport = (name) =>
      page
        .locator("#performance #sports button")
        .filter({ hasText: name })
        .click();
    const map = page.locator('#performance #tiles[data-ready="yes"]');
    const tabs = page.locator("#performance #sports button");
    const active = page.locator("#performance #sports [aria-pressed=true]");
    const range = async (days, names, expected) => {
      await page.click('[data-days="' + days + '"]');
      await page.waitForFunction(
        (count) =>
          document
            .querySelector("#performance")
            ?.shadowRoot?.querySelectorAll("#sports button").length === count,
        names.length,
        { timeout: 5000 },
      );
      assert.deepEqual(await tabs.allTextContents(), names);
      if (expected) {
        assert.equal(await active.innerText(), expected);
        await map.waitFor();
      } else await page.locator("#performance #empty").waitFor();
    };
    await map.waitFor();
    const year = ["Running", "Cycling", "Swimming", "All sports"];
    assert.deepEqual(await tabs.allTextContents(), year);
    for (const next of ["Cycling", "Running"]) {
      await sport("Swimming");
      await page.locator("#performance #map").waitFor({ state: "hidden" });
      await sport("Swimming");
      await sport(next);
      await map.waitFor();
      assert.equal(await active.innerText(), next);
    }
    await sport("Swimming");
    await range(90, ["Running", "Cycling", "All sports"], "Running");
    await range(30, ["Cycling"], "Cycling");
    await range(7, [], null);
    assert.equal(await page.evaluate(() => window.liveMaps), 0);
    await range(365, year, "Cycling");
    await sport("All sports");
    await range(90, ["Running", "Cycling", "All sports"], "All sports");
    assert.equal(await page.evaluate(() => window.liveMaps), 1);
    assert.deepEqual(errors, []);
    console.log(
      "Sport switching, date filtering, fallback and empty ranges passed",
    );
  } finally {
    await browser.close();
  }
})().catch((err) => {
  console.error(err);
  process.exitCode = 1;
});
