// Writes latest.json, where installed apps look for the next version, next to the files of a release.
//
//   node tools/update-list.mjs <folder> <tag>
//
// It lists each file that has a signature (.sig). Without any, the apps can't update themselves, and
// there is no list.
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const [folder, tag] = process.argv.slice(2);
const version = tag.replace(/^v/, "");
const KINDS = [
  [/_aarch64\.app\.tar\.gz$/, ["darwin-aarch64"]],
  [/_x64\.app\.tar\.gz$/, ["darwin-x86_64"]],
  [/_x64-setup\.exe$/, ["windows-x86_64", "windows-x86_64-nsis"]],
  [/_arm64-setup\.exe$/, ["windows-aarch64", "windows-aarch64-nsis"]],
  [/_x64_.*\.msi$/, ["windows-x86_64-msi"]],
  [/_arm64_.*\.msi$/, ["windows-aarch64-msi"]],
  [/_amd64\.AppImage$/, ["linux-x86_64", "linux-x86_64-appimage"]],
  [/_aarch64\.AppImage$/, ["linux-aarch64", "linux-aarch64-appimage"]],
  [/_amd64\.deb$/, ["linux-x86_64-deb"]],
  [/_arm64\.deb$/, ["linux-aarch64-deb"]],
  [/\.x86_64\.rpm$/, ["linux-x86_64-rpm"]],
  [/\.aarch64\.rpm$/, ["linux-aarch64-rpm"]],
];

const platforms = {};
for (const name of readdirSync(folder).filter((name) => name.endsWith(".sig"))) {
  const file = name.slice(0, -4);
  const targets = KINDS.find(([kind]) => kind.test(file))?.[1];
  if (!targets) throw new Error(`Which computers is ${file} for?`);
  const signature = readFileSync(join(folder, name), "utf8").trim();
  const url = `https://github.com/nicktrieu-ops/lean-browser/releases/download/${tag}/${file}`;
  for (const target of targets) platforms[target] = { signature, url };
}
if (Object.keys(platforms).length) {
  const list = { version, pub_date: new Date().toISOString(), platforms };
  writeFileSync(join(folder, "latest.json"), JSON.stringify(list, null, 2));
}
console.log(`${Object.keys(platforms).length} kinds of computers can update themselves`);
