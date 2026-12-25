// Checks that a built app really shows a web page.
//
//   node tests/smoke.mjs <command> [args...]
//
// Serves a page over plain http, runs the command ("{url}" is replaced by the page's address) and
// passes once the page, running inside the app, reports back a sensible size.
//   SMOKE_HOST        host name of this machine as the app sees it (default 127.0.0.1)
//   SMOKE_SCREENSHOT  shell command to run once the page has loaded
import { spawn, execSync } from "node:child_process";
import { createServer } from "node:http";

const PORT = 8765;
const TIMEOUT_MS = 90_000;
const PAGE = `<!DOCTYPE html><meta name="viewport" content="width=device-width">
<title>Smoke test</title>
<body style="margin:0;height:100vh;box-sizing:border-box;border:8px solid red;background:#0a0;color:#fff;font:28px sans-serif">
PAGE TOP<div style="position:fixed;right:8px;bottom:8px">PAGE BOTTOM</div>
<script>setTimeout(() => fetch("/report?w=" + innerWidth + "&h=" + innerHeight), 1500)</script>`;

const [command, ...args] = process.argv.slice(2);
const url = `http://${process.env.SMOKE_HOST ?? "127.0.0.1"}:${PORT}/`;
let child;

function finish(code, message) {
  console.log(message);
  child?.kill();
  process.exit(code);
}

createServer((req, res) => {
  const { pathname, searchParams } = new URL(req.url, url);
  console.log(`${req.method} ${req.url}`);
  res.setHeader("Content-Type", "text/html");
  if (pathname !== "/report") return res.end(PAGE);
  res.end();
  const [w, h] = ["w", "h"].map((key) => Number(searchParams.get(key)));
  if (process.env.SMOKE_SCREENSHOT) {
    try {
      execSync(process.env.SMOKE_SCREENSHOT, { stdio: "inherit" });
    } catch (err) {
      console.log(`Screenshot failed: ${err.message}`);
    }
  }
  if (w >= 300 && h >= 300) finish(0, `PASS: page shown at ${w}x${h}`);
  else finish(1, `FAIL: page area is only ${w}x${h}`);
}).listen(PORT, "0.0.0.0", () => {
  child = spawn(command, args.map((arg) => arg.replace("{url}", url)), { stdio: "inherit" });
  child.on("error", (err) => finish(1, `FAIL: ${err.message}`));
  child.on("exit", (code) => code && finish(1, `FAIL: command exited with ${code}`));
});
setTimeout(() => finish(1, "FAIL: the app never loaded the page"), TIMEOUT_MS);
