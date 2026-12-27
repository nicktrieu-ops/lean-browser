// Checks that the YouTube script takes the ads out of what the player reads, and nothing else.
//
//   node tests/youtube.mjs
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createContext, runInContext } from "node:vm";

const script = readFileSync(new URL("../src-tauri/src/shield/youtube.js", import.meta.url), "utf8");
const answer = () => ({ adPlacements: [1], adSlots: [2], playerAds: [3], videoDetails: { title: "Video" } });

/** A page with just what the script uses. `ad` is the ad that shows, if any. */
function open(hostname, { ads = null, ad = null } = {}) {
  const page = createContext({
    location: { hostname },
    localStorage: { getItem: () => ads },
    document: { querySelector: () => ad },
    setInterval: (work) => (page.tick = work),
    Response: class {
      async json() {
        return answer();
      }
    },
  });
  page.window = page;
  runInContext(script, page);
  return page;
}
const same = (page, code, expected) => assert.equal(runInContext(`JSON.stringify(${code})`, page), JSON.stringify(expected));

const kept = { videoDetails: { title: "Video" } };
const text = JSON.stringify(JSON.stringify(answer()));
for (const host of ["www.youtube.com", "m.youtube.com", "youtube.com", "www.youtube-nocookie.com"]) {
  const page = open(host);
  runInContext(`var ytInitialPlayerResponse = ${JSON.stringify(answer())};`, page);
  same(page, "ytInitialPlayerResponse", kept);
  same(page, `JSON.parse(${text})`, kept);
  same(page, `JSON.parse('[{"playerResponse":' + ${text} + '}]')`, [{ playerResponse: kept }]);
  same(page, 'JSON.parse("[1,null,true]")', [1, null, true]);
  assert.equal(JSON.stringify(await runInContext("new Response().json()", page)), JSON.stringify(kept));
}

for (const page of [open("example.com"), open("notyoutube.com"), open("www.youtube.com", { ads: "on" })]) {
  same(page, `JSON.parse(${text})`, answer());
  assert.equal(page.tick, undefined);
}

let clicks = 0;
const video = { duration: 30, currentTime: 2 };
const ad = { querySelector: (what) => (what === "video" ? video : { click: () => clicks++ }) };
open("www.youtube.com", { ad }).tick();
assert.deepEqual([clicks, video.currentTime], [1, 30]);
console.log("PASS");
