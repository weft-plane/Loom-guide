// Navigation bar: highlights the section you are reading, slides a pill under the link, shows how far
// down the page you are, shrinks once you scroll, and opens as a menu on small screens.
(function () {
  var bar = document.getElementById("top-bar");
  var nav = document.getElementById("site-nav");
  if (!bar || !nav) return;
  var links = Array.prototype.slice.call(nav.querySelectorAll("a"));
  var pill = nav.querySelector(".nav-pill");
  var progress = document.getElementById("progress");
  var btn = document.getElementById("menu-btn");
  var cfg = window.GUIDE || {};

  // GitHub link, only when the guide knows where Loom lives.
  var gh = document.getElementById("gh-link");
  if (gh && cfg.repo) { gh.href = cfg.repo.replace(/\.git$/, ""); gh.hidden = false; }

  var sections = links.map(function (a) { return document.querySelector(a.getAttribute("href")); });
  var active = -1, hover = null;

  function place(link) {
    if (!pill) return;
    if (!link || getComputedStyle(pill).display === "none") { pill.classList.remove("on"); return; }
    pill.style.width = link.offsetWidth + "px";
    pill.style.transform = "translateX(" + link.offsetLeft + "px)";
    pill.classList.add("on");
  }
  function setActive(i) {
    if (i === active) return;
    active = i;
    links.forEach(function (a, n) { if (n === i) a.setAttribute("aria-current", "true"); else a.removeAttribute("aria-current"); });
    if (!hover) place(links[i]);
  }

  function update() {
    var y = window.scrollY;
    bar.classList.toggle("scrolled", y > 8);
    var max = Math.max(1, document.documentElement.scrollHeight - window.innerHeight);
    if (progress) progress.style.transform = "scaleX(" + Math.min(1, y / max).toFixed(4) + ")";
    var line = y + bar.offsetHeight + window.innerHeight * 0.25, idx = -1;
    for (var i = 0; i < sections.length; i++) {
      if (sections[i] && sections[i].getBoundingClientRect().top + y <= line) idx = i;
    }
    if (y + window.innerHeight >= document.documentElement.scrollHeight - 4) idx = sections.length - 1;
    if (y < 40) idx = -1;
    setActive(idx);
  }
  var ticking = false;
  window.addEventListener("scroll", function () {
    if (ticking) return;
    ticking = true;
    requestAnimationFrame(function () { ticking = false; update(); });
  }, { passive: true });
  window.addEventListener("resize", function () { active = -2; update(); });

  // The pill follows the pointer (or keyboard focus) and returns to the current section.
  links.forEach(function (a) {
    a.addEventListener("mouseenter", function () { hover = a; place(a); });
    a.addEventListener("focus", function () { hover = a; place(a); });
  });
  function rest() { hover = null; place(links[active]); }
  nav.addEventListener("mouseleave", rest);
  nav.addEventListener("focusout", function (e) { if (!nav.contains(e.relatedTarget)) rest(); });

  // Menu on small screens.
  function setOpen(open) {
    nav.classList.toggle("open", open);
    btn.setAttribute("aria-expanded", String(open));
    btn.setAttribute("aria-label", open ? "Close the menu" : "Open the menu");
  }
  btn.addEventListener("click", function () { setOpen(!nav.classList.contains("open")); });
  links.forEach(function (a) { a.addEventListener("click", function () { setOpen(false); }); });
  document.addEventListener("keydown", function (e) { if (e.key === "Escape" && nav.classList.contains("open")) { setOpen(false); btn.focus(); } });
  document.addEventListener("click", function (e) { if (nav.classList.contains("open") && !bar.contains(e.target)) setOpen(false); });

  update();
  if (document.fonts && document.fonts.ready) document.fonts.ready.then(function () { active = -2; update(); });
})();
