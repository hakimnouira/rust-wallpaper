/**
 * RustWallpaper Companion - Popup Dashboard Script (Option 3 Minimalist Command)
 * Pure async/await, pure DOM APIs, zero inline handlers.
 */

document.addEventListener("DOMContentLoaded", async () => {
  const statusBadge = document.getElementById("statusBadge");
  const statusText = document.getElementById("statusText");
  const refreshBtn = document.getElementById("refreshBtn");
  const monitorSelect = document.getElementById("monitorSelect");
  const pauseBtn = document.getElementById("pauseBtn");
  const resumeBtn = document.getElementById("resumeBtn");
  const muteBtn = document.getElementById("muteBtn");
  const unmuteBtn = document.getElementById("unmuteBtn");
  const nextBtn = document.getElementById("nextBtn");
  const rescanBtn = document.getElementById("rescanBtn");
  const detectedMediaList = document.getElementById("detectedMediaList");
  const urlInput = document.getElementById("urlInput");
  const applyBtn = document.getElementById("applyBtn");
  const saveBtn = document.getElementById("saveBtn");
  const feedback = document.getElementById("feedback");
  const globalOverlayToggle = document.getElementById("globalOverlayToggle");
  const siteOverlayToggle = document.getElementById("siteOverlayToggle");
  const autoImportZipToggle = document.getElementById("autoImportZipToggle");
  const autoImportIconPacksToggle = document.getElementById("autoImportIconPacksToggle");
  const deleteZipAfterImportToggle = document.getElementById("deleteZipAfterImportToggle");
  const iconPackCard = document.getElementById("iconPackCard");
  const iconPackTitle = document.getElementById("iconPackTitle");
  const importIconPackBtn = document.getElementById("importIconPackBtn");
  const iconPackFeedback = document.getElementById("iconPackFeedback");
  const siteHostLabel = document.getElementById("siteHostLabel");
  const historyList = document.getElementById("historyList");
  const clearHistoryBtn = document.getElementById("clearHistoryBtn");
  const pairingCard = document.getElementById("pairingCard");
  const pairingCodeInput = document.getElementById("pairingCodeInput");
  const pairBtn = document.getElementById("pairBtn");
  const pairingFeedback = document.getElementById("pairingFeedback");

  let activeHostname = "";
  let activeIconPackInfo = null;
  let currentSettings = {
    hoverBadgesEnabled: true,
    disabledHosts: [],
    targetMonitor: "all",
    autoImportZipDownloads: false,
    autoImportIconPacks: false,
    deleteZipAfterImport: false,
  };

  function setPairingVisible(needsPairing, message = "") {
    if (!pairingCard) return;
    pairingCard.style.display = needsPairing ? "block" : "none";
    if (pairingFeedback) {
      pairingFeedback.textContent = message;
      pairingFeedback.className = message ? "msg-feedback error" : "msg-feedback";
    }
  }

  function setFeedback(text, type = "") {
    feedback.textContent = text;
    feedback.className = type ? `msg-feedback ${type}` : "msg-feedback";
  }

  function setDaemonStatus(online) {
    if (online) {
      statusBadge.classList.add("online");
      statusText.textContent = "Online";
    } else {
      statusBadge.classList.remove("online");
      statusText.textContent = "Offline";
    }
  }

  function getSelectedMonitor() {
    return monitorSelect.value === "all" ? null : monitorSelect.value;
  }

  function renderEmptyListItem(container, message) {
    const li = document.createElement("li");
    li.className = "empty-state";
    li.textContent = message;
    container.replaceChildren(li);
  }

  // --- Settings ---

  async function loadSettings() {
    try {
      const res = await chrome.runtime.sendMessage({ action: "GET_SETTINGS" });
      if (res && res.success && res.settings) {
        currentSettings = res.settings;
      }
    } catch (_) {}

    globalOverlayToggle.checked = Boolean(currentSettings.hoverBadgesEnabled);
    if (autoImportZipToggle) {
      autoImportZipToggle.checked =
        currentSettings.autoImportZipDownloads !== undefined
          ? Boolean(currentSettings.autoImportZipDownloads)
          : true;
    }
    if (autoImportIconPacksToggle) {
      autoImportIconPacksToggle.checked =
        currentSettings.autoImportIconPacks !== undefined
          ? Boolean(currentSettings.autoImportIconPacks)
          : true;
    }
    if (deleteZipAfterImportToggle) {
      deleteZipAfterImportToggle.checked = Boolean(currentSettings.deleteZipAfterImport);
    }
    if (currentSettings.targetMonitor) {
      monitorSelect.value = currentSettings.targetMonitor;
    }
    syncSiteToggle();
  }

  function syncSiteToggle() {
    if (!activeHostname) {
      siteHostLabel.textContent = "Unavailable on this page";
      siteOverlayToggle.checked = false;
      siteOverlayToggle.disabled = true;
      return;
    }

    siteHostLabel.textContent = activeHostname;
    siteOverlayToggle.disabled = !currentSettings.hoverBadgesEnabled;
    const isDisabled = currentSettings.disabledHosts.includes(activeHostname);
    siteOverlayToggle.checked = !isDisabled;
  }

  globalOverlayToggle.addEventListener("change", async () => {
    const enabled = globalOverlayToggle.checked;
    try {
      const res = await chrome.runtime.sendMessage({
        action: "UPDATE_SETTINGS",
        settings: { hoverBadgesEnabled: enabled },
      });
      if (res && res.success && res.settings) {
        currentSettings = res.settings;
      } else {
        currentSettings.hoverBadgesEnabled = enabled;
      }
      syncSiteToggle();
    } catch (_) {}
  });

  if (autoImportZipToggle) {
    autoImportZipToggle.addEventListener("change", async () => {
      const enabled = autoImportZipToggle.checked;
      try {
        const res = await chrome.runtime.sendMessage({
          action: "UPDATE_SETTINGS",
          settings: { autoImportZipDownloads: enabled },
        });
        if (res && res.success && res.settings) {
          currentSettings = res.settings;
        } else {
          currentSettings.autoImportZipDownloads = enabled;
        }
      } catch (_) {}
    });
  }

  if (deleteZipAfterImportToggle) {
    deleteZipAfterImportToggle.addEventListener("change", async () => {
      const enabled = deleteZipAfterImportToggle.checked;
      try {
        const res = await chrome.runtime.sendMessage({
          action: "UPDATE_SETTINGS",
          settings: { deleteZipAfterImport: enabled },
        });
        if (res && res.success && res.settings) {
          currentSettings = res.settings;
        } else {
          currentSettings.deleteZipAfterImport = enabled;
        }
      } catch (_) {}
    });
  }

  siteOverlayToggle.addEventListener("change", async () => {
    if (!activeHostname) return;
    const enabled = siteOverlayToggle.checked;
    const nextDisabled = new Set(currentSettings.disabledHosts || []);
    if (enabled) {
      nextDisabled.delete(activeHostname);
    } else {
      nextDisabled.add(activeHostname);
    }

    try {
      const res = await chrome.runtime.sendMessage({
        action: "UPDATE_SETTINGS",
        settings: { disabledHosts: Array.from(nextDisabled) },
      });
      if (res && res.success && res.settings) {
        currentSettings = res.settings;
      } else {
        currentSettings.disabledHosts = Array.from(nextDisabled);
      }
      syncSiteToggle();
    } catch (_) {}
  });

  if (autoImportIconPacksToggle) {
    autoImportIconPacksToggle.addEventListener("change", async () => {
      const enabled = autoImportIconPacksToggle.checked;
      try {
        const res = await chrome.runtime.sendMessage({
          action: "UPDATE_SETTINGS",
          settings: { autoImportIconPacks: enabled },
        });
        if (res && res.success && res.settings) {
          currentSettings = res.settings;
        } else {
          currentSettings.autoImportIconPacks = enabled;
        }
      } catch (_) {}
    });
  }

  // --- Daemon Status & Monitors ---

  async function checkStatus() {
    try {
      const res = await chrome.runtime.sendMessage({ action: "CHECK_STATUS" });
      if (res && typeof res.paired === "boolean") {
        setPairingVisible(!res.paired);
      }
      if (res && res.success && res.data) {
        setDaemonStatus(true);
        if (Array.isArray(res.data.monitors) && res.data.monitors.length > 0) {
          const allOption = document.createElement("option");
          allOption.value = "all";
          allOption.textContent = "All Monitors (Synchronized)";
          const options = [allOption];

          for (const m of res.data.monitors) {
            const opt = document.createElement("option");
            const devName = m.device_name || m.name || (typeof m === "string" ? m : null);
            opt.value = devName || "all";
            if (devName) {
              const shortName = devName.replace(/^\\\\\.\\/, "");
              const primaryTag = m.is_primary ? " (Primary)" : "";
              opt.textContent = `${shortName}${primaryTag} (${m.width || 0}x${m.height || 0})`;
            } else {
              opt.textContent = String(m);
            }
            options.push(opt);
          }

          monitorSelect.replaceChildren(...options);
          if (currentSettings.targetMonitor) {
            monitorSelect.value = currentSettings.targetMonitor;
          }
        }
      } else {
        setDaemonStatus(false);
      }
    } catch (_) {
      setDaemonStatus(false);
    }
  }

  refreshBtn.addEventListener("click", () => {
    void checkStatus();
  });

  monitorSelect.addEventListener("change", async () => {
    currentSettings.targetMonitor = monitorSelect.value;
    try {
      await chrome.runtime.sendMessage({
        action: "UPDATE_SETTINGS",
        settings: { targetMonitor: monitorSelect.value },
      });
    } catch (_) {}
  });

  // --- Playback Controls ---

  async function sendPlaybackAction(actionName, successText, failText) {
    try {
      const res = await chrome.runtime.sendMessage({
        action: "SEND_ACTION",
        payload: { action: actionName, monitor: getSelectedMonitor() },
      });
      if (res && res.success) {
        setFeedback(successText, "success");
      } else if (res && res.needsPairing) {
        setPairingVisible(true, res.error || "Please pair the extension first.");
        setFeedback(res.error || "Pairing required.", "error");
      } else if (res && res.daemonOffline) {
        setDaemonStatus(false);
        setFeedback("Desktop engine is offline.", "error");
      } else {
        setFeedback(failText, "error");
      }
    } catch (_) {
      setFeedback("Failed to contact extension bridge.", "error");
    }
  }

  pauseBtn.addEventListener("click", () => {
    void sendPlaybackAction("pause", "Paused desktop playback.", "Failed to pause playback.");
  });
  resumeBtn.addEventListener("click", () => {
    void sendPlaybackAction("resume", "Resumed desktop playback.", "Failed to resume playback.");
  });
  muteBtn.addEventListener("click", () => {
    void sendPlaybackAction("mute", "Muted desktop wallpaper.", "Failed to mute wallpaper.");
  });
  unmuteBtn.addEventListener("click", () => {
    void sendPlaybackAction("unmute", "Unmuted desktop wallpaper.", "Failed to unmute wallpaper.");
  });
  nextBtn.addEventListener("click", () => {
    void sendPlaybackAction("next", "Switched to next wallpaper.", "Failed to switch wallpaper.");
  });

  // --- Wallpaper Submit Helper ---

  async function submitWallpaper(url, title, apply) {
    if (!url) {
      setFeedback("Please enter a valid media URL.", "error");
      return;
    }

    setFeedback(apply ? "Downloading and applying..." : "Saving to library...", "");
    applyBtn.disabled = true;
    saveBtn.disabled = true;

    try {
      const res = await chrome.runtime.sendMessage({
        action: "SET_WALLPAPER",
        url,
        title: title || "Web Wallpaper",
        monitor: getSelectedMonitor(),
        apply,
      });

      if (res && res.success) {
        const data = res.data || {};
        const kind = data.media_type === "image" ? "Image" : "Video";
        const resolution = data.resolution || "resolution unavailable";
        setFeedback(
          data.applied === false
            ? `${kind} saved to library (${resolution})`
            : `${kind} applied (${resolution})`,
          "success"
        );
        if (url === urlInput.value.trim()) {
          urlInput.value = "";
        }
        await loadHistory();
      } else if (res && res.downloaded) {
        const data = res.data || {};
        const kind = data.media_type === "image" ? "Image" : "Video";
        const resolution = data.resolution || "resolution unavailable";
        setFeedback(
          `${kind} downloaded (${resolution}), but not applied: ${res.error || "Unknown error"}`,
          "error"
        );
        await loadHistory();
      } else if (res && res.needsPairing) {
        setPairingVisible(true, res.error || "Please pair the extension first.");
        setFeedback(res.error || "Pairing required.", "error");
      } else if (res && res.daemonOffline) {
        setDaemonStatus(false);
        setFeedback("RustWallpaper desktop app is offline.", "error");
      } else {
        setFeedback((res && res.error) || "Failed to process wallpaper.", "error");
      }
    } catch (_) {
      setFeedback("Error contacting RustWallpaper bridge.", "error");
    } finally {
      applyBtn.disabled = false;
      saveBtn.disabled = false;
    }
  }

  applyBtn.addEventListener("click", () => {
    void submitWallpaper(urlInput.value.trim(), "Manual Web Wallpaper", true);
  });

  saveBtn.addEventListener("click", () => {
    void submitWallpaper(urlInput.value.trim(), "Manual Web Wallpaper", false);
  });

  // --- Detected Media on This Page ---

  function renderDetectedMedia(result) {
    if (!result || result.restricted) {
      renderEmptyListItem(detectedMediaList, "Browser internal pages cannot be scanned.");
      return;
    }

    const items = Array.isArray(result.items) ? result.items : [];
    if (items.length === 0) {
      renderEmptyListItem(detectedMediaList, "No videos or HD images detected on this page.");
      return;
    }

    const nodes = items.slice(0, 15).map((item) => {
      const li = document.createElement("li");
      li.className = "media-item";
      li.title = item.url;

      const info = document.createElement("div");
      info.className = "media-info";

      const title = document.createElement("div");
      title.className = "media-title";
      title.textContent = item.title || item.url;

      const meta = document.createElement("div");
      meta.className = "media-meta";
      const parts = [String(item.type || "media").toUpperCase()];
      if (item.dimensions) parts.push(item.dimensions);
      if (item.source === "network") parts.push("stream");
      meta.textContent = parts.join(" · ");

      info.appendChild(title);
      info.appendChild(meta);

      const actions = document.createElement("div");
      actions.className = "item-actions";

      const applyItemBtn = document.createElement("button");
      applyItemBtn.className = "mini-btn accent";
      applyItemBtn.type = "button";
      applyItemBtn.textContent = "Apply";
      applyItemBtn.addEventListener("click", () => {
        void submitWallpaper(item.url, item.title || "Web Media", true);
      });

      const saveItemBtn = document.createElement("button");
      saveItemBtn.className = "mini-btn";
      saveItemBtn.type = "button";
      saveItemBtn.textContent = "Save";
      saveItemBtn.addEventListener("click", () => {
        void submitWallpaper(item.url, item.title || "Web Media", false);
      });

      actions.appendChild(applyItemBtn);
      actions.appendChild(saveItemBtn);

      li.appendChild(info);
      li.appendChild(actions);
      return li;
    });

    detectedMediaList.replaceChildren(...nodes);
  }

  async function scanTabMedia() {
    rescanBtn.disabled = true;
    renderEmptyListItem(detectedMediaList, "Scanning active tab...");
    try {
      const res = await chrome.runtime.sendMessage({ action: "SCAN_TAB_MEDIA" });
      if (res && typeof res.hostname === "string") {
        activeHostname = res.hostname;
        syncSiteToggle();
      }
      renderDetectedMedia(res);
    } catch (_) {
      renderEmptyListItem(detectedMediaList, "Could not scan active tab.");
    } finally {
      rescanBtn.disabled = false;
    }
  }

  rescanBtn.addEventListener("click", () => {
    void scanTabMedia();
  });

  // --- Recent Wallpapers ---

  async function loadHistory() {
    try {
      const data = await chrome.storage.local.get(["wallpaperHistory"]);
      const list = Array.isArray(data.wallpaperHistory) ? data.wallpaperHistory : [];
      if (list.length === 0) {
        renderEmptyListItem(historyList, "No recent wallpapers");
        return;
      }

      const nodes = list.slice(0, 6).map((item) => {
        const li = document.createElement("li");
        li.className = "history-item";
        li.title = item.url || "";

        const info = document.createElement("div");
        info.className = "history-info";

        const title = document.createElement("div");
        title.className = "history-title";
        title.textContent = item.title || item.url || "Wallpaper";

        const meta = document.createElement("div");
        meta.className = "history-meta";
        const parts = [];
        if (item.mediaType) parts.push(item.mediaType.toUpperCase());
        if (item.resolution) parts.push(item.resolution);
        meta.textContent = parts.join(" · ") || item.url || "";

        info.appendChild(title);
        info.appendChild(meta);

        const actions = document.createElement("div");
        actions.className = "item-actions";

        const reapplyBtn = document.createElement("button");
        reapplyBtn.className = "mini-btn accent";
        reapplyBtn.type = "button";
        reapplyBtn.textContent = "Apply";
        reapplyBtn.addEventListener("click", () => {
          void submitWallpaper(item.url, item.title || "Recent Wallpaper", true);
        });

        actions.appendChild(reapplyBtn);
        li.appendChild(info);
        li.appendChild(actions);
        return li;
      });

      historyList.replaceChildren(...nodes);
    } catch (_) {
      renderEmptyListItem(historyList, "No recent wallpapers");
    }
  }

  clearHistoryBtn.addEventListener("click", async () => {
    try {
      await chrome.runtime.sendMessage({ action: "CLEAR_HISTORY" });
      await loadHistory();
    } catch (_) {}
  });

  // --- Icon Pack Page Card ---

  function isFallbackIconPackUrl(rawUrl) {
    if (!rawUrl || !/^https?:\/\//i.test(rawUrl)) return false;
    try {
      const parsed = new URL(rawUrl);
      const host = parsed.hostname.toLowerCase();
      const path = parsed.pathname.toLowerCase();
      if (host.includes("vsthemes.org") && path.includes("/icon/")) return true;
      if (host.includes("icon-icons.com")) return true;
      if (host.includes("icons8.com")) return true;
      if (host.includes("flaticon.com")) return true;
      if (host.includes("deviantart.com") && path.includes("icon")) return true;
    } catch (_) {}
    return false;
  }

  async function detectActiveIconPackPage(activeTab) {
    if (!iconPackCard || !activeTab || !activeTab.url || !/^https?:\/\//i.test(activeTab.url)) {
      return;
    }

    let info = null;
    if (typeof activeTab.id === "number") {
      try {
        const res = await chrome.tabs.sendMessage(activeTab.id, {
          action: "CHECK_ICON_PACK_PAGE",
        });
        if (res && res.isIconPackPage) {
          info = {
            tabId: activeTab.id,
            pageUrl: activeTab.url,
            archiveUrl: res.archiveUrl || null,
            title: res.title || activeTab.title || "Icon Pack",
          };
        }
      } catch (_) {}
    }

    if (!info && isFallbackIconPackUrl(activeTab.url)) {
      info = {
        tabId: activeTab.id ?? null,
        pageUrl: activeTab.url,
        archiveUrl: null,
        title: activeTab.title || "Icon Pack",
      };
    }

    if (info) {
      activeIconPackInfo = info;
      if (iconPackTitle) {
        iconPackTitle.textContent = info.title;
      }
      iconPackCard.style.display = "block";
    }
  }

  if (importIconPackBtn) {
    importIconPackBtn.addEventListener("click", async () => {
      if (!activeIconPackInfo) return;
      importIconPackBtn.disabled = true;
      if (iconPackFeedback) {
        iconPackFeedback.textContent = "Importing icon pack...";
        iconPackFeedback.className = "msg-feedback";
      }

      try {
        let res = null;
        if (activeIconPackInfo.archiveUrl) {
          res = await chrome.runtime.sendMessage({
            action: "IMPORT_ICON_PACK_URL",
            url: activeIconPackInfo.archiveUrl,
            page_url: activeIconPackInfo.pageUrl,
            title: activeIconPackInfo.title,
          });
        } else if (typeof activeIconPackInfo.tabId === "number") {
          try {
            const tabRes = await chrome.tabs.sendMessage(activeIconPackInfo.tabId, {
              action: "TRIGGER_ICON_PACK_IMPORT",
            });
            if (tabRes && tabRes.method === "download" && tabRes.success) {
              if (iconPackFeedback) {
                iconPackFeedback.textContent = "Download started — will auto-import on completion.";
                iconPackFeedback.className = "msg-feedback success";
              }
              return;
            }
            res = (tabRes && tabRes.response) || tabRes;
          } catch (_) {
            res = await chrome.runtime.sendMessage({
              action: "IMPORT_ICON_PACK_URL",
              url: activeIconPackInfo.pageUrl,
              page_url: activeIconPackInfo.pageUrl,
              title: activeIconPackInfo.title,
            });
          }
        }

        if (res && res.success) {
          const packName = (res.data && res.data.name) || activeIconPackInfo.title;
          const count =
            res.data && typeof res.data.icon_count === "number" ? res.data.icon_count : 0;
          if (iconPackFeedback) {
            iconPackFeedback.textContent = `Imported ${packName} (${count} icons)`;
            iconPackFeedback.className = "msg-feedback success";
          }
        } else if (res && res.needsPairing) {
          setPairingVisible(true, res.error || "Please pair the extension first.");
          if (iconPackFeedback) {
            iconPackFeedback.textContent = res.error || "Pairing required.";
            iconPackFeedback.className = "msg-feedback error";
          }
        } else if (res && res.daemonOffline) {
          setDaemonStatus(false);
          if (iconPackFeedback) {
            iconPackFeedback.textContent = "RustWallpaper desktop app is offline.";
            iconPackFeedback.className = "msg-feedback error";
          }
        } else {
          if (iconPackFeedback) {
            iconPackFeedback.textContent = (res && res.error) || "Failed to import icon pack.";
            iconPackFeedback.className = "msg-feedback error";
          }
        }
      } catch (_) {
        if (iconPackFeedback) {
          iconPackFeedback.textContent = "Error contacting RustWallpaper bridge.";
          iconPackFeedback.className = "msg-feedback error";
        }
      } finally {
        importIconPackBtn.disabled = false;
      }
    });
  }

  if (pairBtn && pairingCodeInput) {
    const submitPair = async () => {
      const code = pairingCodeInput.value.trim();
      if (!code) {
        if (pairingFeedback) {
          pairingFeedback.textContent = "Enter the pairing code from the desktop app.";
          pairingFeedback.className = "msg-feedback error";
        }
        return;
      }
      pairBtn.disabled = true;
      if (pairingFeedback) {
        pairingFeedback.textContent = "Pairing...";
        pairingFeedback.className = "msg-feedback";
      }
      try {
        const res = await chrome.runtime.sendMessage({ action: "PAIR_EXTENSION", code });
        if (res && res.success) {
          pairingCodeInput.value = "";
          setPairingVisible(false);
          setFeedback("Extension paired successfully!", "success");
          await checkStatus();
        } else {
          if (pairingFeedback) {
            pairingFeedback.textContent = (res && res.error) || "Invalid or expired pairing code.";
            pairingFeedback.className = "msg-feedback error";
          }
        }
      } catch (_) {
        if (pairingFeedback) {
          pairingFeedback.textContent = "Failed to contact extension background worker.";
          pairingFeedback.className = "msg-feedback error";
        }
      } finally {
        pairBtn.disabled = false;
      }
    };

    pairBtn.addEventListener("click", () => {
      void submitPair();
    });
    pairingCodeInput.addEventListener("keydown", (e) => {
      if (e.key === "Enter") {
        void submitPair();
      }
    });
  }

  // --- Live Updates & Initial Load ---

  chrome.runtime.onMessage.addListener((message) => {
    if (message && message.action === "HEALTH_UPDATE") {
      setDaemonStatus(Boolean(message.online));
    }
  });

  try {
    const [activeTab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (activeTab && activeTab.url && /^https?:\/\//i.test(activeTab.url)) {
      if (
        activeTab.url.includes("/videos/") ||
        activeTab.url.includes(".mp4") ||
        activeTab.url.includes(".webm") ||
        activeTab.url.includes(".zip")
      ) {
        urlInput.value = activeTab.url;
      }
      await detectActiveIconPackPage(activeTab);
    }
  } catch (_) {}

  await loadSettings();
  await Promise.all([checkStatus(), scanTabMedia(), loadHistory()]);
});
