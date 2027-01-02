// Drives the Linux app and checks the small windows that pages open, as sites do to sign in: they
// reach the page that opened them, close themselves, and are gone once the VPN is on, because they
// would go around it.
//
//   xvfb-run -a -s "-screen 0 1400x900x24" node tests/popup.mjs <path of the app>
//
// Needs xdotool, a window manager (openbox) and what tests/ovpnserver.mjs needs. POPUP_SHOTS is a folder for screenshots, which need
// ImageMagick.
import { execFileSync, spawn } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";

const PORT = 8771;
const VPN_PORT = 21821;
const base = `http://127.0.0.1:${PORT}`;
const home = mkdtempSync(join(tmpdir(), "lean-popup-"));
const PAGE = `<!DOCTYPE html><title>Opener</title><body style="margin:0;height:100vh">
<script>
  const say = (what) => fetch("${base}/say?" + what);
  say("opener");
  let popup;
  addEventListener("message", (e) => say(e.data));
  addEventListener("click", () => {
    popup = window.open("", "", "width=400,height=300");
    popup.document.write('<title>Popup</title><script>opener.postMessage("hello", "*");' +
      'addEventListener("keydown", (e) => e.key === "c" && close());' +
      'setInterval(() => fetch("${base}/say?popup"), 200);<\\/script>');
  });
</script>`;

const heard = {};
const server = createServer((req, res) => {
  const { pathname, search } = new URL(req.url, base);
  if (pathname === "/say") {
    const what = search.slice(1);
    heard[what] = (heard[what] || 0) + 1;
    return res.end();
  }
  res.setHeader("Content-Type", "text/html");
  res.end(PAGE);
});

const children = [];
function run(command, args, options = {}) {
  const child = spawn(command, args, { stdio: "ignore", ...options });
  child.on("error", (err) => finish(`${command}: ${err.message}`));
  children.push(child);
  return child;
}

function finish(problem) {
  if (problem) shot("failed");
  for (const child of children) child.kill();
  console.log(problem ? `FAIL: ${problem}\n${JSON.stringify(heard)}` : "PASS");
  process.exit(problem ? 1 : 0);
}

const wait = (ms) => new Promise((done) => setTimeout(done, ms));
async function until(what, check, seconds = 15) {
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await wait(100)) {
    if (check()) return console.log(`ok: ${what}`);
  }
  finish(what);
  await new Promise(() => {});
}

const x = (...args) => execFileSync("xdotool", args.map(String), { encoding: "utf8" });
function click(left, top) {
  x("mousemove", left - 5, top - 5);
  x("mousemove", left, top, "click", 1);
}
function shot(name) {
  if (!process.env.POPUP_SHOTS) return;
  try {
    execFileSync("import", ["-window", "root", join(process.env.POPUP_SHOTS, `popup-${name}.png`)]);
  } catch (err) {
    console.log(`No screenshot: ${err.message}`);
  }
}
/** Whether a window with the page's title is open. */
function popupShows() {
  try {
    return !!x("search", "--onlyvisible", "--name", "^Popup$");
  } catch {
    return false; // None was found.
  }
}

async function test() {
  const conf = join(home, "test.conf");
  let ready = false;
  const vpn = run(process.execPath, ["tests/ovpnserver.mjs", "-port", VPN_PORT, "-conf", conf], {
    stdio: ["pipe", "pipe", "inherit"],
  });
  vpn.stdout.on("data", (text) => (ready ||= String(text).includes("READY")));
  await until("the VPN server runs", () => ready);
  const data = join(home, "data/dev.leanbrowser.app");
  mkdirSync(data, { recursive: true });
  const profiles = { Test: readFileSync(conf, "utf8") };
  writeFileSync(join(data, "vpn.json"), JSON.stringify({ active: null, profiles }));

  run("openbox", []);
  await wait(500);
  const env = { ...process.env, HOME: home, XDG_DATA_HOME: join(home, "data"), GDK_BACKEND: "x11" };
  const app = run(process.argv[2], [base], { env });
  await until("the page opens", () => heard.opener, 40);
  await wait(1500);

  const open = async () => {
    heard.popup = 0;
    click(700, 300);
    await until("a window opens and loads things", () => heard.popup > 2 && popupShows());
  };
  await open();
  await until("it reaches the page that opened it", () => heard.hello);
  shot("open");
  x("key", "c");
  await until("it closes itself", () => !popupShows());
  await open();

  // The window may be in front of these.
  x("search", "--name", "^LeanBrowser$", "windowactivate", "--sync");
  click(291, 106); // VPN
  await wait(2000);
  click(1182, 285); // The list of servers
  await wait(500);
  click(1078, 358); // The one from vpn.json
  await wait(500);
  click(1270, 212); // Connect
  await until("it closes once the VPN is on", () => !popupShows());
  shot("vpn");
  // What it sent just before it closed can still be on the way.
  await wait(500);
  const before = heard.popup;
  await wait(2000);
  if (heard.popup > before) finish("the window still loads things around the VPN");
  if (app.exitCode !== null) finish(`the app ended with ${app.exitCode}`);
}

server.listen(PORT, "127.0.0.1", () => test().then(finish).catch((err) => finish(err.stack)));
