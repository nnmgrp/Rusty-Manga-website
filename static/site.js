(function () {
  "use strict";

  var THEME_KEY = "manga_site_theme";
  var SIDEBAR_KEY = "manga_site_sidebar_collapsed";
  var darkMedia = window.matchMedia("(prefers-color-scheme: dark)");

  function applyTheme(pref) {
    var eff = pref === "auto" ? (darkMedia.matches ? "dark" : "light") : pref;
    document.documentElement.setAttribute("data-theme", eff);
    document.querySelectorAll("[data-theme-set]").forEach(function (btn) {
      var val = btn.getAttribute("data-theme-set");
      var active = btn.hasAttribute("data-theme-effective") ? val === eff : val === pref;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-pressed", active ? "true" : "false");
    });
  }

  var savedTheme = localStorage.getItem(THEME_KEY) || "auto";
  applyTheme(savedTheme);

  darkMedia.addEventListener("change", function () {
    if ((localStorage.getItem(THEME_KEY) || "auto") === "auto") {
      applyTheme("auto");
    }
  });

  document.querySelectorAll("[data-theme-set]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      var next = btn.getAttribute("data-theme-set");
      localStorage.setItem(THEME_KEY, next);
      applyTheme(next);
    });
  });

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
})();
