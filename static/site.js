(function () {
  "use strict";

  var THEME_KEY = "manga_site_theme";
  var READER_THEME_KEY = "manga_site_reader_theme";
  var READER_MODE_KEY = "manga_site_reader_mode";
  var PAGE_SEPIA_KEY = "manga_site_page_sepia";
  var MRV_SETTINGS_KEY = "mrv:settings:v1";
  var SIDEBAR_KEY = "manga_site_sidebar_collapsed";
  var darkMedia = window.matchMedia("(prefers-color-scheme: dark)");

  function writeMrvSettingsPatch(patch) {
    try {
      var raw = localStorage.getItem(MRV_SETTINGS_KEY);
      var parsed = raw ? JSON.parse(raw) : {};
      if (!parsed || typeof parsed !== "object") parsed = {};
      Object.keys(patch).forEach(function (k) {
        parsed[k] = patch[k];
      });
      localStorage.setItem(MRV_SETTINGS_KEY, JSON.stringify(parsed));
    } catch (e) {}
  }

  function writeMrvTheme(val) {
    writeMrvSettingsPatch({ theme: val });
  }

  function clampSepia(val) {
    var n = parseInt(val, 10);
    if (isNaN(n)) return 0;
    return Math.max(0, Math.min(60, n));
  }

  function applyTheme(pref) {
    var eff = pref === "auto" ? (darkMedia.matches ? "dark" : "light") : pref;
    document.documentElement.setAttribute("data-theme", eff);
    document.querySelectorAll("[data-theme-set]").forEach(function (btn) {
      var val = btn.getAttribute("data-theme-set");
      var active = btn.hasAttribute("data-theme-effective") ? val === eff : val === pref;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-pressed", active ? "true" : "false");
    });
    var cycleBtn = document.getElementById("sb-theme-cycle-btn");
    if (cycleBtn) {
      cycleBtn.setAttribute("data-theme-pref", pref);
      var label = pref === "auto"
        ? "Тема: Авто"
        : (pref === "light" ? "Тема: Светлая" : (pref === "sepia" ? "Тема: Сепия" : "Тема: Тёмная"));
      cycleBtn.setAttribute("title", label + " (нажмите для смены)");
      cycleBtn.setAttribute("aria-label", label);
    }
    var rPref = "sync";
    try { rPref = localStorage.getItem(READER_THEME_KEY) || "sync"; } catch (e) {}
    if (rPref === "sync") {
      writeMrvTheme(eff);
    }
    updateReaderPreview();
  }

  function applyReaderTheme(rPref) {
    document.querySelectorAll("[data-reader-theme-set]").forEach(function (btn) {
      var active = btn.getAttribute("data-reader-theme-set") === rPref;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-pressed", active ? "true" : "false");
    });
    var sitePref = "auto";
    try { sitePref = localStorage.getItem(THEME_KEY) || "auto"; } catch (e) {}
    var effSite = sitePref === "auto" ? (darkMedia.matches ? "dark" : "light") : sitePref;
    writeMrvTheme(rPref === "sync" ? effSite : rPref);
    updateReaderPreview();
  }

  function updateReaderPreview() {
    var viewport = document.getElementById("reader-pref-viewport");
    var pagesEl = document.getElementById("reader-pref-pages");
    var captionEl = document.getElementById("reader-pref-caption");
    if (!viewport || !pagesEl) return;

    var sitePref = "auto";
    var rPref = "sync";
    var mode = "auto";
    var sepia = 0;
    try {
      sitePref = localStorage.getItem(THEME_KEY) || "auto";
      rPref = localStorage.getItem(READER_THEME_KEY) || "sync";
      mode = localStorage.getItem(READER_MODE_KEY) || "auto";
      sepia = clampSepia(localStorage.getItem(PAGE_SEPIA_KEY));
    } catch (e) {}

    var effSite = sitePref === "auto" ? (darkMedia.matches ? "dark" : "light") : sitePref;
    var effBg = rPref === "sync" ? effSite : rPref;
    viewport.setAttribute("data-reader-bg", effBg);

    var bgLabels = {
      sync: "Как сайт",
      light: "Светлый",
      sepia: "Сепия",
      dark: "Тёмный",
      amoled: "AMOLED"
    };
    var modeLabels = {
      auto: "По главе",
      single: "Страница",
      feed: "Лента",
      double: "Разворот"
    };
    if (captionEl) {
      captionEl.textContent = "Фон: " + (bgLabels[rPref] || rPref) + " · Фильтр: " + sepia + "% · " + (modeLabels[mode] || mode);
    }

    var filterStyle = sepia > 0 ? ' style="filter: sepia(' + (sepia / 100).toFixed(2) + ')"' : "";
    if (mode === "double") {
      pagesEl.innerHTML =
        '<div class="mock-page mock-page--spread"' + filterStyle + '><div class="mock-page-tone"></div><div class="mock-line med"></div><div class="mock-line"></div><div class="mock-line short"></div></div>' +
        '<div class="mock-page mock-page--spread"' + filterStyle + '><div class="mock-page-tone"></div><div class="mock-line"></div><div class="mock-line med"></div><div class="mock-line short"></div></div>';
    } else if (mode === "single") {
      pagesEl.innerHTML =
        '<div class="mock-page mock-page--single"' + filterStyle + '><div class="mock-page-tone"></div><div class="mock-line med"></div><div class="mock-line"></div><div class="mock-line short"></div></div>';
    } else if (mode === "feed") {
      pagesEl.innerHTML =
        '<div class="mock-page mock-page--strip"' + filterStyle + '><div class="mock-page-tone"></div><div class="mock-line"></div><div class="mock-line short"></div><div class="mock-line med"></div><div class="mock-line"></div></div>';
    } else {
      pagesEl.innerHTML =
        '<div class="mock-page mock-page--chapter"' + filterStyle + '><div class="mock-page-tone"></div><div class="mock-line med"></div><div class="mock-line"></div><div class="mock-line short"></div></div>';
    }
  }

  function applyPageSepia(val, fromSlider) {
    var clamped = clampSepia(val);
    var rangeEl = document.getElementById("account-page-sepia-range");
    var valEl = document.getElementById("account-page-sepia-val");
    var panelEl = document.getElementById("account-sepia-panel");
    var customTagEl = document.getElementById("account-sepia-custom-tag");
    if (rangeEl) {
      rangeEl.value = String(clamped);
      rangeEl.style.setProperty("--fill", ((clamped / 60) * 100).toFixed(1) + "%");
    }
    if (valEl) valEl.textContent = clamped + "%";
    if (panelEl) panelEl.classList.toggle("is-disabled", clamped === 0);

    var presetVal = clamped === 0 ? 0 : (clamped <= 30 ? 20 : 45);
    document.querySelectorAll("[data-page-sepia-set]").forEach(function (btn) {
      var active = clampSepia(btn.getAttribute("data-page-sepia-set")) === presetVal;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-pressed", active ? "true" : "false");
    });
    if (customTagEl) {
      var isExact = clamped === 0 || clamped === 20 || clamped === 45;
      customTagEl.hidden = !(fromSlider && !isExact);
    }
    writeMrvSettingsPatch({ pageSepia: clamped });
    updateReaderPreview();
  }

  function applyReaderMode(mode) {
    document.querySelectorAll("[data-reader-mode-set]").forEach(function (btn) {
      var active = btn.getAttribute("data-reader-mode-set") === mode;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-pressed", active ? "true" : "false");
    });
    updateReaderPreview();
  }

  var savedTheme = "auto";
  var savedReaderTheme = "sync";
  var savedReaderMode = "auto";
  var savedPageSepia = 0;
  try {
    savedTheme = localStorage.getItem(THEME_KEY) || "auto";
    savedReaderTheme = localStorage.getItem(READER_THEME_KEY) || "sync";
    savedReaderMode = localStorage.getItem(READER_MODE_KEY) || "auto";
    savedPageSepia = clampSepia(localStorage.getItem(PAGE_SEPIA_KEY));
  } catch (e) {}
  applyTheme(savedTheme);
  applyReaderTheme(savedReaderTheme);
  applyPageSepia(savedPageSepia, true);
  applyReaderMode(savedReaderMode);

  darkMedia.addEventListener("change", function () {
    if ((localStorage.getItem(THEME_KEY) || "auto") === "auto") {
      applyTheme("auto");
    }
  });

  document.querySelectorAll("[data-theme-set]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      var next = btn.getAttribute("data-theme-set");
      try { localStorage.setItem(THEME_KEY, next); } catch (e) {}
      applyTheme(next);
    });
  });

  var cycleBtnEl = document.getElementById("sb-theme-cycle-btn");
  if (cycleBtnEl) {
    cycleBtnEl.addEventListener("click", function () {
      var cur = "auto";
      try { cur = localStorage.getItem(THEME_KEY) || "auto"; } catch (e) {}
      var next = cur === "auto" ? "light" : (cur === "light" ? "dark" : "auto");
      try { localStorage.setItem(THEME_KEY, next); } catch (e) {}
      applyTheme(next);
    });
  }

  document.querySelectorAll("[data-reader-theme-set]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      var next = btn.getAttribute("data-reader-theme-set") || "sync";
      try { localStorage.setItem(READER_THEME_KEY, next); } catch (e) {}
      applyReaderTheme(next);
    });
  });

  document.querySelectorAll("[data-reader-mode-set]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      var next = btn.getAttribute("data-reader-mode-set") || "auto";
      try { localStorage.setItem(READER_MODE_KEY, next); } catch (e) {}
      applyReaderMode(next);
    });
  });

  document.querySelectorAll("[data-page-sepia-set]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      var next = clampSepia(btn.getAttribute("data-page-sepia-set"));
      try { localStorage.setItem(PAGE_SEPIA_KEY, String(next)); } catch (e) {}
      applyPageSepia(next, false);
    });
  });

  var sepiaRangeEl = document.getElementById("account-page-sepia-range");
  if (sepiaRangeEl) {
    sepiaRangeEl.addEventListener("input", function () {
      var next = clampSepia(sepiaRangeEl.value);
      try { localStorage.setItem(PAGE_SEPIA_KEY, String(next)); } catch (e) {}
      applyPageSepia(next, true);
    });
  }

  var shell = document.getElementById("shell");
  if (shell && localStorage.getItem(SIDEBAR_KEY) === "1") {
    shell.classList.add("sidebar-collapsed");
  }
  var collapseBtn = document.getElementById("sb-collapse-btn");
  if (collapseBtn && shell) {
    collapseBtn.addEventListener("click", function () {
      var collapsed = shell.classList.toggle("sidebar-collapsed");
      localStorage.setItem(SIDEBAR_KEY, collapsed ? "1" : "0");
    });
  }

  var menuBtn = document.getElementById("mobile-menu-btn");
  var menuSheet = document.getElementById("mobile-menu-sheet");
  var menuClose = document.getElementById("mobile-menu-close");
  if (menuBtn && menuSheet && typeof menuSheet.showModal === "function") {
    var desktopMedia = window.matchMedia("(min-width: 769px)");
    function closeMenu() {
      if (menuSheet.open) menuSheet.close();
    }
    menuBtn.addEventListener("click", function () {
      if (menuSheet.open) {
        menuSheet.close();
      } else {
        menuSheet.showModal();
        menuBtn.setAttribute("aria-expanded", "true");
      }
    });
    if (menuClose) {
      menuClose.addEventListener("click", closeMenu);
    }
    menuSheet.addEventListener("click", function (ev) {
      if (ev.target === menuSheet) closeMenu();
    });
    menuSheet.addEventListener("close", function () {
      menuBtn.setAttribute("aria-expanded", "false");
    });
    desktopMedia.addEventListener("change", function (ev) {
      if (ev.matches) closeMenu();
    });
  }

  var descToggle = document.getElementById("desc-toggle");
  var descText = document.getElementById("detail-desc");
  if (descToggle && descText) {
    if (descText.scrollHeight <= descText.clientHeight + 4) {
      descToggle.style.display = "none";
    } else {
      descToggle.addEventListener("click", function () {
        var expanded = descText.classList.toggle("expanded");
        descToggle.textContent = expanded ? "Свернуть" : "Показать полностью";
      });
    }
  }

  var zoomTrigger = document.querySelector(".cover-zoom-trigger");
  var lightbox = document.getElementById("cover-lightbox");
  if (zoomTrigger && lightbox && typeof lightbox.showModal === "function") {
    var lbInner = document.getElementById("cover-lightbox-inner");
    var lbImg = document.getElementById("cover-lightbox-img");
    var lbSpinner = document.getElementById("cover-lightbox-spinner");
    var lbClose = document.getElementById("cover-lightbox-close");
    var lbOrig = document.getElementById("cover-lightbox-orig");
    var loadToken = 0;

    function showLoaded(token) {
      if (token !== loadToken) return;
      lbSpinner.hidden = true;
      lbImg.hidden = false;
      requestAnimationFrame(function () {
        if (token === loadToken) lbImg.classList.add("is-loaded");
      });
    }

    zoomTrigger.addEventListener("click", function (ev) {
      var fullUrl = zoomTrigger.getAttribute("data-cover-full") || zoomTrigger.getAttribute("href");
      if (!fullUrl) return;
      ev.preventDefault();
      loadToken += 1;
      var myToken = loadToken;
      lbOrig.setAttribute("href", fullUrl);
      lbImg.classList.remove("is-loaded");
      lbImg.hidden = true;
      lbSpinner.hidden = false;
      lightbox.showModal();

      lbImg.onload = function () { showLoaded(myToken); };
      lbImg.onerror = function () {
        if (myToken !== loadToken) return;
        lbSpinner.hidden = true;
      };
      if (lbImg.getAttribute("src") === fullUrl && lbImg.complete && lbImg.naturalWidth > 0) {
        showLoaded(myToken);
      } else {
        lbImg.setAttribute("src", fullUrl);
        if (lbImg.complete && lbImg.naturalWidth > 0) {
          showLoaded(myToken);
        }
      }
    });

    lbClose.addEventListener("click", function () { lightbox.close(); });
    lightbox.addEventListener("click", function (ev) {
      if (ev.target === lightbox || ev.target === lbInner) {
        lightbox.close();
      }
    });
    lightbox.addEventListener("close", function () {
      loadToken += 1;
      lbImg.classList.remove("is-loaded");
      lbSpinner.hidden = true;
    });
  }

  var avatarInput = document.getElementById("avatar-file-input");
  var cropPanel = document.getElementById("avatar-crop-panel");
  var cropStage = document.getElementById("avatar-crop-stage");
  var cropImg = document.getElementById("avatar-crop-img");
  var cropZoom = document.getElementById("avatar-crop-zoom");
  var cropReset = document.getElementById("avatar-crop-reset");
  var cropXInput = document.getElementById("avatar-crop-x");
  var cropYInput = document.getElementById("avatar-crop-y");
  var cropSizeInput = document.getElementById("avatar-crop-size");
  if (avatarInput && cropPanel && cropStage && cropImg && cropZoom && cropXInput && cropYInput && cropSizeInput) {
    var objectUrl = null;
    var natW = 0;
    var natH = 0;
    var zoom = 1;
    var cropX = 0;
    var cropY = 0;
    var cropSide = 1;
    var dragging = false;
    var dragPtrId = null;
    var lastClientX = 0;
    var lastClientY = 0;

    function clampCrop() {
      var minSide = Math.max(1, Math.min(natW, natH));
      cropSide = Math.max(1, minSide / zoom);
      cropX = Math.max(0, Math.min(cropX, Math.max(0, natW - cropSide)));
      cropY = Math.max(0, Math.min(cropY, Math.max(0, natH - cropSide)));
    }

    function renderCrop() {
      if (!natW || !natH) return;
      clampCrop();
      var box = cropStage.clientWidth || 220;
      var scale = box / cropSide;
      cropImg.style.width = (natW * scale).toFixed(2) + "px";
      cropImg.style.height = (natH * scale).toFixed(2) + "px";
      cropImg.style.left = (-cropX * scale).toFixed(2) + "px";
      cropImg.style.top = (-cropY * scale).toFixed(2) + "px";
      var minSide = Math.max(1, Math.min(natW, natH));
      cropXInput.value = (cropX / natW).toFixed(6);
      cropYInput.value = (cropY / natH).toFixed(6);
      cropSizeInput.value = (cropSide / minSide).toFixed(6);
    }

    function resetCrop() {
      zoom = 1;
      cropZoom.value = "1";
      var minSide = Math.max(1, Math.min(natW, natH));
      cropSide = minSide;
      cropX = (natW - cropSide) / 2;
      cropY = (natH - cropSide) / 2;
      renderCrop();
    }

    avatarInput.addEventListener("change", function () {
      var file = avatarInput.files && avatarInput.files[0];
      if (!file) {
        cropPanel.hidden = true;
        cropXInput.value = "";
        cropYInput.value = "";
        cropSizeInput.value = "";
        return;
      }
      if (objectUrl) {
        URL.revokeObjectURL(objectUrl);
      }
      objectUrl = URL.createObjectURL(file);
      cropImg.onload = function () {
        natW = cropImg.naturalWidth || 0;
        natH = cropImg.naturalHeight || 0;
        if (natW > 0 && natH > 0) {
          cropPanel.hidden = false;
          resetCrop();
        }
      };
      cropImg.src = objectUrl;
    });

    cropZoom.addEventListener("input", function () {
      if (!natW || !natH) return;
      var cx = cropX + cropSide / 2;
      var cy = cropY + cropSide / 2;
      zoom = Math.max(1, Math.min(3, parseFloat(cropZoom.value) || 1));
      var minSide = Math.max(1, Math.min(natW, natH));
      cropSide = Math.max(1, minSide / zoom);
      cropX = cx - cropSide / 2;
      cropY = cy - cropSide / 2;
      renderCrop();
    });

    if (cropReset) {
      cropReset.addEventListener("click", resetCrop);
    }

    cropStage.addEventListener("pointerdown", function (ev) {
      if (!natW || !natH || ev.button !== 0) return;
      dragging = true;
      dragPtrId = ev.pointerId;
      lastClientX = ev.clientX;
      lastClientY = ev.clientY;
      cropStage.setPointerCapture(ev.pointerId);
      ev.preventDefault();
    });

    cropStage.addEventListener("pointermove", function (ev) {
      if (!dragging || ev.pointerId !== dragPtrId) return;
      var box = cropStage.clientWidth || 220;
      var scale = box / cropSide;
      var dx = ev.clientX - lastClientX;
      var dy = ev.clientY - lastClientY;
      lastClientX = ev.clientX;
      lastClientY = ev.clientY;
      cropX -= dx / scale;
      cropY -= dy / scale;
      renderCrop();
    });

    function endDrag(ev) {
      if (dragging && (!ev || ev.pointerId === dragPtrId)) {
        dragging = false;
        dragPtrId = null;
      }
    }
    cropStage.addEventListener("pointerup", endDrag);
    cropStage.addEventListener("pointercancel", endDrag);
  }

  document.querySelectorAll("[data-dismiss-banner]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      var id = btn.getAttribute("data-dismiss-banner") || "";
      try {
        localStorage.setItem("mrv_dismissed_banner", id);
      } catch (e) {}
      var el = document.getElementById("site-banner");
      if (el) el.hidden = true;
    });
  });


  // Forum: view modes (list | cards | feed), open modes (page | modal | split), draggable splitter & AJAX interactions
  var forumShell = document.getElementById("forum-shell");
  if (forumShell) {
    var FORUM_VIEW_KEY = "manga_site_forum_view";
    var FORUM_OPEN_KEY = "manga_site_forum_open";
    var FORUM_SPLIT_W_KEY = "manga_site_forum_split_width";
    var forumLayout = document.getElementById("forum-layout");
    var forumTopics = document.getElementById("forum-topics");
    var workspaceEl = forumShell.closest(".workspace");
    var modeSubtitleEl = document.getElementById("forum-mode-subtitle");
    var listTitleEl = document.getElementById("forum-list-title");
    var splitPane = document.getElementById("forum-split-pane");
    var splitBody = document.getElementById("forum-split-body");
    var splitCrumb = document.getElementById("forum-split-crumb");
    var splitClose = document.getElementById("forum-split-close");
    var splitOpenFull = document.getElementById("forum-split-open-full");
    var splitter = document.getElementById("forum-splitter");
    var modalDialog = document.getElementById("forum-topic-dialog");
    var modalBody = document.getElementById("forum-modal-body");
    var modalClose = document.getElementById("forum-modal-close");
    var modalOpenFull = document.getElementById("forum-modal-open-full");
    var sortSelect = document.querySelector(".forum-sort-select");
    var settingsBtn = document.getElementById("forum-settings-btn");
    var settingsPanel = document.getElementById("forum-settings-panel");
    var settingsClose = document.getElementById("forum-settings-close");
    var settingsBackdrop = document.getElementById("forum-settings-backdrop");
    var settingsWrap = document.getElementById("forum-settings-wrap");
    var phoneMedia = window.matchMedia("(max-width: 768px)");
    var splitCapableMedia = window.matchMedia("(min-width: 960px)");
    var activeTopicId = "";
    var activeAbort = null;

    var VIEW_LABELS = { list: "Строки", cards: "Карточки", feed: "Лента" };
    var LIST_TITLES = { list: "Список тем", cards: "Карточки тем", feed: "Лента тем" };

    function getSavedForumView() {
      var v = "feed";
      try {
        v = localStorage.getItem(FORUM_VIEW_KEY) || "feed";
      } catch (e) {}
      return v === "list" || v === "cards" || v === "feed" ? v : "feed";
    }

    function getSavedForumOpen() {
      var m = "modal";
      try {
        m = localStorage.getItem(FORUM_OPEN_KEY) || "modal";
      } catch (e) {}
      return m === "page" || m === "modal" || m === "split" ? m : "modal";
    }

    function getEffectiveOpenMode() {
      if (phoneMedia.matches) return "page";
      var saved = getSavedForumOpen();
      if (saved === "split" && !splitCapableMedia.matches) return "modal";
      return saved;
    }

    function clampSplitWidth(px) {
      var total = forumLayout ? forumLayout.getBoundingClientRect().width : window.innerWidth;
      var maxW = Math.max(300, Math.round(total * 0.65));
      var minW = Math.min(280, maxW);
      return Math.max(minW, Math.min(maxW, Math.round(px)));
    }

    function applySavedSplitWidth() {
      if (!forumLayout) return;
      var raw = "";
      try {
        raw = localStorage.getItem(FORUM_SPLIT_W_KEY) || "";
      } catch (e) {}
      var num = parseFloat(raw);
      if (num > 0 && isFinite(num)) {
        forumLayout.style.setProperty("--forum-split-w", clampSplitWidth(num) + "px");
      } else {
        forumLayout.style.removeProperty("--forum-split-w");
      }
    }

    function applyForumView(view) {
      if (forumTopics) forumTopics.setAttribute("data-forum-view", view);
      if (forumShell) forumShell.setAttribute("data-forum-view", view);
      if (modeSubtitleEl) modeSubtitleEl.textContent = VIEW_LABELS[view] || "Лента";
      if (listTitleEl) listTitleEl.textContent = LIST_TITLES[view] || "Лента тем";
      document.querySelectorAll("[data-forum-view-set]").forEach(function (btn) {
        var active = btn.getAttribute("data-forum-view-set") === view;
        btn.classList.toggle("active", active);
        btn.setAttribute("aria-pressed", active ? "true" : "false");
      });
    }

    function syncForumOpenButtons() {
      var eff = getEffectiveOpenMode();
      document.querySelectorAll("[data-forum-open-set]").forEach(function (btn) {
        var active = btn.getAttribute("data-forum-open-set") === eff;
        btn.classList.toggle("active", active);
        btn.setAttribute("aria-pressed", active ? "true" : "false");
      });
    }

    function updateSplitBreadcrumb(container) {
      if (!splitCrumb || !container) return;
      var art = container.querySelector(".forum-topic-view");
      if (!art) {
        splitCrumb.textContent = "";
        return;
      }
      var cat = art.getAttribute("data-topic-cat") || "";
      var title = art.getAttribute("data-topic-title") || "";
      splitCrumb.textContent = cat && title ? "Форум \u203A " + cat + " \u203A " + title : title;
    }

    function setTopicParam(id) {
      try {
        var url = new URL(window.location.href);
        if (id) {
          url.searchParams.set("topic", id);
        } else {
          url.searchParams.delete("topic");
        }
        window.history.replaceState(null, "", url.toString());
      } catch (e) {}
    }

    function markSelectedCard(id) {
      activeTopicId = id || "";
      document.querySelectorAll("[data-forum-topic-link]").forEach(function (el) {
        var match = activeTopicId && el.getAttribute("data-topic-id") === activeTopicId;
        el.classList.toggle("is-selected", !!match);
      });
    }

    function closeSplitPane(clearUrl) {
      if (forumLayout) forumLayout.classList.remove("is-split");
      if (workspaceEl) workspaceEl.classList.remove("forum-split-active");
      if (splitPane) splitPane.hidden = true;
      if (splitter) splitter.hidden = true;
      if (splitOpenFull) splitOpenFull.hidden = true;
      if (splitCrumb) splitCrumb.textContent = "";
      markSelectedCard("");
      if (clearUrl) setTopicParam("");
    }

    function loadTopicPartial(id, targetEl, fullLinkEl, isSplitTarget) {
      if (activeAbort && typeof activeAbort.abort === "function") {
        activeAbort.abort();
      }
      var ctrl = typeof AbortController === "function" ? new AbortController() : null;
      activeAbort = ctrl;
      var fullUrl = "/forum/t/" + encodeURIComponent(id);
      if (fullLinkEl) {
        fullLinkEl.setAttribute("href", fullUrl);
        fullLinkEl.hidden = false;
      }
      if (targetEl) {
        targetEl.innerHTML = '<div class="forum-loading">Загрузка темы…</div>';
      }
      fetch("/forum/t/" + encodeURIComponent(id) + "/partial", {
        credentials: "same-origin",
        headers: { "X-Forum-Partial": "1" },
        signal: ctrl ? ctrl.signal : undefined
      })
        .then(function (res) {
          if (!res.ok) throw new Error("HTTP " + res.status);
          return res.text();
        })
        .then(function (html) {
          if (targetEl) {
            targetEl.innerHTML = html;
            targetEl.scrollTop = 0;
            if (isSplitTarget) updateSplitBreadcrumb(targetEl);
          }
        })
        .catch(function (err) {
          if (err && err.name === "AbortError") return;
          if (targetEl) {
            targetEl.innerHTML = '<div class="notice err">Не удалось загрузить тему.</div>';
          }
        });
    }

    function openTopicInSplit(id, useExistingHtml) {
      if (!splitPane || !splitBody || !forumLayout) return;
      if (modalDialog && modalDialog.open) modalDialog.close();
      forumLayout.classList.add("is-split");
      if (workspaceEl) workspaceEl.classList.add("forum-split-active");
      applySavedSplitWidth();
      splitPane.hidden = false;
      if (splitter) splitter.hidden = false;
      markSelectedCard(id);
      setTopicParam(id);
      if (splitOpenFull) {
        splitOpenFull.setAttribute("href", "/forum/t/" + encodeURIComponent(id));
        splitOpenFull.hidden = false;
      }
      if (useExistingHtml) {
        updateSplitBreadcrumb(splitBody);
      } else {
        loadTopicPartial(id, splitBody, splitOpenFull, true);
      }
    }

    function openTopicInModal(id) {
      if (!modalDialog || !modalBody || typeof modalDialog.showModal !== "function") {
        window.location.href = "/forum/t/" + encodeURIComponent(id);
        return;
      }
      closeSplitPane(false);
      markSelectedCard(id);
      if (!modalDialog.open) modalDialog.showModal();
      loadTopicPartial(id, modalBody, modalOpenFull, false);
    }

    function closeSettingsPanel() {
      if (settingsPanel) settingsPanel.hidden = true;
      if (settingsBackdrop) settingsBackdrop.hidden = true;
      if (settingsBtn) settingsBtn.setAttribute("aria-expanded", "false");
    }

    function toggleSettingsPanel() {
      if (!settingsPanel || !settingsBtn) return;
      var willOpen = settingsPanel.hidden;
      settingsPanel.hidden = !willOpen;
      if (settingsBackdrop) settingsBackdrop.hidden = !willOpen;
      settingsBtn.setAttribute("aria-expanded", willOpen ? "true" : "false");
    }

    if (settingsBtn && settingsPanel) {
      settingsBtn.addEventListener("click", function (ev) {
        ev.stopPropagation();
        toggleSettingsPanel();
      });
      if (settingsClose) {
        settingsClose.addEventListener("click", closeSettingsPanel);
      }
      if (settingsBackdrop) {
        settingsBackdrop.addEventListener("click", closeSettingsPanel);
      }
      document.addEventListener("click", function (ev) {
        if (settingsPanel.hidden) return;
        if (settingsWrap && !settingsWrap.contains(ev.target)) {
          closeSettingsPanel();
        }
      });
      document.addEventListener("keydown", function (ev) {
        if (ev.key === "Escape" && !settingsPanel.hidden) {
          closeSettingsPanel();
        }
      });
    }

    if (sortSelect && sortSelect.form) {
      sortSelect.addEventListener("change", function () {
        sortSelect.form.submit();
      });
    }

    applyForumView(getSavedForumView());
    syncForumOpenButtons();

    var initTopicId = forumShell.getAttribute("data-initial-topic") || "0";
    if (initTopicId !== "0" && splitCapableMedia.matches) {
      openTopicInSplit(initTopicId, true);
    }

    document.querySelectorAll("[data-forum-view-set]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        var next = btn.getAttribute("data-forum-view-set") || "feed";
        try {
          localStorage.setItem(FORUM_VIEW_KEY, next);
        } catch (e) {}
        applyForumView(next);
      });
    });

    document.querySelectorAll("[data-forum-open-set]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        var next = btn.getAttribute("data-forum-open-set") || "modal";
        try {
          localStorage.setItem(FORUM_OPEN_KEY, next);
        } catch (e) {}
        syncForumOpenButtons();
        var eff = getEffectiveOpenMode();
        if (eff !== "split") {
          closeSplitPane(true);
        }
        if (eff !== "modal" && modalDialog && modalDialog.open) {
          modalDialog.close();
        }
      });
    });

    forumShell.addEventListener("click", function (ev) {
      if (ev.target.closest("[data-forum-bookmark-btn], [data-forum-like-btn]")) {
        return;
      }
      var link = ev.target.closest("[data-forum-topic-link]");
      if (!link) return;
      if (ev.defaultPrevented || ev.button !== 0 || ev.metaKey || ev.ctrlKey || ev.shiftKey || ev.altKey) {
        return;
      }
      var eff = getEffectiveOpenMode();
      if (eff === "page") return;
      var id = link.getAttribute("data-topic-id");
      if (!id) return;
      ev.preventDefault();
      if (eff === "split") {
        openTopicInSplit(id, false);
      } else {
        openTopicInModal(id);
      }
    });

    if (splitter && forumLayout) {
      var draggingSplit = false;
      var splitPtrId = null;

      splitter.addEventListener("pointerdown", function (ev) {
        if (ev.button !== 0 || !splitCapableMedia.matches || !forumLayout.classList.contains("is-split")) return;
        draggingSplit = true;
        splitPtrId = ev.pointerId;
        splitter.classList.add("is-dragging");
        document.body.classList.add("forum-resizing");
        splitter.setPointerCapture(ev.pointerId);
        ev.preventDefault();
      });

      splitter.addEventListener("pointermove", function (ev) {
        if (!draggingSplit || ev.pointerId !== splitPtrId) return;
        var rect = forumLayout.getBoundingClientRect();
        var padLeft = parseFloat(getComputedStyle(forumLayout).paddingLeft) || 0;
        var nextW = clampSplitWidth(ev.clientX - rect.left - padLeft);
        forumLayout.style.setProperty("--forum-split-w", nextW + "px");
      });

      function stopSplitDrag(ev) {
        if (!draggingSplit || (ev && ev.pointerId !== splitPtrId)) return;
        draggingSplit = false;
        splitPtrId = null;
        splitter.classList.remove("is-dragging");
        document.body.classList.remove("forum-resizing");
        var current = forumLayout.style.getPropertyValue("--forum-split-w");
        if (current) {
          try {
            localStorage.setItem(FORUM_SPLIT_W_KEY, String(parseFloat(current) || ""));
          } catch (e) {}
        }
      }
      splitter.addEventListener("pointerup", stopSplitDrag);
      splitter.addEventListener("pointercancel", stopSplitDrag);
      splitter.addEventListener("dblclick", function () {
        forumLayout.style.removeProperty("--forum-split-w");
        try {
          localStorage.removeItem(FORUM_SPLIT_W_KEY);
        } catch (e) {}
      });
    }

    if (splitClose) {
      splitClose.addEventListener("click", function () {
        closeSplitPane(true);
      });
    }
    if (modalClose && modalDialog) {
      modalClose.addEventListener("click", function () {
        modalDialog.close();
      });
    }
    if (modalDialog) {
      modalDialog.addEventListener("click", function (ev) {
        if (ev.target === modalDialog) modalDialog.close();
      });
      modalDialog.addEventListener("close", function () {
        markSelectedCard("");
      });
    }

    function handleViewportChange() {
      syncForumOpenButtons();
      if (!splitCapableMedia.matches && forumLayout && forumLayout.classList.contains("is-split")) {
        closeSplitPane(false);
      }
      if (phoneMedia.matches && modalDialog && modalDialog.open) {
        modalDialog.close();
      }
    }
    phoneMedia.addEventListener("change", handleViewportChange);
    splitCapableMedia.addEventListener("change", handleViewportChange);
  }

  function findForumCsrf(btn) {
    var topicView = btn.closest(".forum-topic-view");
    if (topicView && topicView.getAttribute("data-csrf")) return topicView.getAttribute("data-csrf");
    var form = btn.closest("form");
    if (form) {
      var input = form.querySelector('input[name="_csrf"]');
      if (input && input.value) return input.value;
    }
    var shellEl = document.getElementById("forum-shell");
    return shellEl ? (shellEl.getAttribute("data-csrf") || "") : "";
  }

  function redirectToLoginHere() {
    window.location.href = "/login?next=" + encodeURIComponent(window.location.pathname + window.location.search);
  }

  // Shared delegated handlers for forum likes, bookmarks, reply quotes, file picker & AJAX partial mutations
  document.addEventListener("click", function (ev) {
    var likeBtn = ev.target.closest("[data-forum-like-btn]");
    if (likeBtn) {
      ev.preventDefault();
      ev.stopPropagation();
      if (likeBtn.getAttribute("data-logged-in") !== "1") {
        redirectToLoginHere();
        return;
      }
      var likeId = likeBtn.getAttribute("data-topic-id");
      if (!likeId) return;
      var likeBody = new URLSearchParams();
      likeBody.set("_csrf", findForumCsrf(likeBtn));
      fetch("/forum/t/" + encodeURIComponent(likeId) + "/like", {
        method: "POST",
        body: likeBody,
        credentials: "same-origin",
        headers: { "X-Forum-Partial": "1" }
      })
        .then(function (res) {
          if (res.status === 401) {
            redirectToLoginHere();
            return null;
          }
          if (!res.ok) return null;
          return res.json();
        })
        .then(function (data) {
          if (!data || !data.ok) return;
          document.querySelectorAll('[data-forum-like-btn][data-topic-id="' + likeId + '"]').forEach(function (b) {
            b.classList.toggle("is-active", !!data.liked);
            b.setAttribute("aria-pressed", data.liked ? "true" : "false");
            var cnt = b.querySelector("[data-forum-like-count]");
            if (cnt) cnt.textContent = String(data.likeCount);
          });
        })
        .catch(function () {});
      return;
    }

    var bmBtn = ev.target.closest("[data-forum-bookmark-btn]");
    if (bmBtn) {
      ev.preventDefault();
      ev.stopPropagation();
      if (bmBtn.getAttribute("data-logged-in") !== "1") {
        redirectToLoginHere();
        return;
      }
      var bmId = bmBtn.getAttribute("data-topic-id");
      if (!bmId) return;
      var bmBody = new URLSearchParams();
      bmBody.set("_csrf", findForumCsrf(bmBtn));
      fetch("/forum/t/" + encodeURIComponent(bmId) + "/bookmark", {
        method: "POST",
        body: bmBody,
        credentials: "same-origin",
        headers: { "X-Forum-Partial": "1" }
      })
        .then(function (res) {
          if (res.status === 401) {
            redirectToLoginHere();
            return null;
          }
          if (!res.ok) return null;
          return res.json();
        })
        .then(function (data) {
          if (!data || !data.ok) return;
          document.querySelectorAll('[data-forum-bookmark-btn][data-topic-id="' + bmId + '"]').forEach(function (b) {
            b.classList.toggle("is-active", !!data.bookmarked);
            b.setAttribute("aria-pressed", data.bookmarked ? "true" : "false");
            var lbl = b.querySelector(".forum-bm-label");
            if (lbl) {
              if (b.classList.contains("forum-bookmark-inline")) {
                lbl.textContent = data.bookmarked ? "Сохранено" : "Сохранить";
              } else {
                lbl.textContent = data.bookmarked ? "В закладках" : "В закладки";
              }
            }
          });
        })
        .catch(function () {});
      return;
    }

    var postLikeBtn = ev.target.closest("[data-forum-post-like-btn]");
    if (postLikeBtn) {
      ev.preventDefault();
      ev.stopPropagation();
      if (postLikeBtn.getAttribute("data-logged-in") !== "1") {
        redirectToLoginHere();
        return;
      }
      var postId = postLikeBtn.getAttribute("data-post-id");
      if (!postId) return;
      var plBody = new URLSearchParams();
      plBody.set("_csrf", findForumCsrf(postLikeBtn));
      fetch("/forum/p/" + encodeURIComponent(postId) + "/like", {
        method: "POST",
        body: plBody,
        credentials: "same-origin",
        headers: { "X-Forum-Partial": "1" }
      })
        .then(function (res) {
          if (res.status === 401) {
            redirectToLoginHere();
            return null;
          }
          if (!res.ok) return null;
          return res.json();
        })
        .then(function (data) {
          if (!data || !data.ok) return;
          document.querySelectorAll('[data-forum-post-like-btn][data-post-id="' + postId + '"]').forEach(function (b) {
            b.classList.toggle("is-active", !!data.liked);
            b.setAttribute("aria-pressed", data.liked ? "true" : "false");
            var cnt = b.querySelector("[data-forum-post-like-count]");
            if (cnt) cnt.textContent = String(data.likeCount);
          });
        })
        .catch(function () {});
      return;
    }

    var reportBtn = ev.target.closest("[data-forum-report-post-btn]");
    if (reportBtn) {
      ev.preventDefault();
      ev.stopPropagation();
      var rpId = reportBtn.getAttribute("data-post-id");
      var menuD = reportBtn.closest("details.forum-kebab");
      if (menuD) menuD.open = false;
      if (!rpId) return;
      var rpBody = new URLSearchParams();
      rpBody.set("_csrf", findForumCsrf(reportBtn));
      fetch("/forum/p/" + encodeURIComponent(rpId) + "/report", {
        method: "POST",
        body: rpBody,
        credentials: "same-origin",
        headers: { "X-Forum-Partial": "1" }
      })
        .then(function (res) {
          if (res.status === 401) {
            redirectToLoginHere();
            return null;
          }
          return res.json();
        })
        .then(function (data) {
          if (data && data.message) {
            alert(data.message);
          }
        })
        .catch(function () {});
      return;
    }

    var shareBtn = ev.target.closest("[data-forum-share-btn]");
    if (shareBtn) {
      ev.preventDefault();
      ev.stopPropagation();
      var relPath = shareBtn.getAttribute("data-share-url") || window.location.pathname;
      var absUrl = new URL(relPath, window.location.origin).toString();
      var shareMenu = shareBtn.closest("details.forum-kebab");
      if (shareMenu) shareMenu.open = false;
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(absUrl).then(function () {
          var lbl = shareBtn.querySelector(".forum-share-label");
          if (lbl) {
            var old = lbl.textContent;
            lbl.textContent = "Скопировано";
            setTimeout(function () { lbl.textContent = old; }, 1600);
          }
        }).catch(function () {
          window.prompt("Ссылка на тему:", absUrl);
        });
      } else {
        window.prompt("Ссылка на тему:", absUrl);
      }
      return;
    }

    var mdWrapBtn = ev.target.closest("[data-md-wrap]");
    if (mdWrapBtn) {
      var wrapScope = mdWrapBtn.closest(".forum-composer");
      var wrapTa = wrapScope ? wrapScope.querySelector("textarea[name='body'], textarea") : null;
      if (!wrapTa) return;
      var marker = mdWrapBtn.getAttribute("data-md-wrap") || "**";
      var ws = wrapTa.selectionStart || 0;
      var we = wrapTa.selectionEnd || 0;
      var sel = wrapTa.value.slice(ws, we);
      var replacement = marker + sel + marker;
      wrapTa.setRangeText(replacement, ws, we, "select");
      if (!sel) {
        wrapTa.setSelectionRange(ws + marker.length, ws + marker.length);
      }
      wrapTa.focus();
      return;
    }

    var mdPrefixBtn = ev.target.closest("[data-md-prefix]");
    if (mdPrefixBtn) {
      var prefScope = mdPrefixBtn.closest(".forum-composer");
      var prefTa = prefScope ? prefScope.querySelector("textarea[name='body'], textarea") : null;
      if (!prefTa) return;
      var prefix = mdPrefixBtn.getAttribute("data-md-prefix") || "";
      var ps = prefTa.selectionStart || 0;
      var lineStart = prefTa.value.lastIndexOf("\n", ps - 1) + 1;
      prefTa.setRangeText(prefix, lineStart, lineStart, "end");
      prefTa.focus();
      return;
    }

    var mdLinkBtn = ev.target.closest("[data-md-link]");
    if (mdLinkBtn) {
      var linkScope = mdLinkBtn.closest(".forum-composer");
      var linkTa = linkScope ? linkScope.querySelector("textarea[name='body'], textarea") : null;
      if (!linkTa) return;
      var ls = linkTa.selectionStart || 0;
      var le = linkTa.selectionEnd || 0;
      var linkLabel = linkTa.value.slice(ls, le) || "текст";
      var snippet = "[" + linkLabel + "](https://)";
      linkTa.setRangeText(snippet, ls, le, "end");
      linkTa.setSelectionRange(ls + linkLabel.length + 3, ls + snippet.length - 1);
      linkTa.focus();
      return;
    }

    var editPostBtn = ev.target.closest("[data-forum-edit-post-btn]");
    if (editPostBtn) {
      var editKebab = editPostBtn.closest("details.forum-kebab");
      if (editKebab) editKebab.open = false;
      var postCard = editPostBtn.closest(".forum-post");
      if (!postCard) return;
      var editForm = postCard.querySelector("[data-forum-edit-form]");
      var bodyEl = postCard.querySelector("[data-post-body]");
      if (editForm) {
        editForm.hidden = false;
        var editTa = editForm.querySelector("textarea[name='body']");
        if (editTa) editTa.focus();
      }
      if (bodyEl) bodyEl.hidden = true;
      return;
    }

    var editCancelBtn = ev.target.closest("[data-forum-edit-cancel]");
    if (editCancelBtn) {
      var ecForm = editCancelBtn.closest("[data-forum-edit-form]");
      var ecPost = editCancelBtn.closest(".forum-post");
      var ecBody = ecPost ? ecPost.querySelector("[data-post-body]") : null;
      if (ecForm) ecForm.hidden = true;
      if (ecBody) ecBody.hidden = false;
      return;
    }

    var replyBtn = ev.target.closest("[data-forum-reply-btn]");
    if (replyBtn) {
      var openKebab = replyBtn.closest("details.forum-kebab");
      if (openKebab) openKebab.open = false;
      var scope = replyBtn.closest(".forum-topic-view");
      if (!scope) return;
      var threaded = scope.getAttribute("data-threaded") === "1";
      var parentInput = scope.querySelector("[data-forum-parent-input]");
      var targetBox = scope.querySelector("[data-forum-reply-target]");
      var authorLabel = scope.querySelector("[data-forum-reply-author]");
      var textarea = scope.querySelector('textarea[name="body"]');
      var replyAuthor = replyBtn.getAttribute("data-parent-author") || "";
      if (parentInput) {
        parentInput.value = threaded ? (replyBtn.getAttribute("data-parent-id") || "0") : "0";
      }
      if (threaded && targetBox) {
        if (authorLabel) authorLabel.textContent = replyAuthor;
        targetBox.hidden = false;
      } else if (targetBox) {
        targetBox.hidden = true;
      }
      if (textarea) {
        var mention = replyAuthor ? "@" + replyAuthor + " " : "";
        if (mention && textarea.value.indexOf(mention) !== 0) {
          textarea.value = mention + textarea.value;
        }
        textarea.focus();
        textarea.setSelectionRange(textarea.value.length, textarea.value.length);
        textarea.scrollIntoView({ behavior: "smooth", block: "center" });
      }
      return;
    }

    var cancelBtn = ev.target.closest("[data-forum-reply-cancel]");
    if (cancelBtn) {
      var form = cancelBtn.closest("form");
      if (!form) return;
      var pInput = form.querySelector("[data-forum-parent-input]");
      var tBox = form.querySelector("[data-forum-reply-target]");
      if (pInput) pInput.value = "0";
      if (tBox) tBox.hidden = true;
      return;
    }

    document.querySelectorAll("details.forum-kebab[open]").forEach(function (d) {
      if (!d.contains(ev.target)) d.open = false;
    });
  });

  document.addEventListener("change", function (ev) {
    var genericInput = ev.target.closest("[data-file-picker-input]");
    if (genericInput) {
      var gPicker = genericInput.closest(".forum-file-picker");
      var gLabel = gPicker ? gPicker.querySelector("[data-file-picker-name]") : null;
      if (gLabel) {
        var files = genericInput.files;
        if (!files || files.length === 0) {
          gLabel.textContent = gLabel.getAttribute("data-default-label") || "Выбрать файл";
        } else if (files.length === 1) {
          gLabel.textContent = files[0].name;
        } else {
          gLabel.textContent = "Выбрано файлов: " + files.length;
        }
      }
      return;
    }
    var fileInput = ev.target.closest("[data-forum-file-input]");
    if (!fileInput) return;
    var picker = fileInput.closest(".forum-file-picker");
    var label = picker ? picker.querySelector("[data-forum-file-name]") : null;
    if (!label) return;
    var file = fileInput.files && fileInput.files[0];
    label.textContent = file ? file.name : "Прикрепить фото";
  });

  document.addEventListener("submit", function (ev) {
    if (ev.defaultPrevented) return;
    var form = ev.target.closest("form[data-forum-partial-form]");
    if (!form) return;
    var container = form.closest("#forum-split-body, #forum-modal-body");
    if (!container) return;
    ev.preventDefault();
    var fd = new FormData(form);
    fetch(form.getAttribute("action"), {
      method: (form.getAttribute("method") || "POST").toUpperCase(),
      body: fd,
      credentials: "same-origin",
      headers: { "X-Forum-Partial": "1" }
    })
      .then(function (res) {
        return res.text().then(function (html) {
          return { ok: res.ok, status: res.status, html: html };
        });
      })
      .then(function (result) {
        if (result.status === 401) {
          redirectToLoginHere();
          return;
        }
        container.innerHTML = result.html;
        if (container.id === "forum-split-body") {
          var crumb = document.getElementById("forum-split-crumb");
          var art = container.querySelector(".forum-topic-view");
          if (crumb && art) {
            crumb.textContent = "Форум \u203A " + (art.getAttribute("data-topic-cat") || "") + " \u203A " + (art.getAttribute("data-topic-title") || "");
          }
        }
      })
      .catch(function () {
        form.submit();
      });
  });
  var teamOpacityInput = document.getElementById("team-banner-opacity-input");
  var teamOpacityVal = document.getElementById("team-opacity-val");
  var teamBannerPreview = document.getElementById("team-banner-preview-img");
  if (teamOpacityInput) {
    teamOpacityInput.addEventListener("input", function () {
      var v = Math.max(0, Math.min(100, parseInt(teamOpacityInput.value, 10) || 0));
      if (teamOpacityVal) teamOpacityVal.textContent = v + "%";
      if (teamBannerPreview) teamBannerPreview.style.opacity = (v / 100).toFixed(2);
    });
  }

  var adminNewsRoot = document.getElementById("admin-news-root");
  if (adminNewsRoot) {
    var anewsCsrf = adminNewsRoot.getAttribute("data-csrf") || "";

    function updateCounter(input, out, limit, suffix) {
      if (!input || !out) return;
      var len = input.value.length;
      out.textContent = suffix ? (len + " " + suffix) : (len + " / " + limit);
      out.classList.toggle("is-warn", limit > 0 && len >= Math.floor(limit * 0.9) && len <= limit);
      out.classList.toggle("is-over", limit > 0 && len > limit);
    }

    var aboutTa = document.getElementById("anews-about-ta");
    var aboutCount = document.getElementById("anews-about-count");
    var aboutDirty = document.getElementById("anews-about-dirty");
    var aboutReset = document.getElementById("anews-about-reset");
    var aboutInitial = aboutTa ? aboutTa.value : "";

    function refreshAboutState() {
      if (!aboutTa) return;
      updateCounter(aboutTa, aboutCount, 2000);
      var dirty = aboutTa.value !== aboutInitial;
      if (aboutDirty) aboutDirty.hidden = !dirty;
      if (aboutReset) aboutReset.hidden = !dirty;
    }
    if (aboutTa) {
      refreshAboutState();
      aboutTa.addEventListener("input", refreshAboutState);
    }
    if (aboutReset && aboutTa) {
      aboutReset.addEventListener("click", function () {
        aboutTa.value = aboutInitial;
        refreshAboutState();
      });
    }

    var createTitle = document.getElementById("anews-create-title");
    var createTitleCount = document.getElementById("anews-create-title-count");
    if (createTitle) {
      updateCounter(createTitle, createTitleCount, 140);
      createTitle.addEventListener("input", function () {
        updateCounter(createTitle, createTitleCount, 140);
      });
    }
    var createBody = document.getElementById("anews-create-body");
    var createBodyCount = document.getElementById("anews-create-body-count");
    if (createBody) {
      updateCounter(createBody, createBodyCount, 2000);
      createBody.addEventListener("input", function () {
        updateCounter(createBody, createBodyCount, 2000);
      });
    }

    function setKindSeg(seg, val) {
      if (!seg) return;
      var targetSel = seg.getAttribute("data-anews-kind-seg");
      var hiddenInput = targetSel ? document.querySelector(targetSel) : null;
      if (hiddenInput) hiddenInput.value = val;
      seg.querySelectorAll("[data-kind-val]").forEach(function (btn) {
        btn.classList.toggle("active", btn.getAttribute("data-kind-val") === val);
      });
    }

    adminNewsRoot.querySelectorAll("[data-anews-kind-seg]").forEach(function (seg) {
      seg.addEventListener("click", function (ev) {
        var btn = ev.target.closest("[data-kind-val]");
        if (!btn) return;
        setKindSeg(seg, btn.getAttribute("data-kind-val") || "announcement");
      });
    });

    function switchMdBoxMode(box, mode) {
      var ta = box.querySelector("textarea");
      var out = box.querySelector("[data-md-preview-out]");
      if (!ta || !out) return;
      box.querySelectorAll("[data-md-mode-btn]").forEach(function (btn) {
        var active = btn.getAttribute("data-md-mode-btn") === mode;
        btn.classList.toggle("active", active);
        btn.setAttribute("aria-selected", active ? "true" : "false");
      });
      if (mode === "code") {
        ta.hidden = false;
        out.hidden = true;
        return;
      }
      ta.hidden = true;
      out.hidden = false;
      var raw = ta.value || "";
      if (!raw.trim()) {
        out.classList.add("is-empty");
        out.textContent = "Предпросмотр пуст — введите текст во вкладке «Код».";
        return;
      }
      var reqId = (parseInt(box.getAttribute("data-preview-seq") || "0", 10) || 0) + 1;
      box.setAttribute("data-preview-seq", String(reqId));
      out.classList.add("is-empty");
      out.textContent = "Загрузка предпросмотра…";
      fetch("/admin/markdown-preview", {
        method: "POST",
        credentials: "same-origin",
        headers: {
          "Content-Type": "application/json",
          "X-CSRF-Token": anewsCsrf
        },
        body: JSON.stringify({ text: raw })
      })
        .then(function (resp) {
          return resp.json().then(function (data) {
            return { ok: resp.ok, data: data };
          });
        })
        .then(function (res) {
          if (box.getAttribute("data-preview-seq") !== String(reqId)) return;
          if (!res.ok) {
            out.classList.add("is-empty");
            out.textContent = (res.data && res.data.error) || "Не удалось построить предпросмотр.";
            return;
          }
          out.classList.remove("is-empty");
          out.innerHTML = (res.data && res.data.html) || "";
        })
        .catch(function () {
          if (box.getAttribute("data-preview-seq") !== String(reqId)) return;
          out.classList.add("is-empty");
          out.textContent = "Ошибка сети при предпросмотре.";
        });
    }

    adminNewsRoot.addEventListener("click", function (ev) {
      var modeBtn = ev.target.closest("[data-md-mode-btn]");
      if (modeBtn) {
        var box = modeBtn.closest("[data-md-preview-box]");
        if (box) switchMdBoxMode(box, modeBtn.getAttribute("data-md-mode-btn") || "code");
        return;
      }
      var mdToolBtn = ev.target.closest(".forum-md-btn");
      if (mdToolBtn) {
        var toolBox = mdToolBtn.closest("[data-md-preview-box]");
        if (toolBox) {
          var previewOut = toolBox.querySelector("[data-md-preview-out]");
          if (previewOut && !previewOut.hidden) {
            switchMdBoxMode(toolBox, "code");
          }
        }
      }
    });

    var anewsSearch = document.getElementById("anews-search");
    var anewsList = document.getElementById("anews-list");
    var anewsVisibleCount = document.getElementById("anews-visible-count");
    var anewsEmptyFilter = document.getElementById("anews-empty-filter");
    var activeFilter = "all";

    function applyAnewsFilter() {
      if (!anewsList) return;
      var q = anewsSearch ? anewsSearch.value.trim().toLowerCase() : "";
      var visible = 0;
      anewsList.querySelectorAll(".anews-row").forEach(function (row) {
        var hay = (row.getAttribute("data-search") || "").toLowerCase();
        var kind = row.getAttribute("data-kind") || "";
        var pinned = row.getAttribute("data-pinned") === "1";
        var active = row.getAttribute("data-active") === "1";
        var matchText = !q || hay.indexOf(q) !== -1;
        var matchFilter =
          activeFilter === "all" ||
          (activeFilter === "pinned" && pinned) ||
          (activeFilter === "hidden" && !active) ||
          activeFilter === kind;
        var show = matchText && matchFilter;
        row.hidden = !show;
        if (show) visible += 1;
      });
      if (anewsVisibleCount) anewsVisibleCount.textContent = String(visible);
      if (anewsEmptyFilter) anewsEmptyFilter.hidden = visible !== 0;
    }

    if (anewsSearch) {
      anewsSearch.addEventListener("input", applyAnewsFilter);
    }
    adminNewsRoot.querySelectorAll("[data-anews-filter]").forEach(function (chip) {
      chip.addEventListener("click", function () {
        activeFilter = chip.getAttribute("data-anews-filter") || "all";
        adminNewsRoot.querySelectorAll("[data-anews-filter]").forEach(function (c) {
          c.classList.toggle("active", c === chip);
        });
        applyAnewsFilter();
      });
    });

    var editDialog = document.getElementById("anews-edit-dialog");
    var editForm = document.getElementById("anews-edit-form");
    var editTitle = document.getElementById("anews-edit-title");
    var editTitleCount = document.getElementById("anews-edit-title-count");
    var editBody = document.getElementById("anews-edit-body");
    var editPinned = document.getElementById("anews-edit-pinned");
    var editClose = document.getElementById("anews-edit-close");
    var editCancel = document.getElementById("anews-edit-cancel");
    var editKindSeg = editDialog ? editDialog.querySelector("[data-anews-kind-seg]") : null;

    if (editTitle) {
      editTitle.addEventListener("input", function () {
        updateCounter(editTitle, editTitleCount, 140);
      });
    }
    if (editDialog && typeof editDialog.showModal === "function") {
      function closeEditDialog() {
        if (editDialog.open) editDialog.close();
      }
      if (editClose) editClose.addEventListener("click", closeEditDialog);
      if (editCancel) editCancel.addEventListener("click", closeEditDialog);
      editDialog.addEventListener("click", function (ev) {
        if (ev.target === editDialog) closeEditDialog();
      });

      adminNewsRoot.addEventListener("click", function (ev) {
        var btn = ev.target.closest("[data-anews-edit]");
        if (!btn || !editForm) return;
        var id = btn.getAttribute("data-id") || "0";
        editForm.setAttribute("action", "/admin/announcements/" + encodeURIComponent(id) + "/update");
        setKindSeg(editKindSeg, btn.getAttribute("data-kind") || "announcement");
        if (editTitle) editTitle.value = btn.getAttribute("data-title") || "";
        if (editBody) editBody.value = btn.getAttribute("data-body") || "";
        if (editPinned) editPinned.checked = btn.getAttribute("data-pinned") === "1";
        updateCounter(editTitle, editTitleCount, 140);
        var editBox = editDialog.querySelector("[data-md-preview-box]");
        if (editBox) switchMdBoxMode(editBox, "code");
        editDialog.showModal();
      });
    }
  }

  // Generic <dialog> open/close triggers (used by Admin Content & /manga/{slug} quick upload)
  document.addEventListener("click", function (ev) {
    var openBtn = ev.target.closest("[data-open-dialog]");
    if (openBtn) {
      var sel = openBtn.getAttribute("data-open-dialog");
      var dlg = sel ? document.querySelector(sel) : null;
      if (dlg && typeof dlg.showModal === "function") dlg.showModal();
      return;
    }
    var closeBtn = ev.target.closest("[data-dialog-close]");
    if (closeBtn) {
      var parentDlg = closeBtn.closest("dialog");
      if (parentDlg && parentDlg.open) parentDlg.close();
      return;
    }
    var modeBtn = ev.target.closest("[data-upload-mode-btn]");
    if (modeBtn) {
      var root = modeBtn.closest("[data-upload-mode-root]");
      if (!root) return;
      var mode = modeBtn.getAttribute("data-upload-mode-btn") || "archive";
      root.querySelectorAll("[data-upload-mode-btn]").forEach(function (b) {
        b.classList.toggle("active", b === modeBtn);
      });
      root.querySelectorAll("[data-upload-panel]").forEach(function (p) {
        p.hidden = p.getAttribute("data-upload-panel") !== mode;
      });
    }
  });
  document.querySelectorAll("dialog.anews-dialog").forEach(function (dlg) {
    dlg.addEventListener("click", function (ev) {
      if (ev.target === dlg && dlg.open) dlg.close();
    });
  });

  var adminContentRoot = document.getElementById("admin-content-root");
  if (adminContentRoot) {
    var PAGE_SIZE = 12;
    var currentPage = 1;
    var formatFilter = "all";
    var onlyDrafts = false;
    var searchInput = document.getElementById("acontent-search");
    var listEl = document.getElementById("acontent-series-list");
    var visibleCountEl = document.getElementById("acontent-visible-count");
    var emptyEl = document.getElementById("acontent-empty-filter");
    var pagEl = document.getElementById("acontent-pagination");
    var toggleAllBtn = document.getElementById("acontent-toggle-all");

    function updateToggleAllLabel() {
      if (!toggleAllBtn || !listEl) return;
      var cards = Array.prototype.filter.call(
        listEl.querySelectorAll(".acontent-series-card"),
        function (c) { return !c.hidden; }
      );
      var allOpen = cards.length > 0 && cards.every(function (c) {
        return c.classList.contains("is-open");
      });
      toggleAllBtn.textContent = allOpen ? "Свернуть все" : "Развернуть все";
    }

    function renderContentList(resetPage) {
      if (!listEl) return;
      if (resetPage) currentPage = 1;
      var q = searchInput ? searchInput.value.trim().toLowerCase() : "";
      var allCards = Array.prototype.slice.call(listEl.querySelectorAll(".acontent-series-card"));
      var matched = allCards.filter(function (card) {
        var fmt = card.getAttribute("data-format") || "";
        var hasDrafts = card.getAttribute("data-has-drafts") === "1";
        var hay = (card.getAttribute("data-search") || "").toLowerCase();
        var okFmt = formatFilter === "all" || fmt === formatFilter;
        var okDraft = !onlyDrafts || hasDrafts;
        var okQ = !q || hay.indexOf(q) !== -1;
        return okFmt && okDraft && okQ;
      });

      var totalPages = Math.max(1, Math.ceil(matched.length / PAGE_SIZE));
      if (currentPage > totalPages) currentPage = totalPages;
      var start = (currentPage - 1) * PAGE_SIZE;
      var end = start + PAGE_SIZE;

      allCards.forEach(function (c) { c.hidden = true; });
      matched.forEach(function (c, idx) {
        c.hidden = idx < start || idx >= end;
      });

      if (visibleCountEl) visibleCountEl.textContent = String(matched.length);
      if (emptyEl) emptyEl.hidden = matched.length !== 0;

      if (pagEl) {
        if (totalPages <= 1) {
          pagEl.hidden = true;
          pagEl.innerHTML = "";
        } else {
          pagEl.hidden = false;
          var parts = [];
          parts.push('<button type="button" class="acontent-page-btn" data-acontent-page="' + (currentPage - 1) + '"' + (currentPage <= 1 ? " disabled" : "") + ">←</button>");
          for (var p = 1; p <= totalPages; p += 1) {
            if (totalPages > 7 && p !== 1 && p !== totalPages && Math.abs(p - currentPage) > 1) {
              if (p === 2 || p === totalPages - 1) parts.push('<span class="anews-row-meta" style="padding:0 4px">…</span>');
              continue;
            }
            parts.push('<button type="button" class="acontent-page-btn' + (p === currentPage ? " active" : "") + '" data-acontent-page="' + p + '">' + p + "</button>");
          }
          parts.push('<button type="button" class="acontent-page-btn" data-acontent-page="' + (currentPage + 1) + '"' + (currentPage >= totalPages ? " disabled" : "") + ">→</button>");
          pagEl.innerHTML = parts.join("");
        }
      }
      updateToggleAllLabel();
    }

    if (searchInput) {
      searchInput.addEventListener("input", function () { renderContentList(true); });
    }
    adminContentRoot.querySelectorAll("[data-acontent-format]").forEach(function (chip) {
      chip.addEventListener("click", function () {
        formatFilter = chip.getAttribute("data-acontent-format") || "all";
        adminContentRoot.querySelectorAll("[data-acontent-format]").forEach(function (c) {
          c.classList.toggle("active", c === chip);
        });
        renderContentList(true);
      });
    });
    var draftsBtn = document.getElementById("acontent-drafts-toggle");
    if (draftsBtn) {
      draftsBtn.addEventListener("click", function () {
        onlyDrafts = !onlyDrafts;
        draftsBtn.classList.toggle("active", onlyDrafts);
        draftsBtn.setAttribute("aria-pressed", onlyDrafts ? "true" : "false");
        renderContentList(true);
      });
    }
    if (toggleAllBtn && listEl) {
      toggleAllBtn.addEventListener("click", function () {
        var visibleCards = Array.prototype.filter.call(
          listEl.querySelectorAll(".acontent-series-card"),
          function (c) { return !c.hidden; }
        );
        var shouldOpen = !visibleCards.every(function (c) {
          return c.classList.contains("is-open");
        });
        visibleCards.forEach(function (c) {
          c.classList.toggle("is-open", shouldOpen);
          var tBtn = c.querySelector("[data-acontent-toggle]");
          if (tBtn) tBtn.setAttribute("aria-expanded", shouldOpen ? "true" : "false");
        });
        updateToggleAllLabel();
      });
    }
    if (pagEl) {
      pagEl.addEventListener("click", function (ev) {
        var btn = ev.target.closest("[data-acontent-page]");
        if (!btn || btn.disabled) return;
        var next = parseInt(btn.getAttribute("data-acontent-page") || "1", 10);
        if (!isNaN(next) && next >= 1) {
          currentPage = next;
          renderContentList(false);
          if (listEl) listEl.scrollIntoView({ behavior: "smooth", block: "nearest" });
        }
      });
    }

    var newTitleDlg = document.getElementById("acontent-new-title-dialog");
    var openNewTitleBtn = document.getElementById("acontent-open-new-title");
    if (openNewTitleBtn && newTitleDlg && typeof newTitleDlg.showModal === "function") {
      openNewTitleBtn.addEventListener("click", function () { newTitleDlg.showModal(); });
    }
    var uploadDlg = document.getElementById("acontent-upload-dialog");
    var openUploadBtn = document.getElementById("acontent-open-upload");
    var uploadSeriesSel = document.getElementById("acontent-upload-series");
    if (openUploadBtn && uploadDlg && typeof uploadDlg.showModal === "function") {
      openUploadBtn.addEventListener("click", function () { uploadDlg.showModal(); });
    }

    adminContentRoot.addEventListener("click", function (ev) {
      var toggleBtn = ev.target.closest("[data-acontent-toggle]");
      if (toggleBtn) {
        var card = toggleBtn.closest(".acontent-series-card");
        if (card) {
          var isOpen = card.classList.toggle("is-open");
          toggleBtn.setAttribute("aria-expanded", isOpen ? "true" : "false");
          updateToggleAllLabel();
        }
        return;
      }
      var quickBtn = ev.target.closest("[data-acontent-quick-upload]");
      if (quickBtn && uploadDlg && typeof uploadDlg.showModal === "function") {
        var sid = quickBtn.getAttribute("data-acontent-quick-upload") || "";
        if (uploadSeriesSel && sid) uploadSeriesSel.value = sid;
        uploadDlg.showModal();
      }
    });

    // Slug preview helper (only when user hasn't manually typed a slug)
    var ntTitle = document.getElementById("acontent-nt-title");
    var ntSlug = document.getElementById("acontent-nt-slug");
    var slugTouched = false;
    var translitMap = {
      а:"a",б:"b",в:"v",г:"g",д:"d",е:"e",ё:"yo",ж:"zh",з:"z",и:"i",й:"y",
      к:"k",л:"l",м:"m",н:"n",о:"o",п:"p",р:"r",с:"s",т:"t",у:"u",ф:"f",
      х:"h",ц:"ts",ч:"ch",ш:"sh",щ:"sch",ъ:"",ы:"y",ь:"",э:"e",ю:"yu",я:"ya"
    };
    if (ntSlug) {
      ntSlug.addEventListener("input", function () {
        slugTouched = ntSlug.value.trim().length > 0;
      });
    }
    if (ntTitle && ntSlug) {
      ntTitle.addEventListener("input", function () {
        if (slugTouched) return;
        ntSlug.value = ntTitle.value
          .toLowerCase()
          .split("")
          .map(function (ch) { return translitMap[ch] !== undefined ? translitMap[ch] : ch; })
          .join("")
          .replace(/[^a-z0-9]+/g, "-")
          .replace(/^-+|-+$/g, "")
          .slice(0, 64);
      });
    }

    // Cover image live preview in New Title modal
    var coverInput = document.getElementById("acontent-cover-input");
    var coverPreview = document.getElementById("acontent-cover-preview");
    var coverObjUrl = null;
    if (coverInput && coverPreview) {
      coverInput.addEventListener("change", function () {
        if (coverObjUrl) {
          URL.revokeObjectURL(coverObjUrl);
          coverObjUrl = null;
        }
        var f = coverInput.files && coverInput.files[0];
        if (!f) {
          coverPreview.textContent = "Нет обложки";
          return;
        }
        coverObjUrl = URL.createObjectURL(f);
        coverPreview.innerHTML = "";
        var img = document.createElement("img");
        img.src = coverObjUrl;
        img.alt = "Превью обложки";
        coverPreview.appendChild(img);
      });
    }

    renderContentList(true);
  }

  // Admin → Forum compact category registry (10 per page + scroll + edit modal)
  var adminForumRoot = document.getElementById("admin-forum-root");
  if (adminForumRoot) {
    var F_PAGE_SIZE = 10;
    var fPage = 1;
    var fFilter = "all";
    var fSearch = document.getElementById("aforum-search");
    var fList = document.getElementById("aforum-list");
    var fCount = document.getElementById("aforum-visible-count");
    var fEmpty = document.getElementById("aforum-empty-filter");
    var fPag = document.getElementById("aforum-pagination");

    function renderForumCats(reset) {
      if (!fList) return;
      if (reset) fPage = 1;
      var q = fSearch ? fSearch.value.trim().toLowerCase() : "";
      var rows = Array.prototype.slice.call(fList.querySelectorAll(".aforum-row"));
      var matched = rows.filter(function (row) {
        var locked = row.getAttribute("data-locked") === "1";
        var hay = (row.getAttribute("data-search") || "").toLowerCase();
        var okF = fFilter === "all" || (fFilter === "locked" && locked) || (fFilter === "open" && !locked);
        var okQ = !q || hay.indexOf(q) !== -1;
        return okF && okQ;
      });
      var totalPages = Math.max(1, Math.ceil(matched.length / F_PAGE_SIZE));
      if (fPage > totalPages) fPage = totalPages;
      var start = (fPage - 1) * F_PAGE_SIZE;
      var end = start + F_PAGE_SIZE;
      rows.forEach(function (r) { r.hidden = true; });
      matched.forEach(function (r, idx) { r.hidden = idx < start || idx >= end; });
      if (fCount) fCount.textContent = String(matched.length);
      if (fEmpty) fEmpty.hidden = matched.length !== 0;
      if (fPag) {
        if (totalPages <= 1) {
          fPag.hidden = true;
          fPag.innerHTML = "";
        } else {
          fPag.hidden = false;
          var parts = [];
          parts.push('<button type="button" class="acontent-page-btn" data-aforum-page="' + (fPage - 1) + '"' + (fPage <= 1 ? " disabled" : "") + ">←</button>");
          for (var p = 1; p <= totalPages; p += 1) {
            parts.push('<button type="button" class="acontent-page-btn' + (p === fPage ? " active" : "") + '" data-aforum-page="' + p + '">' + p + "</button>");
          }
          parts.push('<button type="button" class="acontent-page-btn" data-aforum-page="' + (fPage + 1) + '"' + (fPage >= totalPages ? " disabled" : "") + ">→</button>");
          fPag.innerHTML = parts.join("");
        }
      }
    }

    if (fSearch) fSearch.addEventListener("input", function () { renderForumCats(true); });
    adminForumRoot.querySelectorAll("[data-aforum-filter]").forEach(function (chip) {
      chip.addEventListener("click", function () {
        fFilter = chip.getAttribute("data-aforum-filter") || "all";
        adminForumRoot.querySelectorAll("[data-aforum-filter]").forEach(function (c) {
          c.classList.toggle("active", c === chip);
        });
        renderForumCats(true);
      });
    });
    if (fPag) {
      fPag.addEventListener("click", function (ev) {
        var btn = ev.target.closest("[data-aforum-page]");
        if (!btn || btn.disabled) return;
        var next = parseInt(btn.getAttribute("data-aforum-page") || "1", 10);
        if (!isNaN(next) && next >= 1) {
          fPage = next;
          renderForumCats(false);
        }
      });
    }

    var fEditDlg = document.getElementById("aforum-edit-dialog");
    var fEditForm = document.getElementById("aforum-edit-form");
    var fEditName = document.getElementById("aforum-edit-name");
    var fEditOrder = document.getElementById("aforum-edit-order");
    var fEditDesc = document.getElementById("aforum-edit-desc");
    var fEditLocked = document.getElementById("aforum-edit-locked");
    adminForumRoot.addEventListener("click", function (ev) {
      var btn = ev.target.closest("[data-aforum-edit]");
      if (!btn || !fEditDlg || !fEditForm) return;
      var id = btn.getAttribute("data-id") || "0";
      fEditForm.setAttribute("action", "/admin/forum/categories/" + encodeURIComponent(id) + "/update");
      if (fEditName) fEditName.value = btn.getAttribute("data-name") || "";
      if (fEditDesc) fEditDesc.value = btn.getAttribute("data-description") || "";
      if (fEditOrder) fEditOrder.value = btn.getAttribute("data-sort-order") || "0";
      if (fEditLocked) fEditLocked.checked = btn.getAttribute("data-locked") === "1";
      if (typeof fEditDlg.showModal === "function") fEditDlg.showModal();
    });
    renderForumCats(true);
  }

  // Forum multi-image XHR upload with real progress bar, counter N/limit, and Markdown insertion
  function countForumMdImages(text) {
    var re = /!\[[^\]]*\]\(\/media\/forum\/[^)\s]+\.(?:webp|gif)\)/gi;
    var matches = (text || "").match(re);
    return matches ? matches.length : 0;
  }

  function refreshForumUploadCounter(box) {
    if (!box) return;
    var ta = box.querySelector("textarea[name='body']");
    var countEl = box.querySelector("[data-forum-upload-count]");
    if (ta && countEl) {
      countEl.textContent = String(countForumMdImages(ta.value));
    }
  }

  function uploadForumFiles(box, files) {
    if (!box || !files || !files.length) return;
    var ta = box.querySelector("textarea[name='body']");
    var scope = box.getAttribute("data-upload-scope") || "topic";
    var maxImages = parseInt(box.getAttribute("data-max-images") || "0", 10) || 0;
    var csrf = box.getAttribute("data-csrf") || "";
    var prog = box.querySelector("[data-forum-upload-progress]");
    var bar = box.querySelector("[data-forum-upload-bar]");
    var pctEl = box.querySelector("[data-forum-upload-pct]");
    var statusEl = box.querySelector("[data-forum-upload-status]");
    if (!ta) return;

    function showErr(msg) {
      if (!statusEl) return;
      statusEl.textContent = msg;
      statusEl.hidden = false;
    }
    if (statusEl) statusEl.hidden = true;

    var current = countForumMdImages(ta.value);
    var remaining = maxImages - current;
    if (remaining <= 0) {
      showErr("Достигнут лимит изображений (" + maxImages + ").");
      return;
    }
    var queue = Array.prototype.slice.call(files, 0, remaining);
    if (files.length > remaining) {
      showErr("Будут загружены только первые " + remaining + " фото (лимит: " + maxImages + ").");
    }

    var idx = 0;
    function next() {
      if (idx >= queue.length) {
        if (prog) prog.hidden = true;
        refreshForumUploadCounter(box);
        return;
      }
      var file = queue[idx];
      idx += 1;
      var fd = new FormData();
      fd.append("_csrf", csrf);
      fd.append("scope", scope);
      fd.append("file", file);

      var xhr = new XMLHttpRequest();
      xhr.open("POST", "/forum/uploads", true);
      xhr.setRequestHeader("X-CSRF-Token", csrf);
      if (prog) prog.hidden = false;
      if (bar) bar.style.setProperty("--upload-pct", "0%");
      if (pctEl) pctEl.textContent = "0%";
      xhr.upload.addEventListener("progress", function (ev) {
        if (!ev.lengthComputable) return;
        var p = Math.round((ev.loaded / ev.total) * 100);
        if (bar) bar.style.setProperty("--upload-pct", p + "%");
        if (pctEl) pctEl.textContent = p + "%";
      });
      xhr.onload = function () {
        var data = null;
        try { data = JSON.parse(xhr.responseText || "{}"); } catch (e) {}
        if (xhr.status >= 200 && xhr.status < 300 && data && data.url) {
          var snippet = "\n![фото](" + data.url + ")\n";
          var pos = ta.selectionStart || ta.value.length;
          ta.setRangeText(snippet, pos, ta.selectionEnd || pos, "end");
          ta.focus();
          refreshForumUploadCounter(box);
          next();
        } else {
          if (prog) prog.hidden = true;
          showErr((data && data.error) || "Ошибка загрузки файла (" + xhr.status + ").");
        }
      };
      xhr.onerror = function () {
        if (prog) prog.hidden = true;
        showErr("Ошибка сети при загрузке файла.");
      };
      xhr.send(fd);
    }
    next();
  }

  document.addEventListener("change", function (ev) {
    var multi = ev.target.closest("[data-forum-multi-upload]");
    if (!multi) return;
    var box = multi.closest("[data-forum-upload-box]");
    if (box && multi.files && multi.files.length) {
      uploadForumFiles(box, multi.files);
      multi.value = "";
    }
  });
  document.addEventListener("input", function (ev) {
    var ta = ev.target.closest("[data-forum-upload-box] textarea[name='body']");
    if (ta) refreshForumUploadCounter(ta.closest("[data-forum-upload-box]"));
  });
  document.addEventListener("paste", function (ev) {
    var ta = ev.target.closest("[data-forum-upload-box] textarea[name='body']");
    if (!ta || !ev.clipboardData || !ev.clipboardData.files || !ev.clipboardData.files.length) return;
    var imgFiles = Array.prototype.filter.call(ev.clipboardData.files, function (f) {
      return f.type && f.type.indexOf("image/") === 0;
    });
    if (imgFiles.length) {
      ev.preventDefault();
      uploadForumFiles(ta.closest("[data-forum-upload-box]"), imgFiles);
    }
  });
  document.querySelectorAll("[data-forum-upload-box]").forEach(refreshForumUploadCounter);

  // Admin → Settings: Registration & invite codes (.invite-settings-*)
  var inviteRoot = document.getElementById("invite-settings-root");
  if (inviteRoot) {
    var regSel = document.getElementById("invite-reg-mode-select");
    var regDesc = document.getElementById("invite-reg-mode-desc");
    var regHints = {
      open: "Любой посетитель может зарегистрироваться и сразу войти.",
      approval: "Новые аккаунты ожидают ручного подтверждения модератором.",
      invite: "Регистрация доступна только по действующему инвайт-коду.",
      closed: "Регистрация новых аккаунтов полностью закрыта."
    };
    if (regSel && regDesc) {
      regSel.addEventListener("change", function () {
        regDesc.textContent = regHints[regSel.value] || "";
      });
    }

    var maxInput = document.getElementById("invite-max-uses");
    function syncInviteChips() {
      if (!maxInput) return;
      var val = parseInt(maxInput.value || "1", 10);
      if (isNaN(val)) val = 1;
      val = Math.max(1, Math.min(100, val));
      maxInput.value = String(val);
      inviteRoot.querySelectorAll("[data-invite-preset]").forEach(function (ch) {
        ch.classList.toggle("active", parseInt(ch.getAttribute("data-invite-preset") || "0", 10) === val);
      });
    }
    if (maxInput) {
      maxInput.addEventListener("input", syncInviteChips);
      inviteRoot.querySelectorAll("[data-invite-step]").forEach(function (btn) {
        btn.addEventListener("click", function () {
          var delta = parseInt(btn.getAttribute("data-invite-step") || "0", 10);
          var cur = parseInt(maxInput.value || "1", 10) || 1;
          maxInput.value = String(Math.max(1, Math.min(100, cur + delta)));
          syncInviteChips();
        });
      });
      inviteRoot.querySelectorAll("[data-invite-preset]").forEach(function (btn) {
        btn.addEventListener("click", function () {
          maxInput.value = btn.getAttribute("data-invite-preset") || "1";
          syncInviteChips();
        });
      });
    }

    var genBtn = document.getElementById("invite-gen-code-btn");
    var codeInput = document.getElementById("invite-custom-code");
    if (genBtn && codeInput) {
      genBtn.addEventListener("click", function () {
        var chars = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
        var arr = new Uint8Array(10);
        if (window.crypto && window.crypto.getRandomValues) {
          window.crypto.getRandomValues(arr);
        } else {
          for (var i = 0; i < arr.length; i += 1) arr[i] = Math.floor(Math.random() * 256);
        }
        var out = "";
        for (var j = 0; j < arr.length; j += 1) {
          out += chars[arr[j] % chars.length];
          if (j === 4) out += "-";
        }
        codeInput.value = out;
        codeInput.focus();
      });
    }

    var invSearch = document.getElementById("invite-search");
    var invScroll = document.getElementById("invite-codes-scroll");
    var invCount = document.getElementById("invite-visible-count");
    var invEmpty = document.getElementById("invite-empty-filter");
    var invFilter = "all";
    function applyInviteFilter() {
      if (!invScroll) return;
      var q = invSearch ? invSearch.value.trim().toLowerCase() : "";
      var visible = 0;
      invScroll.querySelectorAll(".invite-code-row").forEach(function (row) {
        var st = row.getAttribute("data-status") || "";
        var hay = (row.getAttribute("data-search") || "").toLowerCase();
        var show = (invFilter === "all" || st === invFilter) && (!q || hay.indexOf(q) !== -1);
        row.hidden = !show;
        if (show) visible += 1;
      });
      if (invCount) invCount.textContent = String(visible);
      if (invEmpty) invEmpty.hidden = visible !== 0;
    }
    if (invSearch) invSearch.addEventListener("input", applyInviteFilter);
    inviteRoot.querySelectorAll("[data-invite-filter]").forEach(function (chip) {
      chip.addEventListener("click", function () {
        invFilter = chip.getAttribute("data-invite-filter") || "all";
        inviteRoot.querySelectorAll("[data-invite-filter]").forEach(function (c) {
          c.classList.toggle("active", c === chip);
        });
        applyInviteFilter();
      });
    });

    inviteRoot.addEventListener("click", function (ev) {
      var copyBtn = ev.target.closest("[data-copy-invite]");
      if (!copyBtn) return;
      var code = copyBtn.getAttribute("data-copy-invite") || "";
      var label = copyBtn.querySelector("span");
      function markCopied() {
        copyBtn.classList.add("is-copied");
        if (label) label.textContent = "Скопировано";
        setTimeout(function () {
          copyBtn.classList.remove("is-copied");
          if (label) label.textContent = "Копировать";
        }, 1600);
      }
      if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(code).then(markCopied).catch(function () {});
      }
    });
  }

  /* Public catalog: grid/list switcher (localStorage) + lazy expandable chapters */
  var catalogRoot = document.getElementById("catalog-root");
  if (catalogRoot) {
    var CAT_VIEW_KEY = "manga_site_catalog_view";
    var CAT_CH_PER_PAGE = 10;
    var catViewInput = document.getElementById("catalog-view-input");
    var catCollapseAllBtn = document.getElementById("cat-collapse-all-btn");
    var catCache = Object.create(null); // slug -> { loading, error, chapters }
    var catUi = Object.create(null);    // slug -> { search, sort, page }

    function escHtml(s) {
      return String(s == null ? "" : s)
        .replace(/&/g, "&amp;")
        .replace(/</g, "&lt;")
        .replace(/>/g, "&gt;")
        .replace(/"/g, "&quot;")
        .replace(/'/g, "&#39;");
    }

    function setCatalogView(view, persist) {
      var v = view === "list" ? "list" : "grid";
      catalogRoot.setAttribute("data-catalog-view", v);
      if (catViewInput) catViewInput.value = v;
      if (persist) {
        try { localStorage.setItem(CAT_VIEW_KEY, v); } catch (e) {}
      }
      document.querySelectorAll("[data-catalog-view-btn]").forEach(function (btn) {
        var active = btn.getAttribute("data-catalog-view-btn") === v;
        btn.classList.toggle("active", active);
        btn.setAttribute("aria-pressed", active ? "true" : "false");
      });
    }

    function syncCollapseAllBtn() {
      if (!catCollapseAllBtn) return;
      var anyOpen = !!catalogRoot.querySelector(".cat-item.is-open");
      catCollapseAllBtn.hidden = !anyOpen;
    }

    function getCatUi(slug) {
      if (!catUi[slug]) {
        catUi[slug] = { search: "", sort: "desc", page: 1 };
      }
      return catUi[slug];
    }

    function buildPageWindow(cur, total) {
      var out = [];
      var lastEllipsis = false;
      for (var i = 1; i <= total; i++) {
        if (i === 1 || i === total || Math.abs(i - cur) <= 1) {
          out.push(i);
          lastEllipsis = false;
        } else if (!lastEllipsis) {
          out.push(0);
          lastEllipsis = true;
        }
      }
      return out;
    }

    function renderChapterPanel(slug, panel) {
      var entry = catCache[slug];
      if (!entry || entry.loading) {
        panel.innerHTML = '<div class="cat-ch-status">Загрузка глав…</div>';
        return;
      }
      if (entry.error) {
        panel.innerHTML = '<div class="cat-ch-status">' + escHtml(entry.error) + '</div>';
        return;
      }
      var all = entry.chapters || [];
      if (all.length === 0) {
        panel.innerHTML = '<div class="cat-ch-status">Опубликованных глав пока нет.</div>';
        return;
      }

      var ui = getCatUi(slug);
      var q = ui.search.trim().toLowerCase();
      var list = all.filter(function (c) {
        if (!q) return true;
        return ((c.label || "") + " " + (c.title || "")).toLowerCase().indexOf(q) !== -1;
      });
      list.sort(function (a, b) {
        var diff = (Number(a.number) || 0) - (Number(b.number) || 0);
        if (Math.abs(diff) < 1e-6) diff = (a.id || 0) - (b.id || 0);
        return ui.sort === "desc" ? -diff : diff;
      });

      var total = list.length;
      var totalPages = Math.max(1, Math.ceil(total / CAT_CH_PER_PAGE));
      if (ui.page > totalPages) ui.page = totalPages;
      if (ui.page < 1) ui.page = 1;
      var start = (ui.page - 1) * CAT_CH_PER_PAGE;
      var slice = list.slice(start, start + CAT_CH_PER_PAGE);

      var toolbarHtml = "";
      if (all.length >= 5) {
        toolbarHtml =
          '<div class="cat-ch-toolbar">' +
            '<input type="search" class="cat-ch-search" data-cat-ch-search="' + escHtml(slug) + '" value="' + escHtml(ui.search) + '" placeholder="Фильтр глав…" aria-label="Фильтр глав">' +
            '<button type="button" class="cat-ch-sort-btn" data-cat-ch-sort="' + escHtml(slug) + '">' + (ui.sort === "desc" ? "Новые ↓" : "Старые ↑") + "</button>" +
          "</div>";
      }

      var rowsHtml = slice.length === 0
        ? '<div class="cat-ch-status">Главы не найдены.</div>'
        : '<div class="cat-ch-scroll">' + slice.map(function (c) {
            var badge = "";
            if (c.isRead) {
              badge = '<span class="cat-chip cat-chip--lib is-completed">Прочитано</span>';
            } else if (c.readPage > 0 && c.pageCount > 0) {
              badge = '<span class="cat-chip">стр. ' + escHtml(c.readPage) + "/" + escHtml(c.pageCount) + "</span>";
            }
            var titlePart = c.title ? '<span class="cat-ch-title">' + escHtml(c.title) + "</span>" : "";
            var pagesPart = c.pageCount > 0 ? "<span>" + escHtml(c.pageCount) + " стр.</span>" : "";
            var datePart = c.date ? "<span>" + escHtml(c.date) + "</span>" : "";
            return (
              '<a class="cat-ch-row" href="/read/' + encodeURIComponent(c.id) + '">' +
                '<div class="cat-ch-main">' +
                  '<span class="cat-ch-dot' + (c.isRead ? " is-read" : "") + '"></span>' +
                  '<span class="cat-ch-label">' + escHtml(c.label) + "</span>" +
                  titlePart +
                  badge +
                "</div>" +
                '<div class="cat-ch-meta">' + pagesPart + datePart + "</div>" +
              "</a>"
            );
          }).join("") + "</div>";

      var pagerHtml = "";
      if (total > CAT_CH_PER_PAGE) {
        var win = buildPageWindow(ui.page, totalPages);
        pagerHtml =
          '<div class="cat-ch-pager">' +
            "<span>" + (start + 1) + "–" + Math.min(start + CAT_CH_PER_PAGE, total) + " из " + total + "</span>" +
            '<div class="cat-ch-pager-btns">' +
              '<button type="button" class="cat-ch-pg-btn" data-cat-ch-pg="' + (ui.page - 1) + '" data-cat-slug="' + escHtml(slug) + '"' + (ui.page === 1 ? " disabled" : "") + ">‹</button>" +
              win.map(function (p) {
                if (p === 0) return '<span class="cat-page-ellipsis">…</span>';
                return '<button type="button" class="cat-ch-pg-btn' + (p === ui.page ? " active" : "") + '" data-cat-ch-pg="' + p + '" data-cat-slug="' + escHtml(slug) + '">' + p + "</button>";
              }).join("") +
              '<button type="button" class="cat-ch-pg-btn" data-cat-ch-pg="' + (ui.page + 1) + '" data-cat-slug="' + escHtml(slug) + '"' + (ui.page === totalPages ? " disabled" : "") + ">›</button>" +
            "</div>" +
          "</div>";
      }

      var activeSearch = panel.querySelector("[data-cat-ch-search]");
      var hadFocus = activeSearch && document.activeElement === activeSearch;
      var caretPos = hadFocus ? activeSearch.selectionStart : null;
      panel.innerHTML = toolbarHtml + rowsHtml + pagerHtml;
      if (hadFocus) {
        var nextInput = panel.querySelector("[data-cat-ch-search]");
        if (nextInput) {
          nextInput.focus();
          if (caretPos != null && nextInput.setSelectionRange) {
            try { nextInput.setSelectionRange(caretPos, caretPos); } catch (e) {}
          }
        }
      }
    }

    function loadAndRenderChapters(slug, panel) {
      if (catCache[slug] && !catCache[slug].error) {
        renderChapterPanel(slug, panel);
        return;
      }
      catCache[slug] = { loading: true, error: "", chapters: [] };
      renderChapterPanel(slug, panel);
      fetch("/api/catalog/" + encodeURIComponent(slug) + "/chapters", {
        credentials: "same-origin",
        headers: { "Accept": "application/json" }
      })
        .then(function (res) {
          return res.json().then(function (data) {
            return { ok: res.ok, data: data };
          });
        })
        .then(function (result) {
          if (!result.ok || !result.data || !Array.isArray(result.data.chapters)) {
            catCache[slug] = {
              loading: false,
              error: (result.data && result.data.error) || "Не удалось загрузить главы.",
              chapters: []
            };
          } else {
            catCache[slug] = { loading: false, error: "", chapters: result.data.chapters };
          }
          renderChapterPanel(slug, panel);
        })
        .catch(function () {
          catCache[slug] = { loading: false, error: "Ошибка сети при загрузке глав.", chapters: [] };
          renderChapterPanel(slug, panel);
        });
    }

    document.querySelectorAll("[data-catalog-view-btn]").forEach(function (btn) {
      btn.addEventListener("click", function () {
        setCatalogView(btn.getAttribute("data-catalog-view-btn") || "grid", true);
      });
    });

    if (catCollapseAllBtn) {
      catCollapseAllBtn.addEventListener("click", function () {
        catalogRoot.querySelectorAll(".cat-item.is-open").forEach(function (art) {
          art.classList.remove("is-open");
          var panel = art.querySelector("[data-cat-panel]");
          if (panel) panel.hidden = true;
          art.querySelectorAll("[data-cat-expand]").forEach(function (b) {
            b.setAttribute("aria-expanded", "false");
          });
        });
        syncCollapseAllBtn();
      });
    }

    catalogRoot.addEventListener("click", function (ev) {
      var expandBtn = ev.target.closest("[data-cat-expand]");
      if (expandBtn) {
        var slug = expandBtn.getAttribute("data-cat-expand");
        var art = expandBtn.closest(".cat-item");
        if (!slug || !art) return;
        var panel = art.querySelector("[data-cat-panel]");
        if (!panel) return;
        var willOpen = !art.classList.contains("is-open");
        art.classList.toggle("is-open", willOpen);
        panel.hidden = !willOpen;
        art.querySelectorAll("[data-cat-expand]").forEach(function (b) {
          b.setAttribute("aria-expanded", willOpen ? "true" : "false");
        });
        if (willOpen) {
          loadAndRenderChapters(slug, panel);
        }
        syncCollapseAllBtn();
        return;
      }

      var sortBtn = ev.target.closest("[data-cat-ch-sort]");
      if (sortBtn) {
        var sSlug = sortBtn.getAttribute("data-cat-ch-sort");
        var sPanel = sortBtn.closest("[data-cat-panel]");
        if (!sSlug || !sPanel) return;
        var sUi = getCatUi(sSlug);
        sUi.sort = sUi.sort === "desc" ? "asc" : "desc";
        sUi.page = 1;
        renderChapterPanel(sSlug, sPanel);
        return;
      }

      var pgBtn = ev.target.closest("[data-cat-ch-pg]");
      if (pgBtn && !pgBtn.disabled) {
        var pSlug = pgBtn.getAttribute("data-cat-slug");
        var pPanel = pgBtn.closest("[data-cat-panel]");
        if (!pSlug || !pPanel) return;
        var pUi = getCatUi(pSlug);
        pUi.page = parseInt(pgBtn.getAttribute("data-cat-ch-pg") || "1", 10) || 1;
        renderChapterPanel(pSlug, pPanel);
      }
    });

    catalogRoot.addEventListener("input", function (ev) {
      var search = ev.target.closest("[data-cat-ch-search]");
      if (!search) return;
      var slug = search.getAttribute("data-cat-ch-search");
      var panel = search.closest("[data-cat-panel]");
      if (!slug || !panel) return;
      var ui = getCatUi(slug);
      ui.search = search.value;
      ui.page = 1;
      renderChapterPanel(slug, panel);
    });
  }
})();
