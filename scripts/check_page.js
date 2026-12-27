// Opens web pages of scenes (export format "html") in a real browser, on a pretend phone, and
// looks whether they show something, move, and turn under a finger.
//   node scripts/check_page.js PAGE.html [PAGE.html ...]
// Needs Playwright with Chromium; without it says so and ends with 77.
let playwright;
try { playwright = require("playwright"); } catch { console.log("SKIPPED: no Playwright here"); process.exit(77); }
const path = require("path");
(async () => {
  const browser = await playwright.chromium.launch({ args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] });
  const context = await browser.newContext({ ...playwright.devices["Pixel 7"], deviceScaleFactor: 1 });
  let bad = 0;
  for (const file of process.argv.slice(2)) {
    const page = await context.newPage(), wrong = [];
    page.on("pageerror", e => wrong.push(e.message));
    page.on("console", m => { if (m.type() === "error") wrong.push(m.text()); });
    page.on("request", r => { if (!/^(file|data|blob):/.test(r.url())) wrong.push("asks the network for " + r.url()); });
    await page.goto("file://" + path.resolve(file));
    await page.waitForFunction(() => window.viewer || !/^One moment/.test(document.getElementById("wait").textContent), null, { timeout: 60000 });
    const says = await page.evaluate(() => window.viewer ? "" : document.getElementById("wait").textContent);
    if (says) wrong.push(says);
    else {
      // How many different colours, and how much two pictures differ.
      const take = () => page.evaluate(() => {
        viewer.draw();
        const from = document.getElementById("view"), to = document.createElement("canvas");
        to.width = to.height = 96;
        const c = to.getContext("2d", { willReadFrequently: true });
        c.drawImage(from, 0, 0, 96, 96);
        return Array.from(c.getImageData(0, 0, 96, 96).data);
      });
      const colours = p => new Set(p.map((_, i) => i % 4 ? 0 : (p[i] >> 3) << 10 | (p[i + 1] >> 3) << 5 | p[i + 2] >> 3)).size;
      const apart = (a, b) => a.filter((v, i) => Math.abs(v - b[i]) > 8).length;
      await page.evaluate(() => viewer.set(0));
      const first = await take();
      if (colours(first) < 12) wrong.push("nothing to see: " + colours(first) + " colours");
      if (await page.locator("#time").isVisible()) {
        await page.locator("#time").evaluate(e => { e.value = 400; e.dispatchEvent(new Event("input")); });
        if (apart(first, await take()) < 20) wrong.push("the time slider changes nothing");
        await page.evaluate(() => viewer.set(0));
      }
      const { width, height } = page.viewportSize(), touch = await context.newCDPSession(page);
      const finger = (type, points) => touch.send("Input.dispatchTouchEvent", { type, touchPoints: points.map(([x, y], id) => ({ x, y, id })) });
      const x = width / 2, y = height / 3;
      await finger("touchStart", [[x, y]]);
      for (let i = 1; i < 6; i++) await finger("touchMove", [[x + 18 * i, y + 4 * i]]);
      await finger("touchEnd", []);
      await page.waitForTimeout(900);
      const turned = await take();
      if (apart(first, turned) < 100) wrong.push("a finger does not turn it");
      await finger("touchStart", [[x - 30, y], [x + 30, y]]);
      for (let i = 1; i < 6; i++) await finger("touchMove", [[x - 30 - 10 * i, y], [x + 30 + 10 * i, y]]);
      await finger("touchEnd", []);
      await page.waitForTimeout(900);
      if (apart(turned, await take()) < 100) wrong.push("two fingers do not bring it closer");
    }
    console.log((wrong.length ? "BAD  " : "GOOD ") + file + wrong.map(w => "\n     " + w).join(""));
    bad += wrong.length ? 1 : 0;
    await page.close();
  }
  await browser.close();
  process.exit(bad ? 1 : 0);
})();
