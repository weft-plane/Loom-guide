// Small helpers for the guide page: system picker, copy buttons, the clone command, and the tour button.
(function () {
  var body = document.body;
  var cfg = window.GUIDE || {};

  // Pick the system once, remember it.
  var saved = null;
  try { saved = localStorage.getItem("guide_os"); } catch (e) {}
  var guess = /Win/i.test(navigator.platform || "") ? "win" : "unix";
  function setOs(os) {
    body.setAttribute("data-system", os);
    document.querySelectorAll(".os button").forEach(function (b) {
      b.setAttribute("aria-pressed", String(b.getAttribute("data-pick") === os));
    });
    try { localStorage.setItem("guide_os", os); } catch (e) {}
  }
  setOs(saved === "win" || saved === "unix" ? saved : guess);
  document.querySelectorAll(".os button").forEach(function (b) {
    b.addEventListener("click", function () { setOs(b.getAttribute("data-pick")); });
  });

  // The clone command.
  var clone = document.getElementById("clone-cmd");
  if (clone) {
    clone.textContent = "git clone " + (cfg.repo || "<repository-url>") + " " + (cfg.folder || "loom") + "\ncd " + (cfg.folder || "loom");
  }

  // Copy buttons.
  document.querySelectorAll(".code .copy").forEach(function (btn) {
    btn.addEventListener("click", function () {
      var text = btn.parentElement.querySelector("pre").innerText;
      var done = function () {
        btn.textContent = "Copied";
        setTimeout(function () { btn.textContent = "Copy"; }, 1400);
      };
      if (navigator.clipboard && navigator.clipboard.writeText) navigator.clipboard.writeText(text).then(done, done);
      else {
        var ta = document.createElement("textarea");
        ta.value = text; document.body.appendChild(ta); ta.select();
        try { document.execCommand("copy"); } catch (e) {}
        ta.remove(); done();
      }
    });
  });

  // "Start the guided tour" presses the demo's own Tutorial button (same origin).
  var tourBtn = document.getElementById("tour-btn");
  var frame = document.getElementById("demo");
  if (tourBtn && frame) {
    tourBtn.addEventListener("click", function () {
      var tries = 0;
      (function press() {
        try {
          var doc = frame.contentDocument;
          var open = doc && doc.querySelector("header .tour-open");
          if (open) { open.click(); frame.scrollIntoView({ behavior: "smooth", block: "center" }); return; }
        } catch (e) {}
        if (++tries < 20) setTimeout(press, 250);
        else window.open("demo/", "_blank", "noopener");
      })();
    });
  }
})();
