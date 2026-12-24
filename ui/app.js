(() => {
  const tauriInvoke = window.__TAURI__?.core?.invoke;
  const isTauri = typeof tauriInvoke === "function";

  // Fallback in-memory engine so UI works identically outside Tauri for quick preview.
  const local = {
    adblockEnabled: true,
    blockedCount: 0,
    ruleCount: 43,
    blockedDomains: ["doubleclick.net", "googlesyndication.com", "googleadservices.com", "taboola.com", "outbrain.com"],
    downloads: [],
    nextDownloadId: 1,
    vpnConnected: false,
    vpnActive: null,
    vpnProfiles: [],
    bookmarks: new Set(),
  };

  async function call(cmd, args = {}) {
    if (isTauri) return tauriInvoke(cmd, args);
    switch (cmd) {
      case "resolve_url": {
        const raw = (args.input || "").trim();
        if (!raw) return "about:blank";
        if (/^https?:\/\//.test(raw) || raw.startsWith("about:")) return raw;
        if (!raw.includes(" ") && raw.includes(".")) return `https://${raw}`;
        return `https://duckduckgo.com/?q=${encodeURIComponent(raw).replace(/%20/g, "+")}`;
      }
      case "check_adblock": {
        if (!local.adblockEnabled) return false;
        const url = (args.url || "").toLowerCase();
        if (local.blockedDomains.some((d) => url.includes(d))) {
          local.blockedCount += 1;
          return true;
        }
        return false;
      }
      case "toggle_adblock":
        local.adblockEnabled = !!args.enabled;
        return { enabled: local.adblockEnabled, total_blocked: local.blockedCount, rule_count: local.ruleCount };
      case "get_adblock_stats":
        return { enabled: local.adblockEnabled, total_blocked: local.blockedCount, rule_count: local.ruleCount };
      case "detect_media": {
        const u = (args.url || "").toLowerCase();
        if (/\.(mp4|webm|m3u8|mpd|mp3|m4a)(\?|#|$)/.test(u)) return { url: args.url, label: "Direct Media" };
        if (/youtube\.com\/watch|youtu\.be\/|vimeo\.com\/|tiktok\.com\//.test(u)) return { url: args.url, label: "Page Video (yt-dlp)" };
        return null;
      }
      case "start_video_download": {
        const job = {
          id: local.nextDownloadId++,
          url: args.url,
          quality: args.quality,
          status: "Queued (preview mode — run in Tauri with yt-dlp)",
          progress_percent: 0,
        };
        local.downloads.unshift(job);
        return job;
      }
      case "list_downloads":
        return local.downloads;
      case "import_vpn_profile": {
        if (!args.config.includes("[Interface]") || !args.config.includes("[Peer]")) {
          throw new Error("WireGuard config must contain [Interface] and [Peer]");
        }
        if (!local.vpnProfiles.includes(args.name)) local.vpnProfiles.push(args.name);
        return { state: local.vpnConnected ? "Connected" : "Disconnected", active_profile: local.vpnActive, profiles: local.vpnProfiles };
      }
      case "connect_vpn":
        local.vpnConnected = true;
        local.vpnActive = args.name;
        return { state: { Connected: { server_name: args.name, endpoint: "wireguard" } }, active_profile: args.name, profiles: local.vpnProfiles };
      case "disconnect_vpn":
        local.vpnConnected = false;
        local.vpnActive = null;
        return { state: "Disconnected", active_profile: null, profiles: local.vpnProfiles };
      case "get_vpn_status":
        return { state: local.vpnConnected ? { Connected: { server_name: local.vpnActive, endpoint: "wireguard" } } : "Disconnected", active_profile: local.vpnActive, profiles: local.vpnProfiles };
      case "add_bookmark":
        local.bookmarks.add(args.url);
        return Array.from(local.bookmarks);
      default:
        return null;
    }
  }

  // Tab state
  let tabSeq = 1;
  const tabs = [];
  let activeTabId = null;

  const $ = (id) => document.getElementById(id);
  const els = {
    tabs: $("tabs-container"),
    newTabBtn: $("new-tab-btn"),
    backBtn: $("back-btn"),
    forwardBtn: $("forward-btn"),
    reloadBtn: $("reload-btn"),
    omniboxForm: $("omnibox-form"),
    urlInput: $("url-input"),
    bookmarkBtn: $("bookmark-btn"),
    newTabPage: $("new-tab-page"),
    ntpSearchForm: $("ntp-search-form"),
    ntpSearchInput: $("ntp-search-input"),
    webFrame: $("web-frame"),
    shieldBtn: $("shield-btn"),
    shieldDot: $("shield-dot"),
    blockedCount: $("blocked-count"),
    panelBlockedCount: $("panel-blocked-count"),
    ntpBlockedStat: $("ntp-blocked-stat"),
    ntpRulesStat: $("ntp-rules-stat"),
    adblockToggle: $("adblock-toggle"),
    simulateBlockBtn: $("simulate-block-btn"),
    downloadBtn: $("download-btn"),
    mediaDot: $("media-dot"),
    videoUrlInput: $("video-url-input"),
    videoQuality: $("video-quality"),
    startDownloadBtn: $("start-download-btn"),
    mediaDetectedHint: $("media-detected-hint"),
    downloadsList: $("downloads-list"),
    vpnBtn: $("vpn-btn"),
    vpnDot: $("vpn-dot"),
    vpnLabel: $("vpn-label"),
    ntpVpnStat: $("ntp-vpn-stat"),
    vpnStatusText: $("vpn-status-text"),
    vpnToggleBtn: $("vpn-toggle-btn"),
    vpnProfileSelect: $("vpn-profile-select"),
    vpnProfileName: $("vpn-profile-name"),
    vpnConfigInput: $("vpn-config-input"),
    vpnImportBtn: $("vpn-import-btn"),
    vpnFeedback: $("vpn-feedback"),
    statusMsg: $("status-msg"),
    runtimeMode: $("runtime-mode"),
  };

  els.runtimeMode.textContent = isTauri ? "Tauri + Rust Core" : "Preview Mode (No Tauri)";

  function setStatus(msg) {
    els.statusMsg.textContent = msg;
  }

  function currentTab() {
    return tabs.find((t) => t.id === activeTabId) || null;
  }

  function createTab(url = "about:blank") {
    const tab = {
      id: tabSeq++,
      title: "New Tab",
      url,
      history: [url],
      index: 0,
    };
    tabs.push(tab);
    activeTabId = tab.id;
    renderTabs();
    syncViewport();
    return tab;
  }

  function closeTab(id) {
    const idx = tabs.findIndex((t) => t.id === id);
    if (idx === -1) return;
    tabs.splice(idx, 1);
    if (tabs.length === 0) {
      createTab("about:blank");
      return;
    }
    if (activeTabId === id) {
      activeTabId = tabs[Math.max(0, idx - 1)].id;
    }
    renderTabs();
    syncViewport();
  }

  function renderTabs() {
    els.tabs.innerHTML = "";
    for (const tab of tabs) {
      const btn = document.createElement("div");
      btn.className = "tab" + (tab.id === activeTabId ? " active" : "");
      btn.setAttribute("role", "tab");
      btn.setAttribute("aria-selected", tab.id === activeTabId ? "true" : "false");
      btn.innerHTML = `<span class="tab-title"></span><button class="tab-close" title="Close tab" aria-label="Close tab">✕</button>`;
      btn.querySelector(".tab-title").textContent = tab.title;
      btn.addEventListener("click", (e) => {
        if (e.target.classList.contains("tab-close")) {
          closeTab(tab.id);
          return;
        }
        activeTabId = tab.id;
        renderTabs();
        syncViewport();
      });
      els.tabs.appendChild(btn);
    }
  }

  async function navigate(rawInput) {
    const tab = currentTab();
    if (!tab) return;
    const resolved = await call("resolve_url", { input: rawInput });
    tab.url = resolved;
    tab.title = resolved === "about:blank" ? "New Tab" : resolved.replace(/^https?:\/\//, "").split("/")[0];
    tab.history = tab.history.slice(0, tab.index + 1);
    tab.history.push(resolved);
    tab.index = tab.history.length - 1;

    renderTabs();
    syncViewport();
    setStatus(`Loaded ${tab.title}`);

    if (resolved !== "about:blank") {
      const media = await call("detect_media", { url: resolved });
      if (media) {
        els.mediaDot.classList.remove("hidden");
        els.videoUrlInput.value = media.url;
        els.mediaDetectedHint.textContent = `Detected: ${media.label}`;
      } else {
        els.mediaDot.classList.add("hidden");
      }
    }
  }

  function syncViewport() {
    const tab = currentTab();
    if (!tab) return;
    if (tab.url === "about:blank") {
      els.urlInput.value = "";
      els.newTabPage.classList.remove("hidden");
      els.webFrame.classList.add("hidden");
      els.webFrame.src = "about:blank";
    } else {
      els.urlInput.value = tab.url;
      els.newTabPage.classList.add("hidden");
      els.webFrame.classList.remove("hidden");
      els.webFrame.src = tab.url;
    }
    els.bookmarkBtn.textContent = local.bookmarks.has(tab.url) ? "★" : "☆";
  }

  function togglePanel(id) {
    const panelIds = ["shield-panel", "download-panel", "vpn-panel"];
    for (const pid of panelIds) {
      const el = $(pid);
      if (pid === id) el.classList.toggle("hidden");
      else el.classList.add("hidden");
    }
  }

  async function refreshAdBlockUI() {
    const stats = await call("get_adblock_stats");
    if (!stats) return;
    els.adblockToggle.checked = stats.enabled;
    els.shieldDot.className = "dot " + (stats.enabled ? "green" : "gray");
    els.blockedCount.textContent = stats.total_blocked;
    els.panelBlockedCount.textContent = stats.total_blocked;
    els.ntpBlockedStat.textContent = stats.total_blocked;
    els.ntpRulesStat.textContent = stats.rule_count;
  }

  function renderDownloads(list) {
    if (!list || list.length === 0) {
      els.downloadsList.innerHTML = `<div class="empty-msg">No downloads yet.</div>`;
      return;
    }
    els.downloadsList.innerHTML = "";
    for (const job of list) {
      const item = document.createElement("div");
      item.className = "download-item";
      const statusText = typeof job.status === "string" ? job.status : JSON.stringify(job.status);
      item.innerHTML = `<div class="url"></div><div class="meta"></div>`;
      item.querySelector(".url").textContent = job.url;
      item.querySelector(".meta").textContent = `${job.quality} • ${statusText}`;
      els.downloadsList.appendChild(item);
    }
  }

  function renderVpnStatus(status) {
    if (!status) return;
    const isConnected = status.state && typeof status.state === "object" && "Connected" in status.state;
    els.vpnDot.className = "dot " + (isConnected ? "green" : "gray");
    els.vpnLabel.textContent = isConnected ? "VPN On" : "VPN";
    els.ntpVpnStat.textContent = isConnected ? "On" : "Off";
    els.vpnStatusText.textContent = isConnected
      ? `Connected: ${status.active_profile || ""}`
      : "Disconnected";
    els.vpnToggleBtn.textContent = isConnected ? "Disconnect" : "Connect";

    els.vpnProfileSelect.innerHTML = "";
    if (!status.profiles || status.profiles.length === 0) {
      const opt = document.createElement("option");
      opt.value = "";
      opt.textContent = "No profiles imported";
      els.vpnProfileSelect.appendChild(opt);
    } else {
      for (const name of status.profiles) {
        const opt = document.createElement("option");
        opt.value = name;
        opt.textContent = name;
        if (name === status.active_profile) opt.selected = true;
        els.vpnProfileSelect.appendChild(opt);
      }
    }
  }

  // Event wiring
  els.newTabBtn.addEventListener("click", () => createTab("about:blank"));
  els.backBtn.addEventListener("click", () => {
    const t = currentTab();
    if (t && t.index > 0) {
      t.index -= 1;
      t.url = t.history[t.index];
      syncViewport();
    }
  });
  els.forwardBtn.addEventListener("click", () => {
    const t = currentTab();
    if (t && t.index < t.history.length - 1) {
      t.index += 1;
      t.url = t.history[t.index];
      syncViewport();
    }
  });
  els.reloadBtn.addEventListener("click", () => syncViewport());

  els.omniboxForm.addEventListener("submit", (e) => {
    e.preventDefault();
    navigate(els.urlInput.value);
  });
  els.ntpSearchForm.addEventListener("submit", (e) => {
    e.preventDefault();
    navigate(els.ntpSearchInput.value);
  });
  document.querySelectorAll(".shortcut").forEach((btn) => {
    btn.addEventListener("click", () => navigate(btn.dataset.url));
  });

  els.bookmarkBtn.addEventListener("click", async () => {
    const t = currentTab();
    if (!t || t.url === "about:blank") return;
    await call("add_bookmark", { title: t.title, url: t.url });
    local.bookmarks.add(t.url);
    els.bookmarkBtn.textContent = "★";
    setStatus(`Bookmarked ${t.title}`);
  });

  els.shieldBtn.addEventListener("click", () => togglePanel("shield-panel"));
  els.downloadBtn.addEventListener("click", () => togglePanel("download-panel"));
  els.vpnBtn.addEventListener("click", () => togglePanel("vpn-panel"));
  document.querySelectorAll("[data-close]").forEach((btn) => {
    btn.addEventListener("click", () => $(btn.dataset.close).classList.add("hidden"));
  });

  els.adblockToggle.addEventListener("change", async (e) => {
    await call("toggle_adblock", { enabled: e.target.checked });
    await refreshAdBlockUI();
    setStatus(e.target.checked ? "Ad blocker enabled" : "Ad blocker paused");
  });

  els.simulateBlockBtn.addEventListener("click", async () => {
    const blocked = await call("check_adblock", { url: "https://stats.doubleclick.net/r/collect" });
    await refreshAdBlockUI();
    setStatus(blocked ? "Blocked stats.doubleclick.net" : "Allowed (shield is paused)");
  });

  els.startDownloadBtn.addEventListener("click", async () => {
    const url = els.videoUrlInput.value.trim();
    if (!url) return;
    const quality = els.videoQuality.value;
    try {
      await call("start_video_download", { url, quality });
      const list = await call("list_downloads");
      renderDownloads(list);
      setStatus(`Queued video download (${quality})`);
    } catch (err) {
      setStatus(`Download error: ${err}`);
    }
  });

  els.vpnImportBtn.addEventListener("click", async () => {
    const name = els.vpnProfileName.value.trim() || "Custom WireGuard";
    const config = els.vpnConfigInput.value.trim();
    try {
      const status = await call("import_vpn_profile", { name, config });
      renderVpnStatus(status);
      els.vpnFeedback.textContent = `Imported "${name}"`;
      setStatus(`VPN profile imported: ${name}`);
    } catch (err) {
      els.vpnFeedback.textContent = String(err);
    }
  });

  els.vpnToggleBtn.addEventListener("click", async () => {
    const status = await call("get_vpn_status");
    const isConnected = status.state && typeof status.state === "object" && "Connected" in status.state;
    if (isConnected) {
      renderVpnStatus(await call("disconnect_vpn"));
      setStatus("VPN disconnected");
    } else {
      const name = els.vpnProfileSelect.value;
      if (!name) {
        els.vpnFeedback.textContent = "Import a WireGuard .conf profile first.";
        return;
      }
      renderVpnStatus(await call("connect_vpn", { name }));
      setStatus(`VPN connected: ${name}`);
    }
  });

  // Keyboard shortcuts
  window.addEventListener("keydown", (e) => {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "t") {
      e.preventDefault();
      createTab("about:blank");
    } else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "l") {
      e.preventDefault();
      els.urlInput.focus();
      els.urlInput.select();
    } else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "w") {
      e.preventDefault();
      if (activeTabId != null) closeTab(activeTabId);
    }
  });

  // Boot
  createTab("about:blank");
  refreshAdBlockUI();
  call("get_vpn_status").then(renderVpnStatus);
})();
