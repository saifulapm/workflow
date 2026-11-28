// A milestone's shot set for a look review, run by `playwright-cli run-code`
// after the caller replaces JOB with
//   {"base", "out", "states": [{"screen", "state", "path", "click"?}],
//    "move"?: {"name", "from", "click", "keep"}}
// For each state, at 390 and 1280 px, it saves
// <out>/<screen>-<state>-<width>-first.png, the first frame the browser
// paints, and -settled.png once the load, the network and the fonts are done.
// A state with a `click` (a Playwright selector) is the page once that click
// is made on the settled page; its first shot is the next frame painted.
// A move opens `from`, marks the `keep` element, makes the click, and saves
// <out>/move-<name>-<width>-100ms.png and -settled.png; `kept` says whether
// the element after the move is the one marked before it. It returns each
// shot's layout shift and timings, which the caller keeps as metrics.json.
async (page) => {
  const job = JOB;
  const WIDTHS = [390, 1280];
  await page.addInitScript(() => {
    window.__shift = 0;
    new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) {
        if (!entry.hadRecentInput) window.__shift += entry.value;
      }
    }).observe({ type: "layout-shift", buffered: true });
  });
  const size = (width) => page.setViewportSize({ width, height: width === 390 ? 844 : 800 });
  const frame = () => page.evaluate(() => new Promise((done) => requestAnimationFrame(() => done())));
  const settle = async () => {
    await page.waitForLoadState("load");
    await page.waitForLoadState("networkidle");
    await page.evaluate(() => document.fonts.ready);
    // Late work a load event does not wait for: a font swap, a deferred render.
    await page.waitForTimeout(500);
  };
  const timings = () =>
    page.evaluate(() => {
      const nav = performance.getEntriesByType("navigation")[0];
      const paint = performance.getEntriesByName("first-contentful-paint")[0];
      return {
        layoutShift: Number(window.__shift.toFixed(4)),
        firstContentfulPaintMs: paint ? Math.round(paint.startTime) : null,
        domContentLoadedMs: Math.round(nav.domContentLoadedEventEnd),
        loadMs: Math.round(nav.loadEventEnd),
      };
    });
  // Each visit starts from a blank page, so no state is served from the last.
  const open = async (path) => {
    await page.goto("about:blank");
    await page.goto(job.base + path, { waitUntil: "commit" });
  };

  const metrics = {};
  for (const s of job.states) {
    const key = `${s.screen}-${s.state}`;
    metrics[key] = {};
    for (const width of WIDTHS) {
      await size(width);
      const name = `${job.out}/${key}-${width}`;
      await open(s.path);
      let firstShotMs = null;
      if (s.click) {
        await settle();
        await page.click(s.click);
        await frame();
      } else {
        await page.waitForFunction(
          () => performance.getEntriesByName("first-contentful-paint").length > 0,
          null,
          { polling: "raf", timeout: 10000 },
        );
        firstShotMs = await page.evaluate(() => Math.round(performance.now()));
      }
      await page.screenshot({ path: `${name}-first.png` });
      await settle();
      await page.screenshot({ path: `${name}-settled.png` });
      metrics[key][width] = { ...(await timings()), firstShotMs };
    }
  }

  if (job.move) {
    const m = job.move;
    metrics[`move-${m.name}`] = {};
    for (const width of WIDTHS) {
      await size(width);
      const name = `${job.out}/move-${m.name}-${width}`;
      await open(m.from);
      await settle();
      await page.evaluate(() => {
        window.__shift = 0;
      });
      await page.evaluate((keep) => {
        document.querySelector(keep).__kept = true;
      }, m.keep);
      await page.click(m.click);
      await page.waitForTimeout(100);
      await page.screenshot({ path: `${name}-100ms.png` });
      await settle();
      await page.screenshot({ path: `${name}-settled.png` });
      const kept = await page.evaluate((keep) => document.querySelector(keep)?.__kept === true, m.keep);
      const layoutShift = await page.evaluate(() => Number(window.__shift.toFixed(4)));
      metrics[`move-${m.name}`][width] = { kept, layoutShift, url: page.url() };
    }
  }
  return metrics;
}
