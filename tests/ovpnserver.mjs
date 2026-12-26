#!/usr/bin/env node
// Runs a real OpenVPN server for the tests, with the same pages behind it as tests/wgserver:
//
//   http://lean.vpn/           a page that reports its size, printed here as "PAGE 1280x720"
//   http://lean.vpn/ip         the address the visitor comes from
//   http://lean.vpn/bytes?n=N  N bytes
//   http://lean.vpn/upload     answers with the number of bytes received
//
//   node tests/ovpnserver.mjs -port 1194 -conf client.ovpn [-host 127.0.0.1] [-mode crypt]
//
// Servers with the same -keys name share their keys, so one profile fits them all. With -nowhere,
// clients can connect but reach nothing.
//
// Needs openvpn and openssl, on Linux or macOS, and admin rights, which it asks sudo for. It
// prints READY once clients can connect, and ends when its input closes.
import { execFileSync, spawn } from "node:child_process";
import { createSocket } from "node:dgram";
import { chmodSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";

if (process.getuid()) {
  const child = spawn("sudo", ["-n", process.execPath, ...process.argv.slice(1)], { stdio: "inherit" });
  child.on("exit", (code) => process.exit(code ?? 1));
  await new Promise(() => {});
}

// Homebrew's folders are missing under sudo.
process.env.PATH += ":/usr/local/sbin:/usr/local/bin:/opt/homebrew/sbin:/opt/homebrew/bin:/usr/sbin:/sbin";

const flag = (name, fallback) => {
  const i = process.argv.indexOf(name);
  return i < 0 ? fallback : process.argv[i + 1];
};
const port = Number(flag("-port", 1194));
const host = flag("-host", "127.0.0.1");
const conf = flag("-conf");
const mode = flag("-mode", "crypt");
const ip = `10.77.${port % 256}.1`;

// The keys stay between runs, so that a server can be restarted.
const dir = join(tmpdir(), `lean-ovpn-${flag("-keys", `${port}-${mode}`)}`);
const file = (name) => join(dir, name);
const text = (name) => readFileSync(file(name), "utf8").trim();
const run = (command, ...args) => execFileSync(command, args, { cwd: dir, stdio: "pipe" });
if (!existsSync(file("done"))) {
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  run("openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "ca.key", "-out", "ca.crt", "-subj", "/CN=Test CA", "-days", "30");
  for (const [name, usage] of [["server", "serverAuth"], ["client", "clientAuth"]]) {
    writeFileSync(file("ext"), `extendedKeyUsage=${usage}\n`);
    run("openssl", "req", "-newkey", "rsa:2048", "-nodes", "-keyout", `${name}.key`, "-out", `${name}.csr`, "-subj", `/O=Lean/CN=${name}`);
    run("openssl", "x509", "-req", "-in", `${name}.csr`, "-CA", "ca.crt", "-CAkey", "ca.key", "-CAcreateserial", "-out", `${name}.crt`, "-days", "30", "-extfile", "ext");
  }
  run("openvpn", "--genkey", "secret", "static.key");
  run("openvpn", "--genkey", "tls-crypt-v2-server", "v2-server.key");
  run("openvpn", "--tls-crypt-v2", "v2-server.key", "--genkey", "tls-crypt-v2-client", "v2-client.key");
  writeFileSync(file("login.sh"), '#!/bin/sh\n[ "$(cat "$1")" = "$(printf \'tester\\nsecret word\')" ]\n');
  chmodSync(file("login.sh"), 0o700);
  writeFileSync(file("done"), "");
}

const inline = (tag, name) => `<${tag}>\n${text(name)}\n</${tag}>`;
const withCert = [inline("cert", "client.crt"), inline("key", "client.key")];
const withLogin = {
  server: [`auth-user-pass-verify ${file("login.sh")} via-file`, "script-security 2", "verify-client-cert none", "username-as-common-name"],
  client: ["auth-user-pass"],
};
const modes = {
  // Today's defaults: client certificates and tls-crypt.
  crypt: {
    server: ["proto udp", `tls-crypt ${file("static.key")}`],
    client: ["proto udp", "cipher AES-256-GCM", "verify-x509-name server name", inline("tls-crypt", "static.key"), ...withCert],
  },
  // Like many providers: a username and password over TCP.
  login: {
    server: ["proto tcp-server", `tls-auth ${file("static.key")} 0`, "auth SHA512", "compress stub-v2", "allow-compression yes", ...withLogin.server],
    client: ["proto tcp", "auth SHA512", "key-direction 1", 'verify-x509-name "O=Lean, CN=server"', inline("tls-auth", "static.key"), ...withLogin.client],
  },
  // An old server: no negotiation, separate signatures, and compression turned on but not used.
  old: {
    server: ["proto udp", "auth SHA256", "data-ciphers AES-256-CBC", "tls-version-max 1.2", "comp-lzo no", "allow-compression yes", "topology net30"],
    client: ["proto udp", "auth SHA256", "cipher AES-256-CBC", "comp-lzo no", ...withCert],
  },
  // A separate tls-crypt key per client, which the server wants to see twice.
  crypt2: {
    server: ["proto udp", `tls-crypt-v2 ${file("v2-server.key")} force-cookie`, "data-ciphers CHACHA20-POLY1305"],
    client: ["proto udp", inline("tls-crypt-v2", "v2-client.key"), ...withCert],
  },
  // New keys every few seconds, signed in with a token after the first time.
  renew: {
    server: ["proto udp", "reneg-sec 4", "auth-gen-token 3600 120", ...withLogin.server],
    client: ["proto udp", ...withLogin.client],
  },
};
const { server, client } = modes[mode];

const serverConf = file(`server-${port}.conf`);
writeFileSync(serverConf, [
  "dev tun",
  `port ${port}`,
  `server 10.77.${port % 256}.0 255.255.255.0`,
  ...(mode === "old" ? [] : ["topology subnet"]),
  `push "dhcp-option DNS ${ip}"`,
  `push "route 10.77.0.0 255.255.0.0"`,
  "keepalive 1 4",
  "dh none",
  `ca ${file("ca.crt")}`,
  `cert ${file("server.crt")}`,
  `key ${file("server.key")}`,
  "verb 3",
  ...server,
].join("\n"));
if (conf) {
  const profile = ["client", "dev tun", `remote ${host} ${port}`, "nobind", "remote-cert-tls server", inline("ca", "ca.crt"), ...client];
  // Linux keeps even root from writing to another user's file in /tmp.
  rmSync(conf, { force: true });
  writeFileSync(conf, profile.join("\n") + "\n");
  chmodSync(conf, 0o644);
}

const openvpn = spawn("openvpn", ["--config", serverConf], { stdio: ["ignore", "pipe", "inherit"] });
const stop = () => openvpn.kill();
openvpn.on("error", (err) => {
  console.error(err.message);
  process.exit(1);
});
openvpn.on("exit", (code) => process.exit(code ?? 0));
process.stdin.on("end", stop).on("error", stop).resume();
for (const signal of ["SIGINT", "SIGTERM"]) process.on(signal, stop);
const log = [];
createInterface({ input: openvpn.stdout }).on("line", (line) => {
  log.push(line);
  if (process.env.OVPN_LOG) console.error(line);
  if (line.includes("Initialization Sequence Completed")) serve();
  if (line.includes("Exiting due to fatal error")) console.error(log.join("\n"));
});

const PAGE = `<!doctype html><meta name="viewport" content="width=device-width">
<title>Through the tunnel</title><h1>Through OpenVPN</h1>
<script>
setInterval(() => fetch("/report?size=" + innerWidth + "x" + innerHeight), 500)
</script>`;

async function serve() {
  if (process.argv.includes("-nowhere")) return console.log("READY");
  const dns = createSocket("udp4");
  dns.on("message", (query, from) => dns.send(answer(query), from.port, from.address));
  await new Promise((done) => dns.bind(53, ip, done));

  const block = Buffer.from(Array.from({ length: 64 * 1024 }, (_, i) => i % 251));
  createServer(async (req, res) => {
    const { pathname, searchParams } = new URL(req.url, "http://lean.vpn");
    if (pathname === "/ip") return res.end(req.socket.remoteAddress);
    if (pathname === "/report") {
      console.log("PAGE", searchParams.get("size"));
      return res.end();
    }
    if (pathname === "/upload") {
      let size = 0;
      for await (const chunk of req) size += chunk.length;
      return res.end(String(size));
    }
    if (pathname === "/bytes") {
      let left = Number(searchParams.get("n"));
      res.setHeader("Content-Length", left);
      res.setMaxListeners(0);
      while (left > 0 && !res.destroyed) {
        const part = block.subarray(0, Math.min(left, block.length));
        left -= part.length;
        if (!res.write(part)) await Promise.race(["drain", "close"].map((e) => new Promise((done) => res.once(e, done))));
      }
      return res.end();
    }
    res.setHeader("Content-Type", "text/html");
    res.end(PAGE);
  }).listen(80, ip, () => console.log("READY"));
}

// Knows one name, lean.vpn.
function answer(query) {
  let end = 12;
  const labels = [];
  while (query[end]) {
    labels.push(query.toString("latin1", end + 1, end + 1 + query[end]));
    end += query[end] + 1;
  }
  const question = query.subarray(12, end + 5);
  const known = labels.join(".").toLowerCase() === "lean.vpn";
  const isA = query.readUInt16BE(end + 1) === 1;
  const head = Buffer.alloc(12);
  query.copy(head, 0, 0, 2);
  head.writeUInt16BE(known ? 0x8180 : 0x8183, 2);
  head.writeUInt16BE(1, 4);
  head.writeUInt16BE(known && isA ? 1 : 0, 6);
  if (!known || !isA) return Buffer.concat([head, question]);
  const record = Buffer.from([0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, ...ip.split(".").map(Number)]);
  return Buffer.concat([head, question, record]);
}
