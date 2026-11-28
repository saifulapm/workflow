// A screen's shots for a look review, run by `playwright-cli run-code` after
// the caller replaces JOB with {"url", "screen", "state", "out"}. At 390 and
// 1280 px it saves <out>/<screen>-<state>-<width>-first.png as soon as the
// page has painted and -settled.png once the load, the network and the fonts
// are done, and returns each width's layout shift and timings as JSON.
async (page) => {
  const job = JOB;
  await page.addInitScript(() => {
    window.__shift = 0;
    new PerformanceObserver((list) => {
      for (const entry of list.getEntries()) {
        if (!entry.hadRecentInput) window.__shift += entry.value;
      }
    }).observe({ type: "layout-shift", buffered: true });
  });
  const metrics = {};
  for (const width of [390, 1280]) {
    await page.setViewportSize({ width, height: width === 390 ? 844 : 800 });
    const name = `${job.out}/${job.screen}-${job.state}-${width}`;
    await page.goto(job.url, { waitUntil: "commit" });
    await page.waitForFunction(
      () => performance.getEntriesByName("first-contentful-paint").length > 0,
      null,
      { polling: "raf", timeout: 10000 },
    );
    await page.screenshot({ path: `${name}-first.png` });
    await page.waitForLoadState("networkidle");
    await page.evaluate(() => document.fonts.ready);
    // Late work a load event does not wait for: a font swap, a deferred render.
    await page.waitForTimeout(500);
    await page.screenshot({ path: `${name}-settled.png` });
    metrics[width] = await page.evaluate(() => {
      const nav = performance.getEntriesByType("navigation")[0];
      const paint = performance.getEntriesByName("first-contentful-paint")[0];
      return {
        layoutShift: Number(window.__shift.toFixed(4)),
        firstContentfulPaintMs: Math.round(paint.startTime),
        domContentLoadedMs: Math.round(nav.domContentLoadedEventEnd),
        loadMs: Math.round(nav.loadEventEnd),
      };
    });
  }
  return JSON.stringify(metrics);
}
