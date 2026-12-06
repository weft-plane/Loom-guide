// Motion for the guide page: a 3D scene behind the page that drifts and changes colour as you scroll,
// stones that lift and roll under the pointer, and boxes that rise into place. No libraries.
(function () {
  var root = document.documentElement;
  var reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  var finePointer = window.matchMedia("(hover: hover) and (pointer: fine)").matches;
  var dark = window.matchMedia("(prefers-color-scheme: dark)");

  // ---- stones: every box gets its own slightly different, rounded outline
  var boxes = Array.prototype.slice.call(document.querySelectorAll(".point, .step, .note, .demo-frame"));
  var seed = 7;
  function rnd() { seed = (seed * 16807) % 2147483647; return seed / 2147483647; }
  boxes.forEach(function (el) {
    function r() { return Math.round(14 + rnd() * 18); }
    el.style.borderRadius = r() + "px " + r() + "px " + r() + "px " + r() + "px / " + r() + "px " + r() + "px " + r() + "px " + r() + "px";
  });

  // ---- rise into place as they come into view
  if ("IntersectionObserver" in window && !reduce) {
    var io = new IntersectionObserver(function (entries) {
      entries.forEach(function (e) {
        if (e.isIntersecting) { e.target.classList.add("in"); io.unobserve(e.target); }
      });
    }, { threshold: 0.08 });
    boxes.forEach(function (el) { io.observe(el); });
  } else {
    boxes.forEach(function (el) { el.classList.add("in"); });
  }

  // ---- pebbles: tilt towards the pointer, lift, and roll a little
  if (finePointer && !reduce) {
    boxes.forEach(function (el) {
      if (el.classList.contains("demo-frame")) return; // the demo handles its own pointer
      el.addEventListener("pointerenter", function () { el.classList.add("hot"); });
      el.addEventListener("pointermove", function (e) {
        var b = el.getBoundingClientRect();
        var px = (e.clientX - b.left) / b.width;
        var py = (e.clientY - b.top) / b.height;
        var max = b.width * b.height > 140000 ? 3 : 9; // big boxes turn less
        var ry = (px - 0.5) * 2 * max;
        var rx = -(py - 0.5) * 2 * max;
        var roll = (px - 0.5) * (max / 3);
        el.style.transform = "perspective(900px) rotateX(" + rx.toFixed(2) + "deg) rotateY(" + ry.toFixed(2) + "deg) rotateZ(" + roll.toFixed(2) + "deg) translateZ(" + (max * 2.2).toFixed(1) + "px) scale(1.012)";
        el.style.setProperty("--mx", e.clientX - b.left + "px");
        el.style.setProperty("--my", e.clientY - b.top + "px");
        el.style.setProperty("--sx", (-ry * 1.4).toFixed(1) + "px");
        el.style.setProperty("--sy", (rx * 1.4).toFixed(1) + "px");
      });
      el.addEventListener("pointerleave", function () {
        el.classList.remove("hot");
        el.style.transform = "";
        el.style.setProperty("--mx", "-300px");
        el.style.setProperty("--my", "-300px");
      });
    });
  }

  // ---- the scene: low-poly stones floating in a tunnel, drawn on a canvas
  var cv = document.getElementById("bg");
  if (!cv || !cv.getContext) return;
  var ctx = cv.getContext("2d");
  var W = 0, H = 0, dpr = 1;
  var DEPTH = 1500, NEAR = 90;

  var GEOS = [
    { v: [[1, 0, 0], [-1, 0, 0], [0, 1, 0], [0, -1, 0], [0, 0, 1], [0, 0, -1]],
      f: [[0, 2, 4], [2, 1, 4], [1, 3, 4], [3, 0, 4], [2, 0, 5], [1, 2, 5], [3, 1, 5], [0, 3, 5]] },
    { v: [[1, 1, 1], [-1, -1, 1], [-1, 1, -1], [1, -1, -1]],
      f: [[0, 1, 2], [0, 3, 1], [0, 2, 3], [1, 3, 2]] },
    { v: [[-1, -1, -1], [1, -1, -1], [1, 1, -1], [-1, 1, -1], [-1, -1, 1], [1, -1, 1], [1, 1, 1], [-1, 1, 1]],
      f: [[0, 1, 2, 3], [4, 7, 6, 5], [0, 4, 5, 1], [1, 5, 6, 2], [2, 6, 7, 3], [3, 7, 4, 0]] }
  ];
  var shapes = [];
  var seed2 = 11;
  function r2() { seed2 = (seed2 * 48271) % 2147483647; return seed2 / 2147483647; }
  function build() {
    shapes = [];
    var n = W < 700 ? 22 : 40;
    for (var i = 0; i < n; i++) {
      shapes.push({
        g: GEOS[Math.floor(r2() * GEOS.length)],
        x: (r2() * 2 - 1) * 900, y: (r2() * 2 - 1) * 520, z: r2() * DEPTH,
        s: 26 + r2() * 70,
        a: r2() * 6.28, b: r2() * 6.28, c: r2() * 6.28,
        va: (r2() - 0.5) * 0.6, vb: (r2() - 0.5) * 0.6, vc: (r2() - 0.5) * 0.4,
        hue: r2() * 80 - 40,
      });
    }
  }
  function resize() {
    dpr = Math.min(window.devicePixelRatio || 1, 1.5);
    W = window.innerWidth; H = window.innerHeight;
    cv.width = Math.round(W * dpr); cv.height = Math.round(H * dpr);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    if (!shapes.length || (W < 700) !== (shapes.length < 30)) build();
  }
  resize();
  window.addEventListener("resize", function () { resize(); if (reduce) draw(0); });

  var mx = 0, my = 0, camX = 0, camY = 0;
  window.addEventListener("pointermove", function (e) { mx = e.clientX / W - 0.5; my = e.clientY / H - 0.5; }, { passive: true });

  var lastScroll = window.scrollY, vel = 0, hue = 250;
  function sceneHue() {
    var max = Math.max(1, document.documentElement.scrollHeight - H);
    return 240 + (window.scrollY / max) * 170; // indigo, through teal and green, to amber
  }

  function draw(t) {
    var isDark = dark.matches;
    ctx.clearRect(0, 0, W, H);
    var camZ = window.scrollY * 0.9 + t * 14;
    var f = Math.min(W, 1200) * 0.9 + H * 0.2;
    var cx = W / 2 - camX, cy = H / 2 - camY;
    var list = [];
    for (var i = 0; i < shapes.length; i++) {
      var s = shapes[i];
      var pz = (((s.z - camZ) % DEPTH) + DEPTH) % DEPTH;
      if (pz < NEAR) continue;
      list.push({ s: s, pz: pz });
    }
    list.sort(function (p, q) { return q.pz - p.pz; });
    for (var k = 0; k < list.length; k++) {
      var sh = list[k].s, pz2 = list[k].pz;
      var k2 = f / pz2;
      var ox = cx + sh.x * k2, oy = cy + sh.y * k2;
      var fade = Math.min(1, (pz2 - NEAR) / 160) * (1 - pz2 / DEPTH);
      var a = sh.a + t * sh.va, b = sh.b + t * sh.vb + vel * 0.02, c = sh.c + t * sh.vc;
      var ca = Math.cos(a), sa = Math.sin(a), cb = Math.cos(b), sb = Math.sin(b), cc = Math.cos(c), sc = Math.sin(c);
      var pts = sh.g.v.map(function (v) {
        var x = v[0], y = v[1], z = v[2], t1;
        t1 = y * ca - z * sa; z = y * sa + z * ca; y = t1;       // around x
        t1 = x * cb + z * sb; z = -x * sb + z * cb; x = t1;      // around y
        t1 = x * cc - y * sc; y = x * sc + y * cc; x = t1;       // around z
        return [x, y, z];
      });
      var faces = sh.g.f.map(function (idx) {
        var zz = 0, i2;
        for (i2 = 0; i2 < idx.length; i2++) zz += pts[idx[i2]][2];
        // normal for simple shading
        var p0 = pts[idx[0]], p1 = pts[idx[1]], p2 = pts[idx[2]];
        var ux = p1[0] - p0[0], uy = p1[1] - p0[1], uz = p1[2] - p0[2];
        var vx = p2[0] - p0[0], vy = p2[1] - p0[1], vz = p2[2] - p0[2];
        var nx = uy * vz - uz * vy, ny = uz * vx - ux * vz, nz = ux * vy - uy * vx;
        var nl = Math.sqrt(nx * nx + ny * ny + nz * nz) || 1;
        var lit = (-nx * 0.4 + -ny * 0.6 + -nz * 0.7) / nl;
        return { idx: idx, z: zz / idx.length, lit: lit };
      });
      faces.sort(function (p, q) { return q.z - p.z; });
      var size = sh.s * k2;
      for (var fi = 0; fi < faces.length; fi++) {
        var face = faces[fi];
        ctx.beginPath();
        for (var j = 0; j < face.idx.length; j++) {
          var pt = pts[face.idx[j]];
          var X = ox + pt[0] * size, Y = oy + pt[1] * size;
          if (j === 0) ctx.moveTo(X, Y); else ctx.lineTo(X, Y);
        }
        ctx.closePath();
        var light = (isDark ? 46 : 62) + face.lit * (isDark ? 22 : 16);
        var alpha = fade * (isDark ? 0.42 : 0.3);
        ctx.fillStyle = "hsla(" + (hue + sh.hue) + ",75%," + light + "%," + alpha + ")";
        ctx.fill();
        ctx.strokeStyle = "hsla(" + (hue + sh.hue + 30) + ",85%," + (isDark ? 75 : 45) + "%," + fade * 0.5 + ")";
        ctx.lineWidth = 1;
        ctx.stroke();
      }
    }
  }

  var start = performance.now();
  function frame(now) {
    var t = (now - start) / 1000;
    var y = window.scrollY;
    vel = vel * 0.9 + (y - lastScroll) * 0.1; lastScroll = y;
    hue += (sceneHue() - hue) * 0.06;
    camX += (mx * 220 - camX) * 0.05;
    camY += (my * 140 - camY) * 0.05;
    root.style.setProperty("--h", hue.toFixed(1));
    draw(t);
    requestAnimationFrame(frame);
  }
  if (reduce) { root.style.setProperty("--h", sceneHue().toFixed(1)); draw(0); }
  else requestAnimationFrame(frame);
})();
