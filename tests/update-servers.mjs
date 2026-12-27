// Refreshes the server list that ships with the app: `node tests/update-servers.mjs`.
// The app itself does the same every week, see core/src/servers.rs.
import { writeFileSync } from "node:fs";

const LIST = "https://raw.githubusercontent.com/9xN/auto-ovpn/main/json/data.json";
const [{ servers }] = await (await fetch(LIST)).json();
const lines = servers.map(({ countryshort, speed, numvpnsessions, openvpn_configdata_base64 }) => {
  const config = Buffer.from(openvpn_configdata_base64, "base64").toString();
  const [, proto] = config.match(/^proto (tcp|udp)/m);
  const [, host, port] = config.match(/^remote ([\d.]+) (\d+)/m);
  return [countryshort, host, port, proto, speed, numvpnsessions].join("\t");
});
writeFileSync(new URL("../core/servers/servers.tsv", import.meta.url), lines.join("\n") + "\n");
console.log(`${lines.length} servers`);
