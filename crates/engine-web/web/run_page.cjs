// Loads a page in headless Chromium through Playwright and prints what the page writes into
// #out (decision 0589). Used by `cargo test -p engine-web --test browser` for pages that draw:
// they wait on the GPU in real time, which Chrome's own --dump-dom does not wait for.
// Usage: node run_page.cjs <url> [keys]. With `keys` (for example `ArrowRight,Space`) the
// page plays live: the mouse moves over the canvas, each key is held for 0.7 s, then the input recording is printed.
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
    const page = await browser.newPage();
    const logs = [];
    page.on("console", (m) => logs.length < 20 && logs.push(m.text().slice(0, 400)));
    await page.goto(process.argv[2]);
    const keys = process.argv[3];
    if (keys) {
      await page.waitForFunction(() => window.sproutyard !== undefined, null, { timeout: 600000 });
      // Let the game settle (a character lands before it can jump).
      await page.waitForTimeout(1000);
      // The cursor over the canvas: the pointer actions follow it.
      await page.mouse.move(100, 80);
      for (const key of keys.split(",")) {
        await page.keyboard.down(key);
        await page.waitForTimeout(700);
        await page.keyboard.up(key);
      }
      await page.waitForTimeout(200);
      const [recording, sounds] = await page.evaluate(() => [
        window.sproutyard.game.recording(),
        Number(window.sproutyard.game.sounds_started()),
      ]);
      process.stdout.write(JSON.stringify({ ok: true, recording, sounds }));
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
