// Checks that the Linux app keeps ads out of a page, and lets them in when the blocker is off.
//
//   xvfb-run -a node tests/shield.mjs <path of the app>
//
// SHIELD_LISTS is a folder with the real easylist.txt and easyprivacy.txt to use as well.
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";

const PORT = 8771;
const RULES = {
  easylist: "[Adblock Plus 2.0]\n||localhost^$script,third-party\n@@||localhost^*/allowed.js\n/banner/*/ad.\n##.sponsored\n",
  easyprivacy: "[Adblock Plus 2.0]\n/track-visit?\n",
};
// The rules may still be on their way when the first page opens. The real ones take WebKit a while.
const WAIT = process.env.SHIELD_LISTS ? 30000 : 4000;
const PAGE = `<!DOCTYPE html><title>Shield test</title><body>
<p class="sponsored">Sponsored</p>
<p class="ad-banner">Hidden by the app's own styles</p>
<script>
  const ads = "http://localhost:${PORT}";
  const add = (tag, src) => document.body.append(Object.assign(document.createElement(tag), { src }));
  setTimeout(() => {
    add("script", ads + "/ads.js");
    add("script", ads + "/lib/allowed.js");
    add("img", "/banner/7/ad.png");
    add("img", "/photo.png");
    fetch("/track-visit?x=1").catch(() => {});
  }, ${WAIT});
  setTimeout(() => fetch("/done?" + new URLSearchParams({
    hidden: !document.querySelector(".sponsored").offsetHeight,
    styled: !document.querySelector(".ad-banner").offsetHeight,
  })), ${WAIT} + 2000);
</script>`;

let heard = () => {};
let asked = [];
const server = createServer((req, res) => {
  const { pathname, searchParams } = new URL(req.url, "http://127.0.0.1");
  asked.push(pathname);
  res.setHeader("Content-Type", pathname === "/" ? "text/html" : pathname.endsWith(".js") ? "text/javascript" : "text/plain");
  res.end(pathname === "/" ? PAGE : "");
  if (pathname === "/done") heard({
    hidden: searchParams.get("hidden") === "true",
    styled: searchParams.get("styled") === "true",
  });
});

async function visit(enabled) {
  const home = mkdtempSync(join(tmpdir(), "lean-shield-"));
  const data = join(home, "data/dev.leanbrowser.app");
  mkdirSync(join(data, "filters"), { recursive: true });
  for (const [name, rules] of Object.entries(RULES)) {
    const real = join(process.env.SHIELD_LISTS || "", `${name}.txt`);
    const more = process.env.SHIELD_LISTS && existsSync(real) ? readFileSync(real, "utf8") : "";
    writeFileSync(join(data, "filters", `${name}.txt`), rules + more);
  }
  const settings = { search_engine_url: "https://www.google.com/search?q=", adblock_enabled: enabled };
  if (!enabled) writeFileSync(join(data, "browser.json"), JSON.stringify({ bookmarks: [], history: [], settings }));
  asked = [];
  const app = spawn(process.argv[2], [`http://127.0.0.1:${PORT}/`], {
    stdio: "inherit",
    env: { ...process.env, HOME: home, XDG_DATA_HOME: join(home, "data"), GDK_BACKEND: "x11" },
  });
  const { hidden, styled } = await Promise.race([
    new Promise((done) => (heard = done)),
    new Promise((_, fail) => setTimeout(() => fail(new Error("the page never reported back")), 60000)),
  ]);
  if (process.env.SHIELD_HOLD) await new Promise((done) => setTimeout(done, Number(process.env.SHIELD_HOLD)));
  app.kill();
  return { hidden, styled, asked };
}

const ADS = ["/ads.js", "/banner/7/ad.png", "/track-visit"];
const REST = ["/lib/allowed.js", "/photo.png"];
server.listen(PORT, "0.0.0.0", async () => {
  try {
    for (const enabled of [true, false]) {
      const { hidden, styled, asked } = await visit(enabled);
      const problems = [
        ...ADS.filter((path) => asked.includes(path) === enabled).map((path) => `${path} ${enabled ? "loaded" : "did not load"}`),
        ...REST.filter((path) => !asked.includes(path)).map((path) => `${path} did not load`),
        ...(hidden === enabled ? [] : [`the sponsored text is ${hidden ? "hidden" : "visible"}`]),
        ...(styled === enabled ? [] : [`the banner is ${styled ? "hidden" : "visible"}`]),
      ];
      if (problems.length) throw new Error(`with the blocker ${enabled ? "on" : "off"}, ${problems.join(", ")}`);
      console.log(`ok: with the blocker ${enabled ? "on" : "off"}`);
    }
    console.log("PASS");
    process.exit(0);
  } catch (error) {
    console.log(`FAIL: ${error.message}`);
    process.exit(1);
  }
});
