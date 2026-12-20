(function () {
  "use strict";

  var THEME_KEY = "manga_site_theme";
  var SIDEBAR_KEY = "manga_site_sidebar_collapsed";
  var SCROLL_MODE_KEY = "manga_site_scroll_mode";
  var darkMedia = window.matchMedia("(prefers-color-scheme: dark)");

  function normalizeScrollMode(val) {
    return val === "page" ? "page" : "inner";
  }

  function applyScrollMode(mode) {
    var eff = normalizeScrollMode(mode);
    document.documentElement.dataset.scrollMode = eff;
    var isPage = eff === "page";
    document.querySelectorAll("[data-scroll-mode-toggle]").forEach(function (btn) {
      btn.textContent = isPage ? "Прокрутка: Страница" : "Прокрутка: Внутри";
      btn.setAttribute("aria-pressed", isPage ? "true" : "false");
      btn.classList.toggle("is-page", isPage);
    });
  }

  var savedScrollMode = "inner";
  try {
    savedScrollMode = normalizeScrollMode(localStorage.getItem(SCROLL_MODE_KEY));
  } catch (e) {}
  applyScrollMode(savedScrollMode);

  document.querySelectorAll("[data-scroll-mode-toggle]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      var cur = normalizeScrollMode(document.documentElement.dataset.scrollMode);
      var next = cur === "page" ? "inner" : "page";
      try {
        localStorage.setItem(SCROLL_MODE_KEY, next);
      } catch (e) {}
      applyScrollMode(next);
    });
  });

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
})();
