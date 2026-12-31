/**
 * RustWallpaper Companion - Background Service Worker (Manifest V3)
 * Handles context menus, desktop notifications, loopback API communication,
 * alarm-based health monitoring, and session-persisted stream capture.
 */

const API_BASE = "http://127.0.0.1:24242";
const API_TIMEOUT_MS = 4000;
const HEALTH_ALARM_NAME = "rw-health-check";
const HEALTH_ALARM_PERIOD_MIN = 0.5;
const MAX_RETRY_ATTEMPTS = 2;
const MAX_STREAMS_PER_TAB = 25;
const MAX_HISTORY_ITEMS = 20;

const DEFAULT_SETTINGS = {
  hoverBadgesEnabled: true,
  disabledHosts: [],
  targetMonitor: "all",
  autoImportZipDownloads: true,
  autoApplyZipDownloads: true,
  deleteZipAfterImport: false,
  autoImportIconPacks: true,
  autoImportWidgetPacks: true,
};

const RESTRICTED_URL_RE = /^(chrome|brave|edge|opera|vivaldi|about|chrome-extension|devtools|view-source):/i;

// --- Session Storage Helpers (Zero Volatile Globals) ---

async function getSessionState(keys) {
  try {
    return await chrome.storage.session.get(keys);
  } catch (_) {
    return {};
  }
}

async function setSessionState(values) {
  try {
    await chrome.storage.session.set(values);
  } catch (_) {}
}

async function updateBadge(online) {
  try {
    if (online) {
      await chrome.action.setBadgeText({ text: "" });
    } else {
      await chrome.action.setBadgeText({ text: "OFF" });
      await chrome.action.setBadgeBackgroundColor({ color: "#EF4444" });
    }
  } catch (_) {}
}

async function getAuthToken() {
  try {
    const local = await chrome.storage.local.get(["authToken"]);
    if (local && local.authToken) return local.authToken;
  } catch (_) {}
  const session = await getSessionState(["authToken"]);
  if (session && session.authToken) {
    try {
      await chrome.storage.local.set({ authToken: session.authToken });
    } catch (_) {}
    return session.authToken;
  }
  return null;
}

async function setAuthToken(token) {
  try {
    await chrome.storage.local.set({ authToken: token });
  } catch (_) {}
  await setSessionState({ authToken: token });
}

async function clearAuthToken() {
  try {
    await chrome.storage.local.remove(["authToken"]);
  } catch (_) {}
  await setSessionState({ authToken: null });
}

async function pairWithDaemon(code) {
  const trimmed = typeof code === "string" ? code.trim() : "";
  if (!trimmed) {
    return { success: false, error: "Please enter a pairing code." };
  }

  const controller = new AbortController();
  const timeoutId = setTimeout(() => controller.abort(), API_TIMEOUT_MS);
  try {
    const res = await fetch(`${API_BASE}/api/auth/pair`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ code: trimmed }),
      cache: "no-store",
      signal: controller.signal,
    });
    const data = await res.json().catch(() => ({}));
    if (res.ok && data && data.token) {
      await setAuthToken(data.token);
      return { success: true };
    }
    return {
      success: false,
      error: (data && (data.message || data.error)) || `Pairing failed (HTTP ${res.status})`,
    };
  } catch (err) {
    const isOffline =
      err && (err.name === "AbortError" || (err.message && err.message.includes("Failed to fetch")));
    return {
      success: false,
      error: isOffline
        ? "RustWallpaper daemon is offline. Start the desktop app first."
        : (err && err.message) || "Pairing request failed.",
      daemonOffline: isOffline,
    };
  } finally {
    clearTimeout(timeoutId);
  }
}

// --- IDM-Style Network Media Sniffing ---

function classifyStreamUrl(url) {
  const lower = url.toLowerCase();
  const isVideoFormat =
    lower.includes(".mp4") || lower.includes(".webm") || lower.includes(".m3u8");
  const isTikTok = lower.includes("tiktokcdn.com") || lower.includes("tiktokv.com");
  const isReddit = lower.includes("v.redd.it/");
  const isInstagram = lower.includes("cdninstagram.com");

  if (!isVideoFormat && !isTikTok && !isReddit && !isInstagram) {
    return null;
  }

  let cleanUrl = url;
  if (cleanUrl.includes("/hls/") && cleanUrl.includes(".m3u8")) {
    cleanUrl = cleanUrl.replace("/hls/", "/mc/720p/").replace(".m3u8", ".mp4");
  }

  let streamType = "video";
  if (isTikTok) streamType = "tiktok";
  else if (isReddit) streamType = "reddit";
  else if (isInstagram) streamType = "instagram";

  return { cleanUrl, streamType };
}

async function recordTabStream(tabId, cleanUrl, streamType) {
  const key = String(tabId);
  const { tabMediaStreams = {} } = await getSessionState(["tabMediaStreams"]);
  const streams = Array.isArray(tabMediaStreams[key]) ? [...tabMediaStreams[key]] : [];

  if (streams.some((item) => item.url === cleanUrl)) {
    return;
  }

  streams.unshift({ url: cleanUrl, type: streamType, timestamp: Date.now() });
  if (streams.length > MAX_STREAMS_PER_TAB) {
    streams.length = MAX_STREAMS_PER_TAB;
  }

  tabMediaStreams[key] = streams;
  await setSessionState({ tabMediaStreams });

  try {
    await chrome.tabs.sendMessage(tabId, {
      action: "MEDIA_STREAM_DETECTED",
      mediaUrl: cleanUrl,
      type: streamType,
    });
  } catch (_) {
    // Content script may not be active in this tab
  }
}

if (chrome.webRequest && chrome.webRequest.onBeforeRequest) {
  chrome.webRequest.onBeforeRequest.addListener(
    (details) => {
      if (!details.url || details.tabId < 0) return;
      const classified = classifyStreamUrl(details.url);
      if (!classified) return;
      void recordTabStream(details.tabId, classified.cleanUrl, classified.streamType);
    },
    {
      urls: [
        "*://*.tiktokcdn.com/*",
        "*://*.tiktokv.com/*",
        "*://*.cdninstagram.com/*",
        "*://v.redd.it/*",
        "*://*/*.mp4*",
        "*://*/*.webm*",
        "*://*/*.m3u8*",
      ],
    }
  );
}

chrome.tabs.onRemoved.addListener((tabId) => {
  void (async () => {
    const key = String(tabId);
    const { tabMediaStreams = {} } = await getSessionState(["tabMediaStreams"]);
    if (Object.prototype.hasOwnProperty.call(tabMediaStreams, key)) {
      delete tabMediaStreams[key];
      await setSessionState({ tabMediaStreams });
    }
  })();
});

// --- Alarms & Lifecycle ---

async function ensureHealthAlarm() {
  try {
    const existing = await chrome.alarms.get(HEALTH_ALARM_NAME);
    if (!existing) {
      chrome.alarms.create(HEALTH_ALARM_NAME, { periodInMinutes: HEALTH_ALARM_PERIOD_MIN });
    }
  } catch (_) {}
}

async function setupContextMenus() {
  try {
    await chrome.contextMenus.removeAll();
    chrome.contextMenus.create({
      id: "rust-wallpaper-root",
      title: "RustWallpaper: Set as Live Wallpaper",
      contexts: ["video", "image", "link"],
    });
    chrome.contextMenus.create({
      id: "set-media-wallpaper",
      parentId: "rust-wallpaper-root",
      title: "Apply to Desktop Wallpaper",
      contexts: ["video", "image", "link"],
    });
    chrome.contextMenus.create({
      id: "set-media-wallpaper-primary",
      parentId: "rust-wallpaper-root",
      title: "Apply to Primary Monitor Only",
      contexts: ["video", "image", "link"],
    });
    chrome.contextMenus.create({
      id: "save-media-library",
      parentId: "rust-wallpaper-root",
      title: "Save to Library Only",
      contexts: ["video", "image", "link"],
    });
  } catch (_) {}
}

chrome.runtime.onInstalled.addListener(() => {
  void (async () => {
    await setupContextMenus();
    await ensureHealthAlarm();
    await checkDaemonHealth();
  })();
});

chrome.runtime.onStartup.addListener(() => {
  void (async () => {
    await setupContextMenus();
    await ensureHealthAlarm();
    await checkDaemonHealth();
  })();
});

chrome.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name === HEALTH_ALARM_NAME) {
    void checkDaemonHealth();
  }
});

// --- Connection Health Monitoring ---

async function checkDaemonHealth() {
  const { daemonOnline: prevOnline = false } = await getSessionState(["daemonOnline"]);
  let online = false;

  const controller = new AbortController();
  const timeoutId = setTimeout(() => controller.abort(), API_TIMEOUT_MS);
  try {
    const resp = await fetch(`${API_BASE}/api/status`, {
      cache: "no-store",
      signal: controller.signal,
    });
    online = resp.ok;
  } catch (_) {
    online = false;
  } finally {
    clearTimeout(timeoutId);
  }

  await setSessionState({
    daemonOnline: online,
    lastHealthCheck: Date.now(),
  });
  await updateBadge(online);

  if (online !== prevOnline) {
    try {
      await chrome.runtime.sendMessage({
        action: "HEALTH_UPDATE",
        online,
      });
    } catch (_) {}
  }

  return online;
}

// --- Toast & Notification Helpers ---

async function sendToastToTab(tabId, text, status = "info") {
  if (typeof tabId !== "number" || tabId < 0) return;
  try {
    await chrome.tabs.sendMessage(tabId, {
      action: "SHOW_TOAST",
      text,
      status,
    });
  } catch (_) {}
}

function notifyUser(title, message) {
  try {
    chrome.notifications.create({
      type: "basic",
      iconUrl: "icons/icon-128.png",
      title,
      message,
      priority: 1,
    });
  } catch (_) {}
}

// --- Context Menu Handler ---

chrome.contextMenus.onClicked.addListener((info, tab) => {
  void (async () => {
    let mediaUrl = info.srcUrl || info.linkUrl;
    if (!mediaUrl && info.pageUrl) {
      mediaUrl = info.pageUrl;
    }

    const tabId = tab && typeof tab.id === "number" ? tab.id : null;

    if (!mediaUrl) {
      await sendToastToTab(tabId, "Could not detect a media URL here.", "error");
      notifyUser("No Media Detected", "Could not determine a direct media URL from this page element.");
      return;
    }

    const apply = info.menuItemId !== "save-media-library";
    let monitor = null;
    if (info.menuItemId === "set-media-wallpaper-primary") {
      monitor = "primary";
    } else {
      const stored = await chrome.storage.local.get(["targetMonitor"]);
      monitor = stored.targetMonitor || null;
    }

    const title = tab && tab.title ? tab.title : "Web Wallpaper";
    await sendWallpaperWithRetry(mediaUrl, title, monitor, apply, tabId, true);
  })();
});

// --- Media Scanning & Deduplication ---

function normalizeMediaUrl(rawUrl) {
  if (!rawUrl || typeof rawUrl !== "string") return "";
  try {
    const parsed = new URL(rawUrl);
    parsed.hash = "";
    return parsed.href;
  } catch (_) {
    return rawUrl.trim();
  }
}

function extractHostname(url) {
  try {
    return new URL(url).hostname || "";
  } catch (_) {
    return "";
  }
}

function guessTitleFromUrl(url, fallback) {
  try {
    const pathname = new URL(url).pathname;
    const file = pathname.split("/").pop() || "";
    const stem = file.replace(/\.[^.]+$/, "").replace(/[_-]+/g, " ").trim();
    if (stem) return stem;
  } catch (_) {}
  return fallback || "Web Media";
}

async function scanActiveTabMedia() {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  if (!tab || typeof tab.id !== "number" || !tab.url) {
    return { success: true, hostname: "", restricted: true, items: [] };
  }

  const restricted = RESTRICTED_URL_RE.test(tab.url);
  const hostname = restricted ? "" : extractHostname(tab.url);

  if (restricted) {
    return { success: true, hostname, restricted: true, items: [] };
  }

  let pageItems = [];
  try {
    const response = await chrome.tabs.sendMessage(tab.id, { action: "SCAN_PAGE_MEDIA" });
    if (response && Array.isArray(response.items)) {
      pageItems = response.items;
    }
  } catch (_) {
    // Content script may not be loaded on this page (e.g. Chrome Web Store or before reload)
  }

  const { tabMediaStreams = {} } = await getSessionState(["tabMediaStreams"]);
  const captured = Array.isArray(tabMediaStreams[String(tab.id)])
    ? tabMediaStreams[String(tab.id)]
    : [];

  const merged = [];
  const seen = new Set();

  for (const item of pageItems) {
    if (!item || !item.url) continue;
    const norm = normalizeMediaUrl(item.url);
    if (!norm || seen.has(norm)) continue;
    seen.add(norm);
    merged.push({
      url: item.url,
      title: item.title || guessTitleFromUrl(item.url, tab.title),
      type: item.type || "media",
      source: item.source || "page",
      dimensions: item.dimensions || null,
    });
  }

  for (const stream of captured) {
    if (!stream || !stream.url) continue;
    const norm = normalizeMediaUrl(stream.url);
    if (!norm || seen.has(norm)) continue;
    seen.add(norm);
    merged.push({
      url: stream.url,
      title: guessTitleFromUrl(stream.url, tab.title || "Captured Stream"),
      type: stream.type || "video",
      source: "network",
      dimensions: null,
    });
  }

  return { success: true, hostname, restricted: false, items: merged };
}

// --- Settings Helpers ---

async function getSettings() {
  const stored = await chrome.storage.local.get([
    "hoverBadgesEnabled",
    "disabledHosts",
    "targetMonitor",
    "autoImportZipDownloads",
    "deleteZipAfterImport",
    "autoImportIconPacks",
    "autoImportWidgetPacks",
  ]);
  return {
    hoverBadgesEnabled:
      typeof stored.hoverBadgesEnabled === "boolean"
        ? stored.hoverBadgesEnabled
        : DEFAULT_SETTINGS.hoverBadgesEnabled,
    disabledHosts: Array.isArray(stored.disabledHosts)
      ? stored.disabledHosts
      : DEFAULT_SETTINGS.disabledHosts,
    targetMonitor:
      typeof stored.targetMonitor === "string" && !stored.targetMonitor.startsWith("hw:")
        ? stored.targetMonitor
        : DEFAULT_SETTINGS.targetMonitor,
    autoImportZipDownloads:
      typeof stored.autoImportZipDownloads === "boolean"
        ? stored.autoImportZipDownloads
        : DEFAULT_SETTINGS.autoImportZipDownloads,
    deleteZipAfterImport:
      typeof stored.deleteZipAfterImport === "boolean"
        ? stored.deleteZipAfterImport
        : DEFAULT_SETTINGS.deleteZipAfterImport,
    autoImportIconPacks:
      typeof stored.autoImportIconPacks === "boolean"
        ? stored.autoImportIconPacks
        : DEFAULT_SETTINGS.autoImportIconPacks,
    autoImportWidgetPacks:
      typeof stored.autoImportWidgetPacks === "boolean"
        ? stored.autoImportWidgetPacks
        : DEFAULT_SETTINGS.autoImportWidgetPacks,
  };
}

async function updateSettings(patch) {
  const current = await getSettings();
  const next = {
    hoverBadgesEnabled:
      typeof patch.hoverBadgesEnabled === "boolean"
        ? patch.hoverBadgesEnabled
        : current.hoverBadgesEnabled,
    disabledHosts: Array.isArray(patch.disabledHosts)
      ? patch.disabledHosts
      : current.disabledHosts,
    targetMonitor:
      typeof patch.targetMonitor === "string"
        ? patch.targetMonitor
        : current.targetMonitor,
    autoImportZipDownloads:
      typeof patch.autoImportZipDownloads === "boolean"
        ? patch.autoImportZipDownloads
        : current.autoImportZipDownloads,
    deleteZipAfterImport:
      typeof patch.deleteZipAfterImport === "boolean"
        ? patch.deleteZipAfterImport
        : current.deleteZipAfterImport,
    autoImportIconPacks:
      typeof patch.autoImportIconPacks === "boolean"
        ? patch.autoImportIconPacks
        : current.autoImportIconPacks,
    autoImportWidgetPacks:
      typeof patch.autoImportWidgetPacks === "boolean"
        ? patch.autoImportWidgetPacks
        : current.autoImportWidgetPacks,
  };
  await chrome.storage.local.set(next);
  return next;
}

// --- Message Router ---

chrome.runtime.onMessage.addListener((message, sender, sendResponse) => {
  if (!message || !message.action) {
    sendResponse({ success: false, error: "Invalid message" });
    return false;
  }

  if (message.action === "GET_CAPTURED_MEDIA") {
    void (async () => {
      const tabId = sender.tab ? sender.tab.id : message.tabId ?? null;
      const { tabMediaStreams = {}, daemonOnline = false } = await getSessionState([
        "tabMediaStreams",
        "daemonOnline",
      ]);
      const media = tabId !== null ? tabMediaStreams[String(tabId)] || [] : [];
      sendResponse({ success: true, media, daemonOnline });
    })();
    return true;
  }

  if (message.action === "PAIR_EXTENSION") {
    void (async () => {
      const result = await pairWithDaemon(message.code);
      sendResponse(result);
    })();
    return true;
  }

  if (message.action === "UNPAIR_EXTENSION") {
    void (async () => {
      await clearAuthToken();
      sendResponse({ success: true });
    })();
    return true;
  }

  if (message.action === "CHECK_STATUS") {
    void (async () => {
      const paired = Boolean(await getAuthToken());
      const online = await checkDaemonHealth();
      if (!online) {
        sendResponse({
          success: false,
          error: "RustWallpaper daemon is not running on 127.0.0.1:24242",
          daemonOnline: false,
          paired,
        });
        return;
      }

      const controller = new AbortController();
      const timeoutId = setTimeout(() => controller.abort(), API_TIMEOUT_MS);
      try {
        const resp = await fetch(`${API_BASE}/api/status`, {
          cache: "no-store",
          signal: controller.signal,
        });
        if (!resp.ok) throw new Error(`HTTP ${resp.status}`);
        const data = await resp.json();
        sendResponse({ success: true, data, daemonOnline: true, paired });
      } catch (err) {
        sendResponse({ success: false, error: err.message, daemonOnline: false, paired });
      } finally {
        clearTimeout(timeoutId);
      }
    })();
    return true;
  }

  if (message.action === "CHECK_HEALTH") {
    void (async () => {
      const online = await checkDaemonHealth();
      sendResponse({ online });
    })();
    return true;
  }

  if (message.action === "SCAN_TAB_MEDIA") {
    void (async () => {
      try {
        const result = await scanActiveTabMedia();
        sendResponse(result);
      } catch (err) {
        sendResponse({
          success: false,
          hostname: "",
          restricted: false,
          items: [],
          error: err.message,
        });
      }
    })();
    return true;
  }

  if (message.action === "SET_WALLPAPER") {
    void (async () => {
      let targetUrl = message.url;
      const tabId = sender.tab ? sender.tab.id : message.tabId ?? null;

      if (targetUrl && targetUrl.startsWith("blob:")) {
        const { tabMediaStreams = {} } = await getSessionState(["tabMediaStreams"]);
        const captured = tabId !== null ? tabMediaStreams[String(tabId)] || [] : [];
        if (captured.length > 0) {
          targetUrl = captured[0].url;
        } else {
          sendResponse({
            success: false,
            error: "This site uses blob: URLs for video playback. Try right-clicking the video and using 'Set as Wallpaper' from the context menu instead.",
          });
          return;
        }
      }

      const stored = await chrome.storage.local.get(["targetMonitor"]);
      const monitor = message.monitor || stored.targetMonitor || null;
      const apply = message.apply !== false;
      const showToast = Boolean(sender.tab || message.fromPage);

      const allowBrowserDownloadFallback = Boolean(message.allowBrowserDownloadFallback);

      const result = await sendWallpaperWithRetry(
        targetUrl,
        message.title || "Web Video Wallpaper",
        monitor,
        apply,
        tabId,
        showToast,
        allowBrowserDownloadFallback
      );
      sendResponse(result);
    })();
    return true;
  }

  if (message.action === "SEND_ACTION") {
    void (async () => {
      const token = await getAuthToken();
      if (!token) {
        sendResponse({
          success: false,
          needsPairing: true,
          error: "Extension is not paired. Open the popup and enter a pairing code from RustWallpaper.",
        });
        return;
      }

      const controller = new AbortController();
      const timeoutId = setTimeout(() => controller.abort(), API_TIMEOUT_MS);
      try {
        const headers = {
          "Content-Type": "application/json",
          Authorization: `Bearer ${token}`,
        };

        const payload = { ...(message.payload || {}) };
        if (typeof payload.monitor === "string" && payload.monitor.startsWith("hw:")) {
          payload.monitor = null;
        }

        const resp = await fetch(`${API_BASE}/api/action`, {
          method: "POST",
          headers,
          body: JSON.stringify(payload),
          signal: controller.signal,
        });

        if (resp.status === 401) {
          await clearAuthToken();
          sendResponse({
            success: false,
            needsPairing: true,
            error: "Extension pairing expired or rejected. Please re-pair in the popup.",
          });
          return;
        }

        const data = await resp.json().catch(() => ({}));
        sendResponse({ success: resp.ok, data });
      } catch (err) {
        const isOffline =
          err.name === "AbortError" || (err.message && err.message.includes("Failed to fetch"));
        sendResponse({
          success: false,
          error: isOffline
            ? "RustWallpaper daemon is offline. Please start the RustWallpaper desktop app."
            : err.message,
          daemonOffline: isOffline,
        });
      } finally {
        clearTimeout(timeoutId);
      }
    })();
    return true;
  }

  if (message.action === "GET_SETTINGS") {
    void (async () => {
      const settings = await getSettings();
      sendResponse({ success: true, settings });
    })();
    return true;
  }

  if (message.action === "UPDATE_SETTINGS") {
    void (async () => {
      const settings = await updateSettings(message.settings || {});
      sendResponse({ success: true, settings });
    })();
    return true;
  }

  if (message.action === "IMPORT_ICON_PACK_URL") {
    void (async () => {
      const tabId = sender.tab ? sender.tab.id : message.tabId ?? null;
      const showToast = Boolean(sender.tab || message.fromPage);
      const packUrl = message.url;
      if (!packUrl) {
        sendResponse({ success: false, error: "Missing icon pack URL." });
        return;
      }

      let { daemonOnline = false, lastHealthCheck = 0 } = await getSessionState([
        "daemonOnline",
        "lastHealthCheck",
      ]);
      if (!daemonOnline && Date.now() - lastHealthCheck > 5000) {
        daemonOnline = await checkDaemonHealth();
      }
      if (!daemonOnline) {
        if (showToast) {
          await sendToastToTab(tabId, "RustWallpaper desktop app is offline.", "error");
        }
        sendResponse({
          success: false,
          error: "RustWallpaper daemon is not running. Please start the desktop app.",
          daemonOffline: true,
        });
        return;
      }

      if (showToast) {
        await sendToastToTab(tabId, "Importing icon pack into RustWallpaper...", "info");
      }

      try {
        const payload = {
          url: packUrl,
          page_url: message.page_url || "",
          title: message.title || "Icon Pack",
        };
        const { ok, status, needsPairing, data } = await postLocalJsonWithRetry(
          "/api/icon-pack",
          payload,
          120000
        );
        if (needsPairing) {
          await notifyPairingRequired(tabId);
          sendResponse({
            success: false,
            needsPairing: true,
            error: "Extension is not paired. Open the popup and enter a pairing code.",
          });
          return;
        }
        if (!ok || !data || data.success === false) {
          const errMsg = (data && (data.message || data.error)) || `Server responded with ${status}`;
          if (showToast) {
            await sendToastToTab(tabId, errMsg, "error");
          }
          sendResponse({ success: false, error: errMsg });
          return;
        }

        const packName = data.name || payload.title;
        const iconCount =
          typeof data.icon_count === "number"
            ? data.icon_count
            : Array.isArray(data.icons)
            ? data.icons.length
            : 0;
        notifyUser(
          "Icon Pack Imported",
          `${packName} · ${iconCount} icons — Open Widgets tab to apply`
        );
        if (showToast) {
          await sendToastToTab(
            tabId,
            `Icon Pack Imported: ${packName} (${iconCount} icons)`,
            "success"
          );
        }
        sendResponse({ success: true, data });
      } catch (err) {
        const isOffline =
          err &&
          (err.name === "AbortError" ||
            (err.message && (err.message.includes("Failed to fetch") || err.message.includes("NetworkError"))));
        const errMsg = isOffline
          ? "RustWallpaper daemon is offline. Please start the desktop app."
          : (err && err.message) || "Failed to import icon pack.";
        if (showToast) {
          await sendToastToTab(tabId, errMsg, "error");
        }
        sendResponse({ success: false, error: errMsg, daemonOffline: isOffline });
      }
    })();
    return true;
  }

  if (message.action === "importWidgetPack") {
    void (async () => {
      const tabId = sender.tab ? sender.tab.id : message.tabId ?? null;
      const showToast = Boolean(sender.tab || message.fromPage);
      const packUrl = typeof message.url === "string" ? message.url.trim() : "";
      const packTitle =
        (typeof message.title === "string" && message.title.trim()) || "Widget Pack";

      if (!/^https?:\/\//i.test(packUrl)) {
        const errMsg = "Missing or invalid widget pack URL.";
        notifyUser("Widget Pack Import Failed", errMsg);
        sendResponse({ success: false, error: errMsg });
        return;
      }

      let { daemonOnline = false, lastHealthCheck = 0 } = await getSessionState([
        "daemonOnline",
        "lastHealthCheck",
      ]);
      if (!daemonOnline && Date.now() - lastHealthCheck > 5000) {
        daemonOnline = await checkDaemonHealth();
      }
      if (!daemonOnline) {
        const errMsg = "RustWallpaper daemon is not running. Please start the desktop app.";
        notifyUser("RustWallpaper Not Running", errMsg);
        if (showToast) {
          await sendToastToTab(tabId, "RustWallpaper desktop app is offline.", "error");
        }
        sendResponse({ success: false, error: errMsg, daemonOffline: true });
        return;
      }

      if (showToast) {
        await sendToastToTab(tabId, "Importing widget pack into RustWallpaper...", "info");
      }

      try {
        const { ok, status, needsPairing, data } = await postLocalJsonWithRetry(
          "/api/widget-pack",
          { url: packUrl, title: packTitle },
          120000
        );
        if (needsPairing) {
          await notifyPairingRequired(tabId);
          sendResponse({
            success: false,
            needsPairing: true,
            error: "Extension is not paired. Open the popup and enter a pairing code.",
          });
          return;
        }
        if (!ok || !data || data.success === false) {
          const errMsg = (data && (data.message || data.error)) || `Server responded with ${status}`;
          notifyUser("Widget Pack Import Failed", errMsg);
          if (showToast) {
            await sendToastToTab(tabId, errMsg, "error");
          }
          sendResponse({ success: false, error: errMsg });
          return;
        }

        await notifyWidgetPackImported(data, packTitle, tabId, showToast);
        sendResponse({ success: true, data });
      } catch (err) {
        const isOffline =
          err &&
          (err.name === "AbortError" ||
            (err.message && (err.message.includes("Failed to fetch") || err.message.includes("NetworkError"))));
        const errMsg = isOffline
          ? "RustWallpaper daemon is offline. Please start the desktop app."
          : (err && err.message) || "Failed to import widget pack.";
        notifyUser(
          isOffline ? "RustWallpaper Not Running" : "Widget Pack Import Failed",
          errMsg
        );
        if (showToast) {
          await sendToastToTab(tabId, errMsg, "error");
        }
        sendResponse({ success: false, error: errMsg, daemonOffline: isOffline });
      }
    })();
    return true;
  }

  if (message.action === "CLEAR_HISTORY") {
    void (async () => {
      await chrome.storage.local.set({ wallpaperHistory: [] });
      sendResponse({ success: true });
    })();
    return true;
  }

  return false;
});

// --- Wallpaper Upload & Retry ---

const WALLPAPER_ZIP_HOSTS = [
  "desktophut.com",
  "mylivewallpapers.com",
  "moewalls.com",
  "motionbgs.com",
  "wallpaperwaifu.com",
  "wallpaperswaifu.com",
  "wallhaven.cc",
  "pixabay.com",
  "pexels.com",
  "wallpaperengine",
];

const TRUSTED_VIDEO_DOWNLOAD_HOSTS = [
  "desktophut.com",
  "mylivewallpapers.com",
  "moewalls.com",
  "motionbgs.com",
  "pixabay.com",
  "cdn.pixabay.com",
  "wallpaperwaifu.com",
  "wallpaperswaifu.com",
];

const WALLPAPER_MEDIA_DOWNLOAD_RE = /\.(zip|mp4|webm|mkv|mov|png|jpe?g|webp|bmp)$/i;

function isLikelyWallpaperZipDownload(item) {
  if (!item || !item.filename) return false;
  const filenameLower = item.filename.toLowerCase();
  if (!filenameLower.endsWith(".zip")) return false;

  const sources = [item.finalUrl || "", item.url || "", item.referrer || ""]
    .join(" ")
    .toLowerCase();

  if (WALLPAPER_ZIP_HOSTS.some((host) => sources.includes(host))) {
    return true;
  }

  return /wallpaper|live[-_ ]?wallpaper|scene[-_ ]?pkg/i.test(`${filenameLower} ${sources}`);
}

function isLikelyTrustedVideoDownload(item) {
  if (!item || !item.filename) return false;
  const filenameLower = item.filename.toLowerCase();
  if (!/\.(mp4|webm|mkv|mov)$/i.test(filenameLower)) return false;

  const sources = [item.finalUrl || "", item.url || "", item.referrer || ""]
    .join(" ")
    .toLowerCase();
  return TRUSTED_VIDEO_DOWNLOAD_HOSTS.some((host) => sources.includes(host));
}

const ICON_PACK_ARCHIVE_RE = /\.(zip|rar|7z)$/i;

function isLikelyIconPackDownload(item) {
  if (!item || !item.filename) return false;
  const filenameLower = item.filename.toLowerCase();
  if (!ICON_PACK_ARCHIVE_RE.test(filenameLower)) return false;

  const sources = [item.finalUrl || "", item.url || "", item.referrer || ""]
    .join(" ")
    .toLowerCase();

  if (
    sources.includes("vsthemes.org/en/icon") ||
    /vsthemes\.org\/[^/]+\/icon\//i.test(sources) ||
    sources.includes("icon-icons.com") ||
    sources.includes("icons8.com") ||
    sources.includes("flaticon.com") ||
    sources.includes("deviantart.com")
  ) {
    return true;
  }

  return /(?:icon|ico|pack|curs)/i.test(filenameLower);
}

function deriveTitleFromDownload(item, fallback = "Web Wallpaper") {
  const rawPath = (item && item.filename) || "";
  const baseName = rawPath.split(/[\\/]/).pop() || "";
  let stem = baseName.replace(/\.(rmskin|zip|rar|7z|mp4|webm|mkv|mov)$/i, "");
  stem = stem.replace(/^[a-z0-9]{8,12}-/i, "");
  stem = stem.replace(/^mylivewallpapers-com-/i, "");
  const cleaned = stem.replace(/[-_]+/g, " ").replace(/\s+/g, " ").trim();
  if (!cleaned) return fallback;
  return cleaned.replace(/\b[a-z]/g, (ch) => ch.toUpperCase());
}

async function postLocalJsonWithRetry(endpoint, payload, timeoutMs = 120000) {
  const token = await getAuthToken();
  if (!token) {
    return {
      ok: false,
      status: 401,
      needsPairing: true,
      data: { message: "Extension is not paired with RustWallpaper." },
    };
  }

  const controller = new AbortController();
  const timeoutId = setTimeout(() => controller.abort(), timeoutMs);
  try {
    const headers = {
      "Content-Type": "application/json",
      Authorization: `Bearer ${token}`,
    };

    const resp = await fetch(`${API_BASE}${endpoint}`, {
      method: "POST",
      headers,
      body: JSON.stringify(payload),
      signal: controller.signal,
    });

    if (resp.status === 401) {
      await clearAuthToken();
      const data = await resp.json().catch(() => ({}));
      return { ok: false, status: 401, needsPairing: true, data };
    }

    const data = await resp.json().catch(() => ({}));
    return { ok: resp.ok, status: resp.status, data };
  } finally {
    clearTimeout(timeoutId);
  }
}

async function cleanupCompletedDownload(downloadId, shouldDelete) {
  if (!shouldDelete || !chrome.downloads) return;
  try {
    await chrome.downloads.removeFile(downloadId);
  } catch (_) {}
  try {
    await chrome.downloads.erase({ id: downloadId });
  } catch (_) {}
}

async function notifyIconPackImported(resData, fallbackName) {
  const packName = (resData && resData.name) || fallbackName || "Icon Pack";
  const iconCount =
    resData && typeof resData.icon_count === "number"
      ? resData.icon_count
      : Array.isArray(resData && resData.icons)
      ? resData.icons.length
      : 0;

  notifyUser(
    "Icon Pack Imported",
    `${packName} · ${iconCount} icons — Open Widgets tab to apply`
  );

  try {
    const [activeTab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (activeTab && activeTab.id) {
      await sendToastToTab(
        activeTab.id,
        `Icon Pack Imported: ${packName} (${iconCount} icons)`,
        "success"
      );
    }
  } catch (_) {}
}

async function notifyPairingRequired(tabId = null) {
  notifyUser(
    "RustWallpaper Pairing Required",
    "Click the RustWallpaper extension icon and enter a pairing code from Desktop -> Extension."
  );
  try {
    let targetTabId = tabId;
    if (typeof targetTabId !== "number") {
      const [activeTab] = await chrome.tabs.query({ active: true, currentWindow: true });
      targetTabId = activeTab && typeof activeTab.id === "number" ? activeTab.id : null;
    }
    if (typeof targetTabId === "number") {
      await sendToastToTab(
        targetTabId,
        "Pair RustWallpaper extension in popup first.",
        "error"
      );
    }
  } catch (_) {}
}

async function tryImportLocalIconPack(item, downloadId, deleteAfterImport) {
  const iconPayload = {
    path: item.filename,
    name: deriveTitleFromDownload(item, "Icon Pack"),
    source_url: item.finalUrl || item.url || "",
    referrer: item.referrer || "",
    only_if_icon_pack: true,
  };

  const { ok, needsPairing, data: resData } = await postLocalJsonWithRetry(
    "/api/icon-pack/import-local",
    iconPayload,
    120000
  );
  if (needsPairing) {
    await notifyPairingRequired();
    return { imported: false, ignored: false, needsPairing: true };
  }
  if (resData && resData.ignored) {
    return { imported: false, ignored: true };
  }
  if (!ok || !resData || resData.success === false) {
    return { imported: false, ignored: false };
  }

  await notifyIconPackImported(resData, iconPayload.name);
  await cleanupCompletedDownload(downloadId, deleteAfterImport);
  return { imported: true, ignored: false };
}

async function notifyWidgetPackImported(resData, fallbackName, tabId = null, showToast = true) {
  const pack = (resData && resData.pack) || resData || {};
  const packName = pack.name || fallbackName || "Widget Pack";
  const filesCount = typeof pack.files_count === "number" ? pack.files_count : null;
  const details = filesCount !== null ? `${packName} · ${filesCount} files` : packName;

  notifyUser("Widget Pack Imported", `${details} — Open Widgets tab to view`);

  if (!showToast) return;
  try {
    let targetTabId = tabId;
    if (typeof targetTabId !== "number") {
      const [activeTab] = await chrome.tabs.query({ active: true, currentWindow: true });
      targetTabId = activeTab && typeof activeTab.id === "number" ? activeTab.id : null;
    }
    if (typeof targetTabId === "number") {
      await sendToastToTab(targetTabId, `Widget Pack Imported: ${packName}`, "success");
    }
  } catch (_) {}
}

async function tryImportLocalWidgetPack(item, downloadId, deleteAfterImport) {
  const payload = {
    path: item.filename,
    title: deriveTitleFromDownload(item, "Widget Pack"),
    source_url: item.finalUrl || item.url || "",
  };

  try {
    const { ok, status, needsPairing, data: resData } = await postLocalJsonWithRetry(
      "/api/widget-pack/import-local",
      payload,
      120000
    );
    if (needsPairing) {
      await notifyPairingRequired();
      return { imported: false, needsPairing: true };
    }
    if (!ok || !resData || resData.success === false) {
      const errMsg =
        (resData && (resData.message || resData.error)) || `Server responded with ${status}`;
      notifyUser("Widget Pack Import Failed", errMsg);
      return { imported: false };
    }

    await notifyWidgetPackImported(resData, payload.title);
    await cleanupCompletedDownload(downloadId, deleteAfterImport);
    return { imported: true };
  } catch (err) {
    const isOffline =
      err &&
      (err.name === "AbortError" ||
        (err.message && (err.message.includes("Failed to fetch") || err.message.includes("NetworkError"))));
    notifyUser(
      isOffline ? "RustWallpaper Not Running" : "Widget Pack Import Failed",
      isOffline
        ? "RustWallpaper daemon is offline. Please start the desktop app."
        : (err && err.message) || "Failed to import local widget pack."
    );
    return { imported: false };
  }
}

async function handleCompletedDownload(downloadId) {
  try {
    const stored = await chrome.storage.local.get([
      "autoImportZipDownloads",
      "autoApplyZipDownloads",
      "deleteZipAfterImport",
      "autoImportIconPacks",
      "autoImportWidgetPacks",
      "targetMonitor",
    ]);
    const autoImportZip =
      stored.autoImportZipDownloads !== undefined
        ? Boolean(stored.autoImportZipDownloads)
        : DEFAULT_SETTINGS.autoImportZipDownloads;
    const autoImportIconPacks =
      stored.autoImportIconPacks !== undefined
        ? Boolean(stored.autoImportIconPacks)
        : DEFAULT_SETTINGS.autoImportIconPacks;
    const autoImportWidgetPacks =
      stored.autoImportWidgetPacks !== undefined
        ? Boolean(stored.autoImportWidgetPacks)
        : DEFAULT_SETTINGS.autoImportWidgetPacks;
    const deleteZipAfterImport =
      stored.deleteZipAfterImport !== undefined
        ? Boolean(stored.deleteZipAfterImport)
        : DEFAULT_SETTINGS.deleteZipAfterImport;
    if (!autoImportZip && !autoImportIconPacks && !autoImportWidgetPacks) return;

    const { processedDownloadIds = [] } = await getSessionState(["processedDownloadIds"]);
    if (processedDownloadIds.includes(downloadId)) return;

    const results = await chrome.downloads.search({ id: downloadId });
    const item = results && results[0];
    if (!item || !item.filename) {
      return;
    }

    const isRmSkin = /\.rmskin$/i.test(item.filename);
    if (
      !isRmSkin &&
      !ICON_PACK_ARCHIVE_RE.test(item.filename) &&
      !WALLPAPER_MEDIA_DOWNLOAD_RE.test(item.filename)
    ) {
      return;
    }

    if (isRmSkin) {
      if (!autoImportWidgetPacks) return;
      const nextIds = [downloadId, ...processedDownloadIds].slice(0, 50);
      await setSessionState({ processedDownloadIds: nextIds });

      let { daemonOnline = false } = await getSessionState(["daemonOnline"]);
      if (!daemonOnline) {
        daemonOnline = await checkDaemonHealth();
      }
      if (!daemonOnline) return;

      await tryImportLocalWidgetPack(item, downloadId, deleteZipAfterImport);
      return;
    }

    const { extensionInitiatedDownloads = {} } = await getSessionState([
      "extensionInitiatedDownloads",
    ]);
    const initiatedMeta = extensionInitiatedDownloads[String(downloadId)] || null;
    if (initiatedMeta) {
      const updated = { ...extensionInitiatedDownloads };
      delete updated[String(downloadId)];
      await setSessionState({ extensionInitiatedDownloads: updated });
    }

    const isZip = /\.zip$/i.test(item.filename);
    const isVideoExt = /\.(mp4|webm|mkv|mov)$/i.test(item.filename);
    const isImageExt = /\.(png|jpe?g|webp|bmp)$/i.test(item.filename);
    const isTrustedVideo =
      (Boolean(initiatedMeta) && (isVideoExt || isImageExt)) || isLikelyTrustedVideoDownload(item);
    const likelyIconPack = !initiatedMeta && isLikelyIconPackDownload(item);
    if (!likelyIconPack && !isZip && !isTrustedVideo) {
      return;
    }
    if (likelyIconPack && !autoImportIconPacks && !(isZip && autoImportZip)) {
      return;
    }
    if ((isZip || isTrustedVideo) && !likelyIconPack && !autoImportZip && !initiatedMeta) {
      return;
    }

    const nextIds = [downloadId, ...processedDownloadIds].slice(0, 50);
    await setSessionState({ processedDownloadIds: nextIds });

    let { daemonOnline = false } = await getSessionState(["daemonOnline"]);
    if (!daemonOnline) {
      daemonOnline = await checkDaemonHealth();
    }
    if (!daemonOnline) return;

    if (likelyIconPack && autoImportIconPacks) {
      const iconResult = await tryImportLocalIconPack(item, downloadId, deleteZipAfterImport);
      if (iconResult.imported || !isZip || !autoImportZip || !isLikelyWallpaperZipDownload(item)) {
        return;
      }
    }

    if (!isZip && !isTrustedVideo) return;

    if (autoImportZip || initiatedMeta) {
      const autoApply =
        initiatedMeta && typeof initiatedMeta.apply === "boolean"
          ? initiatedMeta.apply
          : stored.autoApplyZipDownloads !== undefined
          ? Boolean(stored.autoApplyZipDownloads)
          : DEFAULT_SETTINGS.autoApplyZipDownloads;
      const rawMonitor = (initiatedMeta && initiatedMeta.monitor) || stored.targetMonitor || null;
      const cleanMonitor =
        rawMonitor && rawMonitor !== "all" && !(typeof rawMonitor === "string" && rawMonitor.startsWith("hw:"))
          ? rawMonitor
          : null;

      const payload = {
        path: item.filename,
        source_url: item.finalUrl || item.url || "",
        referrer: item.referrer || "",
        title: (initiatedMeta && initiatedMeta.title) || deriveTitleFromDownload(item),
        monitor: cleanMonitor,
        apply: autoApply,
        only_if_wallpaper_zip: isZip && !initiatedMeta,
      };

      const { ok, needsPairing, data: resData } = await postLocalJsonWithRetry(
        "/api/import-local",
        payload,
        120000
      );

      if (needsPairing) {
        const toastTabId = initiatedMeta && initiatedMeta.tabId ? initiatedMeta.tabId : null;
        await notifyPairingRequired(toastTabId);
        return;
      }

      if (resData && resData.ignored) {
        if (autoImportIconPacks && ICON_PACK_ARCHIVE_RE.test(item.filename)) {
          await tryImportLocalIconPack(item, downloadId, deleteZipAfterImport);
        }
        return;
      }

      if (!ok || !resData || !resData.success) {
        return;
      }

      const mediaType =
        resData.media_type === "image"
          ? "Image"
          : resData.media_type === "scene"
          ? "4K Scene"
          : "Video";
      const resolution = resData.resolution || "Resolution unavailable";
      const resolvedTitle = resData.title || payload.title;
      const applied = resData.applied === true;
      const summary = `${resolvedTitle} · ${mediaType} · ${resolution}`;

      notifyUser(
        applied
          ? isZip
            ? "Wallpaper Imported from ZIP"
            : "Wallpaper Imported"
          : "Wallpaper Saved to Library",
        summary
      );

      try {
        const toastTabId = initiatedMeta && initiatedMeta.tabId ? initiatedMeta.tabId : null;
        const targetTabId =
          toastTabId ||
          ((await chrome.tabs.query({ active: true, currentWindow: true }))[0] || {}).id;
        if (targetTabId) {
          await sendToastToTab(
            targetTabId,
            applied
              ? `Imported & applied: ${resolvedTitle}`
              : `Saved to library: ${resolvedTitle}`,
            "success"
          );
        }
      } catch (_) {}

      await saveToHistory({
        url: item.finalUrl || item.url || resData.source || item.filename,
        resolvedSource: resData.source || null,
        title: resolvedTitle,
        mediaType: resData.media_type || "video",
        resolution,
        width: resData.width || null,
        height: resData.height || null,
        timestamp: Date.now(),
      });
      await cleanupCompletedDownload(downloadId, deleteZipAfterImport);
      return;
    }

    if (autoImportIconPacks) {
      await tryImportLocalIconPack(item, downloadId, deleteZipAfterImport);
    }
  } catch (_) {}
}

if (chrome.downloads && chrome.downloads.onChanged) {
  chrome.downloads.onChanged.addListener((delta) => {
    if (delta && delta.state && delta.state.current === "complete") {
      void handleCompletedDownload(delta.id);
    }
  });
}

function shouldTryBrowserDownloadFallback(url, allowFallback) {
  if (allowFallback) return true;
  const lower = (url || "").toLowerCase();
  return TRUSTED_VIDEO_DOWNLOAD_HOSTS.some((host) => lower.includes(host));
}

async function triggerBrowserDownloadFallback(url, title, monitor, apply, tabId, showToast) {
  if (!chrome.downloads || !chrome.downloads.download) return null;
  try {
    const downloadId = await chrome.downloads.download({
      url,
      conflictAction: "uniquify",
    });
    if (typeof downloadId !== "number") return null;

    const { extensionInitiatedDownloads = {} } = await getSessionState([
      "extensionInitiatedDownloads",
    ]);
    extensionInitiatedDownloads[String(downloadId)] = {
      title: title || "Web Wallpaper",
      monitor: monitor || null,
      apply: apply !== false,
      tabId: tabId ?? null,
      startedAt: Date.now(),
    };
    await setSessionState({ extensionInitiatedDownloads });

    if (showToast) {
      await sendToastToTab(
        tabId,
        "Downloading via browser — will auto-apply when done...",
        "info"
      );
    }
    notifyUser(
      "Downloading via Browser",
      "RustWallpaper will automatically import and apply when finished."
    );
    return {
      success: true,
      viaBrowserDownload: true,
      data: {
        media_type: "video",
        resolution: "Browser download",
        applied: apply !== false,
      },
      message: "Downloading via browser; will auto-import on completion.",
    };
  } catch (_) {
    return null;
  }
}

async function sendWallpaperWithRetry(
  url,
  title,
  monitor,
  apply = true,
  tabId = null,
  showToast = false,
  allowBrowserDownloadFallback = false
) {
  let { daemonOnline = false, lastHealthCheck = 0 } = await getSessionState([
    "daemonOnline",
    "lastHealthCheck",
  ]);

  if (!daemonOnline && Date.now() - lastHealthCheck > 5000) {
    daemonOnline = await checkDaemonHealth();
  }

  if (!daemonOnline) {
    if (showToast) {
      await sendToastToTab(tabId, "RustWallpaper desktop app is offline.", "error");
    }
    notifyUser(
      "RustWallpaper Not Running",
      "Please start the RustWallpaper desktop app, then try again."
    );
    return {
      success: false,
      error: "RustWallpaper daemon is not running. Please start the desktop app.",
      daemonOffline: true,
    };
  }

  if (showToast) {
    await sendToastToTab(
      tabId,
      apply ? "Sending media to RustWallpaper..." : "Saving media to RustWallpaper library...",
      "info"
    );
  }
  notifyUser(
    apply ? "Downloading Wallpaper..." : "Saving to Library...",
    "Sending live media to RustWallpaper engine."
  );

  let lastError = null;

  for (let attempt = 0; attempt <= MAX_RETRY_ATTEMPTS; attempt++) {
    let requestTimeoutId;
    try {
      const cleanMonitor =
        monitor && monitor !== "all" && !(typeof monitor === "string" && monitor.startsWith("hw:"))
          ? monitor
          : null;
      const payload = {
        url,
        title: title || "Web Wallpaper",
        monitor: cleanMonitor,
        apply,
      };

      const controller = new AbortController();
      requestTimeoutId = setTimeout(() => controller.abort(), 180000);

      const token = await getAuthToken();
      if (!token) {
        clearTimeout(requestTimeoutId);
        if (showToast) {
          await sendToastToTab(tabId, "Pair extension in popup first.", "error");
        }
        notifyUser(
          "Pairing Required",
          "Open the RustWallpaper extension popup and enter a pairing code from the desktop app."
        );
        return {
          success: false,
          needsPairing: true,
          error: "Extension is not paired. Open the popup and enter a pairing code.",
        };
      }

      const headers = {
        "Content-Type": "application/json",
        Authorization: `Bearer ${token}`,
      };

      const response = await fetch(`${API_BASE}/api/wallpaper`, {
        method: "POST",
        headers,
        body: JSON.stringify(payload),
        signal: controller.signal,
      });

      clearTimeout(requestTimeoutId);
      requestTimeoutId = undefined;

      if (response.status === 401) {
        await clearAuthToken();
        if (showToast) {
          await sendToastToTab(tabId, "Extension pairing required (401).", "error");
        }
        notifyUser(
          "Pairing Required",
          "Your extension token was rejected. Open the extension popup to re-pair."
        );
        return {
          success: false,
          needsPairing: true,
          error: "Extension is not paired (401). Enter a new pairing code in the popup.",
        };
      }

      if (!response.ok) {
        const errData = await response.json().catch(() => ({}));
        const msg = errData.message || `Server responded with ${response.status}`;
        const downloaded = errData.downloaded === true;
        const mediaType = errData.media_type === "image" ? "Image" : "Video";
        const resolution =
          errData.width && errData.height
            ? `${errData.width} x ${errData.height}`
            : "Resolution unavailable";

        if (downloaded) {
          await saveToHistory({
            url,
            resolvedSource: errData.source || null,
            title: errData.title || title,
            mediaType: errData.media_type || "video",
            resolution,
            width: errData.width || null,
            height: errData.height || null,
            timestamp: Date.now(),
          });
          if (showToast) {
            await sendToastToTab(tabId, `Downloaded (${resolution}) - not applied`, "error");
          }
          notifyUser("Wallpaper Downloaded (Not Applied)", `${mediaType} · ${resolution}. ${msg}`);
          return {
            success: false,
            error: msg,
            downloaded: true,
            data: { ...errData, resolution },
          };
        }

        if (response.status >= 400 && response.status < 500) {
          if (
            (response.status === 403 || response.status === 422) &&
            shouldTryBrowserDownloadFallback(url, allowBrowserDownloadFallback)
          ) {
            const fallbackRes = await triggerBrowserDownloadFallback(
              url,
              title,
              monitor,
              apply,
              tabId,
              showToast
            );
            if (fallbackRes) return fallbackRes;
          }
          if (showToast) {
            await sendToastToTab(tabId, msg, "error");
          }
          notifyUser("Failed to Download Wallpaper", msg);
          return { success: false, error: msg };
        }
        if (
          response.status === 502 &&
          shouldTryBrowserDownloadFallback(url, allowBrowserDownloadFallback)
        ) {
          const fallbackRes = await triggerBrowserDownloadFallback(
            url,
            title,
            monitor,
            apply,
            tabId,
            showToast
          );
          if (fallbackRes) return fallbackRes;
        }
        lastError = msg;
        continue;
      }

      const resData = await response.json();
      const dimensions = resData.resolution || "Resolution unavailable";
      const mediaType =
        resData.media_type === "image"
          ? "Image"
          : resData.media_type === "scene"
          ? "4K Scene"
          : "Video";
      const resultSummary = `${mediaType} · ${dimensions}`;
      const applied = resData.applied === true;

      if (showToast) {
        await sendToastToTab(
          tabId,
          applied ? `Applied ${resultSummary}` : `Saved ${resultSummary} to library`,
          "success"
        );
      }
      notifyUser(
        applied ? "Wallpaper Applied" : "Wallpaper Saved",
        `${resultSummary}${applied ? (monitor ? ` · ${monitor}` : " · All monitors") : " · Saved to library"}.`
      );

      await saveToHistory({
        url,
        resolvedSource: resData.source || null,
        title: resData.title || title,
        mediaType: resData.media_type || "video",
        resolution: resData.resolution || null,
        width: resData.width || null,
        height: resData.height || null,
        timestamp: Date.now(),
      });

      return {
        success: true,
        data: resData,
        message: applied
          ? `${resultSummary} applied successfully.`
          : `${resultSummary} downloaded to the library.`,
      };
    } catch (err) {
      if (requestTimeoutId) clearTimeout(requestTimeoutId);
      const isNetworkError =
        err.name === "AbortError" ||
        (err.message && (err.message.includes("Failed to fetch") || err.message.includes("NetworkError")));

      if (err.name === "AbortError") {
        if (showToast) {
          await sendToastToTab(tabId, "Request timed out. Check library before retrying.", "error");
        }
        return {
          success: false,
          error:
            "The wallpaper request timed out. Check the library before trying again to avoid a duplicate download.",
          timedOut: true,
        };
      }

      if (isNetworkError) {
        await setSessionState({ daemonOnline: false });
        await updateBadge(false);
        if (showToast) {
          await sendToastToTab(tabId, "RustWallpaper desktop app stopped responding.", "error");
        }
        notifyUser(
          "RustWallpaper Not Reachable",
          "The desktop app stopped responding. Make sure RustWallpaper.exe is running."
        );
        return {
          success: false,
          error: "RustWallpaper daemon became unreachable during download.",
          daemonOffline: true,
        };
      }
      lastError = err.message;
    }
  }

  if (showToast) {
    await sendToastToTab(tabId, lastError || "Failed to apply wallpaper.", "error");
  }
  notifyUser("Failed to Apply Wallpaper", lastError || "Unknown error after retries.");
  return { success: false, error: lastError || "Failed after multiple attempts." };
}

async function saveToHistory(item) {
  try {
    const data = await chrome.storage.local.get(["wallpaperHistory"]);
    let history = Array.isArray(data.wallpaperHistory) ? data.wallpaperHistory : [];
    history.unshift(item);
    if (history.length > MAX_HISTORY_ITEMS) {
      history = history.slice(0, MAX_HISTORY_ITEMS);
    }
    await chrome.storage.local.set({ wallpaperHistory: history });
  } catch (_) {}
}
