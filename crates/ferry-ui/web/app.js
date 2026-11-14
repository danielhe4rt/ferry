// The panel's frame: a port of PanelCard.qml (the header with the lock and the close button, the three tabs)
// and the glue to the host (window.ferryBridge, bridge.js). The views live in screens.js, pair.js and
// settings.js; the rules in the plugin's own Model.js, Arrange.js, Geometry.js and Strings.js, loaded
// unchanged by libs.js.
(function () {
  "use strict";

  var TABS = ["screens", "pair", "settings"];

  function viewOf(v) {
    if (v === "arrange" || v === "screens" || v === "popover") return "screens";
    if (v === "pair" || v === "settings") return v;
    return "";
  }

  function boot(libs) {
    var Strings = libs.Strings;
    var App = {
      M: libs.Model, G: libs.Geometry, A: libs.Arrange, S: Strings, Gl: libs.Glyphs,
      t: function (key, args) { return Strings.t(key, args); },
      tab: "screens",
      noHostText: "Not connected: this page is not running inside the Ferry app, so it cannot reach ferryd.",
      now: function () { return clockNow; }
    };
    var clockNow = Date.now();
    var t = App.t;
    var client = App.client = FerryClient.create(libs.Model);

    // -------------------------------------------------------------------- host messages
    App.hide = function () { window.ferryBridge.post({ kind: "hide" }); };
    App.copy = function (text) {
      if (!window.ferryBridge.post({ kind: "copy", text: String(text) })) {
        // no host: the browser's own clipboard, where it is allowed
        try { navigator.clipboard.writeText(String(text)); } catch (e) { /* nothing to do */ }
      }
    };

    // The tray follows the widget state (Model.widget), sent only when it changes. It is computed on every
    // change from ferryd, not on a frame: a hidden WebView2 runs no animation frames, and the tray must
    // still follow while the panel is closed.
    var lastTray = "";
    function updateTray() {
      // between hello and the first `state` snapshot nothing is known yet: keep what the tray shows
      if (client.connected && !client.status) return;
      var w = libs.Model.widget({
        connected: client.connected, status: client.status, layout: client.layout, summary: client.summary,
        attention: client.attention, hello: client.hello, chord: client.escapeChord
      });
      var tip = "Ferry: " + w.headline;
      var peer = client.summary.peer || "";
      if (peer && w.headline.indexOf(peer) < 0) tip += " · " + peer;
      else if (!peer && w.state === "ready" && client.status) {
        var names = (client.status.peers || []).filter(function (p) { return p && p.state === "connected"; }).map(function (p) { return p.name; });
        if (names.length) tip += " · " + libs.Model.joinNames(names);
      }
      tip = tip.replace(/[\r\n]+/g, " ");
      // a Windows tray tooltip holds 127 characters
      if (tip.length > 127) tip = tip.slice(0, 126) + "…";
      var key = w.state + "\n" + tip;
      if (key === lastTray) return;
      lastTray = key;
      window.ferryBridge.post({ kind: "tray", state: w.state, tooltip: tip });
    }

    // -------------------------------------------------------------------- the frame
    var appEl = document.getElementById("app");
    document.getElementById("title").textContent = t("panel.title");
    document.querySelectorAll("[data-icon]").forEach(function (n) { n.innerHTML = Icons.icon(n.dataset.icon); });
    var closeBtn = document.getElementById("close");
    closeBtn.title = t("panel.close");
    closeBtn.setAttribute("aria-label", t("panel.close"));
    closeBtn.addEventListener("click", App.hide);

    var lockRow = document.getElementById("lock");
    var lockSwitch = document.getElementById("lock-switch");
    document.getElementById("lock-label").textContent = t("lock.label");
    lockSwitch.setAttribute("aria-label", t("lock.label"));
    lockSwitch.title = t("lock.description");
    lockSwitch.addEventListener("click", function (e) {
      e.preventDefault();
      client.setLock(!client.locked, function () { render(); });
    });

    var tabButtons = {};
    document.querySelectorAll(".tab").forEach(function (b) {
      tabButtons[b.dataset.tab] = b;
      b.textContent = t("panel.tab." + b.dataset.tab);
      b.addEventListener("click", function () { App.setTab(b.dataset.tab); });
    });
    var versionEl = document.getElementById("version");
    var hostWarn = document.getElementById("hostwarn");

    var views = {
      screens: ScreensView(App, document.getElementById("view-screens")),
      pair: PairView(App, document.getElementById("view-pair")),
      settings: SettingsView(App, document.getElementById("view-settings"))
    };

    App.setTab = function (v) {
      var tab = viewOf(v) || "screens";
      if (tab === App.tab) return;
      App.tab = tab;
      TABS.forEach(function (name) {
        document.getElementById("view-" + name).hidden = name !== tab;
        tabButtons[name].classList.toggle("on", name === tab);
        tabButtons[name].setAttribute("aria-selected", name === tab ? "true" : "false");
      });
      renderNow();
      if (views[tab].onTab) views[tab].onTab();
    };

    // -------------------------------------------------------------------- render
    var scheduled = false;
    function render() {
      if (scheduled) return;
      scheduled = true;
      // a timeout and not a frame: frames stop while the window is hidden, and the state must not go stale
      setTimeout(renderNow, 0);
    }
    function renderNow() {
      scheduled = false;
      try {
        var canLock = client.connected && !client.firstRun;
        lockRow.hidden = !canLock;
        lockSwitch.classList.toggle("on", client.locked);
        lockSwitch.setAttribute("aria-checked", client.locked ? "true" : "false");
        lockRow.classList.toggle("on", client.locked);
        versionEl.textContent = client.connected && client.version ? t("footer.version", [client.version]) : "";
        hostWarn.hidden = window.ferryBridge.hasHost;
        hostWarn.textContent = App.noHostText;
        if (!document.hidden) views[App.tab].render();
      } catch (e) {
        console.error("ferry: render failed", e);
      }
    }
    App.render = render;
    App.renderNow = renderNow;

    client.on("change", function () { updateTray(); render(); });
    client.on("ui", function (v) {
      if (viewOf(v)) App.setTab(viewOf(v));
      // A hidden window comes forward on that view.
      window.ferryBridge && window.ferryBridge.post && window.ferryBridge.post({ kind: "show", view: viewOf(v) || "" });
    });

    // the clock: once a second while something counts (a pairing), else every 20 s
    var lastTick = 0;
    setInterval(function () {
      var now = Date.now();
      var fast = (views.pair.wantsTick && views.pair.wantsTick()) || (client.pairing && libs.Model.isPairLive(client.pairing.stage));
      if (!fast && now - lastTick < 20000) return;
      lastTick = now;
      clockNow = now;
      if (!document.hidden) render();
    }, 1000);

    document.addEventListener("visibilitychange", function () {
      if (!document.hidden) { clockNow = Date.now(); renderNow(); }
    });

    // -------------------------------------------------------------------- keys (PanelCard)
    document.addEventListener("keydown", function (e) {
      if (e.altKey && !e.ctrlKey && e.key >= "1" && e.key <= "3") {
        App.setTab(TABS[Number(e.key) - 1]);
        e.preventDefault();
        return;
      }
      if (e.ctrlKey && (e.key === "PageDown" || e.key === "PageUp")) {
        var i = TABS.indexOf(App.tab);
        App.setTab(TABS[(i + (e.key === "PageDown" ? 1 : TABS.length - 1)) % TABS.length]);
        e.preventDefault();
        return;
      }
      if (e.defaultPrevented) return;
      if (views[App.tab].onKey(e)) {
        e.preventDefault();
        render();
        return;
      }
      // anything a view leaves alone closes the panel
      if (e.key === "Escape") { e.preventDefault(); App.hide(); }
    });

    // -------------------------------------------------------------------- the host
    window.ferryBridge.attach({
      onConnected: function (up) { client.handlers.onConnected(up); updateTray(); render(); },
      onLine: function (line) { client.handlers.onLine(line); },
      show: function (view) {
        var v = viewOf(view);
        if (v) App.setTab(v);
        clockNow = Date.now();
        TABS.forEach(function (name) { if (views[name].onShown) views[name].onShown(); });
        renderNow();
      }
    });

    document.getElementById("boot").remove();
    appEl.hidden = false;
    tabButtons.screens.classList.add("on");
    tabButtons.screens.setAttribute("aria-selected", "true");
    updateTray();
    renderNow();
    window.FerryApp = App;
  }

  FerryLibs.loadAll().then(boot, function (err) {
    console.error("ferry: could not load the plugin libraries", err);
    var b = document.getElementById("boot");
    b.textContent = "Ferry could not load its plugin files (" + (err && err.message ? err.message : err) + ").";
    b.classList.add("err");
  });
})();
