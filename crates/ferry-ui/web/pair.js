// The Pair tab: a port of panels/PairPanel.qml and views/PairStart, PairWait, CodeCard, PairResult, StepBar.
// Everything on screen is Model.pairFlow() of the last `pairing` event and what this tab remembers (what
// the user asked for, that they pressed Cancel, the last attempt that failed).
(function () {
  "use strict";

  function PairView(App, root) {
    var M = App.M, t = App.t, esc = UI.esc, client = App.client;

    var st = {
      openedAt: Date.now(),
      intent: "",
      dialAddr: "",
      addrText: "",
      starting: null,
      cancelAt: 0,
      dismissedAt: 0,
      ignoreBefore: 0,
      failure: null,
      dialError: "",
      dialHint: "",
      acceptError: "",
      answerError: "",
      notice: "",
      idInfo: null,
      nearby: [],
      copiedAt: 0
    };
    var flow = null;
    var lastScreen = "";

    root.innerHTML = '<div class="pair"></div>';
    var box = root.firstChild;

    function cancelRequested() {
      return st.cancelAt > 0 && client.pairingAt >= st.cancelAt && client.pairingAt - st.cancelAt < 5000;
    }

    function computeFlow() {
      return M.pairFlow({
        event: client.pairing,
        at: client.pairingAt,
        status: client.status,
        now: App.now(),
        openedAt: st.openedAt,
        dismissedAt: st.dismissedAt,
        ignoreBefore: st.ignoreBefore,
        starting: st.starting,
        intent: st.intent,
        addr: st.dialAddr,
        cancelRequested: cancelRequested(),
        failure: st.failure,
        layout: client.layout
      });
    }

    function stoppable() { return flow && (flow.canCancel || st.starting !== null); }

    // ------------------------------------------------------------------------------- what it does
    function dial(text) {
      var check = M.addrCheck(text);
      if (!check.ok) {
        st.dialError = check.error;
        st.dialHint = "";
        App.render();
        return false;
      }
      st.dialError = "";
      st.dialHint = "";
      st.notice = "";
      st.answerError = "";
      st.intent = "dial";
      st.dialAddr = check.addr;
      st.addrText = check.addr;
      st.failure = null;
      st.cancelAt = 0;
      st.starting = { role: "dialer", addr: check.addr };
      client.pairStart(check.addr, function (result, error) {
        st.starting = null;
        if (error) {
          // the dial's events (`connecting`, and the `failed` that ends it) are over
          st.ignoreBefore = Date.now();
          st.intent = "";
          var e = M.errorText(error);
          st.dialError = e.message;
          st.dialHint = e.hint;
        }
        App.render();
      });
      App.render();
      return true;
    }

    function accept() {
      st.acceptError = "";
      st.notice = "";
      st.answerError = "";
      st.intent = "accept";
      st.failure = null;
      st.cancelAt = 0;
      client.pairAccept(function (result, error) {
        if (error) {
          st.intent = "";
          var e = M.errorText(error);
          st.acceptError = e.message + (e.hint !== "" ? " " + e.hint : "");
        }
        App.render();
      });
      App.render();
    }

    // Any connection may answer and the first answer wins: a later one is no_pairing, which is not an error to show.
    function answer(match) {
      st.answerError = "";
      client.pairAnswer(match, function (result, error) {
        if (!error || error.code === "no_pairing") return;
        st.answerError = M.errorText(error).message;
        App.render();
      });
    }

    function cancel() {
      if (!stoppable()) return;
      st.cancelAt = Date.now();
      st.notice = "";
      client.pairCancel(function (result, error) {
        if (error) st.cancelAt = 0;
        App.render();
      });
    }

    function dismiss() {
      st.dismissedAt = Date.now();
      st.notice = "";
      st.answerError = "";
      st.failure = null;
      st.intent = "";
      App.render();
    }

    function retry() {
      var again = st.intent === "accept" || (flow && flow.role === "acceptor");
      dismiss();
      if (again) accept();
      else if (st.dialAddr !== "") dial(st.dialAddr);
    }

    client.on("pairing", function (event) {
      // A dial that failed ends with a `failed` event too; the error under the field already says it.
      if (event && event.stage === "failed" && event.role === "dialer" && !event.peer && (st.starting !== null || st.dialError !== "")) {
        st.ignoreBefore = Date.now();
        return;
      }
      st.failure = M.pairRemember(st.failure, event, Date.now(), st.cancelAt > 0 && Date.now() - st.cancelAt < 5000);
    });

    function fetchId() {
      if (!client.connected) return;
      client.call("id", null, function (result) { if (result) { st.idInfo = result; App.render(); } });
    }
    client.on("session", fetchId);

    function fetchNearby() {
      if (!client.hasMethod("discover.list") || !flow || flow.screen !== "start") return;
      client.call("discover.list", null, function (result) {
        if (result) { st.nearby = M.nearbyRows(result, M.peerRows(client.status, client.peers, client.layout, client.summary, App.now())); App.render(); }
      });
    }
    setInterval(function () {
      if (!document.hidden && App.tab === "pair") fetchNearby();
    }, 3000);

    // ------------------------------------------------------------------------------------- html
    function stepBar(steps) {
      return '<ol class="stepbar">' + steps.map(function (s) {
        return '<li class="' + s.state + '"><span class="n">' + (s.state === "done" ? Icons.icon("check") : (s.state === "failed" ? Icons.icon("close") : s.n)) + "</span>" + esc(s.label) + "</li>";
      }).join('<li class="line" aria-hidden="true"></li>') + "</ol>";
    }

    var HERO_ICON = { plus: "plus", bell: "bell", link: "link", key: "key", timer: "timer", checkCircle: "checkCircle", alertCircle: "alertCircle", linkOff: "linkOff" };

    function hero(h) {
      return '<div class="hero tone-' + esc(h.tone) + '"><div class="hero-icon">' + Icons.icon(HERO_ICON[h.glyph] || "plus") + "</div>" +
        '<div class="hero-text"><div class="hero-title">' + esc(h.title) + "</div>" + (h.meta ? '<div class="hero-meta">' + esc(h.meta) + "</div>" : "") + "</div>" +
        (h.detail ? '<span class="pill tone-' + esc(h.detailTone) + '">' + esc(h.detail) + "</span>" : "") + "</div>";
    }

    function spinner() { return '<div class="spinner" aria-hidden="true"></div>'; }

    function startHtml() {
      var off = !client.connected;
      var busy = st.starting !== null;
      var self = M.selfAddress(st.idInfo);
      var html = "";
      if (off) {
        html += '<div class="card off-card"><div class="card-title">' + Icons.icon("plug") + "<span>" + esc(t("hero.off.title")) + "</span></div><p>" +
          esc(window.ferryBridge.hasHost ? t("off.body") : App.noHostText) + "</p></div>";
      }
      html += '<div class="pair-start">';
      // pair with a machine
      html += '<div class="pane-dial">';
      if (st.nearby.length) {
        html += '<div class="section">' + esc(t("pair.nearby")) + '</div><div class="nearby">';
        st.nearby.forEach(function (n, i) {
          var choosable = !n.trusted && n.addr;
          html += '<div class="nearby-row"><div class="grow"><div>' + esc(n.name || n.addr) + '</div><div class="dim small">' + esc(n.addr) + " · " + esc(n.tag) + "</div></div>" +
            (choosable ? UI.button(t("pair.nearby.go"), "nearby", { quiet: true, k: "nearby-" + i, disabled: busy || off, data: { addr: n.addr } }) : "") + "</div>";
        });
        html += "</div>";
      }
      html += '<div class="section">' + esc(t(st.nearby.length ? "pair.dial.or" : "pair.dial.title")) + "</div>" +
        '<div class="field-row"><input type="text" class="field grow" data-k="addr" data-act="addr" spellcheck="false" autocomplete="off"' +
        ' placeholder="' + esc(t("pair.dial.placeholder")) + '" aria-label="' + esc(t("pair.dial.label")) + '"' + (busy || off ? " disabled" : "") + ">" +
        UI.button(t("pair.dial.go"), "dial", { primary: true, disabled: busy || off }) + "</div>";
      if (st.dialError) {
        html += '<p class="err small">' + Icons.icon("alert") + " " + esc(st.dialError) + (st.dialHint ? "<br>" + esc(st.dialHint) : "") + "</p>";
      } else {
        html += '<p class="dim small">' + esc(t("pair.dial.hint")) + "</p>";
      }
      html += "</div><div class=vrule></div>";
      // let another machine pair
      html += '<div class="pane-accept"><div class="section">' + esc(t("pair.accept.section")) + "</div>";
      if (self) {
        html += '<div class="dim small">' + esc(t("pair.accept.at")) + '</div><div class="addr-big">' + esc(self.addr) + "</div>";
      }
      html += UI.button(t("pair.accept.go"), "accept", { disabled: busy || off });
      if (st.acceptError) html += '<p class="err small">' + Icons.icon("alert") + " " + esc(st.acceptError) + "</p>";
      html += "</div></div>";

      if (flow.lastFailure) {
        html += '<p class="err small">' + Icons.icon("alert") + " " + esc(t("pair.last.failed", [flow.lastFailure.title])) + "</p>";
      }
      html += '<hr><p class="dim small">' + esc(t("panel.pair.footer")) + "</p>";
      return html;
    }

    function commandLine(cmd) {
      var copied = Date.now() - st.copiedAt < 3000;
      return '<div class="cmdline"><code>' + esc(cmd) + "</code>" + UI.button(copied ? t("off.copied") : t("off.copy"), "copy", { quiet: true, icon: "copy", data: { text: cmd } }) + "</div>";
    }

    function screenHtml() {
      var f = flow;
      var self = M.selfAddress(st.idInfo);
      switch (f.screen) {
        case "listening":
          return '<div class="pair-card">' +
            (f.lastFailure ? '<p class="err small center-text">' + esc(t("pair.last.failed", [f.lastFailure.title]) + " " + t("pair.last.failed.open")) + "</p>" : "") +
            spinner() + "<h2>" + esc(t("pair.listening.title")) + '</h2><p class="dim">' + esc(t("pair.listening.body")) + "</p>" +
            (self ? '<div class="addr-big center-text">' + esc(self.addr) + "</div>" + commandLine(self.command) : "") +
            (f.remainingText ? '<p class="dim small center-text mono">' + esc(t("pair.listening.expires", [f.remainingText])) + "</p>" : "") +
            "</div>";
        case "connecting": {
          var title = f.role === "acceptor"
            ? (f.who !== "" ? t("pair.connecting.accept", [f.who]) : t("pair.connecting.accept.unknown"))
            : (f.peer && f.peer.name !== "" ? t("pair.connecting.dial.peer", [f.peer.name]) : t("pair.connecting.dial", [f.label]));
          return '<div class="pair-card">' + spinner() + "<h2>" + esc(title) + '</h2><p class="dim">' + esc(t("pair.meta.connecting")) + "</p></div>";
        }
        case "code": {
          var caption = f.peer ? [f.peer.name, f.peer.addr].filter(function (x) { return x; }).join("  ·  ") : "";
          var low = f.expiring || f.fraction < 0.15;
          return '<div class="pair-card">' +
            '<div class="codecard" tabindex="0" data-k="codecard" aria-label="' + esc(t("pair.code.label") + " " + f.codeSpoken) + '">' +
            '<div class="dim small">' + esc(t("pair.code.label")) + "</div>" +
            '<div class="code mono">' + esc(f.codeText) + "</div>" +
            (caption ? '<div class="dim small">' + esc(caption) + "</div>" : "") +
            '<div class="meter' + (low ? " low" : "") + '"><span style="width:' + Math.round(f.fraction * 1000) / 10 + '%"></span></div>' +
            '<div class="small mono ' + (low ? "err" : "dim") + '">' + esc(f.expiring ? t("pair.code.expiring") : t("pair.code.expires", [f.remainingText])) + "</div>" +
            "</div>" +
            '<h2 class="center-text">' + esc(t("pair.code.same", [f.label])) + "</h2>" +
            '<p class="dim small center-text">' + esc(f.role === "acceptor" ? t("pair.code.accept", [f.labelCap]) + " " + t("pair.code.also") : t("pair.code.dial", [f.label])) + "</p>" +
            (st.answerError || st.notice ? '<p class="small center-text ' + (st.answerError ? "err" : "dim") + '">' + esc(st.answerError || st.notice) + "</p>" : "") +
            "</div>";
        }
        case "waiting":
          return '<div class="pair-card">' + spinner() + "<h2>" + esc(f.noCode ? t("pair.nocode.title") : t("pair.waiting.title", [f.label])) + '</h2><p class="dim">' +
            esc(st.notice !== "" ? st.notice : t(f.noCode ? "pair.nocode.body" : "pair.waiting.body")) + "</p></div>";
        case "paired":
          return '<div class="pair-card result ok"><div class="result-icon">' + Icons.icon("checkCircle") + "</div>" +
            "<h2>" + esc(t("pair.done.title", [client.meName || t("me.fallback"), f.who])) + "</h2>" +
            "<p>" + esc(t(f.placed ? "pair.done.placed" : "pair.done.unplaced", [f.who])) + "</p>" +
            (f.peer && f.peer.fingerprint ? '<p class="dim small">' + esc(t("pair.done.fp", [f.who])) + ' <span class="mono">' + esc(M.groupedFingerprint(f.peer.fingerprint)) + "</span></p>" : "") +
            (f.note ? '<p class="dim small">' + esc(f.note) + "</p>" : "") + "</div>";
        default: {
          var fl = f.failure || { title: "", body: "", hint: "" };
          return '<div class="pair-card result bad"><div class="result-icon">' + Icons.icon("alertCircle") + "</div>" +
            "<h2>" + esc(fl.title) + "</h2>" + (fl.body ? "<p>" + esc(fl.body) + "</p>" : "") + (fl.hint ? '<p class="dim small">' + esc(fl.hint) + "</p>" : "") + "</div>";
        }
      }
    }

    function footerHtml() {
      var f = flow;
      if (f.elsewhere) return "";
      var left = "", right = "";
      if (stoppable()) left += UI.button(t(f.screen === "listening" ? "pair.cancel.window" : "pair.cancel"), "cancel");
      if (f.screen === "failed" || f.screen === "closed") left += UI.button(t("pair.back"), "back");
      if (f.screen === "paired") left += UI.button(t("pair.done.again"), "back", { k: "again" });
      if (f.screen === "code") {
        right += UI.button(t("pair.code.differ"), "differ");
        right += UI.button(t("pair.code.match"), "match", { primary: true, icon: "check" });
      }
      if (f.screen === "failed" || f.screen === "closed") {
        right += UI.button(t(f.screen === "closed" || f.role === "acceptor" ? "pair.again.accept" : "pair.retry"), "retry", { primary: true, icon: "refresh" });
      }
      if (f.screen === "paired") right += UI.button(t("pair.done.arrange"), "arrange", { primary: true, icon: "grid" });
      return '<div class="bar"><div class="row-btns">' + left + '</div><span class="grow"></span><div class="row-btns">' + right + "</div></div>";
    }

    function html() {
      if (flow.screen === "start") return '<div class="pair-scroll" data-scroll="pair">' + startHtml() + "</div>";
      return '<div class="pair-head">' + stepBar(flow.steps) + hero(flow.hero) + "</div>" +
        '<div class="pair-scroll" data-scroll="pair">' + screenHtml() + "</div>" + footerHtml();
    }

    UI.delegate(box, "click", {
      dial: function () { dial(st.addrText); },
      nearby: function (b) { st.addrText = b.dataset.addr; dial(b.dataset.addr); },
      accept: accept,
      cancel: cancel,
      back: dismiss,
      retry: retry,
      match: function () { answer(true); },
      differ: function () { answer(false); },
      arrange: function () { App.setTab("screens"); },
      copy: function (b) { App.copy(b.dataset.text); st.copiedAt = Date.now(); App.render(); }
    });
    UI.delegate(box, "input", {
      addr: function (f) {
        st.addrText = f.value;
        if (st.dialError) { st.dialError = ""; st.dialHint = ""; App.render(); }
      }
    });
    UI.delegate(box, "keydown", {
      addr: function (f, e) { if (e.key === "Enter") { e.preventDefault(); dial(f.value); } }
    });

    // The focus goes where the user acts next. On the code it goes to the code and not to a button:
    // nothing that confirms trust may be one stray Enter away.
    function focusScreen() {
      if (App.tab !== "pair") return;
      var sel = { start: '[data-k="addr"]', listening: '[data-k="cancel"]', connecting: '[data-k="cancel"]', waiting: '[data-k="cancel"]',
        code: '[data-k="codecard"]', paired: '[data-k="arrange"]', failed: '[data-k="retry"]', closed: '[data-k="retry"]' }[flow.screen];
      var node = sel ? box.querySelector(sel) : null;
      if (node && !node.disabled) node.focus({ preventScroll: true });
    }

    function render() {
      flow = computeFlow();
      UI.patch(box, html(), { addr: st.addrText });
      if (flow.screen !== lastScreen) {
        lastScreen = flow.screen;
        setTimeout(focusScreen, 0);
      }
    }

    fetchId();

    return {
      render: render,
      onShown: function () {
        st.openedAt = Date.now();
        if (!st.idInfo) fetchId();
      },
      onTab: function () { setTimeout(focusScreen, 0); fetchNearby(); },
      // the clock ticks every second while a pairing runs
      wantsTick: function () { return !!(flow && (flow.active || st.starting !== null)); },
      onKey: function (e) {
        if (e.key === "Escape" && stoppable()) { cancel(); return true; }
        return false;
      }
    };
  }

  window.PairView = PairView;
})();
