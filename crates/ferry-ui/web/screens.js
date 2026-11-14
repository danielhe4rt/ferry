// The Screens tab: a port of panels/ArrangePanel.qml, views/ArrangeCanvas.qml, ArrangeGroup.qml,
// ArrangeSeam.qml and MachinesPane.qml. On the left the layout canvas: every machine's monitors as one
// rigid group, dragged and nudged in a local draft until Apply sends one `layout.set`. On the right the
// machines pane. Every rule is Arrange.js / Geometry.js / Model.js: this file draws and takes the pointer.
(function () {
  "use strict";

  function ScreensView(App, root) {
    var A = App.A, G = App.G, M = App.M, t = App.t, esc = UI.esc, client = App.client;

    // ---------------------------------------------------------------- state (ArrangePanel)
    var st = {
      applied: null,
      draft: A.emptyDraft(),
      liveDrag: null,
      applying: false,
      applyError: null,
      staleSeen: false,
      flashText: "",
      flashTone: "ok",
      baseKey: "",
      // the machines pane
      openPeer: "",
      rename: null,      // { fp, busy, error }
      renameText: {},    // fp -> typed text
      ask: null,         // { fp, again, busy, error }
      copied: "",        // the command just copied
      copiedAt: 0
    };
    var flashTimer = null;

    // ---------------------------------------------------------------- canvas state (ArrangeCanvas)
    var cv = {
      region: null,
      manual: null,
      w: 0, h: 0,
      focusedFp: "",
      keyboardMode: false,
      fps: [],
      fpsKey: "",
      view: { scale: 1, x: 0, y: 0, w: 1, h: 1 },
      fitView: { scale: 1, x: 0, y: 0, w: 1, h: 1 },
      groupEls: {},
      pointer: null      // { kind: "drag"|"pan", ... }
    };
    var d = null; // the last computed state

    // ---------------------------------------------------------------- skeleton
    root.innerHTML =
      '<div class="screens">' +
      '  <div class="sc-left">' +
      '    <div class="sc-top"></div>' +
      '    <div class="sc-stage">' +
      '      <div class="canvas" tabindex="0" role="application">' +
      '        <div class="cv-groups"></div>' +
      '        <svg class="cv-over" xmlns="http://www.w3.org/2000/svg"></svg>' +
      '        <div class="cv-zoom">' +
      '          <button type="button" class="icon-btn bordered" data-z="out">' + Icons.icon("zoomOut") + '</button>' +
      '          <button type="button" class="icon-btn bordered" data-z="fit">' + Icons.icon("fit") + '</button>' +
      '          <button type="button" class="icon-btn bordered" data-z="in">' + Icons.icon("zoomIn") + '</button>' +
      '        </div>' +
      '        <div class="cv-legend">' +
      '          <span><i class="lg-link"></i>' + esc(t("arrange.legend.link")) + '</span>' +
      '          <span><i class="lg-wall"></i>' + esc(t("arrange.legend.wall")) + '</span>' +
      '          <span><i class="lg-off"></i>' + esc(t("arrange.legend.off")) + '</span>' +
      '        </div>' +
      '      </div>' +
      '      <div class="sc-alt"></div>' +
      '    </div>' +
      '    <div class="sc-meta"></div>' +
      '  </div>' +
      '  <div class="sc-divider"></div>' +
      '  <aside class="sc-pane" data-scroll="pane"></aside>' +
      '  <div class="sc-bar"></div>' +
      '</div>';

    var el = {
      screens: root.querySelector(".screens"),
      top: root.querySelector(".sc-top"),
      stage: root.querySelector(".sc-stage"),
      canvas: root.querySelector(".canvas"),
      groups: root.querySelector(".cv-groups"),
      over: root.querySelector(".cv-over"),
      zoom: root.querySelector(".cv-zoom"),
      alt: root.querySelector(".sc-alt"),
      meta: root.querySelector(".sc-meta"),
      pane: root.querySelector(".sc-pane"),
      divider: root.querySelector(".sc-divider"),
      bar: root.querySelector(".sc-bar")
    };
    el.canvas.setAttribute("aria-label", t("arrange.canvas"));
    el.zoom.querySelector('[data-z="out"]').title = t("arrange.zoom.out");
    el.zoom.querySelector('[data-z="fit"]').title = t("arrange.fit");
    el.zoom.querySelector('[data-z="in"]').title = t("arrange.zoom.in");

    // ---------------------------------------------------------------- what the daemon says
    function compute() {
      var live = st.applied !== null ? st.applied : client.layout;
      var meFp = client.meFp;
      var parsed = A.groupsOf(live, meFp);
      var base = parsed.groups;

      // the draft's origins for groups the daemon no longer lists are dropped (an unpaired peer)
      var baseKey = base.map(function (g) { return g.fp; }).join(",");
      if (live !== null && baseKey !== st.baseKey) {
        st.baseKey = baseKey;
        st.draft = A.forgetMissing(st.draft, base);
      }

      var canSet = A.canSet(client.hello);
      var rev = live && live.revision ? live.revision.counter : 0;
      var groups = A.effectiveGroups(base, st.draft, st.liveDrag);
      var analysis = A.analyse(groups);
      var dirty = A.isDirty(st.draft, base);
      var conflict = A.conflictOf(st.draft, live, base, meFp);
      var staleInfo = A.staleInfo(st.applyError);
      var banner = conflict !== null ? conflict
        : (st.staleSeen && dirty ? { counter: staleInfo ? staleInfo.counter : rev, by: staleInfo ? staleInfo.by : t("me.fallback"), mine: false, pending: true } : null);
      var overlapping = analysis.overlaps.length > 0;
      var canApply = A.canApply({
        connected: client.connected, dirty: dirty, canSet: canSet, overlap: overlapping,
        conflict: banner !== null, applying: st.applying, dragging: st.liveDrag !== null
      });
      var status = A.statusOf({
        groups: groups, analysis: analysis, drag: st.liveDrag, dirty: dirty, conflict: banner,
        error: banner !== null ? null : st.applyError, flash: st.flashText, flashTone: st.flashTone, rev: rev,
        canSet: canSet, meName: client.meName, waiting: parsed.waiting
      });
      var mode = !client.connected ? "off"
        : (live === null ? "loading" : (groups.length === 0 ? "nomonitors" : (groups.length === 1 ? "empty" : "arrange")));
      return {
        live: live, meFp: meFp, parsed: parsed, base: base, canSet: canSet, rev: rev, groups: groups,
        analysis: analysis, dirty: dirty, conflict: conflict, banner: banner, overlapping: overlapping,
        canApply: canApply, rows: A.linkRows(analysis, groups), status: status,
        others: groups.filter(function (g) { return !g.self && g.trusted; }), mode: mode
      };
    }

    // ---------------------------------------------------------------- messages
    function flash(text, tone) {
      st.flashText = text;
      st.flashTone = tone || "ok";
      if (flashTimer) clearTimeout(flashTimer);
      flashTimer = setTimeout(function () { st.flashText = ""; App.render(); }, 6000);
    }

    function namesOf(fps) {
      return A.joinNames(fps.map(function (fp) { return A.nameOf(d.groups, fp); }));
    }

    // ---------------------------------------------------------------- drag and drop
    function othersOf(fp) {
      var rects = [], fps = [];
      d.groups.forEach(function (g) {
        if (g.fp === fp || !g.placed) return;
        rects.push(G.groupRects(g));
        fps.push(g.fp);
      });
      return { rects: rects, fps: fps };
    }

    function dragBegan(fp) {
      var g = A.groupBy(d.groups, fp);
      if (!g) return;
      st.applyError = null;
      st.flashText = "";
      st.liveDrag = {
        fp: fp,
        startOrigin: [g.origin[0], g.origin[1]],
        startRects: G.groupRects(g),
        startBounds: g.rect,
        origin: [g.origin[0], g.origin[1]],
        valid: true,
        overlapWith: [],
        guides: [],
        rev: d.live ? d.live.revision : null
      };
      select(fp);
    }

    function dragMoved(fp, dx, dy, free) {
      var ld = st.liveDrag;
      if (!ld || ld.fp !== fp) return;
      var o = othersOf(fp);
      var delta = G.keepVisible(ld.startBounds, cv.view, [dx, dy]);
      var r = G.snapMove({
        start: ld.startRects, others: o.rects, origin: ld.startOrigin, delta: delta,
        threshold: G.snapThreshold(cv.view.scale, 14), free: free === true
      });
      st.liveDrag = Object.assign({}, ld, {
        origin: r.origin, valid: r.valid, guides: r.guides,
        overlapWith: r.overlapWith.map(function (i) { return o.fps[i]; })
      });
    }

    function dragEnded(fp) {
      var ld = st.liveDrag;
      if (!ld || ld.fp !== fp) return;
      if (!ld.valid) {
        flash(t("arrange.status.snapback", [A.nameOf(d.groups, fp), namesOf(ld.overlapWith)]), "warn");
        glide();
        st.liveDrag = null;
        return;
      }
      st.liveDrag = null;
      if (ld.origin[0] === ld.startOrigin[0] && ld.origin[1] === ld.startOrigin[1]) return;
      st.draft = A.withOrigin(st.draft, d.base, ld.rev, fp, ld.origin);
    }

    // ---------------------------------------------------------------- the keyboard
    function nudge(fp, dir, mode) {
      var g = A.groupBy(d.groups, fp);
      if (!g || !d.canSet) return;
      var o = othersOf(fp);
      var r = G.nudgeMove({ start: G.groupRects(g), others: o.rects, dir: dir, mode: mode });
      if (!r.moved) {
        flash(t("arrange.status.blocked.nudge", [g.name, namesOf(r.overlapWith.map(function (i) { return o.fps[i]; }))]), "warn");
        return;
      }
      st.flashText = "";
      st.applyError = null;
      st.draft = A.withOrigin(st.draft, d.base, d.live ? d.live.revision : null, fp, [g.origin[0] + r.delta[0], g.origin[1] + r.delta[1]]);
    }

    // Enter: place the machine that has no place yet where it stands, else Apply
    function enter() {
      var g = cv.focusedFp !== "" ? A.groupBy(d.groups, cv.focusedFp) : null;
      if (g && g.provisional === true && d.canSet) {
        st.draft = A.withOrigin(st.draft, d.base, d.live ? d.live.revision : null, g.fp, g.origin);
        return true;
      }
      return apply();
    }

    // Esc: let go of a drag, then throw the draft away, and only then close the panel
    function cancelOrReset() {
      if (st.liveDrag !== null) {
        glide();
        st.liveDrag = null;
        cv.pointer = null;
        return true;
      }
      if (d.dirty) {
        reset();
        return true;
      }
      return false;
    }

    function undo() {
      if (!A.canUndo(st.draft)) return;
      glide();
      st.applyError = null;
      st.draft = A.undo(st.draft);
    }

    function reset() {
      glide();
      st.applyError = null;
      st.staleSeen = false;
      st.flashText = "";
      st.draft = A.reset(st.draft, d.base);
    }

    // ---------------------------------------------------------------- apply, conflict
    function apply() {
      if (!d.canApply) return false;
      st.applying = true;
      st.applyError = null;
      st.staleSeen = false;
      st.flashText = "";
      var base = d.base;
      client.call("layout.set", A.payload(st.draft, base), function (result, error) {
        st.applying = false;
        if (error) {
          st.applyError = error;
          if (error.code === "stale_layout") st.staleSeen = true;
          console.log("ferry arrange: layout.set refused: " + error.code + " " + error.message);
          App.render();
          return;
        }
        st.applied = result;
        st.draft = A.emptyDraft();
        flash(A.appliedText(result, A.groupsOf(result, client.meFp).groups), "ok");
        client.refreshSoon();
        App.render();
      });
      return true;
    }

    function keepMine() {
      st.draft = A.rebase(st.draft, d.conflict !== null && d.live ? d.live.revision : null);
      st.staleSeen = false;
      st.applyError = null;
      d = compute();
      apply();
    }

    function takeTheirs() {
      glide();
      st.draft = A.emptyDraft();
      st.staleSeen = false;
      st.applyError = null;
      st.flashText = "";
    }

    client.on("change", function (topic) {
      if (topic !== "layout") return;
      var l = client.layout;
      if (st.applied !== null && l && l.revision && st.applied.revision && l.revision.counter >= st.applied.revision.counter) st.applied = null;
      if (st.liveDrag === null && d && !d.dirty) glide();
    });
    client.on("session", function () { st.applied = null; });

    // ---------------------------------------------------------------- the canvas: view
    function needed() {
      var groups = d.groups;
      if (groups.length === 0) return null;
      var content = G.bounding(groups.map(function (g) { return g.rect; }));
      var big = { w: 0, h: 0 };
      groups.forEach(function (g) { big.w = Math.max(big.w, g.rect.w); big.h = Math.max(big.h, g.rect.h); });
      return G.fitRegion(content, big);
    }

    function updateView() {
      cv.fitView = cv.region !== null && cv.w > 0 && cv.h > 0
        ? G.viewFor(cv.region, cv.w, cv.h)
        : { scale: 1, x: 0, y: 0, w: Math.max(1, cv.w), h: Math.max(1, cv.h) };
      cv.view = cv.manual !== null ? cv.manual : cv.fitView;
    }

    function follow() {
      if (st.liveDrag !== null) return;
      var need = needed();
      if (need === null) return;
      if (cv.manual === null && cv.region !== null && cv.w > 0) {
        var content = G.bounding(d.groups.map(function (g) { return g.rect; }));
        var m = 30 / cv.view.scale;
        var wanted = { x: content.x - m, y: content.y - m, w: content.w + 2 * m, h: content.h + 2 * m };
        if (G.contains({ x: cv.view.x, y: cv.view.y, w: cv.view.w, h: cv.view.h }, wanted)) return;
      }
      var grown = G.growRegion(cv.region, need);
      if (grown !== cv.region) {
        var first = cv.region === null;
        cv.region = grown;
        if (!first) glide();
        updateView();
      }
    }

    function fit() {
      cv.manual = null;
      cv.region = d ? needed() : null;
      glide();
    }

    function zoomBy(factor, atX, atY) {
      var px = atX === undefined ? cv.w / 2 : atX;
      var py = atY === undefined ? cv.h / 2 : atY;
      var next = G.zoomAt(cv.view, factor, px, py, cv.fitView.scale, 8);
      cv.manual = next.scale <= cv.fitView.scale * 1.001 ? null : next;
      App.render();
    }

    var glideTimer = null;
    function glide() {
      if (window.matchMedia && matchMedia("(prefers-reduced-motion: reduce)").matches) return;
      el.canvas.classList.add("glide");
      if (glideTimer) clearTimeout(glideTimer);
      glideTimer = setTimeout(function () { el.canvas.classList.remove("glide"); }, 240);
    }

    function cx(px) { return (px - cv.view.x) * cv.view.scale; }
    function cy(py) { return (py - cv.view.y) * cv.view.scale; }
    function toCanvasRect(r) {
      return { x: (r.x - cv.view.x) * cv.view.scale, y: (r.y - cv.view.y) * cv.view.scale, w: r.w * cv.view.scale, h: r.h * cv.view.scale };
    }

    function refreshFps() {
      var key = d.groups.map(function (g) { return g.fp; }).sort().join(",");
      if (key === cv.fpsKey) return;
      cv.fpsKey = key;
      cv.fps = d.groups.slice().sort(function (a, b) { return (a.rect.x - b.rect.x) || (a.rect.y - b.rect.y); }).map(function (g) { return g.fp; });
    }

    // ---------------------------------------------------------------- the canvas: drawing
    function tagsOf(g) {
      var out = [];
      if (g.self) out.push({ text: t("arrange.tag.self"), tone: "accent" });
      if (!g.trusted) out.push({ text: t("arrange.tag.untrusted", [client.meName || t("me.fallback")]), tone: "dim" });
      else if (!g.online) out.push({ text: t("arrange.tag.offline"), tone: "dim" });
      if (g.provisional === true) out.push({ text: t("arrange.tag.unplaced"), tone: "dim" });
      return out;
    }

    function drawCanvas() {
      var groups = d.groups;
      var invalid = {};
      (d.analysis.overlaps || []).forEach(function (o) { invalid[o.a] = true; invalid[o.b] = true; });
      var held = st.liveDrag ? st.liveDrag.fp : "";
      var seen = {};

      groups.forEach(function (g) {
        seen[g.fp] = true;
        var node = cv.groupEls[g.fp];
        if (!node) {
          node = document.createElement("div");
          node.className = "group";
          node.dataset.fp = g.fp;
          node.innerHTML = '<div class="hit"></div><div class="tiles"></div><div class="label"></div>';
          el.groups.appendChild(node);
          cv.groupEls[g.fp] = node;
        }
        var vis = toCanvasRect(g.rect);
        var hit = G.hitRect(vis, 56, 44);
        node.style.left = vis.x + "px";
        node.style.top = vis.y + "px";
        node.style.width = vis.w + "px";
        node.style.height = vis.h + "px";
        node.style.zIndex = g.fp === held ? 8 : (g.fp === cv.focusedFp ? 2 : 1);
        var hitEl = node.firstChild;
        hitEl.style.left = (-hit.innerX) + "px";
        hitEl.style.top = (-hit.innerY) + "px";
        hitEl.style.width = hit.w + "px";
        hitEl.style.height = hit.h + "px";

        var cls = "group"
          + (g.self ? " self" : "")
          + (g.fp === held ? " held" : "")
          + (g.fp === cv.focusedFp ? " selected" : "")
          + (g.fp === cv.focusedFp && cv.keyboardMode && document.activeElement === el.canvas ? " ring" : "")
          + (invalid[g.fp] ? " invalid" : "")
          + (!g.trusted ? " untrusted" : "")
          + (g.provisional === true ? " provisional" : "")
          + (g.trusted && !g.online ? " offline" : "")
          + (d.canSet && !st.applying ? " movable" : "");
        if (node.className !== cls) node.className = cls;
        node.setAttribute("aria-label", A.groupName(g, client.meName));

        // the tiles: positions relative to the group, so a glide of the group carries them
        var tiles = g.monitors.map(function (m) {
          var w = m.w * cv.view.scale, h = m.h * cv.view.scale;
          var tier = G.labelTier(w, h);
          var ratio = m.scale && m.scale !== 1 ? Math.round(m.scale * 100) / 100 : 1;
          var left = (m.x - g.rect.x) / g.rect.w * 100, top = (m.y - g.rect.y) / g.rect.h * 100;
          var html = '<div class="tile" style="left:' + left + "%;top:" + top + "%;width:" + (m.w / g.rect.w * 100) + "%;height:" + (m.h / g.rect.h * 100) + '%">';
          if (tier > 0) {
            html += '<div class="tile-text"><b>' + esc(m.name) + "</b>";
            if (tier >= 2) html += "<span>" + m.w + "×" + m.h + (ratio !== 1 ? " ×" + ratio : "") + "</span>";
            if (tier >= 3 && m.description) html += '<span class="desc">' + esc(m.description) + "</span>";
            html += "</div>";
          }
          return html + "</div>";
        }).join("");
        var tilesEl = node.children[1];
        if (tilesEl._html !== tiles) { tilesEl.innerHTML = tiles; tilesEl._html = tiles; }

        var label = "<b>" + esc(g.name) + "</b>" + tagsOf(g).map(function (tg) {
          return '<span class="tag ' + tg.tone + '">' + esc(tg.text) + "</span>";
        }).join("");
        var labelEl = node.children[2];
        if (labelEl._html !== label) { labelEl.innerHTML = label; labelEl._html = label; }
        // above the group, or inside it when another machine sits right above (a stack)
        var others = [];
        groups.forEach(function (o) { if (o.fp !== g.fp) others = others.concat(G.groupRects(o)); });
        var inside = G.stripBlocked(g.rect, others, labelEl.offsetWidth / cv.view.scale, (labelEl.offsetHeight + 4) / cv.view.scale);
        labelEl.classList.toggle("inside", inside);
      });

      Object.keys(cv.groupEls).forEach(function (fp) {
        if (!seen[fp]) { cv.groupEls[fp].remove(); delete cv.groupEls[fp]; }
      });

      drawOverlay();
    }

    function drawOverlay() {
      var a = d.analysis;
      var s = cv.view.scale;
      var out = [];
      el.over.setAttribute("width", cv.w);
      el.over.setAttribute("height", cv.h);
      el.over.setAttribute("viewBox", "0 0 " + cv.w + " " + cv.h);

      // edges nothing is on the other side of: the pointer stops there
      (a.walls || []).forEach(function (w) {
        var tk = 3;
        var x = w.vertical ? cx(w.line) - tk / 2 : cx(w.span[0]);
        var y = w.vertical ? cy(w.span[0]) : cy(w.line) - tk / 2;
        var ww = w.vertical ? tk : (w.span[1] - w.span[0]) * s;
        var hh = w.vertical ? (w.span[1] - w.span[0]) * s : tk;
        out.push('<rect class="wall" x="' + x + '" y="' + y + '" width="' + ww + '" height="' + hh + '" rx="1.5"/>');
      });

      // where they touch: a glowing bar is a link, dashed is a link that is off, dotted is blocked
      (a.touches || []).forEach(function (tc) {
        var core = 3, halo = core * 3.2;
        var along = tc.vertical ? cy(tc.span[0]) : cx(tc.span[0]);
        var len = (tc.span[1] - tc.span[0]) * s;
        var across = tc.vertical ? cx(tc.line) : cy(tc.line);
        if (tc.kind === "link") {
          if (tc.vertical) {
            out.push('<rect class="seam-halo" x="' + (across - halo / 2) + '" y="' + along + '" width="' + halo + '" height="' + len + '" rx="' + halo / 2 + '"/>');
            out.push('<rect class="seam" x="' + (across - core / 2) + '" y="' + along + '" width="' + core + '" height="' + len + '" rx="1.5"/>');
          } else {
            out.push('<rect class="seam-halo" x="' + along + '" y="' + (across - halo / 2) + '" width="' + len + '" height="' + halo + '" rx="' + halo / 2 + '"/>');
            out.push('<rect class="seam" x="' + along + '" y="' + (across - core / 2) + '" width="' + len + '" height="' + core + '" rx="1.5"/>');
          }
        } else {
          var x1 = tc.vertical ? across : along, y1 = tc.vertical ? along : across;
          var x2 = tc.vertical ? across : along + len, y2 = tc.vertical ? along + len : across;
          out.push('<line class="seam-' + tc.kind + '" x1="' + x1 + '" y1="' + y1 + '" x2="' + x2 + '" y2="' + y2 + '"/>');
        }
      });

      // where two machines would cover each other: the tint is the overlap itself
      (a.overlaps || []).forEach(function (o) {
        (o.areas || []).forEach(function (r) {
          var c = toCanvasRect(r);
          out.push('<rect class="overlap" x="' + c.x + '" y="' + c.y + '" width="' + c.w + '" height="' + c.h + '" rx="2"/>');
        });
      });

      // the lines a snap is lining up with, while a drag runs
      if (st.liveDrag) {
        (st.liveDrag.guides || []).forEach(function (gd) {
          var mg = 24;
          if (gd.axis === "x") out.push('<line class="guide" x1="' + cx(gd.at) + '" y1="' + (cy(gd.from) - mg) + '" x2="' + cx(gd.at) + '" y2="' + (cy(gd.to) + mg) + '"/>');
          else out.push('<line class="guide" x1="' + (cx(gd.from) - mg) + '" y1="' + cy(gd.at) + '" x2="' + (cx(gd.to) + mg) + '" y2="' + cy(gd.at) + '"/>');
        });
      }
      var html = out.join("");
      if (el.over._html !== html) { el.over.innerHTML = html; el.over._html = html; }

      el.zoom.querySelector('[data-z="out"]').disabled = cv.manual === null;
      el.zoom.querySelector('[data-z="in"]').disabled = !(cv.view.scale < cv.fitView.scale * 7.9);
    }

    // ---------------------------------------------------------------- the canvas: pointer
    function canvasPoint(e) {
      var r = el.canvas.getBoundingClientRect();
      return { x: e.clientX - r.left, y: e.clientY - r.top };
    }

    el.canvas.addEventListener("pointerdown", function (e) {
      if (e.button !== 0 && e.button !== 1) return;
      if (e.target.closest(".cv-zoom")) return;
      var groupEl = e.target.closest(".group");
      var p = canvasPoint(e);
      if (groupEl && e.button === 0) {
        var fp = groupEl.dataset.fp;
        cv.focusedFp = fp;
        cv.keyboardMode = false;
        el.canvas.focus({ preventScroll: true });
        select(fp);
        if (d.canSet && !st.applying) {
          cv.pointer = { kind: "drag", fp: fp, x0: p.x, y0: p.y, started: false, scale: cv.view.scale };
          el.canvas.setPointerCapture(e.pointerId);
        }
        e.preventDefault();
        App.render();
      } else if (cv.manual !== null) {
        cv.pointer = { kind: "pan", x0: p.x, y0: p.y, origin: cv.view };
        el.canvas.setPointerCapture(e.pointerId);
        el.canvas.classList.add("panning");
        e.preventDefault();
      }
    });

    el.canvas.addEventListener("pointermove", function (e) {
      var ptr = cv.pointer;
      if (!ptr) return;
      var p = canvasPoint(e);
      var dx = p.x - ptr.x0, dy = p.y - ptr.y0;
      if (ptr.kind === "pan") {
        cv.manual = G.panBy(ptr.origin, dx, dy);
        App.renderNow();
        return;
      }
      if (!ptr.started) {
        if (Math.abs(dx) < 4 && Math.abs(dy) < 4) return;
        ptr.started = true;
        dragBegan(ptr.fp);
      }
      dragMoved(ptr.fp, dx / ptr.scale, dy / ptr.scale, e.altKey || e.ctrlKey);
      App.renderNow();
    });

    function pointerEnd() {
      var ptr = cv.pointer;
      cv.pointer = null;
      el.canvas.classList.remove("panning");
      if (ptr && ptr.kind === "drag" && ptr.started) {
        dragEnded(ptr.fp);
        App.render();
      }
    }
    el.canvas.addEventListener("pointerup", pointerEnd);
    el.canvas.addEventListener("pointercancel", pointerEnd);
    el.canvas.addEventListener("lostpointercapture", function () { if (cv.pointer) pointerEnd(); });

    el.canvas.addEventListener("wheel", function (e) {
      if (d.mode !== "arrange") return;
      e.preventDefault();
      var p = canvasPoint(e);
      zoomBy(e.deltaY < 0 ? 1.18 : 1 / 1.18, p.x, p.y);
    }, { passive: false });

    el.zoom.addEventListener("click", function (e) {
      var b = e.target.closest("[data-z]");
      if (!b) return;
      if (b.dataset.z === "in") zoomBy(1.4);
      else if (b.dataset.z === "out") zoomBy(1 / 1.4);
      else { fit(); App.render(); }
    });

    el.canvas.addEventListener("focus", function () { App.render(); });
    el.canvas.addEventListener("blur", function () { App.render(); });

    // arrows nudge the picked machine: 10 px, Shift 100 px, Ctrl to the next edge; Tab walks the machines
    el.canvas.addEventListener("keydown", function (e) {
      if (d.mode !== "arrange") return;
      var dir = { ArrowLeft: "left", ArrowRight: "right", ArrowUp: "up", ArrowDown: "down" }[e.key];
      if (dir) {
        cv.keyboardMode = true;
        if (cv.focusedFp === "" || !A.groupBy(d.groups, cv.focusedFp)) { cv.focusedFp = cv.fps[0] || ""; select(cv.focusedFp); }
        else nudge(cv.focusedFp, dir, e.ctrlKey ? "edge" : (e.shiftKey ? "far" : "step"));
        e.preventDefault();
        e.stopPropagation();
        App.render();
        return;
      }
      if (e.key === "Tab" && !e.altKey && !e.ctrlKey && cv.fps.length) {
        var i = cv.fps.indexOf(cv.focusedFp);
        var n = i < 0 ? (e.shiftKey ? cv.fps.length - 1 : 0) : i + (e.shiftKey ? -1 : 1);
        if (n < 0 || n >= cv.fps.length) { cv.focusedFp = ""; App.render(); return; }
        cv.focusedFp = cv.fps[n];
        cv.keyboardMode = true;
        select(cv.focusedFp);
        e.preventDefault();
        App.render();
      }
    });

    var ro = new ResizeObserver(function () { App.render(); });
    ro.observe(el.canvas);

    // ---------------------------------------------------------------- the machines pane
    function select(fp) {
      var g = d ? A.groupBy(d.groups, fp) : null;
      var open = g && !g.self && g.trusted ? fp : "";
      if (open !== "" || st.openPeer !== "") {
        st.openPeer = open;
        if (st.rename && st.rename.fp !== open) st.rename = null;
        if (st.ask && st.ask.fp !== open) st.ask = null;
      }
    }

    function heroHtml(hero) {
      var icon = Icons.stateIcon(hero.state, hero.side);
      var html = '<div class="hero tone-' + esc(hero.tone) + '">' +
        '<div class="hero-icon">' + Icons.icon(icon) + "</div>" +
        '<div class="hero-text"><div class="hero-title">' + esc(hero.title) + "</div>";
      if (hero.chord && hero.chord.length) {
        html += '<div class="hero-meta">' + keycaps(hero.chord) + " " + esc(hero.chordTail) + "</div>";
      } else if (hero.meta) {
        html += '<div class="hero-meta">' + esc(hero.meta) + "</div>";
      }
      html += "</div>";
      if (hero.detail) html += '<span class="pill tone-' + esc(hero.detailTone) + '">' + esc(hero.detail) + "</span>";
      return html + "</div>";
    }

    function keycaps(keys) {
      return '<span class="keycaps">' + keys.map(function (k) { return "<kbd>" + esc(k) + "</kbd>"; }).join('<span class="plus">+</span>') + "</span>";
    }

    function offCard() {
      return '<div class="card off-card">' +
        '<div class="card-title">' + Icons.icon("plug") + "<span>" + esc(t("hero.off.title")) + "</span></div>" +
        "<p>" + esc(t("off.body")) + "</p>" +
        '<p class="dim">' + esc(window.ferryBridge.hasHost ? t("off.retrying") : App.noHostText) + "</p>" +
        "</div>";
    }

    function peerRowHtml(r) {
      var open = st.openPeer === r.fingerprint;
      var html = '<div class="peer' + (open ? " open" : "") + '">' +
        '<button type="button" class="peer-head" data-act="peer" data-fp="' + esc(r.fingerprint) + '" data-k="peer-' + esc(r.fingerprint) + '" aria-expanded="' + open + '">' +
        '<span class="dot tone-' + esc(r.tone) + '"></span>' +
        '<span class="peer-kind">' + Icons.icon(r.kind === "laptop" ? "laptop" : "desktop") + "</span>" +
        '<span class="peer-main"><span class="peer-name">' + esc(r.name) +
        (r.locked ? ' <span class="tag dim">' + esc(t("peer.lockedTag")) + "</span>" : "") +
        (r.arrow ? ' <span class="peer-arrow">' + Icons.icon({ left: "arrowLeft", right: "arrowRight", up: "arrowUp", down: "arrowDown" }[r.side] || "arrowRight") + "</span>" : "") +
        '</span><span class="peer-sub">' + esc(r.sub) + "</span></span>" +
        '<span class="peer-end"><span class="peer-lat">' + esc(r.lat) + '</span><span class="peer-st">' + esc(r.st) + "</span></span>" +
        '<span class="chev">' + Icons.icon("chevronDown") + "</span></button>";
      if (open) {
        html += '<div class="peer-body">';
        html += '<dl class="facts">' +
          "<dt>" + esc(t("pair.done.fp")) + "</dt><dd class=mono>" + esc(M.groupedFingerprint(r.fingerprint)) + "</dd>" +
          (r.addr ? "<dt>Address</dt><dd>" + esc(r.addr) + "</dd>" : "") +
          (r.paired ? "<dt></dt><dd class=dim>" + esc(t("pair.trusted.how." + r.paired)) + (r.seen && !r.online ? " · " + esc(r.seen) : "") + "</dd>" : "") +
          (r.detail ? "<dt></dt><dd class=dim>" + esc(r.detail) + "</dd>" : "") +
          "</dl>";
        if (st.ask && st.ask.fp === r.fingerprint) {
          html += '<div class="confirm">' +
            '<div class="confirm-title">' + esc(t("unpair.title", [r.name])) + "</div>" +
            "<p>" + esc(t("unpair.body", [r.name])) + "</p>" +
            (st.ask.error ? '<p class="err">' + esc(t("unpair.failed", [st.ask.error])) + "</p>" : "") +
            '<div class="row-btns">' +
            UI.button(st.ask.busy ? t("unpair.busy") : (st.ask.again ? t("unpair.confirm.again") : t("unpair.confirm", [r.name])), "unpair-yes", { cls: "danger", disabled: st.ask.busy, data: { fp: r.fingerprint } }) +
            UI.button(t("common.cancel"), "unpair-no", { quiet: true }) +
            "</div></div>";
        } else if (st.rename && st.rename.fp === r.fingerprint) {
          var text = st.renameText[r.fingerprint] !== undefined ? st.renameText[r.fingerprint] : r.name;
          var check = M.renameCheck(text, renameCtx(r));
          var err = st.rename.error || (check.ok ? "" : check.error);
          html += '<div class="rename">' +
            '<input type="text" class="field" data-act="rename-text" data-k="rename-' + esc(r.fingerprint) + '" data-fp="' + esc(r.fingerprint) + '" placeholder="' + esc(t("rename.placeholder")) + '" maxlength="80" spellcheck="false">' +
            '<div class="row-btns">' +
            UI.button(st.rename.busy ? t("rename.saving") : t("rename.save"), "rename-save", { primary: true, disabled: st.rename.busy || !check.ok, data: { fp: r.fingerprint } }) +
            UI.button(t("common.cancel"), "rename-cancel", { quiet: true }) +
            "</div>" +
            '<p class="' + (err ? "err" : "dim") + ' small">' + esc(err || t("rename.hint")) + "</p></div>";
        } else {
          html += '<div class="row-btns">' +
            (client.hasMethod("peer.rename") ? UI.button(t("peer.action.rename"), "rename", { icon: "pencil", quiet: true, data: { fp: r.fingerprint } }) : "") +
            UI.button(t("peer.action.unpair"), "unpair", { icon: "trash", quiet: true, data: { fp: r.fingerprint } }) +
            "</div>";
        }
        html += "</div>";
      }
      return html + "</div>";
    }

    function renameCtx(r) {
      return {
        me: client.meName, fingerprint: r.fingerprint, current: r.name,
        others: (paneRows || []).map(function (x) { return { name: x.name, fingerprint: x.fingerprint }; })
      };
    }

    var paneRows = [];
    var renameValues = {};

    function paneHtml() {
      var now = App.now();
      var connected = client.connected;
      var hero = M.hero({
        connected: connected, status: client.status, layout: client.layout, summary: client.summary,
        attention: client.attention, hello: client.hello, chord: client.escapeChord
      });
      var rows = paneRows = M.peerRows(client.status, client.peers, client.layout, client.summary, now);
      var pairing = M.pairFlow({ event: client.pairing, at: client.pairingAt, status: client.status, now: now });
      var banner = M.pairBanner(pairing);
      var travelling = client.state === "away" || client.state === "controlled";
      var html = heroHtml(hero);
      renameValues = {};

      if (connected && banner) {
        html += '<div class="banner' + (banner.urgent ? " urgent" : "") + '">' + Icons.icon("bell") +
          '<span class="grow">' + esc(banner.text) + (banner.clock ? ' <span class="dim mono">' + esc(banner.clock) + "</span>" : "") + "</span>" +
          UI.button(banner.label, "open-pair", { quiet: true }) + "</div>";
      }
      if (!connected) return html + offCard();

      if (client.firstRun) {
        html += '<div class="card"><div class="card-title">' + esc(t("hero.first.title")) + "</div><ol class=steps-list>" +
          "<li>" + esc(t("first.step1")) + "</li><li>" + esc(t("first.step2")) + "</li><li>" + esc(t("first.step3")) + "</li></ol>" +
          UI.button(t("first.cta"), "open-pair", { primary: true, k: "first-cta" }) + "</div>";
      }

      var items = M.attentionActions(client.attention);
      if (items.length) {
        html += '<div class="card attention"><div class="section">' + esc(t("section.attention")) + "</div>";
        items.forEach(function (it, i) {
          html += '<div class="attn">' + Icons.icon("alert", "urgent") + '<div class="grow"><div class="attn-title">' + esc(it.title) + "</div>" +
            (it.body ? '<div class="attn-body">' + UI.rich(it.body) + "</div>" : "");
          var a = it.action;
          if (a) {
            if (a.kind === "copy") {
              var copied = st.copied === a.command && now - st.copiedAt < 4000;
              html += UI.button(copied ? t("attn.copied") : a.label, "copy", { quiet: true, icon: "copy", k: "attn-" + i, data: { text: a.command } });
            } else if (a.kind === "panel") {
              html += UI.button(a.label, "panel", { quiet: true, k: "attn-" + i, data: { view: a.view } });
            } else if (a.kind === "unpair") {
              html += UI.button(a.label, "attn-unpair", { quiet: true, k: "attn-" + i, data: { peer: a.peer } });
            }
          }
          html += "</div></div>";
        });
        html += "</div>";
      }

      if (!client.firstRun) {
        html += '<div class="section">' + esc(t("section.peers")) + "</div><div class=peers>";
        rows.forEach(function (r) {
          html += peerRowHtml(r);
          if (st.rename && st.rename.fp === r.fingerprint) {
            renameValues["rename-" + r.fingerprint] = st.renameText[r.fingerprint] !== undefined ? st.renameText[r.fingerprint] : r.name;
          }
        });
        html += "</div><hr>";

        var canConfig = client.hasMethod("config.set") && client.config !== null;
        if (canConfig) {
          var avail = M.keyAvailable(client.configSchema, "clipboard.enabled") && client.config["clipboard.enabled"] !== undefined;
          var on = avail && client.config["clipboard.enabled"] === true;
          html += '<div class="switch-row"><div class="grow"><div>' + esc(t("clipboard.label")) + "</div>" +
            (avail ? "" : '<div class="dim small">' + esc(t("unavailable.note")) + "</div>") + "</div>" +
            UI.toggle(on, "clipboard", { disabled: !avail, label: t("clipboard.label") }) + "</div>";
        }
        if (travelling) {
          html += UI.button(t("action.release"), "release", { icon: "eject", cls: "wide", title: t("action.release.tip") });
        } else {
          html += '<div class="escape-hint dim small">' + esc(t("escape.hint.lead")) + " " + keycaps(M.chordKeys(client.escapeChord)) + " " + esc(t("escape.hint.tail")) + "</div>";
        }

        var activity = M.activityItems(client.notices, now, 5, client.attention);
        if (activity.length) {
          html += '<div class="section">' + esc(t("section.recent")) + '</div><ul class="activity">';
          activity.forEach(function (a) {
            var name = (App.Gl.NOTICE && App.Gl.NOTICE[a.kind]) || "info";
            html += '<li class="' + (a.urgent ? "urgent" : "") + '">' + Icons.icon(name) + '<div class="grow"><div>' + esc(a.title) + "</div>" +
              (a.body ? '<div class="dim small">' + esc(a.body) + "</div>" : "") + '</div><span class="dim small">' + esc(a.ago) + "</span></li>";
          });
          html += "</ul>";
        }
      }
      return html;
    }

    function rowByFp(fp) {
      for (var i = 0; i < paneRows.length; i++) if (paneRows[i].fingerprint === fp) return paneRows[i];
      return null;
    }

    UI.delegate(el.pane, "click", {
      peer: function (b) {
        var fp = b.dataset.fp;
        st.openPeer = st.openPeer === fp ? "" : fp;
        st.rename = null;
        st.ask = null;
        if (st.openPeer !== "") cv.focusedFp = fp;
        App.render();
      },
      "open-pair": function () { App.setTab("pair"); },
      copy: function (b) { App.copy(b.dataset.text); st.copied = b.dataset.text; st.copiedAt = Date.now(); App.render(); },
      panel: function (b) { App.setTab(b.dataset.view); },
      "attn-unpair": function (b) {
        var name = b.dataset.peer;
        var r = paneRows.filter(function (x) { return x.name === name; })[0];
        if (!r) return;
        st.openPeer = r.fingerprint;
        st.rename = null;
        st.ask = { fp: r.fingerprint, again: true, busy: false, error: "" };
        App.render();
      },
      rename: function (b) {
        st.rename = { fp: b.dataset.fp, busy: false, error: "" };
        delete st.renameText[b.dataset.fp];
        st.ask = null;
        App.renderNow();
        var f = el.pane.querySelector(".rename input");
        if (f) { f.focus(); f.select(); }
      },
      "rename-cancel": function () { st.rename = null; App.render(); },
      "rename-save": function (b) { saveRename(b.dataset.fp); },
      unpair: function (b) { st.ask = { fp: b.dataset.fp, again: false, busy: false, error: "" }; st.rename = null; App.render(); },
      "unpair-no": function () { st.ask = null; App.render(); },
      "unpair-yes": function (b) {
        var fp = b.dataset.fp, again = st.ask && st.ask.again;
        st.ask.busy = true;
        App.render();
        client.unpair(fp, function (result, error) {
          if (error) {
            if (st.ask) { st.ask.busy = false; st.ask.error = M.errorText(error).message; }
          } else {
            st.ask = null;
            st.openPeer = "";
            if (again) App.setTab("pair");
          }
          App.render();
        });
      },
      clipboard: function (b) {
        if (!client.config) return;
        client.setConfig("clipboard.enabled", !(client.config["clipboard.enabled"] === true), function () { App.render(); });
      },
      release: function () { client.release(); }
    });

    UI.delegate(el.pane, "input", {
      "rename-text": function (f) {
        st.renameText[f.dataset.fp] = f.value;
        if (st.rename) st.rename.error = "";
        App.render();
      }
    });
    UI.delegate(el.pane, "keydown", {
      "rename-text": function (f, e) {
        if (e.key === "Enter") { e.preventDefault(); saveRename(f.dataset.fp); }
        else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); st.rename = null; App.render(); }
      }
    });

    function saveRename(fp) {
      var r = rowByFp(fp);
      if (!r || !st.rename) return;
      var text = st.renameText[fp] !== undefined ? st.renameText[fp] : r.name;
      var check = M.renameCheck(text, renameCtx(r));
      if (!check.ok) { st.rename.error = check.error; App.render(); return; }
      if (check.unchanged) { st.rename = null; App.render(); return; }
      st.rename.busy = true;
      App.render();
      client.renamePeer(fp, check.name, function (result, error) {
        if (error) { if (st.rename) { st.rename.busy = false; st.rename.error = M.errorText(error).message; } }
        else { st.rename = null; delete st.renameText[fp]; }
        App.render();
      });
    }

    // ---------------------------------------------------------------- the rest of the tab
    function topHtml() {
      if (d.mode !== "arrange") return "";
      var html = "";
      if (d.banner !== null) {
        html += '<div class="conflict">' + Icons.icon("alert") + '<div class="grow"><div class="conflict-title">' + esc(A.bannerTitle(d.banner)) + "</div>" +
          '<div class="small">' + esc(A.bannerBody(d.banner)) + '</div></div><div class="row-btns">' +
          UI.button(t("arrange.take"), "take", { quiet: true }) +
          UI.button(t("arrange.keep"), "keep", { cls: "danger", disabled: d.overlapping || st.applying }) +
          "</div></div>";
      }
      html += '<div class="eyebrow"><span class="section">' + esc(t("arrange.eyebrow")) + '</span><span class="dim small">' +
        esc(d.canSet ? t("arrange.hint.short") : t("arrange.legacy")) + "</span></div>";
      return html;
    }

    function altHtml() {
      switch (d.mode) {
        case "off": return '<div class="center">' + offCard() + "</div>";
        case "loading": return '<div class="center dim">' + esc(t("arrange.loading")) + "</div>";
        case "empty":
        case "nomonitors": {
          var waiting = d.parsed.waiting;
          var note = waiting.length === 0 ? ""
            : t(waiting.length > 1 ? "arrange.waiting.many" : "arrange.waiting", [A.joinNames(waiting.map(function (g) { return g.name; }))]);
          return '<div class="center"><div class="empty">' +
            '<div class="empty-icon">' + Icons.icon(d.mode === "empty" ? "monitor" : "alert") + "</div>" +
            "<h2>" + esc(d.mode === "nomonitors" ? t("arrange.nomonitors.title") : t("arrange.empty.title")) + "</h2>" +
            "<p>" + esc(d.mode === "nomonitors" ? t("arrange.nomonitors.body") : t("arrange.empty.body")) + "</p>" +
            (note ? '<p class="dim small">' + esc(note) + "</p>" : "") +
            (d.mode === "empty" && waiting.length === 0 ? UI.button(t("arrange.empty.cta"), "open-pair", { primary: true }) : "") +
            "</div></div>";
        }
      }
      return "";
    }

    function metaHtml() {
      if (d.mode !== "arrange") return "";
      var s = d.status;
      var icon = s.glyph === "alert" ? "alert" : (s.glyph === "check" ? "check" : "info");
      var html = '<div class="status tone-' + esc(s.tone) + '" role="' + (s.tone === "err" || s.tone === "warn" ? "alert" : "status") + '">' +
        Icons.icon(icon) + "<span>" + esc(s.text) + "</span></div>";
      d.rows.slice(0, 3).forEach(function (r) {
        html += '<div class="linkrow"><i class="lk ' + (r.kind === "link" ? "on" : "off") + '"></i><span>' + esc(r.primary) + '</span><span class="dim">' +
          esc(r.secondary + (r.kind === "dormant" ? " · " + t("arrange.link.dormant") : "")) + "</span></div>";
      });
      if (d.rows.length > 3) html += '<div class="dim small">' + esc(t("arrange.links.more", [d.rows.length - 3])) + "</div>";
      return html;
    }

    function barHtml() {
      var shown = d.mode === "arrange" && (d.dirty || st.applying || st.applyError !== null);
      if (!shown) return "";
      return '<div class="bar"><span class="dim small grow">' +
        esc(d.others.length > 0 ? t("arrange.sync", [A.joinNames(d.others.map(function (g) { return g.name; }))]) : t("arrange.sync.alone")) +
        "</span>" +
        UI.button(t("arrange.undo"), "undo", { quiet: true, icon: "undo", disabled: !A.canUndo(st.draft) || st.applying }) +
        UI.button(t("arrange.reset", [d.rev]), "reset", { disabled: !d.dirty || st.applying }) +
        UI.button(st.applying ? t("arrange.apply.busy") : t("arrange.apply"), "apply", { primary: true, icon: "check", disabled: !d.canApply }) +
        "</div>";
    }

    var actions = {
      undo: function () { undo(); App.render(); },
      reset: function () { reset(); App.render(); },
      apply: function () { apply(); App.render(); },
      keep: function () { keepMine(); App.render(); },
      take: function () { takeTheirs(); App.render(); },
      "open-pair": function () { App.setTab("pair"); }
    };
    UI.delegate(el.top, "click", actions);
    UI.delegate(el.bar, "click", actions);
    UI.delegate(el.alt, "click", actions);

    // ---------------------------------------------------------------- render
    function render() {
      d = compute();
      var arrange = d.mode === "arrange";
      el.canvas.hidden = !arrange;
      el.alt.hidden = arrange;
      UI.patch(el.top, topHtml());
      UI.patch(el.alt, altHtml());
      UI.patch(el.meta, metaHtml());
      UI.patch(el.bar, barHtml());
      UI.patch(el.pane, paneHtml(), renameValues);

      if (arrange) {
        cv.w = el.canvas.clientWidth;
        cv.h = el.canvas.clientHeight;
        if (cv.w > 0 && cv.h > 0) {
          refreshFps();
          updateView();
          follow();
          updateView();
          drawCanvas();
        }
      }
    }

    return {
      render: render,
      // the panel opened: start from the live layout's picture
      onShown: function () {
        st.flashText = "";
        cv.keyboardMode = false;
        if (d) fit();
      },
      onKey: function (e) {
        if (!d) return false;
        var typing = e.target && (e.target.tagName === "INPUT" || e.target.tagName === "TEXTAREA" || e.target.tagName === "SELECT");
        if (e.key === "Escape") return cancelOrReset();
        if (typing || e.altKey || e.metaKey) return false;
        if (e.ctrlKey && (e.key === "z" || e.key === "Z")) { undo(); return true; }
        if (e.ctrlKey || d.mode !== "arrange") return false;
        if (e.key === "+" || e.key === "=") { zoomBy(1.4); return true; }
        if (e.key === "-" || e.key === "_") { zoomBy(1 / 1.4); return true; }
        if (e.key === "0") { fit(); return true; }
        if (e.key === "Enter" && (e.target === el.canvas || e.target === document.body)) return enter();
        return false;
      }
    };
  }

  window.ScreensView = ScreensView;
})();
