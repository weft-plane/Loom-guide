// The "how it sits in the middle" diagram: dots travel along the lines between the agent, Loom's four steps and the
// model. A dot changes colour (and shrinks a little) where Loom edits it. Runs only while the section is on screen.
(function () {
  var svgs = Array.prototype.slice.call(document.querySelectorAll("svg.flow"));
  if (!svgs.length) return;
  var NS = "http://www.w3.org/2000/svg";
  var reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  var dark = window.matchMedia("(prefers-color-scheme: dark)");

  function setup(svg) {
    var q = function (s) { return svg.querySelector(s); };
    var st = {
      svg: svg, group: q(".dots"), dots: [], clock: { main: 0.2, resp: 1.2, bypass: 3, edit: 1.6 },
      paths: { main: q(".p-main"), resp: q(".p-resp"), bypass: q(".p-bypass"), edit: q(".p-edit") },
      stages: Array.prototype.slice.call(svg.querySelectorAll(".stage")).map(function (g) {
        return { el: g, t0: parseFloat(g.getAttribute("data-t0")), t1: parseFloat(g.getAttribute("data-t1")) };
      }),
    };
    st.chips = Array.prototype.slice.call(svg.querySelectorAll(".chip")).map(function (g) { return buildChip(g); });
    var eye = q(".eye-turn");
    if (eye) st.eye = { g: eye, from: -60, to: 60, t: 0, dur: 1.2 };
    st.len = {};
    Object.keys(st.paths).forEach(function (k) { if (st.paths[k]) st.len[k] = st.paths[k].getTotalLength(); });
    return st;
  }

  // Colours: as the agent sent it is pale blue, deeper blue while recorded and planned. In the Edit step the dot
  // takes the colour of the change applied to it (pin, weight, rewrite, summarize or drop) and keeps it onwards.
  var TYPES = { pin: { h: 46, s: 96, r: 5.6 }, weight: { h: 318, s: 88, r: 7 }, rewrite: { h: 186, s: 92, r: 3.8 }, cut: { h: 18, s: 94, r: 2.9 } };
  var NAMES = ["pin", "weight", "rewrite", "cut"];

  // Each edit chip plays a small demonstration when a request with that edit passes through:
  // a pin appears, a slider moves, some text is replaced, three lines of text become two. Then it fades.
  function el(tag, attrs, parent) {
    var e = document.createElementNS(NS, tag);
    for (var k in attrs) e.setAttribute(k, attrs[k]);
    if (parent) parent.appendChild(e);
    return e;
  }
  var clamp01 = function (v) { return v < 0 ? 0 : v > 1 ? 1 : v; };
  var ease = function (v) { v = clamp01(v); return v * v * (3 - 2 * v); };
  var rand = function (a, b) { return a + Math.random() * (b - a); };
  function buildChip(g) {
    var rect = g.querySelector("rect"), label = g.querySelector("text"), type = g.getAttribute("data-type");
    var x = +rect.getAttribute("x"), y = +rect.getAttribute("y"), w = +rect.getAttribute("width"), h = +rect.getAttribute("height");
    var cx = x + w / 2, cy = y + h / 2, T = TYPES[type];
    var col = "hsl(" + T.h + "," + T.s + "%," + (dark.matches ? 66 : 44) + "%)";
    var viz = el("g", { "class": "viz", opacity: 0 }, g);
    var c = { el: g, type: type, label: label, viz: viz, p: 0, active: false, update: function () {} };

    if (type === "pin") {
      var pin = el("g", {}, viz);
      el("circle", { cx: 0, cy: -5, r: 5.2, fill: col }, pin);
      el("path", { d: "M0,0 L0,10", stroke: col, "stroke-width": 2.4, "stroke-linecap": "round" }, pin);
      el("path", { d: "M-6,-1 L6,-1", stroke: col, "stroke-width": 2, "stroke-linecap": "round" }, pin);
      c.update = function (p) {
        var s = 0.3 + 0.9 * ease(p / 0.25) + 0.12 * Math.sin(clamp01((p - 0.2) / 0.2) * Math.PI);
        pin.setAttribute("transform", "translate(" + cx + "," + (cy + 1) + ") rotate(" + (28 * (1 - ease(p / 0.3))) + ") scale(" + s.toFixed(3) + ")");
      };
    } else if (type === "weight") {
      var x0 = x + 14, x1 = x + w - 44;
      el("line", { x1: x0, y1: cy, x2: x1, y2: cy, stroke: col, "stroke-opacity": 0.4, "stroke-width": 3, "stroke-linecap": "round" }, viz);
      var fill = el("line", { x1: x0, y1: cy, x2: x0, y2: cy, stroke: col, "stroke-width": 3, "stroke-linecap": "round" }, viz);
      var knob = el("circle", { cx: x0, cy: cy, r: 6, fill: col }, viz);
      var num = el("text", { x: x + w - 12, y: cy + 4.5, "text-anchor": "end", fill: col, "font-size": 13, "font-weight": 700 }, viz);
      c.start = function () { c.v0 = rand(0.1, 0.9); do { c.v1 = rand(0.1, 0.9); } while (Math.abs(c.v1 - c.v0) < 0.3); };
      c.update = function (p) {
        var v = c.v0 + (c.v1 - c.v0) * ease((p - 0.18) / 0.55), px = x0 + (x1 - x0) * v;
        knob.setAttribute("cx", px.toFixed(1)); fill.setAttribute("x2", px.toFixed(1)); num.textContent = Math.round(v * 100);
      };
    } else if (type === "rewrite") {
      var t = el("text", { x: cx, y: cy + 4, "text-anchor": "middle", fill: col, "font-size": 12.5, "font-weight": 600 }, viz);
      var from = "use calculator", to = "call the calc tool";
      c.update = function (p) {
        var s;
        if (p < 0.2) s = from;
        else if (p < 0.42) s = from.slice(0, Math.max(0, Math.round(from.length * (1 - (p - 0.2) / 0.22))));
        else s = to.slice(0, Math.min(to.length, Math.round(to.length * ((p - 0.42) / 0.3))));
        t.textContent = s + (p > 0.2 && p < 0.75 && Math.floor(p * 14) % 2 === 0 ? "\u258f" : "");
      };
    } else {
      var bars = [0, 1, 2].map(function (i) { return el("rect", { x: x + 16, y: cy - 10 + i * 8, height: 4, rx: 2, fill: col }, viz); });
      var num2 = el("text", { x: x + w - 14, y: cy + 4.5, "text-anchor": "end", fill: col, "font-size": 12.5, "font-weight": 700 }, viz);
      var W0 = [70, 58, 40], W1 = [58, 32, 0];
      c.update = function (p) {
        var f = ease((p - 0.32) / 0.3);
        bars.forEach(function (b, i) { b.setAttribute("width", Math.max(0, W0[i] + (W1[i] - W0[i]) * f).toFixed(1)); b.setAttribute("opacity", i === 2 ? (1 - f).toFixed(2) : 1); });
        num2.textContent = f > 0.5 ? "2 lines" : "3 lines";
      };
    }
    return c;
  }
  function baseHue(st, t) {
    var s = st.stages, k = [[0, 212], [s[0].t0, 212], [s[0].t1, 224], [s[1].t1, 244], [1, 244]];
    for (var i = 1; i < k.length; i++) {
      if (t <= k[i][0]) { var a = k[i - 1], b = k[i]; var f = b[0] === a[0] ? 1 : (t - a[0]) / (b[0] - a[0]); return a[1] + (b[1] - a[1]) * f; }
    }
    return 244;
  }
  // Where inside the Edit step the change happens, as a fraction of the way through the step.
  function editPoint(st, t) { var e = st.stages[2]; return (t - e.t0) / (e.t1 - e.t0); }

  var scenes = svgs.map(setup);

  function add(st, kind) {
    var halo = document.createElementNS(NS, "circle"), core = document.createElementNS(NS, "circle");
    halo.setAttribute("class", "dot-halo"); core.setAttribute("class", "dot-core");
    st.group.appendChild(halo); st.group.appendChild(core);
    var speed = { main: 1 / 8.5, resp: 1 / 8.5, bypass: 1 / 6, edit: 1 / 2.8 }[kind];
    var d = { kind: kind, t: 0, speed: speed, halo: halo, core: core, type: NAMES[Math.floor(Math.random() * NAMES.length)] };
    st.dots.push(d);
    return d;
  }
  function paint(st, d) {
    var p = st.paths[d.kind]; if (!p) return;
    var pt = p.getPointAtLength(d.t * st.len[d.kind]);
    var L = dark.matches ? 66 : 50, hue, sat = 92, r = 4.4, fade = Math.min(1, d.t * 9, (1 - d.t) * 9);
    var T = TYPES[d.type];
    if (d.kind === "main") {
      var f = editPoint(st, d.t);
      if (f < 0.3) { hue = baseHue(st, d.t); r = 5; }
      else { hue = T.h; sat = T.s; r = T.r; if (f < 0.5) r *= 1 + 0.6 * Math.sin(((f - 0.3) / 0.2) * Math.PI); } // a small pulse as it is changed
    }
    else if (d.kind === "edit") { hue = T.h; sat = T.s; r = 3.8; L = dark.matches ? 68 : 48; }
    else if (d.kind === "resp") { hue = 210; sat = 18; L = dark.matches ? 80 : 42; r = 3.8; }
    else { hue = 214; sat = 40; L = dark.matches ? 70 : 50; r = 3; fade *= 0.7; }
    var color = "hsl(" + hue.toFixed(0) + "," + sat + "%," + L + "%)";
    [d.halo, d.core].forEach(function (c, i) {
      c.setAttribute("cx", pt.x.toFixed(1)); c.setAttribute("cy", pt.y.toFixed(1));
      c.setAttribute("r", (i ? r : r * 2.6).toFixed(1)); c.setAttribute("fill", color);
      c.setAttribute("opacity", (fade * (i ? 1 : 0.22)).toFixed(2));
    });
  }

  // The eye in the "You" box is seen from above: a half disc fixed on its axis that turns left and right,
  // sending a continuous beam of light out from its curved edge that fades with distance.
  // Each turn has a random speed: usually quick, now and then a little slower.
  function moveEye(st, dt) {
    var e = st.eye; if (!e) return;
    e.t += dt;
    if (e.t >= e.dur) {
      e.t = 0; e.from = e.to;
      do { e.to = rand(-78, 78); } while (Math.abs(e.to - e.from) < 50);
      e.dur = Math.random() < 0.5 ? rand(0.8, 1.2) : rand(1.5, 2.2); // fast, or a little longer
    }
    e.g.setAttribute("transform", "rotate(" + (e.from + (e.to - e.from) * ease(e.t / e.dur)).toFixed(2) + ")");
  }

  function play(st, type) {
    st.chips.forEach(function (c) {
      if (c.type !== type || c.active) return;
      c.active = true; c.p = 0; c.el.classList.add("on");
      if (c.start) c.start();
    });
  }

  function frame(st, dt) {
    moveEye(st, dt);
    ["main", "resp", "bypass", "edit"].forEach(function (k) {
      if (!st.paths[k]) return;
      st.clock[k] -= dt;
      if (st.clock[k] <= 0) { add(st, k); st.clock[k] = { main: 1.7, resp: 2.8, bypass: 8, edit: 3.6 }[k]; }
    });
    var lit = [false, false, false, false];
    for (var i = st.dots.length - 1; i >= 0; i--) {
      var d = st.dots[i];
      d.t += dt * d.speed;
      if (d.t >= 1) { d.halo.remove(); d.core.remove(); st.dots.splice(i, 1); continue; }
      paint(st, d);
      if (d.kind === "main") {
        st.stages.forEach(function (s, n) { if (d.t >= s.t0 && d.t <= s.t1) lit[n] = true; });
        if (!d.fired && editPoint(st, d.t) >= 0.3) { d.fired = true; play(st, d.type); }
      }
      if (d.kind === "edit" && d.t > 0.8) { lit[2] = true; if (!d.fired) { d.fired = true; play(st, d.type); } }
    }
    st.chips.forEach(function (c) {
      if (!c.active) return;
      c.p += dt / 3;
      var p = Math.min(1, c.p), a = clamp01(p / 0.12) * clamp01((1 - p) / 0.16);
      c.viz.setAttribute("opacity", a.toFixed(2));
      c.label.setAttribute("opacity", Math.max(0, 1 - 1.4 * a).toFixed(2));
      c.update(p);
      if (c.p >= 1) { c.active = false; c.el.classList.remove("on"); c.viz.setAttribute("opacity", 0); c.label.setAttribute("opacity", 1); }
    });
    st.stages.forEach(function (s, n) { s.el.classList.toggle("lit", lit[n]); });
  }

  // Reduced motion: a still picture with dots already in place.
  function still(st) {
    [0.06, 0.22, 0.42, 0.55, 0.64, 0.7, 0.84].forEach(function (t, i) { var d = add(st, "main"); d.t = t; d.type = NAMES[i % 4]; paint(st, d); });
    [0.3, 0.7].forEach(function (t) { var d = add(st, "resp"); d.t = t; paint(st, d); });

  }
  if (reduce) { scenes.forEach(still); return; }

  var running = false, last = 0, acc = 0, section = document.getElementById("how");
  function loop(now) {
    if (!running) return;
    requestAnimationFrame(loop);
    var dt = Math.min(0.1, (now - last) / 1000); acc += dt; last = now;
    if (acc < 1 / 30) return;
    var step = acc; acc = 0;
    scenes.forEach(function (st) { if (st.svg.getBoundingClientRect().width > 0) frame(st, step); });
  }
  function start() { if (running) return; running = true; last = performance.now(); requestAnimationFrame(loop); }
  function stop() { running = false; }
  if ("IntersectionObserver" in window && section) {
    new IntersectionObserver(function (e) { if (e[0].isIntersecting) start(); else stop(); }, { rootMargin: "80px" }).observe(section);
  } else start();
})();
