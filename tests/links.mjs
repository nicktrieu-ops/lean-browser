// Checks in the Linux app that a link from another app opens in the browser that is already open.
//
//   dbus-run-session -- xvfb-run -a node tests/links.mjs <path of the app>
import { spawn } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";

const PORT = 8772;
const base = `http://127.0.0.1:${PORT}`;
const home = mkdtempSync(join(tmpdir(), "lean-links-"));
const env = { ...process.env, HOME: home, XDG_DATA_HOME: join(home, "data"), GDK_BACKEND: "x11" };

const asked = [];
const server = createServer((req, res) => {
  asked.push(req.url);
  res.setHeader("Content-Type", "text/html");
  res.end("<title>Page</title>page");
});

let app;
function finish(problem) {
  app?.kill();
  console.log(problem ? `FAIL: ${problem}\n${asked}` : "PASS");
  process.exit(problem ? 1 : 0);
}
async function until(what, check, seconds = 40) {
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await new Promise((done) => setTimeout(done, 100))) {
    if (check()) return console.log(`ok: ${what}`);
  }
  finish(what);
  await new Promise(() => {});
}

server.listen(PORT, "127.0.0.1", async () => {
  app = spawn(process.argv[2], [`${base}/first`], { env, stdio: "inherit" });
  await until("the app opens a page", () => asked.includes("/first"));
  const second = spawn(process.argv[2], ["file:///etc/passwd", `${base}/second`], { env, stdio: "inherit" });
  await until("a second start hands over its link and ends", () => second.exitCode === 0 && asked.includes("/second"));
  if (app.exitCode !== null) finish("the first app ended");
  finish();
});
