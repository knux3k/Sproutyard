// Loads a page in headless Chromium through Playwright and prints what the page writes into
// #out (decision 0589). Used by `cargo test -p engine-web --test browser` for pages that draw:
// they wait on the GPU in real time, which Chrome's own --dump-dom does not wait for.
// Usage: node run_page.cjs <url> [keys]. With `keys` (for example `ArrowRight,Space`) the
// page plays live: the mouse moves over the canvas, a finger taps it, each key is held for 0.7 s and 40 ticks, then the input recording is printed.
// With `--saves` instead of keys the page plays live until the game has saved and the page has
// stored the save (decision 0755), then the page is opened again and prints the save files it
// put back from the browser's storage and the game's slot list.
// SPROUTYARD_CHROME names the browser binary.
const { chromium } = require("playwright");

(async () => {
  const browser = await chromium.launch({
    executablePath: process.env.SPROUTYARD_CHROME || undefined,
    // WebGPU on the CPU (SwiftShader): the same on every machine, no GPU needed.
    args: [
      "--no-sandbox",
      "--enable-unsafe-webgpu",
      "--enable-features=Vulkan",
      "--use-angle=swiftshader",
      "--use-webgpu-adapter=swiftshader",
      "--disable-background-networking",
      "--disable-component-update",
      // Web Audio runs without a sound card; the page still waits for a key to start it.
      "--autoplay-policy=no-user-gesture-required",
    ],
  });
  try {
    // A touch screen as well, so the live run can tap (decision 0591).
    const page = await browser.newPage({ hasTouch: true });
    const logs = [];
    page.on("console", (m) => logs.length < 20 && logs.push(m.text().slice(0, 400)));
    page.on("pageerror", (e) => logs.length < 20 && logs.push(String(e).slice(0, 400)));
    await page.goto(process.argv[2]);
    const keys = process.argv[3];
    if (keys === "--saves") {
      const ready = () => page.waitForFunction(() => window.sproutyard !== undefined, null, { timeout: 600000 });
      await ready();
      const first = await page.evaluate(() => window.sproutyard.restored);
      // Past the save (tick 10) and the load (tick 30), and stored by the page.
      await page.waitForFunction(() => Number(window.sproutyard.game.tick()) >= 40 && window.sproutyard.stored() > 0, null, { timeout: 600000 });
      const written = await page.evaluate(() => window.sproutyard.saves());
      await page.reload();
      await ready();
      await page.waitForFunction(() => Number(window.sproutyard.game.tick()) >= 2, null, { timeout: 600000 });
      const [restored, slots] = await page.evaluate(() => [window.sproutyard.restored, window.sproutyard.game.slots()]);
      process.stdout.write(JSON.stringify({ ok: true, first, written, restored, slots: JSON.parse(slots) }));
      if (logs.length) process.stderr.write(logs.join("\n") + "\n");
      return;
    }
    if (keys) {
      await page.waitForFunction(() => window.sproutyard !== undefined, null, { timeout: 600000 });
      // Let the game settle (a character lands before it can jump). Counted in ticks, not
      // time: on a slow machine the first frames (shader compiles) take seconds.
      await page.waitForFunction(() => Number(window.sproutyard.game.tick()) >= 60, null, { timeout: 600000 });
      // The cursor over the canvas: the pointer actions follow it.
      await page.mouse.move(100, 80);
      // A finger taps the canvas: the touch actions follow it.
      await page.touchscreen.tap(120, 90);
      for (const key of keys.split(",")) {
        await page.keyboard.down(key);
        // Held for at least 0.7 s and 40 ticks, however slow the frames are.
        const from = await page.evaluate(() => Number(window.sproutyard.game.tick()));
        await page.waitForTimeout(700);
        await page.waitForFunction((t) => Number(window.sproutyard.game.tick()) >= t + 40, from, { timeout: 600000 });
        await page.keyboard.up(key);
      }
      // The last key's release must reach a tick before the recording is read.
      const after = await page.evaluate(() => Number(window.sproutyard.game.tick()));
      await page.waitForFunction((t) => Number(window.sproutyard.game.tick()) > t + 10, after, { timeout: 600000 });
      const [recording, sounds] = await page.evaluate(() => [
        window.sproutyard.game.recording(),
        Number(window.sproutyard.game.sounds_started()),
      ]);
      process.stdout.write(JSON.stringify({ ok: true, recording, sounds }));
      if (logs.length) process.stderr.write(logs.join("\n") + "\n");
      return;
    }
    await page.waitForFunction(() => document.getElementById("out").textContent !== "running", null, {
      timeout: 600000,
    });
    const out = await page.$eval("#out", (e) => e.textContent);
    process.stdout.write(out);
    if (logs.length) process.stderr.write(logs.join("\n") + "\n");
  } finally {
    await browser.close();
  }
})().catch((e) => {
  process.stderr.write(String(e) + "\n");
  process.exit(1);
});
