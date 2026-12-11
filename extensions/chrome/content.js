/**
 * RustWallpaper Companion - Content Script (Manifest V3)
 * Injects floating "Set as Wallpaper" badges over videos, HD images, and supported platforms.
 * Uses pure DOM APIs, requestAnimationFrame batching, and storage-backed settings.
 */

(function () {
  const BADGE_CLASS = "rust-wallpaper-overlay-btn";
  const CONTAINER_CLASS = "rust-wallpaper-wrapper-relative";
  const TOAST_ID = "rust-wallpaper-toast";
  const SVG_NS = "http://www.w3.org/2000/svg";
  const BATCH_SIZE = 20;

  let daemonOnline = false;
  let hoverBadgesEnabled = true;
  let disabledHosts = [];
  let scanRunning = false;
  let rescanQueued = false;
  let toastTimer = null;

  // --- SVG & DOM Helpers ---

  function createMonitorSvg(size = 16) {
    const svg = document.createElementNS(SVG_NS, "svg");
    svg.setAttribute("class", "rust-wp-icon");
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("width", String(size));
    svg.setAttribute("height", String(size));
    svg.setAttribute("fill", "none");
    svg.setAttribute("stroke", "currentColor");
    svg.setAttribute("stroke-width", "2");
    svg.setAttribute("stroke-linecap", "round");
    svg.setAttribute("stroke-linejoin", "round");

    const rect = document.createElementNS(SVG_NS, "rect");
    rect.setAttribute("x", "2");
    rect.setAttribute("y", "3");
    rect.setAttribute("width", "20");
    rect.setAttribute("height", "14");
    rect.setAttribute("rx", "2");
    rect.setAttribute("ry", "2");

    const line1 = document.createElementNS(SVG_NS, "line");
    line1.setAttribute("x1", "8");
    line1.setAttribute("y1", "21");
    line1.setAttribute("x2", "16");
    line1.setAttribute("y2", "21");

    const line2 = document.createElementNS(SVG_NS, "line");
    line2.setAttribute("x1", "12");
    line2.setAttribute("y1", "17");
    line2.setAttribute("x2", "12");
    line2.setAttribute("y2", "21");

    svg.appendChild(rect);
    svg.appendChild(line1);
    svg.appendChild(line2);
    return svg;
  }

  function createOverlayButton(labelText, titleText, iconSize = 16, extraClass = "") {
    const btn = document.createElement("button");
    btn.className = extraClass ? `${BADGE_CLASS} ${extraClass}` : BADGE_CLASS;
    btn.type = "button";
    btn.title = titleText;

    const svg = createMonitorSvg(iconSize);
    const label = document.createElement("span");
    label.className = "rust-wp-label";
    label.textContent = labelText;

    btn.appendChild(svg);
    btn.appendChild(label);
    return btn;
  }

  function createActionLinkButton(tag, id, className, labelText) {
    const el = document.createElement(tag);
    el.id = id;
    el.className = className;
    if (tag === "button") {
      el.type = "button";
    }
    const svg = createMonitorSvg(15);
    const span = document.createElement("span");
    span.className = "rust-wp-label";
    span.textContent = labelText;
    el.appendChild(svg);
    el.appendChild(span);
    return el;
  }

  // --- Toast Notification ---

  function showToast(text, status = "info") {
    if (!document.body) return;
    let toast = document.getElementById(TOAST_ID);
    if (toast) {
      toast.remove();
    }

    toast = document.createElement("div");
    toast.id = TOAST_ID;
    toast.className = `rust-wallpaper-toast ${status || "info"}`;

    const dot = document.createElement("span");
    dot.className = "rust-wallpaper-toast-dot";

    const msg = document.createElement("span");
    msg.className = "rust-wallpaper-toast-text";
    msg.textContent = text || "";

    toast.appendChild(dot);
    toast.appendChild(msg);
    document.body.appendChild(toast);

    requestAnimationFrame(() => {
      toast.classList.add("visible");
    });

    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      toast.classList.remove("visible");
      setTimeout(() => {
        if (toast.parentNode) toast.parentNode.removeChild(toast);
      }, 220);
    }, 3500);
  }

  // --- Settings & Badge Lifecycle ---

  function isBadgesAllowed() {
    if (!hoverBadgesEnabled) return false;
    const host = window.location.hostname;
    if (host && disabledHosts.includes(host)) return false;
    return true;
  }

  function removeAllBadges() {
    const badges = document.querySelectorAll(
      `.${BADGE_CLASS}, #RustWallpaperSteamBtn, #RustWallpaperPinterestBtn, #RustWallpaperIconPackBtn, #RustWallpaperSiteActionBtn, #RustWallpaperWallhavenSection`
    );
    badges.forEach((el) => el.remove());

    const attached = document.querySelectorAll("[data-rust-wallpaper-attached]");
    attached.forEach((el) => {
      delete el.dataset.rustWallpaperAttached;
    });

    const wrappers = document.querySelectorAll(`.${CONTAINER_CLASS}`);
    wrappers.forEach((el) => {
      el.classList.remove(CONTAINER_CLASS);
    });
  }

  async function loadOverlaySettings() {
    try {
      const stored = await chrome.storage.local.get(["hoverBadgesEnabled", "disabledHosts"]);
      hoverBadgesEnabled =
        typeof stored.hoverBadgesEnabled === "boolean" ? stored.hoverBadgesEnabled : true;
      disabledHosts = Array.isArray(stored.disabledHosts) ? stored.disabledHosts : [];
    } catch (_) {
      hoverBadgesEnabled = true;
      disabledHosts = [];
    }
  }

  chrome.storage.onChanged.addListener((changes, area) => {
    if (area !== "local") return;
    let changed = false;
    if (Object.prototype.hasOwnProperty.call(changes, "hoverBadgesEnabled")) {
      hoverBadgesEnabled =
        typeof changes.hoverBadgesEnabled.newValue === "boolean"
          ? changes.hoverBadgesEnabled.newValue
          : true;
      changed = true;
    }
    if (Object.prototype.hasOwnProperty.call(changes, "disabledHosts")) {
      disabledHosts = Array.isArray(changes.disabledHosts.newValue)
        ? changes.disabledHosts.newValue
        : [];
      changed = true;
    }

    if (changed) {
      if (!isBadgesAllowed()) {
        removeAllBadges();
      } else {
        void scanAll();
      }
    }
  });

  // --- Batching Helper ---

  function nextAnimationFrame() {
    return new Promise((resolve) => requestAnimationFrame(resolve));
  }

  async function processInBatches(elements, handler) {
    const list = Array.from(elements);
    for (let i = 0; i < list.length; i += BATCH_SIZE) {
      if (!isBadgesAllowed()) return;
      const slice = list.slice(i, i + BATCH_SIZE);
      await nextAnimationFrame();
      for (const el of slice) {
        handler(el);
      }
      if (globalThis.scheduler && typeof globalThis.scheduler.yield === "function") {
        await globalThis.scheduler.yield();
      }
    }
  }

  // --- Status & Formatting Helpers ---

  function formatAppliedMedia(data) {
    if (!data) return "resolution unknown";
    const kind =
      data.media_type === "image"
        ? "Image"
        : data.media_type === "scene"
        ? "4K Scene"
        : "Video";
    return `${kind} ${data.resolution || "resolution unknown"}`;
  }

  function successLabel(data) {
    const media = formatAppliedMedia(data);
    return data && data.applied === false ? `${media} · Saved` : `${media} · Applied`;
  }

  function failureLabel(response) {
    if (response && response.downloaded) {
      return `${formatAppliedMedia(response.data)} · Not applied`;
    }
    return (response && response.error) || "Failed";
  }

  function showStatus(btn, text, success) {
    const label = btn.querySelector(".rust-wp-label") || btn.querySelector("span") || btn;
    if (!label) return;

    const originalText = btn.dataset.defaultLabel || "Set as Wallpaper";
    label.textContent = text;

    btn.classList.remove("success", "error");
    if (success === true) {
      btn.classList.add("success");
    } else if (success === false) {
      btn.classList.add("error");
    }

    const duration = success === true ? 2500 : 3500;
    setTimeout(() => {
      label.textContent = originalText;
      btn.classList.remove("success", "error");
    }, duration);
  }

  // --- Video Detection ---

  function extractBestVideoUrl(video) {
    const direct =
      video.currentSrc || video.src || (video.querySelector("source") && video.querySelector("source").src);

    if (window.location.hostname.includes("desktophut.com")) {
      const dhBtn = document.querySelector("a#primaryDownloadBtn");
      if (dhBtn && dhBtn.href && /^https?:\/\//i.test(dhBtn.href)) {
        return dhBtn.href;
      }
    }

    if (window.location.hostname.includes("motionbgs.com")) {
      const info = extractMotionBgsDownloads();
      if (info && info.primaryUrl) {
        return info.primaryUrl;
      }
    }

    if (window.location.hostname.includes("mylivewallpapers.com")) {
      const info = extractMyLiveWallpapersDownloads();
      if (info && info.primaryUrl) {
        return info.primaryUrl;
      }
    }

    if (window.location.hostname.includes("pinterest.")) {
      const directLink = video.closest('a[href*="/pin/"]');
      if (directLink && directLink.href) return directLink.href;
      const pinCard = video.closest(
        '[data-test-id="pin"], [data-test-id="pinWrapper"], [data-grid-item="true"], div[role="listitem"]'
      );
      const cardLink = pinCard ? pinCard.querySelector('a[href*="/pin/"]') : null;
      if (cardLink && cardLink.href) return cardLink.href;
      if (
        window.location.pathname.includes("/pin/") &&
        video.closest('[data-test-id="pin-closeup"], [data-test-id="closeup-body"], [data-test-id="story-pin-closeup"]')
      ) {
        return window.location.href;
      }
    }

    if (
      direct &&
      !direct.startsWith("blob:") &&
      (direct.includes(".mp4") || direct.includes(".webm") || direct.includes("cdn.pixabay.com"))
    ) {
      return direct;
    }

    try {
      const scripts = document.querySelectorAll('script[type="application/ld+json"]');
      for (const script of scripts) {
        const text = script.textContent || "";
        if (text.includes("contentUrl")) {
          const data = JSON.parse(text);
          if (data.contentUrl) return data.contentUrl;
          if (Array.isArray(data["@graph"])) {
            for (const item of data["@graph"]) {
              if (item && item.contentUrl) return item.contentUrl;
            }
          }
        }
      }
    } catch (_) {}

    const ogVideo = document.querySelector(
      'meta[property="og:video"], meta[property="og:video:secure_url"], meta[name="twitter:player:stream"]'
    );
    if (ogVideo && ogVideo.content && !ogVideo.content.startsWith("blob:")) {
      return ogVideo.content;
    }

    if (direct && !direct.startsWith("blob:")) {
      return direct;
    }

    return window.location.href;
  }

  function attachBadgeToVideo(video) {
    if (!isBadgesAllowed()) return;
    if (
      window.location.hostname.includes("pinterest.") &&
      video.closest('[data-test-id="pin"], [data-test-id="pinWrapper"], [data-grid-item="true"], div[role="listitem"]')
    ) {
      return;
    }
    if (video.dataset.rustWallpaperAttached) return;

    const parent = video.parentElement;
    if (!parent) return;

    video.dataset.rustWallpaperAttached = "true";

    const btn = createOverlayButton(
      "Set as Wallpaper",
      "Apply this video as your live desktop wallpaper",
      16
    );
    btn.dataset.defaultLabel = "Set as Wallpaper";

    const parentPos = window.getComputedStyle(parent).position;
    if (parentPos === "static") {
      parent.classList.add(CONTAINER_CLASS);
    }

    btn.addEventListener("click", async (e) => {
      e.stopPropagation();
      e.preventDefault();

      const mediaUrl = extractBestVideoUrl(video);
      if (!mediaUrl) {
        showStatus(btn, "No URL", false);
        return;
      }

      if (mediaUrl.startsWith("blob:")) {
        showStatus(btn, "Blob URL - try context menu", false);
        return;
      }

      showStatus(btn, "Sending...", null);

      try {
        const response = await chrome.runtime.sendMessage({
          action: "SET_WALLPAPER",
          url: mediaUrl,
          title: document.title || "Live Web Video",
          fromPage: true,
        });

        if (response && response.success) {
          showStatus(btn, successLabel(response.data), true);
        } else if (response && response.daemonOffline) {
          showStatus(btn, "App Offline", false);
          daemonOnline = false;
        } else {
          showStatus(btn, failureLabel(response), false);
        }
      } catch (err) {
        if (err && err.message && err.message.includes("Could not establish connection")) {
          showStatus(btn, "Extension reloading...", false);
        } else {
          showStatus(btn, "Offline", false);
        }
      }
    });

    parent.appendChild(btn);

    let hideTimer = null;
    const show = () => {
      if (hideTimer) clearTimeout(hideTimer);
      btn.classList.add("visible");
    };
    const hide = () => {
      hideTimer = setTimeout(() => {
        btn.classList.remove("visible");
      }, 800);
    };

    video.addEventListener("mouseenter", show);
    video.addEventListener("mouseleave", hide);
    btn.addEventListener("mouseenter", show);
    btn.addEventListener("mouseleave", hide);
  }

  // --- Steam Workshop Integration ---

  function extractSteamWorkshopMedia() {
    const enlargedLink = document.querySelector('a[onclick*="ShowEnlargedImagePreview"]');
    if (enlargedLink) {
      const onclickAttr = enlargedLink.getAttribute("onclick") || "";
      const match = onclickAttr.match(/ShowEnlargedImagePreview\(\s*'([^']+)'/);
      if (match && match[1]) {
        return match[1].split("?")[0];
      }
    }

    const previewImg = document.getElementById("previewImage");
    if (previewImg && previewImg.src) {
      return previewImg.src.split("?")[0];
    }

    const video = document.querySelector("#highlight_player_area video, .highlight_player_item video");
    if (video) {
      const src =
        video.currentSrc || video.src || (video.querySelector("source") && video.querySelector("source").src);
      if (src && !src.startsWith("blob:")) return src;
    }

    const ogImg = document.querySelector('meta[property="og:image"]');
    if (ogImg && ogImg.content && ogImg.content.includes("steamusercontent")) {
      return ogImg.content.split("?")[0];
    }

    return window.location.href;
  }

  function attachSteamCardBadge(card) {
    if (!isBadgesAllowed()) return;
    if (card.dataset.rustWallpaperAttached) return;

    const link = card.querySelector("a[href*='filedetails/?id=']") || card.closest("a");
    if (!link) return;

    card.dataset.rustWallpaperAttached = "true";

    const holder = card.querySelector(".workshopItemPreviewHolder, .workshopItemPreviewImage") || card;
    const holderPos = window.getComputedStyle(holder).position;
    if (holderPos === "static") {
      holder.classList.add(CONTAINER_CLASS);
    }

    const cardBtn = createOverlayButton("Set", "Set this workshop item as wallpaper", 14);
    cardBtn.dataset.defaultLabel = "Set";

    cardBtn.addEventListener("click", async (e) => {
      e.stopPropagation();
      e.preventDefault();

      const itemUrl = link.href;
      const titleEl = card.querySelector(".workshopItemTitle, .ugc_title");
      const title = (titleEl && titleEl.textContent && titleEl.textContent.trim()) || "Steam Workshop Item";

      showStatus(cardBtn, "...", null);

      try {
        const response = await chrome.runtime.sendMessage({
          action: "SET_WALLPAPER",
          url: itemUrl,
          title,
          fromPage: true,
        });

        if (response && response.success) {
          showStatus(cardBtn, "Done", true);
        } else if (response && response.daemonOffline) {
          showStatus(cardBtn, "Off", false);
          daemonOnline = false;
        } else {
          showStatus(cardBtn, "Err", false);
        }
      } catch (_) {
        showStatus(cardBtn, "Off", false);
      }
    });

    holder.appendChild(cardBtn);
  }

  async function scanSteamWorkshop() {
    if (!isBadgesAllowed() || !window.location.hostname.includes("steamcommunity.com")) return;

    const highlightArea =
      document.getElementById("highlight_player_area") ||
      document.querySelector(".workshopItemPreviewImageEnlargeableContainer");

    if (highlightArea && !highlightArea.dataset.rustWallpaperAttached) {
      highlightArea.dataset.rustWallpaperAttached = "true";
      highlightArea.classList.add(CONTAINER_CLASS);

      const overlayBtn = createOverlayButton(
        "Set as Wallpaper",
        "Set this Steam Workshop item as desktop wallpaper",
        16,
        "visible"
      );
      overlayBtn.dataset.defaultLabel = "Set as Wallpaper";

      overlayBtn.addEventListener("click", async (e) => {
        e.stopPropagation();
        e.preventDefault();

        const mediaUrl = extractSteamWorkshopMedia();
        const titleEl = document.querySelector(".workshopItemTitle");
        const title = (titleEl && titleEl.textContent && titleEl.textContent.trim()) || document.title;

        showStatus(overlayBtn, "Sending...", null);

        try {
          const response = await chrome.runtime.sendMessage({
            action: "SET_WALLPAPER",
            url: mediaUrl,
            title,
            fromPage: true,
          });

          if (response && response.success) {
            showStatus(overlayBtn, successLabel(response.data), true);
          } else if (response && response.daemonOffline) {
            showStatus(overlayBtn, "App Offline", false);
            daemonOnline = false;
          } else {
            showStatus(overlayBtn, failureLabel(response), false);
          }
        } catch (_) {
          showStatus(overlayBtn, "Offline", false);
        }
      });

      highlightArea.appendChild(overlayBtn);

      const subscribeArea = document.querySelector(
        ".game_area_purchase_game, #ItemControls .workshopItemRatings"
      );
      if (subscribeArea && !document.getElementById("RustWallpaperSteamBtn")) {
        const steamBtn = createActionLinkButton(
          "a",
          "RustWallpaperSteamBtn",
          "rust-wp-steam-action-btn",
          "Set as Wallpaper"
        );
        steamBtn.dataset.defaultLabel = "Set as Wallpaper";

        steamBtn.addEventListener("click", async (e) => {
          e.preventDefault();
          const mediaUrl = extractSteamWorkshopMedia();
          const titleEl = document.querySelector(".workshopItemTitle");
          const title = (titleEl && titleEl.textContent && titleEl.textContent.trim()) || document.title;

          showStatus(steamBtn, "Sending...", null);

          try {
            const response = await chrome.runtime.sendMessage({
              action: "SET_WALLPAPER",
              url: mediaUrl,
              title,
              fromPage: true,
            });

            if (response && response.success) {
              showStatus(steamBtn, successLabel(response.data), true);
            } else if (response && response.daemonOffline) {
              showStatus(steamBtn, "App Offline", false);
              daemonOnline = false;
            } else {
              showStatus(steamBtn, failureLabel(response), false);
            }
          } catch (_) {
            showStatus(steamBtn, "Offline", false);
          }
        });

        subscribeArea.appendChild(steamBtn);
      }
    }

    const workshopItems = document.querySelectorAll(".workshopItem, .workshop_showcase, .ugc");
    await processInBatches(workshopItems, attachSteamCardBadge);
  }

  // --- Pinterest Integration ---

  const capturedMediaUrls = new Set();

  async function refreshCapturedMedia() {
    try {
      const response = await chrome.runtime.sendMessage({ action: "GET_CAPTURED_MEDIA" });
      if (response && response.media && Array.isArray(response.media)) {
        for (const item of response.media) {
          if (item && item.url) capturedMediaUrls.add(item.url);
        }
      }
    } catch (_) {}
  }

  function extractPinterestMedia(cardOrContainer) {
    const video =
      cardOrContainer.querySelector("video") ||
      (cardOrContainer.tagName === "VIDEO" ? cardOrContainer : null);
    if (video) {
      const src =
        video.currentSrc || video.src || (video.querySelector("source") && video.querySelector("source").src);
      if (
        src &&
        !src.startsWith("blob:") &&
        (src.includes(".mp4") || src.includes(".webm") || src.includes("pinimg.com"))
      ) {
        return src;
      }

      const poster = video.getAttribute("poster") || video.poster;
      if (
        poster &&
        (poster.includes("pinimg.com/videos/thumbnails/") || poster.includes("/videos/thumbnails/"))
      ) {
        return poster
          .replace("i.pinimg.com", "v1.pinimg.com")
          .replace("/thumbnails/originals/", "/mc/720p/")
          .replace("/thumbnails/mc/720p/", "/mc/720p/")
          .replace("/thumbnails/", "/mc/720p/")
          .replace(/\.0000000\.(jpg|png)$/i, ".mp4")
          .replace(/\.(jpg|png)$/i, ".mp4");
      }
    }

    const link =
      cardOrContainer.querySelector('a[href*="/pin/"]') ||
      cardOrContainer.closest('a[href*="/pin/"]');
    if (link && link.href) {
      return link.href;
    }

    const img = cardOrContainer.querySelector('img[src*="pinimg.com"]');
    if (img) {
      const imgSrc = img.currentSrc || img.src || "";
      if (imgSrc.includes("pinimg.com")) {
        const origUrl = imgSrc
          .replace(/\/(?:236x|474x|564x|736x|1200x)\//, "/originals/")
          .replace(/\/[0-9]+x[0-9]*(_RS)?\//, "/originals/");
        if (origUrl.includes("/originals/")) {
          return origUrl;
        }
        return imgSrc;
      }
    }

    return null;
  }

  function cleanPinterestTitle(raw) {
    if (!raw) return "Pinterest Wallpaper";
    return raw
      .replace(/\s*\|\s*Pinterest\s*$/i, "")
      .replace(/\s*on\s*Pinterest\s*$/i, "")
      .trim();
  }

  function attachPinterestCardBadge(card) {
    if (!isBadgesAllowed()) return;
    if (!card.matches('[data-test-id="pin"]') && card.querySelector('[data-test-id="pin"]')) {
      return;
    }
    const hasMedia = card.querySelector("video, img[src*='pinimg.com']");
    if (!hasMedia) return;
    if (card.dataset.rustWallpaperAttached) return;

    card.dataset.rustWallpaperAttached = "true";

    const cardPos = window.getComputedStyle(card).position;
    if (cardPos === "static") {
      card.classList.add(CONTAINER_CLASS);
    }

    const cardBtn = createOverlayButton(
      "Set as Wallpaper",
      "Set this Pinterest image or video as desktop wallpaper",
      16
    );
    cardBtn.dataset.defaultLabel = "Set as Wallpaper";

    cardBtn.addEventListener("click", async (e) => {
      e.stopPropagation();
      e.preventDefault();

      const pinLink =
        card.querySelector('a[href*="/pin/"]') || card.closest('a[href*="/pin/"]');
      const mediaUrl = extractPinterestMedia(card);
      const targetUrl = (pinLink && pinLink.href) || mediaUrl;
      if (!targetUrl) {
        showStatus(cardBtn, "No Pin URL", false);
        return;
      }

      const imgAlt = card.querySelector("img[alt]");
      const heading = card.querySelector("h1, h2, h3");
      const candidateTitle =
        (imgAlt && imgAlt.getAttribute("alt") && imgAlt.getAttribute("alt").trim()) ||
        (heading && heading.textContent && heading.textContent.trim()) ||
        "";
      const rawTitle =
        candidateTitle && !/^set as wallpaper$/i.test(candidateTitle)
          ? candidateTitle
          : "Pinterest Wallpaper";
      const title = cleanPinterestTitle(rawTitle);

      showStatus(cardBtn, "Sending...", null);

      try {
        const response = await chrome.runtime.sendMessage({
          action: "SET_WALLPAPER",
          url: targetUrl,
          title,
          fromPage: true,
        });

        if (response && response.success) {
          showStatus(cardBtn, successLabel(response.data), true);
        } else if (response && response.daemonOffline) {
          showStatus(cardBtn, "App Offline", false);
          daemonOnline = false;
        } else {
          showStatus(cardBtn, failureLabel(response), false);
        }
      } catch (_) {
        showStatus(cardBtn, "Offline", false);
      }
    });

    card.appendChild(cardBtn);

    let hideTimer = null;
    const show = () => {
      if (hideTimer) clearTimeout(hideTimer);
      cardBtn.classList.add("visible");
    };
    const hide = () => {
      hideTimer = setTimeout(() => {
        cardBtn.classList.remove("visible");
      }, 800);
    };

    card.addEventListener("mouseenter", show);
    card.addEventListener("mouseleave", hide);
    cardBtn.addEventListener("mouseenter", show);
    cardBtn.addEventListener("mouseleave", hide);
  }

  async function scanPinterest() {
    if (!isBadgesAllowed() || !window.location.hostname.includes("pinterest.")) return;

    if (window.location.pathname.includes("/pin/")) {
      const actionContainer = document.querySelector(
        '[data-test-id="pin-action-buttons"], [data-test-id="closeup-action-bar"], [data-test-id="pin-closeup"]'
      );
      if (actionContainer && !document.getElementById("RustWallpaperPinterestBtn")) {
        const pBtn = createActionLinkButton(
          "button",
          "RustWallpaperPinterestBtn",
          "rust-wp-pinterest-action-btn",
          "Set as Wallpaper"
        );
        pBtn.dataset.defaultLabel = "Set as Wallpaper";

        pBtn.addEventListener("click", async (e) => {
          e.preventDefault();
          e.stopPropagation();

          await refreshCapturedMedia();
          const mediaUrl = window.location.href;
          const h1 = document.querySelector("h1");
          const rawTitle = (h1 && h1.textContent && h1.textContent.trim()) || document.title;
          const title = cleanPinterestTitle(rawTitle);

          showStatus(pBtn, "Sending...", null);

          try {
            const response = await chrome.runtime.sendMessage({
              action: "SET_WALLPAPER",
              url: mediaUrl || window.location.href,
              title,
              fromPage: true,
            });

            if (response && response.success) {
              showStatus(pBtn, successLabel(response.data), true);
            } else if (response && response.daemonOffline) {
              showStatus(pBtn, "App Offline", false);
              daemonOnline = false;
            } else {
              showStatus(pBtn, failureLabel(response), false);
            }
          } catch (_) {
            showStatus(pBtn, "Offline", false);
          }
        });

        actionContainer.appendChild(pBtn);
      }
    }

    const pinCards = document.querySelectorAll(
      '[data-test-id="pin"], [data-test-id="pinWrapper"], [data-grid-item="true"], div[role="listitem"]'
    );
    await processInBatches(pinCards, attachPinterestCardBadge);
  }

  // --- TikTok, Instagram, Reddit ---

  async function scanTikTok() {
    if (!isBadgesAllowed() || !window.location.hostname.includes("tiktok.com")) return;
    const containers = document.querySelectorAll(
      'div[data-e2e="feed-video"], div[data-e2e="recommend-list-item-container"], .tiktok-video-container, div[data-e2e="item-video"]'
    );
    await processInBatches(containers, (box) => {
      const video = box.querySelector("video");
      if (video) attachBadgeToVideo(video);
    });
  }

  async function scanInstagram() {
    if (!isBadgesAllowed() || !window.location.hostname.includes("instagram.com")) return;
    const videos = document.querySelectorAll("article video, div[role='dialog'] video, video");
    await processInBatches(videos, attachBadgeToVideo);
  }

  async function scanReddit() {
    if (!isBadgesAllowed() || !window.location.hostname.includes("reddit.com")) return;
    const players = document.querySelectorAll(
      "shreddit-player, div[data-testid='post-container'] video, video"
    );
    await processInBatches(players, (p) => {
      const video = p.tagName === "VIDEO" ? p : p.querySelector("video");
      if (video) attachBadgeToVideo(video);
    });
  }

  // --- Generic Image Integration (PNG, JPG, WebP, BMP, GIF) ---

  function extractBestImageUrl(img) {
    const link = img.closest("a[href]");
    if (link && link.href && /\.(png|jpe?g|webp|bmp|gif)(\?.*)?$/i.test(link.href)) {
      return link.href;
    }
    return img.currentSrc || img.src || "";
  }

  function cleanImageTitle(img, mediaUrl) {
    const altAttr = img.getAttribute("alt");
    const alt = altAttr ? altAttr.trim() : "";
    if (alt && !/^set as wallpaper$/i.test(alt)) {
      return alt;
    }
    try {
      const pathname = new URL(mediaUrl).pathname;
      const file = pathname.split("/").pop() || "";
      const stem = file.replace(/\.[^.]+$/, "").replace(/[_-]+/g, " ").trim();
      if (stem) return stem;
    } catch (_) {}
    const docTitle = document.title ? document.title.trim() : "";
    if (docTitle && !/^set as wallpaper$/i.test(docTitle)) {
      return docTitle;
    }
    return "Web Image Wallpaper";
  }

  function extractWallhavenTitle(img) {
    const rawDoc = (document.title || "").trim();
    const cleanedDoc = rawDoc
      .replace(/\s*\|\s*\d+x\d+\s+Wallpaper\s*-\s*wallhaven\.cc\s*$/i, "")
      .replace(/\s*-\s*wallhaven\.cc\s*$/i, "")
      .trim();
    if (cleanedDoc && cleanedDoc.length <= 80) {
      return cleanedDoc;
    }
    const wpId = img && img.dataset && img.dataset.wallpaperId;
    if (wpId) {
      return `Wallhaven ${wpId}`;
    }
    if (cleanedDoc) {
      return `${cleanedDoc.slice(0, 77).trim()}...`;
    }
    return "Wallhaven Wallpaper";
  }

  function attachBadgeToImage(img) {
    if (!isBadgesAllowed()) return;
    if (img.dataset.rustWallpaperAttached) return;
    if (img.closest(`.${BADGE_CLASS}`)) return;

    if (
      window.location.hostname.includes("pinterest.") &&
      img.closest('[data-test-id="pin"], [data-test-id="pinWrapper"], [data-grid-item="true"], div[role="listitem"]')
    ) {
      return;
    }
    if (
      window.location.hostname.includes("steamcommunity.com") &&
      img.closest("#highlight_player_area, .workshopItemPreviewImageEnlargeableContainer, .workshopItem, .workshop_showcase, .ugc")
    ) {
      return;
    }

    const rawSrc = extractBestImageUrl(img);
    if (!/^https?:\/\//i.test(rawSrc)) return;
    const pathPart = rawSrc.split("?")[0].toLowerCase();
    if (pathPart.endsWith(".svg")) return;

    const isStandaloneImageTab =
      typeof document.contentType === "string" && document.contentType.startsWith("image/");
    const isWallhavenMain =
      window.location.hostname.includes("wallhaven.cc") && img.id === "wallpaper";

    if (!img.complete) {
      if (!img.dataset.rustWallpaperLoadHooked) {
        img.dataset.rustWallpaperLoadHooked = "true";
        img.addEventListener("load", () => attachBadgeToImage(img), { once: true });
      }
      return;
    }

    const rect = img.getBoundingClientRect();
    if (!isStandaloneImageTab && !isWallhavenMain && (rect.width < 320 || rect.height < 200)) {
      return;
    }

    const parent = (isWallhavenMain && img.closest("section#showcase")) || img.parentElement;
    if (!parent) return;

    img.dataset.rustWallpaperAttached = "true";

    const parentPos = window.getComputedStyle(parent).position;
    if (parentPos === "static") {
      parent.classList.add(CONTAINER_CLASS);
    }

    const alwaysVisible = isStandaloneImageTab || isWallhavenMain;
    const btn = createOverlayButton(
      "Set as Wallpaper",
      "Download and apply this image as your desktop wallpaper",
      16,
      alwaysVisible ? "visible" : ""
    );
    btn.dataset.defaultLabel = "Set as Wallpaper";

    btn.addEventListener("mousedown", (e) => {
      e.stopPropagation();
    });

    btn.addEventListener("click", async (e) => {
      e.stopPropagation();
      e.preventDefault();

      const mediaUrl = extractBestImageUrl(img);
      if (!mediaUrl || !/^https?:\/\//i.test(mediaUrl)) {
        showStatus(btn, "No URL", false);
        return;
      }

      const title = isWallhavenMain ? extractWallhavenTitle(img) : cleanImageTitle(img, mediaUrl);
      showStatus(btn, "Sending...", null);

      try {
        const response = await chrome.runtime.sendMessage({
          action: "SET_WALLPAPER",
          url: mediaUrl,
          title,
          fromPage: true,
          allowBrowserDownloadFallback: isWallhavenMain,
        });

        if (response && response.success) {
          showStatus(btn, successLabel(response.data), true);
        } else if (response && response.daemonOffline) {
          showStatus(btn, "App Offline", false);
          daemonOnline = false;
        } else {
          showStatus(btn, failureLabel(response), false);
        }
      } catch (err) {
        if (err && err.message && err.message.includes("Could not establish connection")) {
          showStatus(btn, "Extension reloading...", false);
        } else {
          showStatus(btn, "Offline", false);
        }
      }
    });

    parent.appendChild(btn);

    let hideTimer = null;
    const show = () => {
      if (hideTimer) clearTimeout(hideTimer);
      btn.classList.add("visible");
    };
    const hide = () => {
      if (alwaysVisible) return;
      hideTimer = setTimeout(() => {
        btn.classList.remove("visible");
      }, 800);
    };

    img.addEventListener("mouseenter", show);
    img.addEventListener("mouseleave", hide);
    btn.addEventListener("mouseenter", show);
    btn.addEventListener("mouseleave", hide);
  }

  // --- Page Media Scanner (for Popup Detected Media list) ---

  function collectPageMedia() {
    const items = [];
    const seen = new Set();

    const addItem = (url, title, type, source, dimensions = null) => {
      if (!url || typeof url !== "string") return;
      if (url.startsWith("data:") || url.startsWith("blob:")) return;
      const lower = url.split("?")[0].toLowerCase();
      if (lower.endsWith(".svg")) return;
      const norm = url.split("#")[0];
      if (seen.has(norm)) return;
      seen.add(norm);
      items.push({
        url,
        title: title || document.title || "Web Media",
        type: type || "media",
        source: source || "page",
        dimensions,
      });
    };

    // 1. Videos
    const hostLower = window.location.hostname.toLowerCase();
    const motionInfo = hostLower.includes("motionbgs.com") ? extractMotionBgsDownloads() : null;
    const myLiveInfo = hostLower.includes("mylivewallpapers.com")
      ? extractMyLiveWallpapersDownloads()
      : null;
    const skipLowResPreviewVideo =
      (motionInfo && motionInfo.items.length > 0) || (myLiveInfo && myLiveInfo.items.length > 0);

    if (!skipLowResPreviewVideo) {
      const videos = document.querySelectorAll("video");
      videos.forEach((video) => {
        const url = extractBestVideoUrl(video);
        if (url && !url.startsWith("blob:")) {
          const dims =
            video.videoWidth && video.videoHeight
              ? `${video.videoWidth}x${video.videoHeight}`
              : null;
          addItem(url, document.title || "Web Video", "video", "video", dims);
        }
      });
    }

    // 2. Pinterest pins
    if (window.location.hostname.includes("pinterest.")) {
      if (window.location.pathname.includes("/pin/")) {
        const h1 = document.querySelector("h1");
        const title = cleanPinterestTitle((h1 && h1.textContent && h1.textContent.trim()) || document.title);
        addItem(window.location.href, title, "pinterest", "pinterest");
      }
      const pinCards = document.querySelectorAll(
        '[data-test-id="pin"], [data-test-id="pinWrapper"], [data-grid-item="true"], div[role="listitem"]'
      );
      pinCards.forEach((card) => {
        if (!card.matches('[data-test-id="pin"]') && card.querySelector('[data-test-id="pin"]')) return;
        const pinLink = card.querySelector('a[href*="/pin/"]') || card.closest('a[href*="/pin/"]');
        const mediaUrl = (pinLink && pinLink.href) || extractPinterestMedia(card);
        if (mediaUrl) {
          const imgAlt = card.querySelector("img[alt]");
          const rawTitle =
            (imgAlt && imgAlt.getAttribute("alt") && imgAlt.getAttribute("alt").trim()) ||
            "Pinterest Pin";
          addItem(mediaUrl, cleanPinterestTitle(rawTitle), "pinterest", "pinterest");
        }
      });
    }

    // 3. Steam Workshop previews
    if (window.location.hostname.includes("steamcommunity.com")) {
      const highlightArea =
        document.getElementById("highlight_player_area") ||
        document.querySelector(".workshopItemPreviewImageEnlargeableContainer");
      if (highlightArea) {
        const mediaUrl = extractSteamWorkshopMedia();
        const titleEl = document.querySelector(".workshopItemTitle");
        const title = (titleEl && titleEl.textContent && titleEl.textContent.trim()) || document.title;
        addItem(mediaUrl, title, "steam", "steam");
      }
      const cards = document.querySelectorAll(".workshopItem, .workshop_showcase, .ugc");
      cards.forEach((card) => {
        const link = card.querySelector("a[href*='filedetails/?id=']") || card.closest("a");
        if (link && link.href) {
          const titleEl = card.querySelector(".workshopItemTitle, .ugc_title");
          const title = (titleEl && titleEl.textContent && titleEl.textContent.trim()) || "Steam Workshop";
          addItem(link.href, title, "steam", "steam");
        }
      });
    }

    // 3b. DesktopHut primary download (.zip or .mp4)
    if (window.location.hostname.includes("desktophut.com")) {
      const dhBtn = document.querySelector("a#primaryDownloadBtn");
      if (dhBtn && dhBtn.href && /^https?:\/\//i.test(dhBtn.href)) {
        const h1 = document.querySelector("main h1") || document.querySelector("h1");
        const title = (h1 && h1.textContent && h1.textContent.trim()) || document.title;
        const kind = dhBtn.href.toLowerCase().includes(".zip") ? "zip" : "video";
        addItem(dhBtn.href, title, kind, "desktophut");
      }
    }

    // 3c. MotionBGs / MyLiveWallpapers / MoeWalls / Wallhaven
    if (motionInfo && motionInfo.items.length > 0) {
      motionInfo.items.forEach((entry) => {
        addItem(
          entry.url,
          `${motionInfo.title} (${entry.label})`,
          "video",
          "motionbgs.com",
          entry.dimensions || null
        );
      });
    } else if (myLiveInfo && myLiveInfo.items.length > 0) {
      myLiveInfo.items.forEach((entry) => {
        addItem(
          entry.url,
          `${myLiveInfo.title} (${entry.label})`,
          entry.kind,
          "mylivewallpapers.com"
        );
      });
    } else if (hostLower.includes("moewalls.com")) {
      const dlLinks = document.querySelectorAll(
        "a[href*='.mp4'], a[href*='.zip'], a[href*='download'], a.download-button, a.btn-download"
      );
      dlLinks.forEach((a) => {
        if (a.href && /^https?:\/\//i.test(a.href)) {
          const h1 = document.querySelector("h1") || document.querySelector(".entry-title");
          const title = (h1 && h1.textContent && h1.textContent.trim()) || document.title;
          const kind = a.href.toLowerCase().includes(".zip") ? "zip" : "video";
          addItem(a.href, title, kind, hostLower);
        }
      });
    } else if (hostLower.includes("wallhaven.cc")) {
      const fullImg = document.querySelector("img#wallpaper");
      if (fullImg && fullImg.src && /^https?:\/\//i.test(fullImg.src)) {
        const title = fullImg.alt || document.title || "Wallhaven Wallpaper";
        addItem(fullImg.src, title, "image", "wallhaven");
      }
    }

    // 4. OpenGraph / Twitter / JSON-LD media
    const ogVideo = document.querySelectorAll(
      'meta[property="og:video"], meta[property="og:video:secure_url"], meta[name="twitter:player:stream"]'
    );
    ogVideo.forEach((meta) => {
      if (meta.content && /^https?:\/\//i.test(meta.content)) {
        addItem(meta.content, document.title || "Stream Media", "video", "meta");
      }
    });

    try {
      const scripts = document.querySelectorAll('script[type="application/ld+json"]');
      for (const script of scripts) {
        const text = script.textContent || "";
        if (!text.includes("contentUrl")) continue;
        const data = JSON.parse(text);
        if (data && data.contentUrl) {
          addItem(data.contentUrl, data.name || document.title, "video", "jsonld");
        }
        if (data && Array.isArray(data["@graph"])) {
          for (const node of data["@graph"]) {
            if (node && node.contentUrl) {
              addItem(node.contentUrl, node.name || document.title, "video", "jsonld");
            }
          }
        }
      }
    } catch (_) {}

    // 5. HD Images (naturalWidth >= 480 && naturalHeight >= 270)
    const images = document.querySelectorAll("img");
    images.forEach((img) => {
      if (img.closest(`.${BADGE_CLASS}`) || img.closest(`#${TOAST_ID}`)) return;
      if (!img.complete) return;
      if (img.naturalWidth < 480 || img.naturalHeight < 270) return;

      const mediaUrl = extractBestImageUrl(img);
      if (!/^https?:\/\//i.test(mediaUrl)) return;
      if (mediaUrl.split("?")[0].toLowerCase().endsWith(".svg")) return;

      addItem(
        mediaUrl,
        cleanImageTitle(img, mediaUrl),
        mediaUrl.toLowerCase().includes(".gif") ? "gif" : "image",
        "image",
        `${img.naturalWidth}x${img.naturalHeight}`
      );
    });

    return items.slice(0, 40);
  }

  // --- Message Listener ---

  chrome.runtime.onMessage.addListener((message, _sender, sendResponse) => {
    if (!message || !message.action) return false;

    if (message.action === "HEALTH_UPDATE") {
      const wasOffline = !daemonOnline;
      daemonOnline = Boolean(message.online);
      if (wasOffline && daemonOnline && isBadgesAllowed()) {
        void scanAll();
      }
      return false;
    }

    if (message.action === "MEDIA_STREAM_DETECTED" && message.mediaUrl) {
      capturedMediaUrls.add(message.mediaUrl);
      if (isBadgesAllowed()) {
        void scanPinterest();
      }
      return false;
    }

    if (message.action === "SCAN_PAGE_MEDIA") {
      const items = collectPageMedia();
      sendResponse({ items });
      return false;
    }

    if (message.action === "SHOW_TOAST") {
      showToast(message.text || "", message.status || "info");
      sendResponse({ ok: true });
      return false;
    }

    if (message.action === "CHECK_ICON_PACK_PAGE") {
      const archiveLink = findDirectIconPackArchiveLink();
      sendResponse({
        isIconPackPage: isIconPackPage(),
        archiveUrl: archiveLink ? archiveLink.href : null,
        title: deriveIconPackPageTitle(),
      });
      return false;
    }

    if (message.action === "TRIGGER_ICON_PACK_IMPORT") {
      void (async () => {
        const btn = document.getElementById("RustWallpaperIconPackBtn");
        const result = await triggerIconPackImport(btn);
        sendResponse(result);
      })();
      return true;
    }

    return false;
  });

  // --- DesktopHut Integration ---

  function scanDesktopHut() {
    if (!window.location.hostname.includes("desktophut.com")) return;
    const dhBtn = document.querySelector("a#primaryDownloadBtn");
    if (!dhBtn || !dhBtn.href || !/^https?:\/\//i.test(dhBtn.href)) return;
    if (document.getElementById("RustWallpaperDesktopHutBtn")) return;

    const parent = dhBtn.parentElement;
    if (!parent || !parent.parentElement) return;

    const rwBtn = createActionLinkButton(
      "button",
      "RustWallpaperDesktopHutBtn",
      "rust-wp-desktophut-action-btn",
      "Set in RustWallpaper"
    );
    rwBtn.dataset.defaultLabel = "Set in RustWallpaper";
    rwBtn.title = "Extract & apply this wallpaper directly in RustWallpaper";

    rwBtn.addEventListener("click", async (e) => {
      e.preventDefault();
      e.stopPropagation();

      const h1 = document.querySelector("main h1") || document.querySelector("h1");
      const title =
        (h1 && h1.textContent && h1.textContent.trim()) ||
        document.title ||
        "DesktopHut Wallpaper";

      showStatus(rwBtn, "Sending...", null);
      try {
        const response = await chrome.runtime.sendMessage({
          action: "SET_WALLPAPER",
          url: dhBtn.href,
          title,
          fromPage: true,
        });

        if (response && response.success) {
          showStatus(rwBtn, successLabel(response.data), true);
        } else if (response && response.daemonOffline) {
          showStatus(rwBtn, "App Offline", false);
          daemonOnline = false;
        } else {
          showStatus(rwBtn, failureLabel(response), false);
        }
      } catch (_) {
        showStatus(rwBtn, "Offline", false);
      }
    });

    parent.parentElement.insertBefore(rwBtn, parent.nextSibling);
  }

  // --- Site-Specific Extractors (MotionBGs, MyLiveWallpapers, MoeWalls, Wallhaven) ---

  function extractMotionBgsDownloads() {
    const host = window.location.hostname.toLowerCase();
    const path = window.location.pathname.toLowerCase();
    if (!host.includes("motionbgs.com")) return null;
    if (
      path === "/" ||
      path.startsWith("/4k/") ||
      path === "/mobile/" ||
      /^\/mobile\/\d+\/?$/.test(path) ||
      path.startsWith("/gifs/") ||
      path.startsWith("/tag:") ||
      path.startsWith("/page/") ||
      path.startsWith("/dl/")
    ) {
      return null;
    }

    const links = Array.from(
      document.querySelectorAll("section.dl a[href^='/dl/'], main a[href^='/dl/']")
    );
    if (links.length === 0) return null;

    const items = [];
    const seen = new Set();
    const addVariant = (el, label, dimensions) => {
      if (!el || !el.href || !/^https?:\/\//i.test(el.href) || seen.has(el.href)) return;
      seen.add(el.href);
      items.push({ url: el.href, label, dimensions });
    };

    const link4k = links.find((a) => (a.getAttribute("href") || "").startsWith("/dl/4k/"));
    const linkHd = links.find((a) => (a.getAttribute("href") || "").startsWith("/dl/hd/"));
    const linkMhd = links.find((a) => (a.getAttribute("href") || "").startsWith("/dl/mhd/"));
    addVariant(link4k, "4K MP4", "3840x2160");
    addVariant(linkHd, "HD MP4", "1920x1080");
    addVariant(linkMhd, "Mobile HD MP4", "720x1280");
    for (const a of links) {
      addVariant(a, "MP4", null);
    }
    if (items.length === 0) return null;

    const h1 = document.querySelector("main h1, h1");
    const rawTitle = (h1 && h1.textContent && h1.textContent.trim()) || document.title || "MotionBGs Wallpaper";
    const title = rawTitle.replace(/\s*[-|]\s*MotionBGs.*$/i, "").trim() || "MotionBGs Wallpaper";
    const anchor =
      document.querySelector("section.dl .download") ||
      (links[0] && links[0].parentElement) ||
      h1;

    const primary = items[0];
    const buttonLabel =
      primary.label === "4K MP4"
        ? "Set 4K in RustWallpaper"
        : primary.label === "HD MP4"
        ? "Set HD in RustWallpaper"
        : primary.label === "Mobile HD MP4"
        ? "Set Mobile HD in RustWallpaper"
        : "Set in RustWallpaper";

    return {
      primaryUrl: primary.url,
      items,
      title,
      anchor,
      buttonLabel,
      insertInsideAnchor: true,
    };
  }

  function extractMyLiveWallpapersDownloads() {
    const host = window.location.hostname.toLowerCase();
    const path = window.location.pathname.toLowerCase();
    if (!host.includes("mylivewallpapers.com")) return null;
    if (
      path === "/" ||
      path.startsWith("/page/") ||
      path.startsWith("/privacy-policy") ||
      path.startsWith("/download/")
    ) {
      return null;
    }

    const anchors = Array.from(
      document.querySelectorAll(".dd .dbox a.wpdm-download-link[data-downloadurl]")
    );
    if (anchors.length === 0) return null;

    const items = [];
    const seen = new Set();
    let desktopBox = null;

    for (const a of anchors) {
      const url = (a.getAttribute("data-downloadurl") || "").trim();
      if (!/^https?:\/\//i.test(url) || seen.has(url)) continue;
      seen.add(url);
      const box = a.closest(".dbox");
      const boxText = (box && box.textContent ? box.textContent : "").toLowerCase();
      const isMobile = url.toLowerCase().includes("/download/mobile-") || boxText.includes("for mobile");
      if (!isMobile && !desktopBox) {
        desktopBox = box;
      }
      items.push({
        url,
        label: isMobile ? "Mobile MP4" : "Desktop 4K ZIP",
        kind: isMobile ? "video" : "zip",
        isDesktop: !isMobile,
        box,
      });
    }

    if (items.length === 0) return null;
    items.sort((a, b) => Number(b.isDesktop) - Number(a.isDesktop));

    const h1 = document.querySelector("h1.entry-title, h1");
    const rawTitle =
      (h1 && h1.textContent && h1.textContent.trim()) ||
      document.title ||
      "MyLiveWallpapers";
    const title =
      rawTitle.replace(/\s*[-|–]\s*MyLiveWallpapers.*$/i, "").trim() || "MyLiveWallpapers";

    return {
      primaryUrl: items[0].url,
      items,
      title,
      anchor: desktopBox || items[0].box || h1,
      buttonLabel: items[0].isDesktop ? "Set 4K in RustWallpaper" : "Set in RustWallpaper",
      insertInsideAnchor: Boolean(desktopBox || items[0].box),
    };
  }

  function scanWallpaperSites() {
    const host = window.location.hostname.toLowerCase();
    const existingBtn = document.getElementById("RustWallpaperSiteActionBtn");

    let targetUrl = null;
    let anchor = null;
    let defaultTitle = "Live Wallpaper";
    let buttonLabel = "Set in RustWallpaper";
    let insertInsideAnchor = false;
    let allowBrowserDownloadFallback = false;

    if (host.includes("motionbgs.com")) {
      const info = extractMotionBgsDownloads();
      if (info) {
        targetUrl = info.primaryUrl;
        anchor = info.anchor;
        defaultTitle = info.title;
        buttonLabel = info.buttonLabel;
        insertInsideAnchor = info.insertInsideAnchor;
        allowBrowserDownloadFallback = true;
      }
    } else if (host.includes("mylivewallpapers.com")) {
      const info = extractMyLiveWallpapersDownloads();
      if (info) {
        targetUrl = info.primaryUrl;
        anchor = info.anchor;
        defaultTitle = info.title;
        buttonLabel = info.buttonLabel;
        insertInsideAnchor = info.insertInsideAnchor;
        allowBrowserDownloadFallback = true;
      }
    } else if (host.includes("moewalls.com")) {
      const dl =
        document.querySelector("a[href*='.mp4']") ||
        document.querySelector("a[href*='.zip']") ||
        document.querySelector("a.download-button, a.btn-download, a[download]");
      const vid = document.querySelector("video source, video");
      targetUrl = (dl && dl.href) || (vid && (vid.currentSrc || vid.src)) || null;
      anchor = dl || document.querySelector("main h1, h1, .entry-title");
      const h1 = document.querySelector("h1, .entry-title");
      defaultTitle = (h1 && h1.textContent && h1.textContent.trim()) || document.title;
      allowBrowserDownloadFallback = true;
    } else if (host.includes("wallhaven.cc")) {
      const fullImg = document.querySelector("img#wallpaper");
      const fullSrc = fullImg && (fullImg.currentSrc || fullImg.src);
      const sidebarContent = document.querySelector("#showcase-sidebar .sidebar-content");
      if (fullSrc && /^https?:\/\//i.test(fullSrc) && sidebarContent) {
        const existingSection = document.getElementById("RustWallpaperWallhavenSection");
        if (existingBtn && existingBtn.dataset.targetUrl === fullSrc) {
          return;
        }
        if (existingSection) {
          existingSection.remove();
        } else if (existingBtn) {
          existingBtn.remove();
        }

        const wpWidth = Number(fullImg.dataset && fullImg.dataset.wallpaperWidth) || 0;
        const whLabel = wpWidth >= 3840 ? "Set 4K in RustWallpaper" : "Set in RustWallpaper";
        const whTitle = extractWallhavenTitle(fullImg);

        const section = document.createElement("div");
        section.id = "RustWallpaperWallhavenSection";
        section.className = "sidebar-section";

        const btn = createActionLinkButton(
          "button",
          "RustWallpaperSiteActionBtn",
          "rust-wp-desktophut-action-btn",
          whLabel
        );
        btn.dataset.defaultLabel = whLabel;
        btn.dataset.targetUrl = fullSrc;
        btn.style.marginTop = "0";
        btn.title = "Download and apply this Wallhaven wallpaper in RustWallpaper";
        btn.addEventListener("click", async (e) => {
          e.preventDefault();
          e.stopPropagation();
          showStatus(btn, "Sending...", null);
          try {
            const response = await chrome.runtime.sendMessage({
              action: "SET_WALLPAPER",
              url: fullSrc,
              title: whTitle,
              fromPage: true,
              allowBrowserDownloadFallback: true,
            });
            if (response && response.success) {
              const okText = response.viaBrowserDownload
                ? "Downloading..."
                : successLabel(response.data);
              showStatus(btn, okText, true);
            } else if (response && response.daemonOffline) {
              showStatus(btn, "App Offline", false);
              daemonOnline = false;
            } else {
              showStatus(btn, failureLabel(response), false);
            }
          } catch (_) {
            showStatus(btn, "Offline", false);
          }
        });

        section.appendChild(btn);
        const tagsSection = sidebarContent.querySelector('.sidebar-section[data-storage-id="showcase-tags"]');
        if (tagsSection) {
          sidebarContent.insertBefore(section, tagsSection);
        } else {
          sidebarContent.prepend(section);
        }
        return;
      }
    }

    if (existingBtn) {
      if (existingBtn.dataset.targetUrl === (targetUrl || "")) {
        return;
      }
      existingBtn.remove();
    }

    if (!targetUrl || !anchor || !anchor.parentElement) return;
    const btn = createActionLinkButton(
      "button",
      "RustWallpaperSiteActionBtn",
      "rust-wp-desktophut-action-btn",
      buttonLabel
    );
    btn.dataset.defaultLabel = buttonLabel;
    btn.dataset.targetUrl = targetUrl;
    btn.title = "Send directly to RustWallpaper";
    btn.addEventListener("click", async (e) => {
      e.preventDefault();
      e.stopPropagation();
      showStatus(btn, "Sending...", null);
      try {
        const response = await chrome.runtime.sendMessage({
          action: "SET_WALLPAPER",
          url: targetUrl,
          title: defaultTitle,
          fromPage: true,
          allowBrowserDownloadFallback,
        });
        if (response && response.success) {
          const okText = response.viaBrowserDownload
            ? "Downloading..."
            : successLabel(response.data);
          showStatus(btn, okText, true);
        } else if (response && response.daemonOffline) {
          showStatus(btn, "App Offline", false);
          daemonOnline = false;
        } else {
          showStatus(btn, failureLabel(response), false);
        }
      } catch (_) {
        showStatus(btn, "Offline", false);
      }
    });
    if (insertInsideAnchor) {
      anchor.appendChild(btn);
    } else {
      anchor.parentElement.insertBefore(btn, anchor.nextSibling);
    }
  }

  // --- Icon Pack Page Detection & 1-Click Import ---

  const ICON_PACK_ARCHIVE_RE = /\.(zip|rar|7z)(\?.*)?$/i;

  function createIconPackSvg(size = 16) {
    const svg = document.createElementNS(SVG_NS, "svg");
    svg.setAttribute("class", "rust-wp-icon");
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("width", String(size));
    svg.setAttribute("height", String(size));
    svg.setAttribute("fill", "none");
    svg.setAttribute("stroke", "currentColor");
    svg.setAttribute("stroke-width", "2");
    svg.setAttribute("stroke-linecap", "round");
    svg.setAttribute("stroke-linejoin", "round");

    const rects = [
      [3, 3, 7, 7],
      [14, 3, 7, 7],
      [14, 14, 7, 7],
      [3, 14, 7, 7],
    ];
    for (const [x, y, w, h] of rects) {
      const r = document.createElementNS(SVG_NS, "rect");
      r.setAttribute("x", String(x));
      r.setAttribute("y", String(y));
      r.setAttribute("width", String(w));
      r.setAttribute("height", String(h));
      r.setAttribute("rx", "1.5");
      svg.appendChild(r);
    }
    return svg;
  }

  function findDirectIconPackArchiveLink() {
    const links = document.querySelectorAll("a[href]");
    let fallback = null;
    for (const a of links) {
      if (!a.href || !/^https?:\/\//i.test(a.href)) continue;
      if (!ICON_PACK_ARCHIVE_RE.test(a.href)) continue;
      const text = (a.textContent || "").toLowerCase();
      if (/icon|pack|download|ico|curs/i.test(`${a.href} ${text}`)) {
        return a;
      }
      if (!fallback) fallback = a;
    }
    return fallback;
  }

  function findIconPackDownloadTrigger() {
    const candidates = document.querySelectorAll(
      "a[href*='download'], a.download-button, a.btn-download, a[download], button.download-button, button.btn-download, button[data-download]"
    );
    for (const el of candidates) {
      if (el.id === "RustWallpaperIconPackBtn") continue;
      if (el.offsetParent === null && el.tagName !== "A") continue;
      return el;
    }
    return null;
  }

  function isIconPackPage() {
    const host = window.location.hostname.toLowerCase();
    const path = window.location.pathname.toLowerCase();
    if (host.includes("vsthemes.org") && path.includes("/icon/")) return true;
    if (host.includes("icon-icons.com")) return true;
    if (host.includes("icons8.com")) return true;
    if (host.includes("flaticon.com")) return true;
    if (
      host.includes("deviantart.com") &&
      (path.includes("icon") || /\bicons?\b/i.test(document.title || ""))
    ) {
      return true;
    }

    if (
      findDirectIconPackArchiveLink() &&
      /\bicons?\b|icon[-_ ]?pack/i.test(`${document.title || ""} ${window.location.href}`)
    ) {
      return true;
    }
    return false;
  }

  function deriveIconPackPageTitle() {
    const h1 = document.querySelector("h1, .entry-title");
    const raw = (h1 && h1.textContent && h1.textContent.trim()) || document.title || "Icon Pack";
    return (
      raw
        .replace(/\s*[-|–]\s*(vsthemes|deviantart|icons8|icon-icons|flaticon).*$/i, "")
        .trim() || "Icon Pack"
    );
  }

  async function triggerIconPackImport(btn = null) {
    const archiveLink = findDirectIconPackArchiveLink();
    const title = deriveIconPackPageTitle();

    if (archiveLink && archiveLink.href) {
      if (btn) showStatus(btn, "Importing...", null);
      showToast("Importing icon pack into RustWallpaper...", "info");
      try {
        const response = await chrome.runtime.sendMessage({
          action: "IMPORT_ICON_PACK_URL",
          url: archiveLink.href,
          page_url: window.location.href,
          title,
          fromPage: true,
        });
        if (response && response.success) {
          if (btn) showStatus(btn, "Imported!", true);
          return { success: true, method: "direct", response };
        }
        if (response && response.daemonOffline) {
          if (btn) showStatus(btn, "App Offline", false);
          daemonOnline = false;
        } else if (btn) {
          showStatus(btn, (response && response.error) || "Failed", false);
        }
        return { success: false, method: "direct", response };
      } catch (_) {
        if (btn) showStatus(btn, "Offline", false);
        return { success: false, method: "direct" };
      }
    }

    const dlTrigger = findIconPackDownloadTrigger();
    if (dlTrigger) {
      if (btn) showStatus(btn, "Downloading...", true);
      showToast("Starting download — RustWallpaper will auto-import on completion.", "info");
      dlTrigger.click();
      return { success: true, method: "download" };
    }

    if (btn) showStatus(btn, "Importing...", null);
    showToast("Sending icon pack page to RustWallpaper...", "info");
    try {
      const response = await chrome.runtime.sendMessage({
        action: "IMPORT_ICON_PACK_URL",
        url: window.location.href,
        page_url: window.location.href,
        title,
        fromPage: true,
      });
      if (response && response.success) {
        if (btn) showStatus(btn, "Imported!", true);
        return { success: true, method: "page", response };
      }
      if (response && response.daemonOffline) {
        if (btn) showStatus(btn, "App Offline", false);
        daemonOnline = false;
      } else if (btn) {
        showStatus(btn, (response && response.error) || "Failed", false);
      }
      return { success: false, method: "page", response };
    } catch (_) {
      if (btn) showStatus(btn, "Offline", false);
      return { success: false, method: "page" };
    }
  }

  function scanIconPackPage() {
    const existing = document.getElementById("RustWallpaperIconPackBtn");
    if (!isBadgesAllowed() || !isIconPackPage()) {
      if (existing) existing.remove();
      return;
    }
    if (existing || !document.body) return;

    const btn = document.createElement("button");
    btn.id = "RustWallpaperIconPackBtn";
    btn.className = "rust-wp-icon-pack-btn";
    btn.type = "button";
    btn.title = "Import this icon pack into RustWallpaper";
    btn.dataset.defaultLabel = "Import Icon Pack to RustWallpaper";

    const svg = createIconPackSvg(16);
    const label = document.createElement("span");
    label.className = "rust-wp-label";
    label.textContent = "Import Icon Pack to RustWallpaper";

    btn.appendChild(svg);
    btn.appendChild(label);

    btn.addEventListener("click", (e) => {
      e.preventDefault();
      e.stopPropagation();
      void triggerIconPackImport(btn);
    });

    document.body.appendChild(btn);
  }

  // --- Main Batched Scan ---

  async function scanAll() {
    if (!isBadgesAllowed()) return;
    if (scanRunning) {
      rescanQueued = true;
      return;
    }

    scanRunning = true;
    try {
      const videos = document.querySelectorAll("video");
      await processInBatches(videos, attachBadgeToVideo);

      const images = document.querySelectorAll("img");
      await processInBatches(images, attachBadgeToImage);

      scanDesktopHut();
      scanWallpaperSites();
      scanIconPackPage();
      await scanSteamWorkshop();
      await scanPinterest();
      await scanTikTok();
      await scanInstagram();
      await scanReddit();
    } finally {
      scanRunning = false;
      if (rescanQueued) {
        rescanQueued = false;
        void scanAll();
      }
    }
  }

  // --- SPA Navigation & Debounced MutationObserver ---

  let scanTimer = null;
  let lastUrl = window.location.href;

  function debouncedScan() {
    if (scanTimer) clearTimeout(scanTimer);
    scanTimer = setTimeout(() => {
      checkUrlChange();
      void scanAll();
    }, 300);
  }

  function checkUrlChange() {
    if (window.location.href !== lastUrl) {
      lastUrl = window.location.href;
      setTimeout(() => {
        void scanAll();
      }, 400);
    }
  }

  const origPushState = history.pushState;
  const origReplaceState = history.replaceState;
  history.pushState = function () {
    origPushState.apply(history, arguments);
    setTimeout(checkUrlChange, 100);
  };
  history.replaceState = function () {
    origReplaceState.apply(history, arguments);
    setTimeout(checkUrlChange, 100);
  };
  window.addEventListener("popstate", () => {
    setTimeout(checkUrlChange, 100);
  });
  window.addEventListener("hashchange", () => {
    setTimeout(checkUrlChange, 100);
  });

  // --- Bootstrap ---

  async function init() {
    await loadOverlaySettings();

    try {
      const resp = await chrome.runtime.sendMessage({ action: "CHECK_HEALTH" });
      if (resp && typeof resp.online === "boolean") {
        daemonOnline = resp.online;
      }
    } catch (_) {}

    if (isBadgesAllowed()) {
      await scanAll();
    }

    if (document.body) {
      const observer = new MutationObserver(() => {
        debouncedScan();
      });
      observer.observe(document.body, { childList: true, subtree: true });
    }
  }

  void init();
})();
