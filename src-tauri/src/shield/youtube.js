// YouTube sends its video ads from the same place as the videos, so rules about addresses don't stop
// them. This takes them out of the answers that tell the player what to show, before it reads them.
// If one starts all the same, for example because YouTube changed something, it is skipped.
(() => {
  if (!/(^|\.)youtube(-nocookie)?\.com$/.test(location.hostname)) return;
  // Set by `youtube_switch` in mod.rs while the ad blocker is off.
  try {
    if (localStorage.getItem("__leanBrowserAds") === "on") return;
  } catch {} // A frame that may not keep anything.

  const ADS = ["adPlacements", "adSlots", "playerAds", "adBreakHeartbeatParams"];
  const clean = (answer) => {
    const parts = Array.isArray(answer) ? answer : [answer];
    for (const part of parts) {
      for (const player of [part, part?.playerResponse]) {
        if (!player || typeof player !== "object") continue;
        for (const name of ADS) if (name in player) delete player[name];
      }
    }
    return answer;
  };

  // The first video of a page comes in the page itself.
  let first;
  Object.defineProperty(window, "ytInitialPlayerResponse", {
    configurable: true,
    get: () => first,
    set: (value) => (first = clean(value)),
  });

  // The ones after it come as text or JSON.
  const parse = JSON.parse;
  JSON.parse = function (...args) {
    return clean(parse.apply(this, args));
  };
  const json = Response.prototype.json;
  Response.prototype.json = function () {
    return json.call(this).then(clean);
  };

  setInterval(() => {
    const player = document.querySelector("#movie_player.ad-showing, .html5-video-player.ad-showing");
    if (!player) return;
    player.querySelector(".ytp-skip-ad-button, .ytp-ad-skip-button, .ytp-ad-skip-button-modern")?.click();
    const video = player.querySelector("video");
    if (video && Number.isFinite(video.duration) && video.currentTime < video.duration - 0.1) {
      video.currentTime = video.duration;
    }
  }, 500);
})();
