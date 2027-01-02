(() => {
  const tauriInvoke = window.__TAURI__?.core?.invoke;
  const isTauri = typeof tauriInvoke === "function";

  // Local fallback so UI works smoothly inside any browser preview without Tauri.
  const local = {
    adblockEnabled: true,
    blockCookies: true,
    downloads: [],
    bookmarks: [
      { title: "Google", url: "https://www.google.com" },
      { title: "Hacker News", url: "https://news.ycombinator.com" },
      { title: "GitHub", url: "https://github.com" },
    ],
    history: [],
  };

  // The app tells which one to use, see core/src/partners.rs.
  let searchEngine = { name: "Google", url: "https://www.google.com/search?q=" };

  async function call(cmd, args = {}) {
    if (isTauri) return tauriInvoke(cmd, args);
    switch (cmd) {
      case "resolve_url": {
        const raw = (args.input || "").trim();
        if (!raw) return "about:blank";
        if (/^https?:\/\//.test(raw) || raw.startsWith("about:")) return raw;
        if (!raw.includes(" ") && raw.includes(".")) return `https://${raw}`;
        return `${searchEngine.url}${encodeURIComponent(raw).replace(/%20/g, "+")}`;
      }
      case "toggle_adblock":
        local.adblockEnabled = args.enabled;
        return;
      case "toggle_cookie_blocker":
        local.blockCookies = args.enabled;
        return;
      case "get_adblock_stats":
        return { enabled: local.adblockEnabled, block_cookies: local.blockCookies, total_blocked: 0, rule_count: 0 };
      case "detect_media": {
        const u = (args.url || "").toLowerCase();
        if (/\.(mp4|webm|m3u8|mpd|mp3|m4a)(\?|#|$)/.test(u)) return { url: args.url, label: "Direct Media" };
        if (/youtube\.com\/watch|youtu\.be\/|vimeo\.com\/|tiktok\.com\//.test(u)) return { url: args.url, label: "Page Video (yt-dlp)" };
        return null;
      }
      case "download_video":
      case "choose_download_folder":
        throw new Error("Downloads only work in the LeanBrowser app, not in this preview.");
      case "list_downloads":
        return local.downloads;
      case "get_vpn_status":
        return { state: "Disconnected", active_profile: null, profiles: [], logins: {}, servers: [] };
      case "import_vpn_profile":
      case "remove_vpn_profile":
      case "set_vpn_login":
      case "connect_vpn":
      case "disconnect_vpn":
        throw new Error("The VPN only works in the LeanBrowser app, not in this preview.");
      case "get_ads":
        return []; // The strip is off, see src-tauri/src/ads.rs.
      case "get_partners":
        return (await fetch("partners.json")).json();
      case "get_search_engine":
        return searchEngine;
      case "add_bookmark": {
        if (!local.bookmarks.some((b) => b.url === args.url)) {
          local.bookmarks.push({ title: args.title, url: args.url });
        }
        return local.bookmarks;
      }
      case "list_bookmarks":
        return local.bookmarks;
      case "import_bookmarks": {
        const found = args.found.filter((b) => !local.bookmarks.some((old) => old.url === b.url));
        local.bookmarks.push(...found);
        return found.length;
      }
      case "import_from_browsers":
      case "export_bookmarks":
        throw new Error("This only works in the LeanBrowser app, not in this preview.");
      case "remove_bookmark":
        local.bookmarks = local.bookmarks.filter((b) => b.url !== args.url);
        return local.bookmarks;
      case "clear_browsing_data":
      case "clear_history":
        local.history = [];
        return null;
      case "suggest": {
        const words = args.input.toLowerCase().split(/\s+/).filter(Boolean);
        const pages = new Map([...local.bookmarks, ...local.history].map((p) => [p.url, p]));
        return [...pages.values()]
          .filter((p) => words.every((w) => `${p.title} ${p.url}`.toLowerCase().includes(w)))
          .slice(0, 6);
      }
      case "record_history":
        if (args.url && !args.url.startsWith("about:")) {
          local.history.unshift({ title: args.title, url: args.url, time: new Date().toLocaleTimeString() });
          local.history = local.history.slice(0, 100);
        }
        return null;
      case "list_history":
        return local.history;
      default:
        return null;
    }
  }

  // Opera-inspired Workspaces (each keeps its own tab list)
  const workspaceLabels = { personal: "Personal", work: "Work", media: "Media", private: "Private" };
  const workspaces = {
    personal: { tabs: [], activeTabId: null },
    work: { tabs: [], activeTabId: null },
    media: { tabs: [], activeTabId: null },
    // Nothing of these tabs is kept: no history, no cookies, and they do not come back.
    private: { tabs: [], activeTabId: null },
  };
  let activeWorkspace = "personal";
  /** The workspace to go back to from the private one. */
  let usualWorkspace = "personal";
  let tabSeq = 1;
  const isPhone = /Android|iPhone|iPad/.test(navigator.userAgent) || (navigator.maxTouchPoints > 1 && /Mac/.test(navigator.platform));
  let readerMode = false;
  /** What Reader Mode shows, or null if the page has no article. */
  let article = null;

  const $ = (id) => document.getElementById(id);
  const els = {
    sidebar: $("sidebar"),
    sidebarToggle: $("sidebar-toggle"),
    wsChip: $("ws-chip"),
    tabs: $("tabs-container"),
    newTabBtn: $("new-tab-btn"),
    cmdPaletteBtn: $("cmd-palette-btn"),
    backBtn: $("back-btn"),
    forwardBtn: $("forward-btn"),
    reloadBtn: $("reload-btn"),
    navBar: $("nav-bar"),
    navGrip: $("nav-grip"),
    omniboxForm: $("omnibox-form"),
    urlInput: $("url-input"),
    omniVpnChip: $("omni-vpn-chip"),
    vpnDot: $("vpn-dot"),
    vpnLabel: $("vpn-label"),
    readerBtn: $("reader-btn"),
    readerView: $("reader-view"),
    readerTitle: $("reader-title"),
    readerMeta: $("reader-meta"),
    readerText: $("reader-text"),
    readerCloseBtn: $("reader-close-btn"),
    bookmarkBtn: $("bookmark-btn"),
    bookmarksBar: $("bookmarks-bar"),
    bmItems: $("bm-items"),
    bmBarToggle: $("bm-bar-toggle"),
    newTabPage: $("new-tab-page"),
    ntpSearchForm: $("ntp-search-form"),
    ntpSearchInput: $("ntp-search-input"),
    webFrame: $("web-frame"),
    shieldBtn: $("shield-btn"),
    blockedCount: $("blocked-count"),
    panelBlockedCount: $("panel-blocked-count"),
    panelRules: $("panel-rules"),
    ntpBlockedStat: $("ntp-blocked-stat"),
    ntpRulesStat: $("ntp-rules-stat"),
    adblockToggle: $("adblock-toggle"),
    downloadBtn: $("download-btn"),
    mediaDot: $("media-dot"),
    sbMediaPip: $("sb-media-pip"),
    sbVpnPip: $("sb-vpn-pip"),
    videoUrlInput: $("video-url-input"),
    videoQuality: $("video-quality"),
    startDownloadBtn: $("start-download-btn"),
    downloadTabBtn: $("download-tab-btn"),
    downloadPercent: $("download-percent"),
    downloadFeedback: $("download-feedback"),
    downloadFolder: $("download-folder"),
    downloadFolderBtn: $("download-folder-btn"),
    downloadsList: $("downloads-list"),
    ntpVpnStat: $("ntp-vpn-stat"),
    vpnHero: $("vpn-hero"),
    vpnStatusText: $("vpn-status-text"),
    vpnSubText: $("vpn-sub-text"),
    vpnToggleBtn: $("vpn-toggle-btn"),
    vpnProfileSelect: $("vpn-profile-select"),
    vpnProfileName: $("vpn-profile-name"),
    vpnConfigInput: $("vpn-config-input"),
    vpnImportBtn: $("vpn-import-btn"),
    viewError: $("view-error"),
    viewErrorText: $("view-error-text"),
    suggestions: $("suggestions"),
    findBar: $("find-bar"),
    findInput: $("find-input"),
    findResult: $("find-result"),
    security: $("security-indicator"),
    vpnFeedback: $("vpn-feedback"),
    vpnAnotherBtn: $("vpn-another-btn"),
    vpnRemoveBtn: $("vpn-remove-btn"),
    vpnFreeNote: $("vpn-free-note"),
    vpnFile: $("vpn-file"),
    vpnLogin: $("vpn-login"),
    vpnUsername: $("vpn-username"),
    vpnPassword: $("vpn-password"),
    bookmarksPanelList: $("bookmarks-panel-list"),
    historyPanelList: $("history-panel-list"),
    settingsBmToggle: $("settings-bm-toggle"),
    settingsThemeToggle: $("settings-theme-toggle"),
    paletteBackdrop: $("palette-backdrop"),
    paletteInput: $("palette-input"),
    paletteList: $("palette-list"),
    statusMsg: $("status-msg"),
    runtimeMode: $("runtime-mode"),
  };

  els.runtimeMode.textContent = isTauri ? "Tauri + Rust Core" : "Preview Mode";

  function setStatus(msg) {
    els.statusMsg.textContent = msg;
  }

  function ws() {
    return workspaces[activeWorkspace];
  }

  function currentTab() {
    const w = ws();
    return w.tabs.find((t) => t.id === w.activeTabId) || null;
  }

  /** Closed tabs, for "Reopen closed tab". */
  const closedTabs = [];

  function makeTab(url, opener = null, title = titleOf(url)) {
    return {
      id: tabSeq++,
      title,
      url,
      history: [url],
      index: 0,
      opener,
      loading: false,
      /** Set when `url` should open even if the tab has a page. */
      load: false,
      zoom: 1,
      /** The page to go back to from the start page, after Home. */
      left: null,
    };
  }

  /** `opener` is the tab that a new one belongs to: it comes next to it, and closing returns there. */
  function createTab(url = "about:blank", opener = null) {
    const tab = makeTab(url, opener);
    const w = ws();
    const after = opener ? w.tabs.indexOf(opener) + 1 : 0;
    w.tabs.splice(after || w.tabs.length, 0, tab);
    w.activeTabId = tab.id;
    readerMode = false;
    renderTabs();
    syncViewport();
    return tab;
  }

  let saveTimer = 0;
  /** Remembers the open tabs, also for after a crash. */
  function saveTabs() {
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      const spaces = {};
      for (const [name, { tabs, activeTabId }] of Object.entries(workspaces)) {
        if (name === "private") continue;
        const kept = tabs.filter((t) => /^https?:/.test(t.url));
        spaces[name] = {
          tabs: kept.map(({ url, title }) => ({ url, title })),
          active: kept.findIndex((t) => t.id === activeTabId),
        };
      }
      localStorage.setItem("tabs", JSON.stringify({ activeWorkspace: usualWorkspace, spaces }));
    }, 300);
  }

  /** Brings back the tabs of the last time. Each one loads once it is chosen. */
  function restoreTabs() {
    let saved = null;
    try {
      saved = JSON.parse(localStorage.getItem("tabs"));
    } catch {}
    for (const [name, { tabs, active }] of Object.entries(saved?.spaces || {})) {
      const w = workspaces[name];
      if (!w) continue;
      w.tabs = tabs.map(({ url, title }) => makeTab(url, null, title));
      w.activeTabId = w.tabs[Math.max(active, 0)]?.id ?? null;
    }
    // If the app ended right after it opened, the page in front may be why. So it waits this time.
    const endedEarly = localStorage.getItem("opening");
    localStorage.setItem("opening", "1");
    setTimeout(() => localStorage.removeItem("opening"), 10000);
    const status = els.statusMsg.textContent;
    switchWorkspace(workspaces[saved?.activeWorkspace] ? saved.activeWorkspace : activeWorkspace);
    if (endedEarly && currentTab().url !== "about:blank") createTab("about:blank");
    setStatus(status);
  }

  /** A new tab that is ready for typing. */
  function openNewTab() {
    togglePanel(null);
    createTab("about:blank");
    focusAddress();
  }

  const isPrivate = (tab) => workspaces.private.tabs.includes(tab);

  function openPrivateTab() {
    togglePanel(null);
    const none = !workspaces.private.tabs.length;
    if (activeWorkspace !== "private") switchWorkspace("private");
    if (!none) createTab("about:blank");
    focusAddress();
  }

  /** Goes back to the usual tabs, after which nothing is left of the private ones. */
  function endPrivate() {
    for (const { id } of workspaces.private.tabs.splice(0)) {
      if (isTauri) page("close_tab", { tab: id }).catch(() => {});
    }
    if (isPhone && isTauri) page("end_private").catch(() => {});
    if (activeWorkspace === "private") switchWorkspace(usualWorkspace);
    setStatus("Private tabs closed");
  }

  function selectTab(id) {
    const w = ws();
    if (w.activeTabId === id) return;
    w.activeTabId = id;
    readerMode = false;
    renderTabs();
    syncViewport();
  }

  /** Goes to the tab `by` places to the right, and around at the end. */
  function stepTab(by) {
    const { tabs, activeTabId } = ws();
    const at = tabs.findIndex((t) => t.id === activeTabId);
    selectTab(tabs[(at + by + tabs.length) % tabs.length].id);
  }

  function closeTab(id) {
    const w = ws();
    const idx = w.tabs.findIndex((t) => t.id === id);
    if (idx === -1) return;
    if (w === workspaces.private && w.tabs.length === 1) return endPrivate();
    const [tab] = w.tabs.splice(idx, 1);
    if (tab.url !== "about:blank" && w !== workspaces.private) closedTabs.push(tab.url);
    if (isTauri) page("close_tab", { tab: id }).catch(() => {});
    if (w.tabs.length === 0) {
      createTab("about:blank");
      return;
    }
    if (w.activeTabId === id) {
      w.activeTabId = (w.tabs.includes(tab.opener) ? tab.opener : w.tabs[Math.min(idx, w.tabs.length - 1)]).id;
      readerMode = false;
      renderTabs();
      syncViewport();
      return;
    }
    renderTabs();
  }

  function reopenTab() {
    const url = closedTabs.pop();
    if (url) createTab(url);
  }

  function switchWorkspace(name) {
    if (!workspaces[name]) return;
    activeWorkspace = name;
    if (name !== "private") usualWorkspace = name;
    document.documentElement.toggleAttribute("data-private", name === "private");
    els.wsChip.textContent = workspaceLabels[name];
    document.querySelectorAll(".ws-btn").forEach((b) => {
      b.classList.toggle("active", b.dataset.workspace === name);
      b.setAttribute("aria-pressed", String(b.dataset.workspace === name));
    });
    if (ws().tabs.length === 0) {
      createTab("about:blank");
    } else {
      readerMode = false;
      renderTabs();
      syncViewport();
    }
    setStatus(`Switched to ${workspaceLabels[name]} workspace`);
  }

  function renderTabs() {
    const w = ws();
    // The tabs are made anew, so the keyboard would lose its place.
    const focused = els.tabs.contains(document.activeElement) ? document.activeElement : null;
    const focusedTab = focused?.closest(".tab").dataset.tab;
    els.tabs.innerHTML = "";
    for (const tab of w.tabs) {
      const el = document.createElement("div");
      el.className = "tab" + (tab.id === w.activeTabId ? " active" : "") + (tab.loading ? " loading" : "");
      el.title = tab.title;
      el.dataset.tab = tab.id;
      el.setAttribute("role", "listitem");
      el.innerHTML = `<button class="tab-main"><span class="tab-dot"></span><span class="tab-title"></span></button><button class="tab-close" title="Close tab">✕</button>`;
      if (tab.id === w.activeTabId) el.firstChild.setAttribute("aria-current", "true");
      el.lastChild.setAttribute("aria-label", `Close ${tab.title}`);
      el.querySelector(".tab-title").textContent = tab.title;
      el.addEventListener("click", (e) => {
        if (e.target.classList.contains("tab-close")) {
          closeTab(tab.id);
          return;
        }
        selectTab(tab.id);
      });
      el.addEventListener("auxclick", (e) => e.button === 1 && closeTab(tab.id));
      els.tabs.appendChild(el);
      if (String(tab.id) === focusedTab) el.querySelector(`.${focused.className}`).focus();
      if (tab.id === w.activeTabId) el.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
    els.reloadBtn.classList.toggle("loading", !!currentTab()?.loading);
    els.reloadBtn.title = currentTab()?.loading ? "Stop" : "Reload";
    saveTabs();
  }

  function titleOf(url) {
    return url === "about:blank" ? "New Tab" : url.replace(/^https?:\/\//, "").split("/")[0];
  }

  async function navigate(rawInput) {
    const tab = currentTab();
    if (!tab) return;
    const resolved = await call("resolve_url", { input: rawInput });
    tab.url = resolved;
    tab.title = titleOf(resolved);
    tab.history = tab.history.slice(0, tab.index + 1);
    tab.history.push(resolved);
    tab.index = tab.history.length - 1;
    tab.load = true;
    tab.left = null;
    readerMode = false;

    // The app records pages once they are open, with their own title.
    if (!isTauri && !isPrivate(tab)) await call("record_history", { title: tab.title, url: resolved });
    renderTabs();
    syncViewport();
    setStatus(`Opened ${tab.title}`);
  }

  /** Marks the download button on pages that are known to have a video. */
  async function updateMediaDot() {
    const url = currentTab()?.url;
    const media = url && url !== "about:blank" && (await call("detect_media", { url }));
    if (url !== currentTab()?.url) return;
    els.mediaDot.classList.toggle("hidden", !media);
    els.sbMediaPip.classList.toggle("hidden", !media);
  }

  /** Set when a page should load once the panel that covers it closes. */
  let loadPending = false;

  function showViewError(text) {
    els.viewErrorText.textContent = text;
    els.viewError.classList.toggle("hidden", !text);
  }

  /** Commands for the page area run one after the other, so that the last tab chosen is the one showing. */
  let pageQueue = Promise.resolve();
  function page(command, args) {
    const done = pageQueue.then(() => call(command, args));
    pageQueue = done.catch(() => {});
    return done;
  }

  /** Counts the pages that the UI has opened. */
  let opened = 0;
  /** The address of the page before, which the page view may report until the next one starts. */
  let addressBefore = null;
  /** Set until the page view has been told to open the page of the tab. */
  let opening = false;

  function recordVisit(tab) {
    if (/^https?:/.test(tab.url) && !isPrivate(tab)) call("record_history", { title: tab.title, url: tab.url });
  }

  /** Keeps the tab and the address bar on the page that links in the page have led to. */
  async function followPage() {
    const tab = currentTab();
    if (document.hidden || opening || !tab || tab.url === "about:blank" || readerMode || loadPending) return;
    const during = opened;
    const url = await call("native_url");
    if (during !== opened || tab !== currentTab() || !/^https?:/.test(url || "") || url === addressBefore) return;
    addressBefore = null;
    if (url !== tab.url) {
      const sameSite = titleOf(url) === titleOf(tab.url);
      tab.url = url;
      // The title of the new page follows. Until then, a page of the same site keeps the old one.
      if (!sameSite) tab.title = titleOf(url);
      if (document.activeElement !== els.urlInput) els.urlInput.value = url;
      showAddressState(tab);
      renderTabs();
      updateMediaDot();
    }
    if (tab.recorded !== url) {
      tab.recorded = url;
      recordVisit(tab);
    }
  }

  function findTab(id) {
    return Object.values(workspaces).flatMap((w) => w.tabs).find((t) => t.id === id);
  }

  /** How long a page may take to answer before the tab says so. */
  const ANSWER_MS = 12000;

  function setLoading(tab, loading) {
    clearTimeout(tab.timer);
    if (loading) {
      tab.timer = setTimeout(() => {
        tab.silent = true;
        if (tab === currentTab()) showSilence(tab);
      }, ANSWER_MS);
    }
    tab.silent = false;
    if (tab.loading === loading) return;
    tab.loading = loading;
    renderTabs();
  }

  /** The Mac's page view stays blank when a site cannot be reached, and tells nobody. */
  function showSilence(tab) {
    showViewError(
      `${titleOf(tab.url)} isn't answering. Check your internet connection${
        vpnStatus.active_profile ? ", or turn off the VPN or choose another server" : ""
      }.`
    );
    syncNativeOverlay();
  }

  /** What the page view reports about a tab, which may be behind others. */
  function onPageEvent({ tab: id, kind, value }) {
    const tab = findTab(id);
    if (!tab) return;
    const wasSilent = tab.silent;
    if (kind === "started") {
      // The page has answered, so from here on it shows what it has.
      setLoading(tab, true);
      clearTimeout(tab.timer);
      if (wasSilent && tab === currentTab()) {
        showViewError("");
        syncNativeOverlay();
      }
      if (tab.zoom !== 1 && tab === currentTab()) call("native_zoom", { scale: tab.zoom }).catch(() => {});
    } else if (kind === "finished") {
      setLoading(tab, false);
      if (tab === currentTab()) {
        refreshAdBlockUI();
        updateKey();
        // Many ads load a little after the page.
        setTimeout(refreshAdBlockUI, 6000);
      }
    } else if (kind === "title") {
      if (!value || tab.url === "about:blank") return;
      tab.title = value;
      renderTabs();
      if (tab.recorded === tab.url) recordVisit(tab);
    } else if (kind === "open") {
      if (tab !== currentTab()) return;
      togglePanel(null);
      createTab(value, tab);
    } else if (kind === "file-started") {
      setLoading(tab, false);
      setStatus(`Saving ${value} to your Downloads folder…`);
      tab.file = value;
    } else if (kind === "file-saved") {
      setStatus(`Saved ${tab.file || "the file"} to your Downloads folder`);
    } else if (kind === "file-failed") {
      setStatus(`Could not save ${tab.file || "the file"}`);
    }
  }

  const isBookmarked = (tab) => bookmarks.some((b) => b.url === tab.url);

  /** Shows whether the page is a bookmark, and whether others can read along. */
  function showAddressState(tab) {
    els.bookmarkBtn.textContent = isBookmarked(tab) ? "★" : "☆";
    els.bookmarkBtn.title = isBookmarked(tab) ? "Remove bookmark" : "Bookmark";
    els.security.classList.toggle("hidden", !/^https?:/.test(tab.url));
    $("key-btn")?.classList.toggle("hidden", !/^https?:/.test(tab.url));
    els.security.classList.toggle("insecure", tab.url.startsWith("http:"));
    els.security.title = tab.url.startsWith("http:") ? "Not encrypted" : "Encrypted connection";
  }

  function syncViewport() {
    const tab = currentTab();
    if (!tab) return;
    loadPending = false;
    showViewError("");
    updateMediaDot();
    updateKey();
    closeSuggestions();
    closeFind();

    els.readerBtn.classList.toggle("active", readerMode);
    if (readerMode) {
      els.newTabPage.classList.add("hidden");
      els.webFrame.classList.add("hidden");
      els.readerView.classList.remove("hidden");
      renderArticle(tab);
      if (isTauri) page("hide_native_webview").catch(() => {});
      return;
    }

    els.readerView.classList.add("hidden");
    if (tab.url === "about:blank") {
      els.urlInput.value = "";
      els.newTabPage.classList.remove("hidden");
      els.webFrame.classList.add("hidden");
      els.webFrame.src = "about:blank";
      if (isTauri) page("hide_native_webview").catch(() => {});
    } else {
      els.urlInput.value = tab.url;
      els.newTabPage.classList.add("hidden");
      if (isTauri) {
        els.webFrame.classList.add("hidden");
        els.webFrame.src = "about:blank";
        if (hasOverlayOpen()) {
          loadPending = true;
          page("hide_native_webview").catch(() => {});
        } else {
          const during = ++opened;
          const load = tab.load;
          tab.load = false;
          opening = true;
          if (load || !tab.started) setLoading(tab, !isPhone);
          tab.started = true;
          page("show_tab", { tab: tab.id, url: tab.url, load, private: isPrivate(tab), area: getViewportRect() }).then((before) => {
            if (tab.silent) showSilence(tab);
            if (during !== opened) return;
            addressBefore = before;
            opening = false;
          }).catch((err) => {
            if (during !== opened) return;
            setLoading(tab, false);
            tab.load = true;
            showViewError(String(err));
            // The page before this one would cover the message.
            syncNativeOverlay();
            setStatus(`Navigation error: ${err}`);
          });
        }
      } else {
        els.webFrame.classList.remove("hidden");
        els.webFrame.src = tab.url;
      }
    }

    showAddressState(tab);
  }

  function getViewportRect() {
    const vp = $("viewport");
    if (!vp) return { x: 48, y: 108, width: 1200, height: 680 };
    const rect = vp.getBoundingClientRect();
    return {
      x: Math.round(rect.left),
      y: Math.round(rect.top),
      width: Math.max(100, Math.round(rect.width)),
      height: Math.max(100, Math.round(rect.height)),
    };
  }

  const PANEL_IDS = [
    "shield-panel",
    "download-panel",
    "vpn-panel",
    "bookmarks-panel",
    "passwords-panel",
    "history-panel",
    "settings-panel",
  ];

  function hasOverlayOpen() {
    const anyPanel = PANEL_IDS.some((pid) => $(pid)?.classList.contains("hidden") === false);
    const paletteOpen = !els.paletteBackdrop?.classList.contains("hidden");
    return anyPanel || paletteOpen;
  }

  let placing = false;

  /** Puts the page where its place in the window is now, or hides it if something else is there. */
  function syncNativeOverlay() {
    if (!isTauri) return;
    if (loadPending && !hasOverlayOpen() && !readerMode) {
      syncViewport();
      return;
    }
    // While the window changes size this runs many times, and only the last one counts.
    if (placing) return;
    placing = true;
    pageQueue = pageQueue.then(() => {
      placing = false;
      const tab = currentTab();
      const visible =
        !!tab && tab.url !== "about:blank" && !readerMode && !hasOverlayOpen() && !loadPending && !tab.silent &&
        els.viewError.classList.contains("hidden");
      return call("sync_native_webview_bounds", { area: getViewportRect(), visible });
    }).catch(() => {});
  }

  async function toggleReader() {
    const tab = currentTab();
    if (!readerMode) {
      if (!tab || tab.url === "about:blank") return setStatus("Open an article first");
      // Until the page is there, the page area still has the one before.
      article = opening || loadPending ? null : await call("read_page").catch(() => null);
      if (tab !== currentTab()) return;
    }
    readerMode = !readerMode;
    togglePanel(null);
    syncViewport();
  }

  function renderArticle(tab) {
    const parts = article?.parts || [];
    els.readerTitle.textContent = article?.title || tab.title;
    els.readerMeta.textContent = parts.length
      ? `${article.from} · ${Math.ceil(parts.reduce((n, p) => n + p.text.split(/\s+/).length, 0) / 230)} min read`
      : "There is no article on this page, or it is still loading. Close Reader Mode to see the page.";
    els.readerText.replaceChildren();
    for (const { kind, text } of parts) {
      let parent = els.readerText;
      if (kind === "li") {
        if (parent.lastChild?.tagName !== "UL") parent.append(document.createElement("ul"));
        parent = parent.lastChild;
      }
      const el = document.createElement(kind);
      el.textContent = text;
      parent.append(el);
    }
    els.readerView.scrollTop = 0;
  }

  function togglePanel(id, forceOpen = null) {
    for (const pid of PANEL_IDS) {
      const el = $(pid);
      if (!el) continue; // Phones have no passwords panel.
      if (pid === id) {
        if (forceOpen === true) el.classList.remove("hidden");
        else if (forceOpen === false) el.classList.add("hidden");
        else el.classList.toggle("hidden");
      } else {
        el.classList.add("hidden");
      }
    }
    syncNativeOverlay();
    // The server list may have been updated.
    if (id === "vpn-panel") refreshVpnStatus();
    if (id === "shield-panel") refreshAdBlockUI();
    if (id === "download-panel") showDownloadFolder();
    if (id === "passwords-panel" && !$(id).classList.contains("hidden")) renderPasswords().catch(() => {});
  }

  async function refreshAdBlockUI() {
    const stats = await call("get_adblock_stats");
    if (!stats) return;
    els.adblockToggle.checked = stats.enabled;
    $("cookie-toggle").checked = stats.block_cookies;
    els.shieldBtn.classList.toggle("paused", !stats.enabled);
    els.blockedCount.textContent = stats.total_blocked;
    els.panelBlockedCount.textContent = stats.total_blocked;
    els.ntpBlockedStat.textContent = stats.total_blocked;
    els.ntpRulesStat.textContent = stats.rule_count.toLocaleString();
    els.panelRules.textContent = stats.rule_count.toLocaleString();
  }

  let bookmarks = [];

  async function renderBookmarks() {
    const list = bookmarks = (await call("list_bookmarks")) || [];
    if (currentTab()) showAddressState(currentTab());
    // Not with `:has(:empty)` in the styles: WebKit does not notice when the first bookmark comes.
    els.bookmarksBar.classList.toggle("empty", !list.length);
    els.bmItems.innerHTML = "";
    els.bookmarksPanelList.innerHTML = "";
    if (!list.length) {
      els.bookmarksPanelList.innerHTML = `<div class="empty-msg">No bookmarks yet.</div>`;
      return;
    }
    for (const [i, bm] of list.entries()) {
      // An imported list can have thousands, and the bar has room for a few.
      if (i < 30) {
        const chip = document.createElement("button");
        chip.className = "bm-item";
        chip.textContent = bm.title;
        chip.title = bm.url;
        chip.addEventListener("click", () => navigate(bm.url));
        els.bmItems.appendChild(chip);
      }

      const row = document.createElement("button");
      row.className = "list-item";
      row.innerHTML = `<div class="url"></div><div class="meta"></div>`;
      row.querySelector(".url").textContent = bm.title;
      row.querySelector(".meta").textContent = bm.url;
      row.addEventListener("click", () => {
        navigate(bm.url);
        togglePanel(null);
      });
      els.bookmarksPanelList.appendChild(row);
    }
  }

  /** Runs an import or export of bookmarks, and says below the buttons how it went. */
  async function moveBookmarks(work) {
    const feedback = $("bm-feedback");
    try {
      feedback.textContent = await work();
      await renderBookmarks();
    } catch (err) {
      feedback.textContent = err.message || String(err);
    }
  }

  const imported = (count) =>
    count ? `Added ${count.toLocaleString()} bookmark${count === 1 ? "" : "s"}.` : "You already have all of these bookmarks.";

  const importFromBrowsers = () => moveBookmarks(async () => imported(await call("import_from_browsers")));

  /** Reads the file that every browser makes when it exports bookmarks. */
  async function importBookmarksFile(file) {
    const page = new DOMParser().parseFromString(await file.text(), "text/html");
    const found = [...page.querySelectorAll("a[href]")]
      .map((a) => ({ title: a.textContent.trim() || a.getAttribute("href"), url: a.getAttribute("href") }))
      .filter((b) => /^https?:\/\//i.test(b.url));
    if (!found.length) throw new Error("There are no bookmarks in this file. Choose the .html file that your other browser exported.");
    return imported(await call("import_bookmarks", { found }));
  }

  /** Says on the new tab page that there is a newer version, and installs it when asked to. */
  async function checkUpdate() {
    if (/iPhone|iPad/.test(navigator.userAgent)) return;
    const update = await call("check_update");
    if (!update || localStorage.getItem("skipped-version") === update.version) return;
    $("update-text").textContent = `LeanBrowser ${update.version} is out.`;
    $("update-note").classList.remove("hidden");
    $("update-btn").textContent = update.installs ? "Update" : "Download";
    $("update-btn").onclick = async () => {
      if (!update.installs) return navigate(update.url);
      $("update-btn").disabled = true;
      $("update-text").textContent = `Installing LeanBrowser ${update.version}. It opens again when it is ready.`;
      try {
        await call("install_update");
      } catch (err) {
        $("update-text").textContent = `The update did not work: ${err}`;
        $("update-btn").textContent = "Download";
        $("update-btn").onclick = () => navigate(update.url);
        $("update-btn").disabled = false;
      }
    };
    $("update-close-btn").onclick = () => {
      localStorage.setItem("skipped-version", update.version);
      $("update-note").classList.add("hidden");
    };
  }

  /** Offers to report an error that the app had. The person sees the report before anyone else does. */
  async function offerCrashReport() {
    const text = await call("take_crash");
    if (!text) return;
    const close = () => $("crash-note").classList.add("hidden");
    $("crash-note").classList.remove("hidden");
    $("crash-close-btn").onclick = close;
    $("crash-btn").onclick = () => {
      close();
      const report = new URLSearchParams({ title: "Problem in LeanBrowser", body: `\`\`\`\n${text}\n\`\`\`\n\nWhat I was doing: ` });
      navigate(`https://github.com/nicktrieu-ops/lean-browser/issues/new?${report}`);
    };
  }

  /** Opens the links that other apps sent, never in a private tab. */
  async function openLinks() {
    for (const url of (await call("take_links")) || []) {
      if (activeWorkspace === "private") switchWorkspace(usualWorkspace);
      togglePanel(null);
      if (currentTab().url !== "about:blank") createTab("about:blank");
      await navigate(url);
    }
  }

  async function makeDefaultBrowser() {
    const say = (text) => ($("default-browser-feedback").textContent = text);
    try {
      say(await call("make_default_browser"));
    } catch (err) {
      say(String(err));
    }
  }

  /** Lights the key on pages that ask for a password. */
  async function updateKey() {
    if (isPhone) return;
    const tab = currentTab();
    const page = await call("page_logins").catch(() => null);
    if (tab === currentTab()) $("key-btn").classList.toggle("active", !!page?.asks);
  }

  function passwordRow(login, text, remove) {
    const row = document.createElement("div");
    row.className = "list-item pw-row";
    row.innerHTML = `<span class="url"></span><button class="secondary-btn small"></button>`;
    row.querySelector(".url").textContent = text;
    const button = row.querySelector("button");
    button.textContent = remove ? "Delete" : "Fill in";
    button.setAttribute("aria-label", `${button.textContent} the password of ${login.user || "this site"} for ${login.site}`);
    button.addEventListener("click", async () => {
      button.disabled = true;
      try {
        await call(remove ? "remove_login" : "fill_login", { login });
        if (remove) renderPasswords(`Deleted the password for ${login.site}.`);
        else togglePanel(null);
      } catch (err) {
        $("pw-feedback").textContent = String(err);
        button.disabled = false;
      }
    });
    return row;
  }

  async function renderPasswords(message = "") {
    const [page, all] = await Promise.all([call("page_logins"), call("list_logins")]);
    $("pw-site").textContent = page ? page.site.replace(/^https:\/\//, "") : "No page is open";
    $("pw-page-list").replaceChildren(
      ...(page?.asks ? page.saved : []).map((user) => passwordRow({ site: page.site, user }, user || "No user name"))
    );
    const typed = page && page.typed !== null;
    $("pw-save-btn").classList.toggle("hidden", !typed);
    $("pw-save-btn").textContent = page?.typed ? `Save the password of ${page.typed}` : "Save this password";
    $("pw-save-btn").onclick = async () => {
      $("pw-save-btn").disabled = true;
      try {
        await call("save_login", { site: page.site });
        renderPasswords("Saved. You can sign in now.");
      } catch (err) {
        $("pw-feedback").textContent = String(err);
      }
      $("pw-save-btn").disabled = false;
    };
    $("pw-feedback").textContent = message ||
      (!typed && page ? "To save a password, type it in the page and press the key before you sign in." : "");
    $("pw-list").replaceChildren(
      ...all.map((login) => passwordRow(login, `${login.site.replace(/^https:\/\//, "")}  ${login.user}`, true))
    );
    if (!all.length) $("pw-list").innerHTML = `<div class="empty-msg">No saved passwords yet.</div>`;
  }

  async function renderHistory() {
    const list = (await call("list_history")) || local.history;
    els.historyPanelList.innerHTML = "";
    if (!list.length) {
      els.historyPanelList.innerHTML = `<div class="empty-msg">No history yet.</div>`;
      return;
    }
    for (const h of list) {
      const row = document.createElement("button");
      row.className = "list-item";
      row.innerHTML = `<div class="url"></div><div class="meta"></div>`;
      row.querySelector(".url").textContent = h.title || h.url;
      row.querySelector(".meta").textContent = h.url;
      row.addEventListener("click", () => {
        navigate(h.url);
        togglePanel(null);
      });
      els.historyPanelList.appendChild(row);
    }
  }

  const isActive = (job) => job.status === "Preparing" || job.status === "Downloading";
  let downloads = [];
  let downloadTimer = null;

  function downloadText(job) {
    const percent = `${Math.round(job.progress_percent)}%`;
    if (job.status.Failed) return job.status.Failed;
    return {
      Preparing: job.progress_percent
        ? `Getting the download tools, only the first time: ${percent}`
        : "Looking for the video…",
      Downloading: percent,
      Completed: "Saved. Click to show it.",
      Cancelled: "Cancelled",
    }[job.status];
  }

  function renderDownloads() {
    if (!downloads.length) {
      els.downloadsList.innerHTML = `<div class="empty-msg">No downloads yet.</div>`;
      return;
    }
    els.downloadsList.innerHTML = "";
    for (const job of [...downloads].reverse()) {
      const done = job.status === "Completed";
      const item = document.createElement(done ? "button" : "div");
      item.className = done ? "list-item" : "download-item";
      item.innerHTML = `<div class="url"></div><div class="meta"></div>`;
      item.querySelector(".url").textContent = job.title || job.url;
      item.querySelector(".meta").textContent = downloadText(job);
      if (done) {
        item.addEventListener("click", () =>
          call("show_download", { id: job.id }).catch((err) => setStatus(String(err)))
        );
      }
      if (isActive(job)) {
        const cancel = document.createElement("button");
        cancel.className = "secondary-btn";
        cancel.textContent = "Cancel";
        cancel.addEventListener("click", () => call("cancel_download", { id: job.id }).then(refreshDownloads));
        item.append(cancel);
      }
      els.downloadsList.appendChild(item);
    }
  }

  async function refreshDownloads() {
    clearTimeout(downloadTimer);
    const before = downloads;
    downloads = (await call("list_downloads")) || [];
    // Building the list again would take the focus and clicks from its buttons.
    if (JSON.stringify(before) !== JSON.stringify(downloads)) renderDownloads();

    const active = downloads.filter(isActive);
    const latest = active.at(-1);
    els.downloadPercent.classList.toggle("hidden", !latest);
    if (latest) {
      els.downloadPercent.textContent = latest.progress_percent ? `${Math.round(latest.progress_percent)}%` : "…";
      setStatus(`${latest.title || latest.url}: ${downloadText(latest)}`);
    }
    for (const job of downloads) {
      const wasActive = before.some((old) => old.id === job.id && isActive(old));
      if (!wasActive || isActive(job)) continue;
      if (job.status === "Completed") setStatus(`Saved ${job.title || job.url}`);
      else if (job.status === "Cancelled") setStatus("Download cancelled");
      else showDownloadProblem(job.status.Failed);
    }
    if (active.length) downloadTimer = setTimeout(refreshDownloads, 500);
  }

  function showDownloadProblem(text) {
    setStatus(text);
    togglePanel("download-panel", true);
    els.downloadFeedback.textContent = text;
  }

  let startingDownload = false;

  /** Saves the video at `url`, or the one in the current tab. */
  async function download(url = null) {
    const tab = currentTab();
    if (!url && (!tab || tab.url === "about:blank")) {
      showDownloadProblem("Open a page with a video first.");
      return;
    }
    // This tab's page has not loaded yet, so the page area still has the one before.
    if (!url && loadPending) url = tab.url;
    // The folder window may still be open.
    if (startingDownload) return;
    startingDownload = true;
    els.downloadFeedback.textContent = "";
    setStatus("Looking for the video…");
    try {
      const job = await call("download_video", { url, quality: els.videoQuality.value });
      if (job) await refreshDownloads();
      else setStatus("Nothing was downloaded, because no folder was chosen");
      if (job && url === els.videoUrlInput.value.trim()) els.videoUrlInput.value = "";
    } catch (err) {
      showDownloadProblem(err.message || String(err));
    } finally {
      startingDownload = false;
      showDownloadFolder();
    }
  }

  async function showDownloadFolder() {
    const folder = await call("get_download_folder");
    els.downloadFolder.textContent = folder || "You choose it at the first download";
    els.downloadFolder.title = folder || "";
    els.downloadFolderBtn.textContent = folder ? "Change" : "Choose";
  }

  let vpnStatus = { state: "Disconnected", active_profile: null, profiles: [], logins: {}, servers: [] };
  let vpnTimer = null;

  /** Turns the Rust `VpnState` into its name and what it carries. */
  function vpnState(status) {
    if (typeof status.state === "string") return [status.state, null];
    return Object.entries(status.state)[0];
  }

  const BEST_SERVER = "Best available server";

  function countryName(code) {
    try {
      return new Intl.DisplayNames("en", { type: "region" }).of(code);
    } catch {
      return code;
    }
  }

  /** "JP 1.2.3.4:443" becomes "Japan, 1.2.3.4". Imported files keep their name. */
  function vpnLabel(name) {
    const server = vpnStatus.servers.find((s) => s.name === name);
    return server && !vpnStatus.profiles.includes(name)
      ? `${countryName(server.country)}, ${name.slice(3).replace(/:\d+$/, "")}`
      : name;
  }

  function vpnOptions(status, chosen) {
    const option = (name, text = name) => new Option(text, name, false, name === chosen);
    const group = (label, options) => {
      const el = document.createElement("optgroup");
      el.label = label;
      el.append(...options);
      return el;
    };
    const countries = Map.groupBy
      ? Map.groupBy(status.servers, (s) => s.country)
      : status.servers.reduce((map, s) => map.set(s.country, [...(map.get(s.country) || []), s]), new Map());
    const groups = [...countries]
      .map(([code, servers]) => [countryName(code), servers])
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([name, servers]) =>
        group(name, servers.map((s) => option(s.name, `${vpnLabel(s.name)} (${Math.round(s.speed / 1e6)} Mbit/s)`)))
      );
    const own = status.profiles.map((name) => option(name));
    return [option(BEST_SERVER), ...(own.length ? [group("Your files", own)] : []), ...groups];
  }

  function renderVpnStatus(status) {
    if (!status) return;
    const [before] = vpnState(vpnStatus);
    const listed = (s) => JSON.stringify([s.profiles, s.servers]);
    const profilesChanged = listed(status) !== listed(vpnStatus);
    const activeChanged = status.active_profile !== vpnStatus.active_profile;
    vpnStatus = status;
    const [state, info] = vpnState(status);
    const detail = state === "Error" ? info.replace(/\.?$/, ".") : "";
    const isOn = !!status.active_profile;
    const isConnected = state === "Connected";
    const color = isConnected ? "green" : isOn || state === "Connecting" ? "amber" : "gray";
    const blocked = "Pages stay blocked until the VPN is back or you turn it off.";
    const isFree = !status.profiles.includes(status.active_profile || els.vpnProfileSelect.value);
    const searching = isFree ? "Looking for a server that works. This can take a minute." : "Waiting for the server to answer";
    const renew = isFree ? " Turning it off and connecting again gets the latest list of servers." : "";
    // With "Best available server", this says which one it turned out to be.
    const through = status.servers.find((s) => s.name.endsWith(` ${info?.endpoint}`))?.name || (isFree && info?.endpoint) || status.active_profile;
    const replaced = isOn && isFree && ![BEST_SERVER, through].includes(status.active_profile);
    const [title, text] = {
      Connected: [
        "Connected",
        `Pages in LeanBrowser go through ${vpnLabel(through)}${
          replaced ? `, because ${vpnLabel(status.active_profile)} isn't working` : ""
        }`,
      ],
      Connecting: ["Connecting…", isOn ? `${searching.replace(/\.?$/, ".")} ${blocked}` : searching],
      Reconnecting: [
        "Reconnecting…",
        `The server stopped answering. ${isFree ? "Looking for another one. " : ""}${blocked}`,
      ],
      Error: ["Not connected", isOn ? `${detail} ${blocked}${renew}` : detail],
      Disconnected: ["Off", "Sites see your own IP address"],
    }[state];

    els.vpnDot.className = `dot ${color}`;
    els.sbVpnPip.className = `sb-pip ${color}`;
    els.vpnLabel.textContent = isConnected ? "VPN on" : isOn ? "VPN…" : "VPN";
    els.ntpVpnStat.textContent = isConnected ? "On" : isOn ? "Not connected" : "Off";
    els.vpnHero.classList.toggle("connected", isConnected);
    els.vpnStatusText.textContent = title;
    els.vpnSubText.textContent = text;
    els.vpnToggleBtn.textContent = isOn ? "Turn off" : state === "Connecting" ? "Cancel" : "Connect";
    if (profilesChanged || activeChanged || !els.vpnProfileSelect.options.length) {
      const chosen = status.active_profile || els.vpnProfileSelect.value;
      els.vpnProfileSelect.replaceChildren(...vpnOptions(status, chosen));
    }

    const failed = state === "Error" && !isOn && els.vpnProfileSelect.value !== BEST_SERVER;
    els.vpnAnotherBtn.classList.toggle("hidden", !isFree || !(isOn || failed));
    els.vpnAnotherBtn.textContent = isOn ? "Try another server" : "Use the best available server";

    renderVpnLogin(profilesChanged || activeChanged);

    // Turning the VPN on or off closes all pages, so they open again the new way.
    if (activeChanged) Object.values(workspaces).forEach((w) => w.tabs.forEach((t) => (t.started = false)));
    if (isTauri && (isConnected || !isOn) && activeChanged) syncViewport();
    else if (isTauri && isConnected && (before === "Connecting" || before === "Error")) syncViewport();

    if (activeChanged && isOn) setBanner(false);
    else if (activeChanged) loadBanner().catch(() => {});

    clearTimeout(vpnTimer);
    if (isOn || state === "Connecting") vpnTimer = setTimeout(refreshVpnStatus, 2000);
  }

  /** Shows the sign-in fields if the chosen profile needs them. `reset` replaces what is typed. */
  function renderVpnLogin(reset) {
    const name = els.vpnProfileSelect.value;
    const username = vpnStatus.logins[name];
    const isOwn = vpnStatus.profiles.includes(name);
    els.vpnFreeNote.hidden = isOwn;
    els.vpnRemoveBtn.hidden = !isOwn;
    els.vpnRemoveBtn.disabled = !!vpnStatus.active_profile;
    els.vpnLogin.hidden = username === undefined;
    els.vpnUsername.disabled = els.vpnPassword.disabled = !!vpnStatus.active_profile;
    els.vpnPassword.placeholder = username ? "Password (saved)" : "Password";
    if (reset) {
      els.vpnUsername.value = username || "";
      els.vpnPassword.value = "";
    }
  }

  /** Says once who runs the free servers, before anything goes through one. */
  function explainRisk(name) {
    if (vpnStatus.profiles.includes(name) || localStorage.getItem("vpn-risk") === "accepted") return false;
    $("vpn-risk").hidden = false;
    $("vpn-risk-ok").focus();
    return true;
  }

  async function connectVpn(name) {
    if (explainRisk(name)) return;
    const saved = vpnStatus.logins[name];
    if (saved !== undefined) {
      const username = els.vpnUsername.value.trim();
      const password = els.vpnPassword.value;
      const changed = password || username !== saved;
      if (!username || (changed && !password)) {
        els.vpnFeedback.textContent = "Enter the username and password from your VPN provider.";
        (username ? els.vpnPassword : els.vpnUsername).focus();
        return;
      }
      if (changed && !(await changeVpn("set_vpn_login", { name, username, password }, "VPN sign-in saved"))) return;
    }
    if (await changeVpn("connect_vpn", { name }, "VPN connected")) els.vpnPassword.value = "";
  }

  /** Changes the server while the VPN is on. The old one stays in use until the new one works. */
  async function switchVpn(name) {
    if (vpnStatus.logins[name] === "") {
      els.vpnFeedback.textContent = `Turn the VPN off to enter the sign-in for ${name}.`;
    } else {
      const done = connectVpn(name);
      els.vpnFeedback.textContent = `Switching to ${vpnLabel(name)}…`;
      await done;
      if (vpnStatus.active_profile === name) els.vpnFeedback.textContent = "";
    }
    if (vpnStatus.active_profile) els.vpnProfileSelect.value = vpnStatus.active_profile;
    renderVpnLogin(true);
  }

  /** Leaves a slow server, or one that a site refuses. The old one stays in use until another works. */
  async function useAnotherServer() {
    const before = vpnStatus.active_profile;
    els.vpnAnotherBtn.disabled = true;
    const change = changeVpn("connect_vpn", { name: BEST_SERVER }, "Connected to another VPN server");
    els.vpnFeedback.textContent = "Looking for another server. This can take a minute.";
    const done = await change;
    els.vpnAnotherBtn.disabled = false;
    if (!done) return;
    els.vpnFeedback.textContent = "";
    if (before !== BEST_SERVER) return;
    // Every new connection closes the pages, also when the choice in the list stays the same.
    Object.values(workspaces).forEach((w) => w.tabs.forEach((t) => (t.started = false)));
    syncViewport();
  }

  /** Some .ovpn files name other files, such as ca.crt. Puts those that were chosen with it inside. */
  async function readVpnFiles(files) {
    const main = files.find((f) => /\.ovpn$/i.test(f.name)) || files[0];
    let config = await main.text();
    for (const file of files) {
      if (file === main) continue;
      const text = (await file.text()).trim();
      config = config
        .split(/\r?\n/)
        .flatMap((line) => {
          const [, tag, path, , direction] =
            line.match(/^\s*(ca|cert|key|extra-certs|tls-auth|tls-crypt|tls-crypt-v2|crl-verify)\s+("[^"]+"|\S+)(\s+([01]))?\s*$/) || [];
          if (path?.replaceAll('"', "").split(/[\\/]+/).pop() !== file.name) return line;
          const block = [`<${tag}>`, text, `</${tag}>`];
          return direction ? [`key-direction ${direction}`, ...block] : block;
        })
        .join("\n");
    }
    return [config, main.name.replace(/\.ovpn$/i, "")];
  }

  async function refreshVpnStatus() {
    renderVpnStatus(await call("get_vpn_status"));
  }

  async function changeVpn(command, args, done) {
    els.vpnFeedback.textContent = "";
    try {
      const change = call(command, args);
      if (command === "connect_vpn" && vpnState(vpnStatus)[0] !== "Connected") {
        renderVpnStatus({ ...vpnStatus, state: "Connecting" });
      }
      renderVpnStatus(await change);
      setStatus(done);
      return true;
    } catch (err) {
      await refreshVpnStatus();
      // A failed connection is already explained next to the button.
      const why = err.message || String(err);
      if (vpnState(vpnStatus)[0] !== "Error" && why !== "Cancelled") els.vpnFeedback.textContent = why;
      return false;
    }
  }

  // The strip changes rarely, so that it does not draw the eye.
  const AD_CHANGE_MS = 10 * 60 * 1000;
  let ads = [];
  let ad = null;
  /** Whether an AdMob banner, which only phones have, covers the strip. */
  let hasBanner = false;
  let bannerRetry = 0;

  function showNextAd() {
    ad = ads[(ads.indexOf(ad) + 1) % ads.length] || null;
    $("ad-strip").classList.toggle("hidden", !ad && !hasBanner);
    $("ad-link").textContent = ad ? ad.text : "";
    $("ad-link").title = ad ? ad.url : "";
  }

  async function loadAds() {
    ads = await call("get_ads");
    ad = ads[Math.floor(Math.random() * ads.length)];
    showNextAd();
  }

  async function loadPartners() {
    const { vpn, tiles } = await call("get_partners");
    for (const { name, url } of tiles) {
      const tile = document.createElement("button");
      tile.className = "dial-card";
      tile.dataset.url = url;
      for (const [part, text] of [["icon", name[0].toUpperCase()], ["name", name], ["partner", "Partner"]]) {
        const span = document.createElement("span");
        span.className = `dial-${part}`;
        span.textContent = text;
        tile.append(span);
      }
      $("shortcuts").append(tile);
    }
    if (!vpn) return;
    $("vpn-offer").classList.remove("hidden");
    $("vpn-offer-text").textContent = vpn.text || "Want your own private servers?";
    $("vpn-offer-btn").textContent = `See ${vpn.name}`;
    $("vpn-offer-btn").addEventListener("click", () => {
      togglePanel(null);
      createTab(vpn.url);
    });
  }

  async function loadSearchEngine() {
    searchEngine = await call("get_search_engine");
    const { name } = searchEngine;
    $("engine-name").textContent = name;
    document.querySelector(".engine-dot").textContent = name[0];
    els.urlInput.placeholder = `Search ${name} or type an address`;
    els.ntpSearchInput.placeholder = `Search ${name} or enter URL`;
  }

  function setBanner(on) {
    hasBanner = on;
    $("ad-strip").classList.toggle("has-banner", on);
    $("ad-strip").classList.toggle("hidden", !ad && !on);
    syncBanner();
  }

  /** Loads a banner. When none comes, as without internet, it tries again later, less and less often. */
  async function loadBanner(retryMs = 60 * 1000) {
    clearTimeout(bannerRetry);
    const status = await call("load_banner");
    $("ad-privacy-row").classList.toggle("hidden", !status.privacyOptions);
    // The VPN, which removes the banner, may have come on in the meantime.
    setBanner(status.loaded && !vpnStatus.active_profile);
    clearTimeout(bannerRetry);
    if (!hasBanner && !vpnStatus.active_profile) {
      bannerRetry = setTimeout(() => loadBanner(Math.min(retryMs * 2, AD_CHANGE_MS)).catch(() => {}), retryMs);
    }
  }

  /** Keeps the banner on the strip, which phones held sideways do not show. */
  function syncBanner() {
    if (!hasBanner) return;
    const r = $("ad-strip").getBoundingClientRect();
    call("place_banner", { x: r.x, y: r.y, width: r.width, height: r.height, visible: r.height > 0 });
  }

  function setTheme(theme) {
    document.documentElement.setAttribute("data-theme", theme);
    els.settingsThemeToggle.checked = theme === "light";
    const icon = $("theme-icon");
    if (icon) {
      icon.innerHTML =
        theme === "light"
          ? `<circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M4.9 4.9l1.4 1.4m11.4 11.4 1.4 1.4M2 12h2m16 0h2M4.9 19.1l1.4-1.4m11.4-11.4 1.4-1.4"/>`
          : `<path d="M21 12.8A9 9 0 1 1 11.2 3a7 7 0 0 0 9.8 9.8z"/>`;
    }
  }

  function toggleTheme() {
    const cur = document.documentElement.getAttribute("data-theme") || "dark";
    chooseTheme(cur === "dark" ? "light" : "dark");
  }

  function chooseTheme(theme) {
    setTheme(theme);
    localStorage.setItem("theme", theme);
    setStatus(`Switched to ${theme} theme`);
  }

  // Command Palette (Ctrl/Cmd+K)
  const commands = [
    { label: "New Tab", hint: "Ctrl/⌘ T", run: () => openNewTab() },
    { label: "New Private Tab", hint: "Ctrl/⌘ Shift N", run: () => openPrivateTab() },
    { label: "Reopen Closed Tab", hint: "Ctrl/⌘ Shift T", run: () => reopenTab() },
    { label: "Find on Page", hint: "Ctrl/⌘ F", run: () => openFind() },
    { label: "Toggle Reader Mode", hint: "Firefox-style", run: () => toggleReader() },
    ...(isPhone ? [] : [{
      label: "Import Bookmarks",
      hint: "Chrome, Edge, Brave…",
      run: () => {
        togglePanel("bookmarks-panel", true);
        importFromBrowsers();
      },
    }]),
    { label: "Open Video Downloader", hint: "Downloads", run: () => togglePanel("download-panel", true) },
    { label: "Open Shields & Ad Blocker", hint: "Brave-style", run: () => togglePanel("shield-panel", true) },
    { label: "Open VPN", hint: "Built-in", run: () => togglePanel("vpn-panel", true) },
    { label: "Clear Browsing Data", hint: "Settings", run: () => {
      togglePanel("settings-panel", true);
      $("clear-data-btn").focus();
    } },
    { label: "Move Navigation Buttons", hint: "Back, Home…", run: () => stepNav(1) },
    { label: "Switch Light / Dark Theme", hint: "Appearance", run: () => toggleTheme() },
    { label: "Workspace: Work", hint: "Opera-style", run: () => switchWorkspace("work") },
    { label: "Workspace: Media", hint: "Opera-style", run: () => switchWorkspace("media") },
    { label: "Workspace: Personal", hint: "Opera-style", run: () => switchWorkspace("personal") },
  ];

  function openPalette() {
    els.paletteBackdrop.classList.remove("hidden");
    els.paletteInput.value = "";
    renderPalette("");
    focusField(els.paletteInput);
    syncNativeOverlay();
  }

  function closePalette() {
    els.paletteBackdrop.classList.add("hidden");
    syncNativeOverlay();
  }

  function renderPalette(query) {
    const q = query.trim().toLowerCase();
    els.paletteList.innerHTML = "";
    const filtered = commands.filter((c) => !q || c.label.toLowerCase().includes(q));
    for (const cmd of filtered) {
      const btn = document.createElement("button");
      btn.className = "palette-item";
      btn.innerHTML = `<span></span><small></small>`;
      btn.querySelector("span").textContent = cmd.label;
      btn.querySelector("small").textContent = cmd.hint;
      btn.addEventListener("click", () => {
        closePalette();
        cmd.run();
      });
      els.paletteList.appendChild(btn);
    }
    if (q) {
      const go = document.createElement("button");
      go.className = "palette-item";
      go.innerHTML = `<span></span><small>Enter</small>`;
      go.querySelector("span").textContent = `Go to / Search "${query}"`;
      go.addEventListener("click", () => {
        closePalette();
        navigate(query);
      });
      els.paletteList.appendChild(go);
    }
  }

  /** Moves the keyboard from the page to a field up here. */
  function focusField(field) {
    if (isTauri && !isPhone) page("focus_interface").catch(() => {});
    field.focus();
    field.select();
  }

  function focusAddress() {
    focusField(els.urlInput);
  }

  // Suggestions of the address bar
  let suggestions = [];
  let chosen = -1;
  let typed = "";

  function closeSuggestions() {
    if (!suggestions.length) return;
    suggestions = [];
    chosen = -1;
    els.suggestions.classList.add("hidden");
    els.urlInput.setAttribute("aria-expanded", "false");
    els.urlInput.removeAttribute("aria-activedescendant");
  }

  async function updateSuggestions() {
    typed = els.urlInput.value;
    const input = typed.trim();
    if (!input) return closeSuggestions();
    const [address, pages] = await Promise.all([call("resolve_url", { input }), call("suggest", { input })]);
    // More may have been typed, or a page opened, in the meantime.
    if (typed.trim() !== input || document.activeElement !== els.urlInput) return;
    const isSearch = address.startsWith(searchEngine.url);
    suggestions = [
      { title: isSearch ? input : address, meta: isSearch ? `Search ${searchEngine.name}` : "Open", url: address, value: input },
      ...pages.filter((p) => p.url !== address).map((p) => ({ title: p.title || p.url, meta: p.url, url: p.url, value: p.url })),
    ];
    chosen = 0;
    renderSuggestions();
  }

  function renderSuggestions() {
    els.suggestions.replaceChildren(
      ...suggestions.map((s, i) => {
        const row = document.createElement("button");
        row.type = "button";
        row.id = `suggestion-${i}`;
        row.className = "suggestion" + (i === chosen ? " active" : "");
        row.setAttribute("role", "option");
        row.setAttribute("aria-selected", String(i === chosen));
        row.tabIndex = -1;
        row.innerHTML = `<span></span><span class="meta"></span>`;
        row.children[0].textContent = s.title;
        row.children[1].textContent = s.meta;
        // Before the address bar loses the focus, which closes the list.
        row.addEventListener("pointerdown", (e) => e.preventDefault());
        row.addEventListener("click", () => openAddress(s.url));
        return row;
      })
    );
    els.suggestions.classList.remove("hidden");
    els.urlInput.setAttribute("aria-expanded", "true");
    els.urlInput.setAttribute("aria-activedescendant", `suggestion-${chosen}`);
  }

  function openAddress(input) {
    typed = "";
    closeSuggestions();
    $("url-clear-btn").classList.add("hidden");
    els.urlInput.blur(); // Closes the on-screen keyboard.
    togglePanel(null);
    navigate(input);
  }

  // Find on page
  function openFind() {
    const tab = currentTab();
    if (!isTauri || isPhone || !tab || tab.url === "about:blank" || readerMode) return;
    togglePanel(null);
    els.findBar.classList.remove("hidden");
    focusField(els.findInput);
  }

  function closeFind() {
    els.findBar.classList.add("hidden");
    els.findResult.textContent = "";
  }

  /** `again` goes on to the next match, instead of looking for more letters of this one. */
  async function find(backwards, again) {
    const text = els.findInput.value;
    const found = !text || (await call("native_find", { text, backwards, again }));
    if (text === els.findInput.value) els.findResult.textContent = found ? "" : "No matches";
  }

  // As in Chrome, up to 300%.
  const ZOOMS = [0.5, 0.67, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3];

  function zoom(step) {
    const tab = currentTab();
    if (!isTauri || isPhone || !tab || tab.url === "about:blank") return;
    const at = ZOOMS.indexOf(tab.zoom) + step;
    tab.zoom = step ? ZOOMS[Math.max(0, Math.min(ZOOMS.length - 1, at))] : 1;
    call("native_zoom", { scale: tab.zoom }).catch(() => {});
    setStatus(`Zoom ${Math.round(tab.zoom * 100)}%`);
  }

  function reload() {
    const tab = currentTab();
    if (!tab || tab.url === "about:blank") return;
    // A page that never came has nothing to reload.
    if (!isTauri || tab.silent || !els.viewError.classList.contains("hidden")) {
      tab.load = true;
      setLoading(tab, false);
      syncViewport();
    } else {
      call("native_reload").catch(() => {});
    }
  }

  /** Shows the start page in this tab. Back returns to the page, which stays as it is. */
  function goHome() {
    const tab = currentTab();
    if (tab.url !== "about:blank") {
      // A page that never came has nothing to return to, so Back opens it again.
      if (tab.silent || !els.viewError.classList.contains("hidden")) tab.load = true;
      if (isTauri) {
        if (tab.loading) call("native_stop").catch(() => {});
        call("native_pause").catch(() => {});
      }
      setLoading(tab, false);
      tab.left = { url: tab.url, title: tab.title };
      tab.url = "about:blank";
      tab.title = titleOf(tab.url);
      readerMode = false;
      renderTabs();
      syncViewport();
    }
    togglePanel(null);
    if (!isPhone) focusAddress();
  }

  function goBack() {
    if (readerMode) return toggleReader();
    const tab = currentTab();
    if (tab.left) {
      Object.assign(tab, tab.left, { left: null });
      renderTabs();
      syncViewport();
    } else if (isTauri) {
      // On the start page the page view still has the page of another tab.
      if (tab.url !== "about:blank") call("native_back").catch(() => {});
    } else if (tab.index > 0) {
      tab.index -= 1;
      tab.url = tab.history[tab.index];
      syncViewport();
    }
  }

  function goForward() {
    const tab = currentTab();
    if (isTauri) {
      if (tab.url !== "about:blank") call("native_forward").catch(() => {});
    } else if (!tab.left && tab.index < tab.history.length - 1) {
      tab.index += 1;
      tab.url = tab.history[tab.index];
      readerMode = false;
      syncViewport();
    }
  }

  // The bar with Back, Forward, Reload and Home. It stays above the page, because nothing of this
  // page can be drawn over it.
  const tabBar = document.querySelector(".tab-bar");
  const toolbar = document.querySelector(".toolbar");
  const NAV_PLACES = {
    "tabs-start": ["before the tabs", () => tabBar.prepend(els.navBar)],
    "tabs-end": ["after the tabs", () => tabBar.append(els.navBar)],
    "address-start": ["before the address bar", () => toolbar.prepend(els.navBar)],
    "address-end": ["after the address bar", () => toolbar.append(els.navBar)],
    row: ["in a row of their own", () => toolbar.after(els.navBar)],
  };
  /** Too narrow for the buttons and an address side by side. */
  const narrow = matchMedia("(max-width: 640px)");
  let navPlace = null;

  const navPlaces = () => Object.keys(NAV_PLACES).filter((p) => !narrow.matches || !p.startsWith("address"));

  function placeNav(place) {
    if (place === navPlace) return;
    navPlace = place;
    // Moving an element takes the keyboard away from it.
    const focused = els.navBar.contains(document.activeElement) && document.activeElement;
    NAV_PLACES[place][1]();
    if (focused) focused.focus();
  }

  function restoreNav() {
    const saved = localStorage.getItem("nav-place");
    const places = navPlaces();
    placeNav(places.includes(saved) ? saved : places.find((p) => p === "address-start") || "tabs-start");
  }

  function saveNav() {
    localStorage.setItem("nav-place", navPlace);
    setStatus(`The buttons are ${NAV_PLACES[navPlace][0]}`);
  }

  function stepNav(by) {
    const places = navPlaces();
    placeNav(places[(places.indexOf(navPlace) + by + places.length) % places.length]);
    saveNav();
  }

  /** The place that the pointer is over. */
  function navPlaceAt(x, y) {
    const { left, width } = tabBar.getBoundingClientRect();
    const side = x < left + width / 2 ? "start" : "end";
    if (y < tabBar.getBoundingClientRect().bottom) return `tabs-${side}`;
    return y < toolbar.getBoundingClientRect().bottom && !narrow.matches ? `address-${side}` : "row";
  }

  function dragNav(down) {
    if (down.button !== 0) return;
    // The bar leaves the page for a moment with each move, so something that stays follows the pointer.
    const shell = tabBar.parentElement;
    const before = navPlace;
    let dragging = false;
    const move = (e) => {
      if (e.pointerId !== down.pointerId) return;
      dragging ||= Math.hypot(e.clientX - down.clientX, e.clientY - down.clientY) > 5;
      if (dragging) placeNav(navPlaceAt(e.clientX, e.clientY));
    };
    const end = (e) => {
      if (e.pointerId !== down.pointerId) return;
      shell.removeEventListener("pointermove", move);
      shell.removeEventListener("pointerup", end);
      shell.removeEventListener("pointercancel", end);
      els.navBar.classList.remove("moving");
      if (navPlace !== before) saveNav();
    };
    shell.setPointerCapture(down.pointerId);
    shell.addEventListener("pointermove", move);
    shell.addEventListener("pointerup", end);
    shell.addEventListener("pointercancel", end);
    els.navBar.classList.add("moving");
  }

  /** Loads the page again after a change to the ad blocker. */
  function reloadForShield() {
    const tab = currentTab();
    // Phones hand the ad blocker's styles over only when they open an address.
    if (isPhone && tab) {
      tab.load = true;
      syncViewport();
    } else {
      reload();
    }
  }

  function showBookmarksBar(show) {
    els.bookmarksBar.classList.toggle("hidden", !show);
    els.settingsBmToggle.checked = show;
    localStorage.setItem("bookmarks-bar", show ? "on" : "off");
    syncNativeOverlay();
  }

  async function toggleBookmark() {
    const t = currentTab();
    if (!t || t.url === "about:blank") return;
    const remove = isBookmarked(t);
    await call(remove ? "remove_bookmark" : "add_bookmark", { title: t.title, url: t.url });
    await renderBookmarks();
    setStatus(remove ? `Removed the bookmark for ${t.title}` : `Bookmarked ${t.title}`);
  }

  async function showHistory() {
    await renderHistory();
    togglePanel("history-panel");
  }

  const PRIVACY_URL = "https://github.com/nicktrieu-ops/lean-browser/blob/main/PRIVACY.md";

  let clearArmed = 0;
  /** Asks for a second press, because nothing brings the data back. */
  async function clearBrowsingData() {
    const button = $("clear-data-btn");
    const say = (text) => ($("clear-data-feedback").textContent = text);
    clearTimeout(clearArmed);
    if (!button.classList.contains("armed")) {
      button.classList.add("armed");
      button.textContent = "Press again to clear";
      clearArmed = setTimeout(() => {
        button.classList.remove("armed");
        button.textContent = "Clear browsing data";
      }, 5000);
      return;
    }
    button.classList.remove("armed");
    button.textContent = "Clear browsing data";
    button.disabled = true;
    say("Clearing…");
    // This page's own settings and open tabs are in the same place as the data of sites.
    const own = Object.entries({ ...localStorage });
    try {
      await call("clear_browsing_data");
      closedTabs.length = 0;
      say("Cleared. Sites that are open now keep what they have loaded until you reload them.");
    } catch (err) {
      say(`Not everything could be cleared: ${err.message || err}`);
    } finally {
      for (const [key, value] of own) if (localStorage.getItem(key) === null) localStorage.setItem(key, value);
      button.disabled = false;
    }
  }

  /** The names come from here and from `src-tauri/src/shortcuts.rs`. */
  function runShortcut(name) {
    const [, number] = name.match(/^tab-(\d)$/) || [];
    if (number) {
      const { tabs } = ws();
      const tab = number === "9" ? tabs.at(-1) : tabs[number - 1];
      if (tab) selectTab(tab.id);
      return;
    }
    ({
      "new-tab": openNewTab,
      "new-private-tab": openPrivateTab,
      "reopen-tab": reopenTab,
      "close-tab": () => closeTab(currentTab().id),
      "next-tab": () => stepTab(1),
      "previous-tab": () => stepTab(-1),
      address: focusAddress,
      commands: () => (els.paletteBackdrop.classList.contains("hidden") ? openPalette() : closePalette()),
      find: openFind,
      reload,
      back: goBack,
      forward: goForward,
      history: showHistory,
      bookmark: toggleBookmark,
      print: () => call("native_print").catch(() => {}),
      "zoom-in": () => zoom(1),
      "zoom-out": () => zoom(-1),
      "zoom-reset": () => zoom(0),
    })[name]?.();
  }

  // Event Wiring
  els.sidebarToggle.addEventListener("click", () => {
    els.sidebar.classList.toggle("collapsed");
    setTimeout(syncNativeOverlay, 160);
  });
  window.addEventListener("resize", syncNativeOverlay);
  // Also covers rotation, the on-screen keyboard and the switch to the phone layout.
  new ResizeObserver(syncNativeOverlay).observe($("viewport"));
  const bannerObserver = new ResizeObserver(syncBanner);
  bannerObserver.observe($("viewport"));
  bannerObserver.observe($("ad-strip"));
  document.querySelectorAll(".ws-btn").forEach((b) => {
    b.addEventListener("click", () => switchWorkspace(b.dataset.workspace));
  });
  $("sb-bookmarks").addEventListener("click", async () => {
    await renderBookmarks();
    togglePanel("bookmarks-panel");
  });
  $("bm-browsers-btn").addEventListener("click", importFromBrowsers);
  $("bm-export-btn").addEventListener("click", () =>
    moveBookmarks(async () => `Saved in Downloads as "${await call("export_bookmarks")}".`));
  $("bm-file-btn").addEventListener("click", () => $("bm-file").click());
  $("bm-file").addEventListener("change", ({ target }) => {
    const [file] = target.files;
    target.value = "";
    if (file) moveBookmarks(() => importBookmarksFile(file));
  });
  $("sb-history").addEventListener("click", showHistory);
  $("clear-history-btn").addEventListener("click", async () => {
    await call("clear_history");
    await renderHistory();
    setStatus("History cleared");
  });
  $("end-private-btn").addEventListener("click", endPrivate);
  $("clear-data-btn").addEventListener("click", clearBrowsingData);
  $("default-browser-btn")?.addEventListener("click", makeDefaultBrowser);
  $("privacy-btn").addEventListener("click", () => {
    togglePanel(null);
    createTab(PRIVACY_URL);
  });
  $("sb-downloads").addEventListener("click", () => togglePanel("download-panel"));
  $("sb-vpn").addEventListener("click", () => togglePanel("vpn-panel"));
  $("sb-theme").addEventListener("click", toggleTheme);
  $("sb-settings").addEventListener("click", () => togglePanel("settings-panel"));

  $("profile-btn")?.addEventListener("click", () => togglePanel("settings-panel"));

  const urlClearBtn = $("url-clear-btn");
  if (urlClearBtn) {
    els.urlInput.addEventListener("input", () => {
      urlClearBtn.classList.toggle("hidden", !els.urlInput.value);
    });
    urlClearBtn.addEventListener("click", () => {
      els.urlInput.value = "";
      urlClearBtn.classList.add("hidden");
      els.urlInput.focus();
    });
  }

  els.newTabBtn.addEventListener("click", openNewTab);
  els.cmdPaletteBtn.addEventListener("click", openPalette);
  els.backBtn.addEventListener("click", goBack);
  els.forwardBtn.addEventListener("click", goForward);
  $("home-btn").addEventListener("click", goHome);
  els.navGrip.addEventListener("pointerdown", dragNav);
  els.navGrip.addEventListener("keydown", (e) => {
    const by = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
    if (!by) return;
    e.preventDefault();
    stepNav(by);
  });
  narrow.addEventListener("change", restoreNav);
  els.reloadBtn.addEventListener("click", () => {
    const tab = currentTab();
    if (!tab?.loading) return reload();
    if (isTauri) call("native_stop").catch(() => {});
    setLoading(tab, false);
  });
  $("view-error-retry").addEventListener("click", reload);

  els.omniboxForm.addEventListener("submit", (e) => {
    e.preventDefault();
    // The first suggestion is what was typed, which may have changed since.
    openAddress(chosen > 0 ? suggestions[chosen].url : els.urlInput.value);
  });
  els.urlInput.addEventListener("input", () => updateSuggestions().catch(() => {}));
  els.urlInput.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      typed = "";
      closeSuggestions();
      const { url } = currentTab();
      els.urlInput.value = url === "about:blank" ? "" : url;
      els.urlInput.select();
    } else if ((e.key === "ArrowDown" || e.key === "ArrowUp") && suggestions.length) {
      e.preventDefault();
      const step = e.key === "ArrowDown" ? 1 : -1;
      chosen = (chosen + step + suggestions.length) % suggestions.length;
      els.urlInput.value = suggestions[chosen].value;
      renderSuggestions();
    }
  });
  els.urlInput.addEventListener("blur", closeSuggestions);
  // A click selects the whole address, ready to type over. A second click places the cursor.
  let justFocused = false;
  els.urlInput.addEventListener("pointerdown", () => {
    justFocused = document.activeElement !== els.urlInput;
  });
  els.urlInput.addEventListener("click", () => {
    if (justFocused && els.urlInput.selectionStart === els.urlInput.selectionEnd) els.urlInput.select();
    justFocused = false;
  });

  els.findBar.addEventListener("submit", (e) => {
    e.preventDefault();
    find(false, true);
  });
  els.findInput.addEventListener("input", () => find(false, false));
  els.findInput.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && e.shiftKey) {
      e.preventDefault();
      find(true, true);
    } else if (e.key === "Escape") {
      e.stopPropagation();
      closeFind();
    }
  });
  $("find-previous").addEventListener("click", () => find(true, true));
  $("find-close").addEventListener("click", closeFind);

  els.ntpSearchForm.addEventListener("submit", (e) => {
    e.preventDefault();
    els.ntpSearchInput.blur();
    navigate(els.ntpSearchInput.value);
  });

  $("shortcuts").addEventListener("click", ({ target }) => {
    const tile = target.closest(".dial-card");
    if (tile?.dataset.action === "open-vpn") togglePanel("vpn-panel", true);
    else if (tile?.dataset.url) navigate(tile.dataset.url);
  });

  for (const button of [els.readerBtn, els.readerCloseBtn, $("settings-reader-btn")]) {
    button.addEventListener("click", toggleReader);
  }

  els.bookmarkBtn.addEventListener("click", toggleBookmark);
  for (const button of [$("key-btn"), $("settings-passwords-btn")]) {
    button?.addEventListener("click", () => togglePanel("passwords-panel"));
  }

  els.bmBarToggle.addEventListener("click", () => showBookmarksBar(false));
  els.settingsBmToggle.addEventListener("change", (e) => showBookmarksBar(e.target.checked));
  els.settingsThemeToggle.addEventListener("change", (e) => {
    chooseTheme(e.target.checked ? "light" : "dark");
  });
  $("cookie-toggle")?.addEventListener("change", async (e) => {
    await call("toggle_cookie_blocker", { enabled: e.target.checked });
    await refreshAdBlockUI();
    reloadForShield();
    setStatus(e.target.checked ? "Cookie popup blocking enabled" : "Cookie popup blocking paused");
  });

  els.omniVpnChip.addEventListener("click", () => togglePanel("vpn-panel"));
  els.shieldBtn.addEventListener("click", () => togglePanel("shield-panel"));
  $("open-external-btn")?.addEventListener("click", () => {
    const t = currentTab();
    if (!t || t.url === "about:blank") return;
    if (isTauri) {
      call("open_external", { url: t.url })
        .then(() => setStatus(`Opened ${t.title} in system browser${vpnStatus.active_profile ? ", outside the VPN" : ""}`))
        .catch((err) => setStatus(`Could not open system browser: ${err}`));
      return;
    }
    window.open(t.url, "_blank", "noopener,noreferrer");
    setStatus(`Opened ${t.title} in new tab`);
  });
  els.downloadBtn.addEventListener("click", () => download());
  els.downloadTabBtn.addEventListener("click", () => download());
  els.startDownloadBtn.addEventListener("click", () => {
    const url = els.videoUrlInput.value.trim();
    if (url) download(url);
  });
  els.downloadFolderBtn.addEventListener("click", async () => {
    try {
      await call("choose_download_folder");
      await showDownloadFolder();
    } catch (err) {
      els.downloadFeedback.textContent = err.message || String(err);
    }
  });
  document.querySelectorAll("[data-close]").forEach((btn) => {
    btn.addEventListener("click", () => {
      $(btn.dataset.close).classList.add("hidden");
      syncNativeOverlay();
    });
  });

  els.adblockToggle.addEventListener("change", async (e) => {
    await call("toggle_adblock", { enabled: e.target.checked });
    await refreshAdBlockUI();
    reloadForShield();
    setStatus(e.target.checked ? "Shields enabled" : "Shields paused");
  });

  els.vpnFile.addEventListener("change", async () => {
    if (!els.vpnFile.files.length) return;
    const [config, name] = await readVpnFiles([...els.vpnFile.files]);
    els.vpnConfigInput.value = config;
    els.vpnProfileName.value ||= name;
    els.vpnFile.value = "";
  });

  els.vpnImportBtn.addEventListener("click", async () => {
    const config = els.vpnConfigInput.value.trim();
    if (!config) {
      els.vpnFeedback.textContent = "Choose the .ovpn file from your VPN provider first, or paste its text.";
      return;
    }
    const name = els.vpnProfileName.value.trim() || "My VPN";
    if (!(await changeVpn("import_vpn_profile", { name, config }, `VPN file saved: ${name}`))) return;
    els.vpnProfileSelect.value = name;
    renderVpnLogin(true);
    els.vpnConfigInput.value = "";
    els.vpnProfileName.value = "";
    const next = vpnStatus.logins[name] === "" ? "Enter your sign-in, then press Connect." : "Press Connect to use it.";
    els.vpnFeedback.textContent = `Saved "${name}". ${next}`;
  });

  els.vpnProfileSelect.addEventListener("change", () => {
    const name = els.vpnProfileSelect.value;
    renderVpnLogin(true);
    if (vpnStatus.active_profile && vpnStatus.active_profile !== name) switchVpn(name);
  });

  els.vpnAnotherBtn.addEventListener("click", () => {
    if (!explainRisk(BEST_SERVER)) useAnotherServer();
  });
  $("vpn-risk-ok").addEventListener("click", () => {
    localStorage.setItem("vpn-risk", "accepted");
    $("vpn-risk").hidden = true;
    connectVpn(els.vpnProfileSelect.value);
  });
  $("vpn-risk-cancel").addEventListener("click", () => {
    $("vpn-risk").hidden = true;
    els.vpnToggleBtn.focus();
  });

  els.vpnRemoveBtn.addEventListener("click", () => {
    const name = els.vpnProfileSelect.value;
    changeVpn("remove_vpn_profile", { name }, `VPN file removed: ${name}`);
  });

  els.vpnToggleBtn.addEventListener("click", () => {
    const name = els.vpnProfileSelect.value;
    if (vpnStatus.active_profile || vpnState(vpnStatus)[0] === "Connecting") {
      changeVpn("disconnect_vpn", {}, "VPN turned off");
    } else {
      connectVpn(name);
    }
  });

  $("ad-link").addEventListener("click", () => {
    if (!ad) return;
    togglePanel(null);
    createTab(ad.url);
  });
  $("ad-privacy-btn").addEventListener("click", () => call("show_ad_privacy").catch(() => {}));
  if (isTauri) {
    window.__TAURI__.event.listen("page", (e) => onPageEvent(e.payload));
    window.__TAURI__.event.listen("shortcut", (e) => runShortcut(e.payload));
    window.__TAURI__.event.listen("links", () => openLinks());
  }
  setInterval(showNextAd, AD_CHANGE_MS);
  if (isTauri) setInterval(() => followPage().catch(() => {}), 500);

  els.paletteBackdrop.addEventListener("click", (e) => {
    if (e.target === els.paletteBackdrop) closePalette();
  });
  els.paletteInput.addEventListener("input", (e) => renderPalette(e.target.value));
  els.paletteInput.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      const q = els.paletteInput.value.trim();
      closePalette();
      if (q) navigate(q);
    } else if (e.key === "Escape") {
      closePalette();
    }
  });

  window.addEventListener("keydown", (e) => {
    // In the computer apps, most of these come as "shortcut" events and never get here.
    const key = e.key.toLowerCase();
    const name = { t: e.shiftKey ? "reopen-tab" : "new-tab", n: e.shiftKey && "new-private-tab", l: "address", w: "close-tab", k: "commands" }[key];
    if ((e.metaKey || e.ctrlKey) && !e.altKey && name) {
      e.preventDefault();
      runShortcut(name);
    } else if (e.key === "Escape") {
      closePalette();
      togglePanel(null);
    }
  });

  // Shortcut hints are written for Mac keyboards.
  if (!/Mac|iPhone|iPad/.test(navigator.platform)) {
    document.querySelectorAll("kbd, .kbd-btn, [title*='⌘']").forEach((el) => {
      el.title = el.title.replace("⌘", "Ctrl+");
      if (!el.children.length) el.textContent = el.textContent.replace(/⌘\s?/, "Ctrl+").replace("⇧ ", "Shift+");
    });
  }

  // Not in the styles, because iPhones show hidden choices of a list.
  document.querySelectorAll(isPhone ? ".computers-only" : ".phones-only").forEach((el) => el.remove());

  // Boot
  setTheme(localStorage.getItem("theme") || "dark");
  restoreNav();
  if (localStorage.getItem("bookmarks-bar") === "off") showBookmarksBar(false);
  restoreTabs();
  if (!isPhone && currentTab().url === "about:blank") els.urlInput.focus();
  refreshAdBlockUI();
  renderBookmarks();
  refreshVpnStatus();
  loadSearchEngine().catch(() => {});
  loadPartners().catch(() => {});
  loadAds().catch(() => {});
  checkUpdate().catch(() => {}); // Without the internet, it asks again at the next start.
  loadBanner().catch(() => {}); // Fails on computers, which have none.
  offerCrashReport().catch(() => {});
  call("startup").then(async ({ url, private: inPrivate }) => {
    if (inPrivate) openPrivateTab();
    if (url) {
      if (currentTab().url !== "about:blank") createTab("about:blank");
      await navigate(url);
    }
    if (!isPhone) await openLinks(); // A Mac sends the link that started the app this way.
  });
})();
