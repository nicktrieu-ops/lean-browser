// Saves a password in the Linux app with real clicks and keys, and fills it in after a reload. Only the
// same site gets it.
//
//   dbus-run-session -- xvfb-run -a -s "-screen 0 1400x900x24" node tests/passwords.mjs <path of the app>
//
// Needs xdotool, openbox and gnome-keyring. PASSWORDS_SHOTS is a folder for screenshots, which need ImageMagick.
import { execFileSync, spawn } from "node:child_process";
import { mkdtempSync, readFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";

const [PORT, OTHER_PORT] = [8773, 8774];
const NAME = "nick";
const PASSWORD = `pa"ss'\\w`;
const home = mkdtempSync(join(tmpdir(), "lean-passwords-"));
const env = { ...process.env, HOME: home, XDG_DATA_HOME: join(home, "data"), GDK_BACKEND: "x11" };
const PAGE = `<!DOCTYPE html><title>Sign in</title><style>input { display: block; width: 400px; height: 100px; font-size: 40px }</style>
<body style="margin:0"><form><input name="user" autocomplete="username"><input name="password" type="password"></form>
<script>
  const [user, password] = document.forms[0].elements;
  // One at a time, because requests sent together can arrive in another order.
  const say = () => fetch("/say?" + new URLSearchParams({ user: user.value, password: password.value })).then(() => setTimeout(say, 200));
  say();
</script>`;

/** What each server's page had in its fields last. */
const seen = {};
for (const port of [PORT, OTHER_PORT]) {
  createServer((req, res) => {
    const { pathname, searchParams } = new URL(req.url, "http://localhost");
    if (pathname === "/say") {
      seen[port] = Object.fromEntries(searchParams);
      return res.end();
    }
    res.setHeader("Content-Type", "text/html");
    res.end(PAGE);
  }).listen(port, "127.0.0.1");
}

const children = [];
const run = (command, args, options) => {
  const child = spawn(command, args, { stdio: "ignore", ...options });
  child.on("error", (err) => finish(`${command}: ${err.message}`));
  children.push(child);
};
const wait = (ms) => new Promise((done) => setTimeout(done, ms));
const x = (...args) => execFileSync("xdotool", args.map(String));
const click = async (left, top) => {
  x("mousemove", left - 5, top);
  x("mousemove", left, top, "click", 1);
  await wait(1000);
};
function shot(name) {
  const folder = process.env.PASSWORDS_SHOTS;
  if (folder) execFileSync("import", ["-window", "root", join(folder, `passwords-${name}.png`)]);
}
function finish(problem) {
  if (problem) shot("failed");
  for (const child of children) child.kill();
  console.log(problem ? `FAIL: ${problem}\n${JSON.stringify(seen)}` : "PASS");
  process.exit(problem ? 1 : 0);
}
async function until(what, check, seconds = 15) {
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await wait(100)) {
    if (check()) return console.log(`ok: ${what}`);
  }
  finish(what);
  await new Promise(() => {});
}
async function open(port) {
  delete seen[port];
  x("key", "ctrl+l");
  x("type", "--delay", 40, `http://127.0.0.1:${port}/`);
  x("key", "Return");
  await until(`the page on port ${port} opens, empty`, () => seen[port]?.password === "");
  await wait(1000);
}
const KEY = [1156, 107];
const has = (port, password) => seen[port].user === NAME && seen[port].password === password;
const saved = () => JSON.parse(readFileSync(join(home, "data/dev.leanbrowser.app/logins.json"), "utf8"));
const inStore = () => {
  try {
    return saved().length;
  } catch {
    return 0; // There is no list yet.
  }
};

async function test() {
  execFileSync("gnome-keyring-daemon", ["--unlock", "--components=secrets"], { env, input: "\n", stdio: ["pipe", "ignore", "ignore"] });
  run("openbox", []);
  await wait(500);
  run(process.argv[2], [`http://127.0.0.1:${PORT}/`], { env });
  await until("the page opens", () => seen[PORT], 40);
  await wait(1500);

  await click(300, 180);
  x("type", "--delay", 40, NAME);
  await until("the page has the name", () => seen[PORT].user === NAME);
  await click(300, 280);
  x("type", "--delay", 40, PASSWORD);
  await until("the page has the password", () => has(PORT, PASSWORD));
  await click(...KEY);
  shot("save");
  await click(1182, 230); // Save
  await until("the app lists it, without the password", () => inStore() === 1 && !JSON.stringify(saved()).includes("ss'"));
  await click(...KEY); // Closes the panel.

  await open(OTHER_PORT);
  await click(...KEY);
  shot("other");
  await click(1285, 222);
  await click(1285, 230);
  if (seen[OTHER_PORT].password || inStore() !== 1) finish("another site got at the password");
  await click(...KEY);

  await open(PORT);
  await click(...KEY);
  shot("fill");
  await click(1285, 224); // Fill in
  await until("it fills in the same password", () => has(PORT, PASSWORD));
  shot("filled");
}

test().then(() => finish()).catch((err) => finish(err.stack));
