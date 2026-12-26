// Checks that a built app really shows a web page.
//
//   node tests/smoke.mjs <command> [args...]
//
// Serves a page over plain http, runs the command ("{url}" is replaced by the page's address) and
// passes once the page, running inside the app, reports back a sensible size, and an ad script from
// the internet does not load while another script does.
//   SMOKE_HOST        host name of this machine as the app sees it (default 127.0.0.1)
//   SMOKE_TIMEOUT     seconds to wait for the page (default 90)
//   SMOKE_SCREENSHOT  shell command to run once the page has loaded
//
// With SMOKE_VPN, the path of the server built from tests/wgserver or of tests/ovpnserver.mjs, the
// page exists only behind that WireGuard or OpenVPN server, under a name that nothing else can look up. The app gets a profile for it:
//   SMOKE_VPN_FILE    where to write the app's vpn.json
import { spawn, execSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { createInterface } from "node:readline";

const PORT = 8765;
// Below 49152: Windows sets random blocks of the ports from there on aside for itself.
const VPN_PORT = 21820;
const TIMEOUT_MS = (Number(process.env.SMOKE_TIMEOUT) || 90) * 1000;
const PAGE = `<!DOCTYPE html><meta name="viewport" content="width=device-width">
<title>Smoke test</title>
<body style="margin:0;height:100vh;box-sizing:border-box;border:8px solid red;background:#0a0;color:#fff;font:28px sans-serif">
PAGE TOP<div style="position:fixed;right:8px;bottom:8px">PAGE BOTTOM</div>
<script>
  const load = (src) => new Promise((done) => {
    const script = document.createElement("script");
    script.onload = () => done("loaded");
    script.onerror = () => done("failed");
    script.src = src;
    document.head.append(script);
    setTimeout(done, 15000, "silent");
  });
  // The ad blocker's first rules are ready a moment after the app opens.
  setTimeout(async () => {
    const [ad, other] = await Promise.all([
      load("https://www.googletagmanager.com/gtag/js?id=G-TEST"),
      load("https://code.jquery.com/jquery-3.7.1.min.js"),
    ]);
    fetch("/report?" + new URLSearchParams({ w: innerWidth, h: innerHeight, ad, other }));
  }, 3000);
</script>`;

const [command, ...args] = process.argv.slice(2);
const host = process.env.SMOKE_HOST || "127.0.0.1";
const vpn = process.env.SMOKE_VPN;
const url = vpn ? "http://lean.vpn/" : `http://${host}:${PORT}/`;
const children = [];

function finish(code, message) {
  console.log(message);
  for (const child of children) child.kill();
  process.exit(code);
}

function start(command, args, stdio) {
  const child = spawn(command, args, { stdio });
  child.on("error", (err) => finish(1, `FAIL: ${err.message}`));
  child.on("exit", (code) => code && finish(1, `FAIL: ${command} exited with ${code}`));
  children.push(child);
  return child;
}

function openApp() {
  start(command, args.map((arg) => arg.replace("{url}", url)), "inherit");
}

function pageShown(w, h, ad, other) {
  if (process.env.SMOKE_SCREENSHOT) {
    try {
      execSync(process.env.SMOKE_SCREENSHOT, { stdio: "inherit" });
    } catch (err) {
      console.log(`Screenshot failed: ${err.message}`);
    }
  }
  if (ad === "loaded") return finish(1, "FAIL: an ad script loaded in the page");
  if (other) console.log(other === "loaded" ? "The ad script was blocked" : "No internet, so the ad blocker was not tested");
  if (w >= 300 && h >= 300) finish(0, `PASS: page shown at ${w}x${h}${vpn ? " through the VPN" : ""}`);
  else finish(1, `FAIL: page area is only ${w}x${h}`);
}

if (vpn) {
  const conf = join(tmpdir(), "lean-smoke.conf");
  const server = start(vpn, ["-host", host, "-port", VPN_PORT, "-conf", conf], ["pipe", "pipe", "inherit"]);
  createInterface({ input: server.stdout }).on("line", (line) => {
    console.log(`server: ${line}`);
    const size = line.match(/^PAGE (\d+)x(\d+)$/);
    if (size) return pageShown(Number(size[1]), Number(size[2]));
    if (line !== "READY") return;
    const file = process.env.SMOKE_VPN_FILE;
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, JSON.stringify({ active: "Test", profiles: { Test: readFileSync(conf, "utf8") } }));
    openApp();
  });
} else {
  createServer((req, res) => {
    const { pathname, searchParams } = new URL(req.url, url);
    console.log(`${req.method} ${req.url}`);
    res.setHeader("Content-Type", "text/html");
    if (pathname !== "/report") return res.end(PAGE);
    res.end();
    const [w, h, ad, other] = ["w", "h", "ad", "other"].map((key) => searchParams.get(key));
    pageShown(Number(w), Number(h), ad, other);
  }).listen(PORT, "0.0.0.0", openApp);
}
setTimeout(() => finish(1, "FAIL: the app never loaded the page"), TIMEOUT_MS);
