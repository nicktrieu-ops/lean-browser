// Drives the Linux app with real clicks and keys, and checks that tabs, links, shortcuts,
// suggestions, saved files and history work as in Chrome.
//
//   xvfb-run -a -s "-screen 0 1400x900x24" node tests/tabs.mjs <path of the app>
//
// Needs xdotool and a window manager (openbox). TABS_SHOTS is a folder for screenshots, which need
// ImageMagick.
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";

const PORT = 8770;
const FAR = "127.0.0.2";
const base = `http://127.0.0.1:${PORT}`;
const home = mkdtempSync(join(tmpdir(), "lean-tabs-"));
mkdirSync(join(home, "Files"));
mkdirSync(join(home, "config"));
writeFileSync(join(home, "config/user-dirs.dirs"), 'XDG_DOWNLOAD_DIR="$HOME/Files"\n');
mkdirSync(join(home, "config/google-chrome/Default"), { recursive: true });
writeFileSync(join(home, "config/google-chrome/Default/Bookmarks"), JSON.stringify({
  roots: { bookmark_bar: { type: "folder", name: "Bar", children: [
    { type: "url", name: "From Chrome", url: "https://example.com/chrome" },
  ] } },
}));

const page = (title, body = "") => `<!DOCTYPE html><title>${title}</title>
<body style="margin:0;height:100vh;font:28px sans-serif">${body || title}
<script>
  const load = Math.random();
  const say = (what) => fetch("/say?" + new URLSearchParams({ page: document.title, what, load }));
  addEventListener("keydown", (e) => say("key " + e.key));
  addEventListener("pointerdown", () => say("click"));
  addEventListener("resize", () => say("height " + innerHeight));
  say("loaded");
  setTimeout(() => window.open("/popup"), 300); // Without a click, so it must not open.
</script>`;
const PAGES = {
  "/first": page("First page", '<a href="/second" target="_blank" style="display:block;height:100%">open the second</a>'),
  "/second": page("Second page", "a needle in a haystack"),
  "/third": page("Third page"),
  "/links": page("Links", `<a href="http://${FAR}:${PORT}/far" style="display:block;height:100%">far</a>`),
  "/popup": page("Popup"),
  "/article": page("Article", `<nav><a href="/first">menu</a></nav><h1>Article</h1><p>${"Plenty to read here. ".repeat(20)}</p>`),
};

// Another site, to see when the app connects to it.
const far = { connections: 0, asked: 0 };
const farServer = createServer((req, res) => {
  if (req.url === "/far") far.asked += 1;
  res.setHeader("Content-Type", "text/html");
  res.end("<title>Far page</title>far");
});
farServer.keepAliveTimeout = 60000;
farServer.on("connection", () => (far.connections += 1));

const said = [];
/** The cookies that came with each visit. */
const visits = [];
const server = createServer((req, res) => {
  const { pathname, searchParams } = new URL(req.url, base);
  if (pathname === "/say") {
    said.push(Object.fromEntries(searchParams));
    return res.end();
  }
  if (pathname === "/file") {
    res.setHeader("Content-Disposition", 'attachment; filename="notes.txt"');
    return res.end("hello");
  }
  if (pathname === "/visit") {
    visits.push(req.headers.cookie || "");
    res.setHeader("Set-Cookie", `visit=${visits.length}; Max-Age=86400`);
    res.setHeader("Content-Type", "text/html");
    return res.end("<title>Visit</title>visit");
  }
  if (pathname === "/silent") return; // Never answers.
  res.setHeader("Content-Type", "text/html");
  res.end(PAGES[pathname] || "");
});

const children = [];
function run(command, args, env = {}) {
  const child = spawn(command, args, { stdio: "ignore", env: { ...process.env, ...env } });
  child.on("error", (err) => finish(`${command}: ${err.message}`));
  children.push(child);
  return child;
}

function finish(problem) {
  if (problem) shot("failed");
  for (const child of children) child.kill();
  console.log(problem ? `FAIL: ${problem}\n${JSON.stringify(said, null, 1)}` : "PASS");
  process.exit(problem ? 1 : 0);
}

const wait = (ms) => new Promise((done) => setTimeout(done, ms));
async function until(what, check, seconds = 15) {
  const end = Date.now() + seconds * 1000;
  for (let result; Date.now() < end; await wait(100)) {
    if ((result = check())) {
      console.log(`ok: ${what}`);
      return result;
    }
  }
  finish(what);
  await new Promise(() => {});
}

const x = (...args) => execFileSync("xdotool", args.map(String));
const keys = (...names) => names.forEach((name) => x("key", "--clearmodifiers", name));
const type = (text) => x("type", "--delay", 15, text);
function shot(name) {
  if (!process.env.TABS_SHOTS) return;
  try {
    execFileSync("import", ["-window", "root", join(process.env.TABS_SHOTS, `${name}.png`)]);
  } catch (err) {
    console.log(`No screenshot: ${err.message}`);
  }
}
const heard = (title, what) => said.filter((s) => s.page === title && s.what === what);
const loads = (title) => heard(title, "loaded").length;

async function go(address) {
  keys("ctrl+l");
  await wait(300);
  type(address);
  await wait(400);
  keys("Return");
}

/** Presses a letter and checks that it reaches this page, and that the page never loaded again. */
async function isInFront(title, letter, times = 1) {
  await wait(700);
  x("key", letter);
  await until(`${title} is in front and has the keyboard`, () => heard(title, `key ${letter}`).length);
  await until(`${title} loaded ${times} time(s)`, () => loads(title) === times);
}

/** Runs an entry of the command list. */
async function command(name) {
  keys("ctrl+k");
  await wait(400);
  type(name);
  await wait(300);
  keys("Tab", "Return");
}

async function test() {
  run("openbox", []);
  await wait(500);
  const env = {
    HOME: home,
    XDG_CONFIG_HOME: join(home, "config"),
    XDG_DATA_HOME: join(home, "data"),
    GDK_BACKEND: "x11",
  };
  let app = run(process.argv[2], [`${base}/first`], env);
  await until("the page from the command line opens", () => loads("First page"), 40);
  await wait(1000);

  x("mousemove", 690, 440);
  x("mousemove", 700, 450);
  await wait(300);
  x("click", 1);
  await until("a click reaches the page", () => heard("First page", "click").length);
  await until("a link for a new tab opens one", () => loads("Second page"));
  await isInFront("Second page", "a");
  shot("two-tabs");

  keys("ctrl+shift+Tab");
  await isInFront("First page", "b");
  keys("ctrl+2");
  await isInFront("Second page", "c");

  // The bar with Back, Forward, Reload and Home, first at the left of the address bar.
  const win = execFileSync("xdotool", ["getactivewindow"]).toString().trim();
  const point = (left, top) => x("mousemove", "--window", win, left, top);
  const heights = () => said.filter((s) => s.page === "Second page" && s.what.startsWith("height")).length;
  const drag = async (from, to) => {
    const count = heights();
    point(...from);
    await wait(200);
    x("mousedown", 1);
    for (const part of [0.3, 0.6, 1]) {
      point(...from.map((n, i) => Math.round(n + (to[i] - n) * part)));
      await wait(150);
    }
    x("mouseup", 1);
    await wait(500);
    return heights() - count;
  };
  if (!(await drag([62, 60], [400, 300]))) finish("the buttons did not move to a row of their own, over the page");
  shot("buttons-row");
  if (!(await drag([62, 100], [90, 60]))) finish("the buttons did not move back to the address bar");
  console.log("ok: the buttons move");
  point(178, 60);
  await wait(200);
  x("click", 1);
  await wait(700);
  shot("home");
  x("key", "g");
  await wait(500);
  if (heard("Second page", "key g").length) finish("the page still has the keyboard after Home");
  point(88, 60);
  await wait(200);
  x("click", 1);
  await isInFront("Second page", "h");

  keys("ctrl+f");
  await wait(400);
  type("needle");
  await wait(600);
  shot("find");
  keys("Escape");

  keys("ctrl+t");
  await wait(500);
  shot("new-tab");
  await go(`127.0.0.1:${PORT}/third`);
  await until("an address without http opens", () => loads("Third page"));
  await isInFront("Third page", "d");

  keys("ctrl+w");
  await isInFront("Second page", "e");
  keys("ctrl+shift+t");
  await until("a closed tab opens again", () => loads("Third page") === 2);

  keys("ctrl+l");
  await wait(300);
  type("second pa");
  await wait(600);
  shot("suggestions");
  keys("Down", "Return");
  await until("a suggestion opens a past page", () => loads("Second page") === 2);

  await go(`${base}/file`);
  await until("a file is saved in the Downloads folder", () => existsSync(join(home, "Files/notes.txt")));

  await go(`${base}/article`);
  await until("the article opens", () => loads("Article"));
  await wait(1000);
  await command("reader");
  await wait(1500);
  shot("reader");
  x("key", "f");
  await wait(500);
  if (heard("Article", "key f").length) finish("the page still has the keyboard in Reader Mode");
  await command("reader");
  await wait(700);
  x("mousemove", 700, 600, "click", 1);
  await until("the page is back after Reader Mode, without loading again", () => heard("Article", "click").length);
  if (loads("Article") !== 1) finish("Reader Mode loaded the page again");

  x("mousemove", 5, 5);
  await go(`${base}/links`);
  await until("the page with a link to another site opens", () => loads("Links"));
  await wait(700);
  x("mousemove", 690, 440);
  x("mousemove", 700, 450);
  await until("resting on a link connects to its site", () => far.connections);
  await wait(500);
  if (far.asked) finish("the link was opened before the click");
  x("click", 1);
  await until("the link opens", () => far.asked);
  if (far.connections !== 1) finish(`the page took ${far.connections} connections`);

  await command("import bookmarks");
  await until("the bookmarks of Chrome are imported", () => {
    const saved = join(home, "data/dev.leanbrowser.app/browser.json");
    return JSON.parse(readFileSync(saved, "utf8")).bookmarks.some((b) => b.title === "From Chrome");
  });
  shot("bookmarks");
  keys("Escape");

  await go(`${base}/silent`);
  await wait(13500);
  shot("silent");

  const file = join(home, "data/dev.leanbrowser.app/browser.json");
  await until("the history has the pages with their titles", () => {
    if (!existsSync(file)) return false;
    const { history } = JSON.parse(readFileSync(file, "utf8"));
    return ["First page", "Second page", "Third page"].every((title) => history.some((h) => h.title === title));
  });
  if (loads("Popup")) finish("a window opened without a click");
  if (app.exitCode !== null) finish(`the app ended with ${app.exitCode}`);

  const saved = () => JSON.parse(readFileSync(file, "utf8")).history;
  const visit = async (what, cookie) => {
    const count = visits.length;
    await go(`${base}/visit?${count}`);
    await until(what, () => visits.length > count);
    if (visits[count] !== cookie) finish(`${what}: the cookie was "${visits[count]}", not "${cookie}"`);
    await wait(800);
  };
  await visit("a site sets a cookie", "");
  await until("the history has the visit", () => saved().some((h) => h.url.endsWith("/visit?0")));
  keys("ctrl+shift+n");
  await wait(700);
  shot("private");
  await visit("a private tab has no cookies of the usual ones", "");
  keys("ctrl+t");
  await wait(500);
  await visit("private tabs share their cookies", "visit=2");
  keys("ctrl+w");
  await wait(500);
  keys("ctrl+w");
  await wait(1000);
  await visit("the usual tabs keep their cookies", "visit=1");
  keys("ctrl+shift+n");
  await wait(700);
  await visit("closing the private tabs forgets their cookies", "");
  keys("ctrl+w");
  await wait(1000);
  if (saved().some((h) => /visit\?[124]$/.test(h.url))) finish("the history has private pages");

  await command("clear browsing");
  await wait(500);
  keys("Return");
  await wait(300);
  shot("clear");
  keys("Return");
  await until("the history is cleared", () => saved().length === 0);
  await wait(1000);
  keys("Escape");
  await visit("the cookies are cleared", "");

  keys("ctrl+1");
  await wait(2000);
  const before = [loads("First page"), loads("Second page")];
  app.kill("SIGKILL");
  await wait(1000);
  app = run(process.argv[2], [], env);
  await until("the tab in front opens again after a crash", () => loads("First page") === before[0] + 1, 40);
  await wait(1500);
  shot("restored");
  if (loads("Second page") !== before[1]) finish("a tab behind loaded before it was chosen");
  keys("ctrl+2");
  await until("the tab behind it opens once chosen", () => loads("Second page") === before[1] + 1);
  finish();
}

farServer.listen(PORT, FAR);
server.listen(PORT, "127.0.0.1", () => test().catch((err) => finish(err.stack)));
