(function () {
  "use strict";

  var THEME_KEY = "manga_site_theme";
  var SIDEBAR_KEY = "manga_site_sidebar_collapsed";
  var darkMedia = window.matchMedia("(prefers-color-scheme: dark)");

  function applyTheme(pref) {
    var eff = pref === "auto" ? (darkMedia.matches ? "dark" : "light") : pref;
    document.documentElement.setAttribute("data-theme", eff);
    document.querySelectorAll("[data-theme-set]").forEach(function (btn) {
      btn.classList.toggle("active", btn.getAttribute("data-theme-set") === pref);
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
})();
