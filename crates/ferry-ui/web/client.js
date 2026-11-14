// The one connection from this page to ferryd: a port of plugin/FerryClient.qml. The host owns the pipe
// (it connects, reconnects and hands every line over through window.ferryBridge); this keeps the
// session: hello, subscribe (or polling for a daemon without it), the snapshots, call() with a timeout,
// pairing events and notices.
//
//   FerryClient.create(Model) -> client
//   client.call(method, params, cb(result, error), timeoutMs)   exactly one of the two is set
//   client.on("change", fn(topic))   any snapshot or connection change
//   client.on("pairing", fn(event)) | ("notice", fn(notice)) | ("ui", fn(view)) | ("edge", fn(e)) | ("session", fn())
(function () {
  "use strict";

  function create(Model) {
    var CALL_TIMEOUT_MS = 5000;
    var POLL_MS = 1000;

    var listeners = {};
    var pending = {};
    var pendingCount = 0;
    var nextId = 1;
    var guard = null;
    var pollTimer = null;
    var pollBusy = false;

    var c = {
      pipeUp: false,
      hello: null,
      session: 0,
      status: null,
      peers: null,
      layout: null,
      config: null,
      configPending: [],
      configSchema: null,
      pairing: null,
      pairingAt: 0,
      lastNotice: null,
      notices: []
    };

    // ------------------------------------------------------------------ derived, one place
    Object.defineProperties(c, {
      connected: { get: function () { return c.pipeUp && c.hello !== null; } },
      eventMode: { get: function () { return c.connected && Model.supportsEvents(c.hello); } },
      attention: { get: function () { return c.connected ? Model.attentionOf(c.status, c.layout) : []; } },
      summary: { get: function () { return c.connected ? Model.summaryOf(c.status, c.layout) : { state: "off" }; } },
      state: { get: function () { return c.summary.state; } },
      meName: { get: function () { return Model.meName(c.status, c.hello); } },
      escapeChord: { get: function () { return Model.chordOf(c.status); } },
      locked: { get: function () { return c.status ? c.status.locked === true : false; } },
      firstRun: { get: function () { return Model.isFirstRun(c.connected, c.status, c.peers); } },
      version: { get: function () { return c.hello && c.hello.version ? String(c.hello.version) : ""; } },
      meFp: { get: function () { return c.status && c.status.me ? String(c.status.me.fingerprint || "") : (c.hello && c.hello.fingerprint ? String(c.hello.fingerprint) : ""); } }
    });

    c.on = function (name, fn) {
      (listeners[name] = listeners[name] || []).push(fn);
    };
    function emit(name, arg) {
      (listeners[name] || []).forEach(function (fn) {
        try { fn(arg); } catch (e) { console.error("ferry: listener of " + name + " threw", e); }
      });
    }
    function changed(topic) { emit("change", topic); }

    c.hasMethod = function (name) { return c.connected && Model.hasMethod(c.hello, name); };

    function send(obj) {
      return window.ferryBridge.post({ kind: "line", line: JSON.stringify(obj) });
    }

    c.call = function (method, params, callback, timeoutMs) {
      var id = nextId++;
      if (!c.pipeUp || !window.ferryBridge.hasHost) {
        if (callback) setTimeout(function () { callback(null, { code: "not_connected", message: "ferryd is not running" }); }, 0);
        return 0;
      }
      var request = { id: id, method: method };
      if (params !== undefined && params !== null) request.params = params;
      pending[id] = { method: method, callback: callback || null, deadline: Date.now() + (timeoutMs || CALL_TIMEOUT_MS) };
      pendingCount++;
      if (!send(request)) {
        settle(id, null, { code: "not_connected", message: "the host did not take the request" });
        return 0;
      }
      if (!guard) guard = setInterval(sweep, 500);
      return id;
    };

    // Calls that never got an answer fail after their deadline instead of hanging a view.
    function sweep() {
      var now = Date.now();
      Object.keys(pending).forEach(function (k) {
        var e = pending[k];
        if (e && e.deadline < now) settle(Number(k), null, { code: "timeout", message: e.method + " did not answer" });
      });
      if (pendingCount <= 0 && guard) { clearInterval(guard); guard = null; }
    }

    function settle(id, result, error) {
      var entry = pending[id];
      if (!entry) return;
      delete pending[id];
      pendingCount--;
      if (entry.callback) {
        try { entry.callback(result === undefined ? null : result, error || null); }
        catch (e) { console.error("ferry: callback of " + entry.method + " threw", e); }
      }
    }

    function failAll(error) {
      Object.keys(pending).forEach(function (k) { settle(Number(k), null, error); });
    }

    // ----------------------------------------------------------------- the actions views use
    c.refreshSoon = function () { if (!Model.supportsEvents(c.hello)) pollNow(); };

    c.setLock = function (on, cb) {
      c.call("lock", { on: !!on }, function (result, error) {
        if (result && c.status) { c.status = Object.assign({}, c.status, { locked: result.locked === true }); changed("state"); }
        c.refreshSoon();
        if (cb) cb(result, error);
      });
    };
    c.release = function (cb) {
      c.call("release", null, function (r, e) { c.refreshSoon(); if (cb) cb(r, e); });
    };
    c.setConfig = function (key, value, cb) {
      c.call("config.set", { key: key, value: value }, function (result, error) {
        if (result && c.config) {
          var next = Object.assign({}, c.config);
          next[result.key] = result.value;
          c.config = next;
          changed("config");
        }
        if (cb) cb(result, error);
      });
    };
    c.pairStart = function (addr, cb) {
      c.call("pair.start", { addr: addr }, function (r, e) { if (cb) cb(r, e); }, 15000);
    };
    c.pairAccept = function (cb) { c.call("pair.accept", null, function (r, e) { if (cb) cb(r, e); }); };
    c.pairAnswer = function (match, cb) { c.call("pair.answer", { match: !!match }, function (r, e) { if (cb) cb(r, e); }); };
    c.pairCancel = function (cb) { c.call("pair.cancel", null, function (r, e) { if (cb) cb(r, e); }); };
    c.unpair = function (peer, cb) {
      c.call("unpair", { peer: peer }, function (r, e) { c.refreshSoon(); if (cb) cb(r, e); });
    };
    c.renamePeer = function (peer, name, cb) {
      c.call("peer.rename", { peer: peer, name: name }, function (r, e) { c.refreshSoon(); if (cb) cb(r, e); });
    };

    function applyConfig(data) {
      if (data && data.values) {
        c.config = data.values;
        c.configPending = Array.isArray(data.pending) ? data.pending : [];
      } else {
        c.config = data;
        c.configPending = [];
      }
    }

    // ------------------------------------------------------------------------------ internals
    function onLine(line) {
      var msg;
      try { msg = JSON.parse(line); }
      catch (e) { console.warn("ferry: unreadable line from ferryd: " + String(line).slice(0, 80)); return; }
      if (msg === null || typeof msg !== "object") return;
      if (msg.event !== undefined) { onEvent(String(msg.event), msg.data); return; }
      if (msg.id === undefined) return;
      if (msg.error !== undefined) settle(msg.id, null, msg.error);
      else settle(msg.id, msg.result, null);
    }

    function onEvent(name, data) {
      switch (name) {
        case "hello":
          // a second hello is a new daemon session on a pipe the host reconnected without telling us
          if (c.hello !== null) dropSession();
          c.hello = data || {};
          c.session++;
          afterHello();
          changed("hello");
          emit("session");
          break;
        case "state": c.status = data; changed("state"); break;
        case "peers": c.peers = data; changed("peers"); break;
        case "layout": c.layout = data; changed("layout"); break;
        case "config": applyConfig(data); changed("config"); break;
        case "pairing":
          c.pairing = data;
          c.pairingAt = Date.now();
          emit("pairing", data);
          changed("pairing");
          break;
        case "notice": {
          var notice = Object.assign({}, data, { at: Date.now() });
          // the text of a pair_code toast holds the code: nothing that outlives the pairing keeps it
          if (notice.kind === "pair_code") { notice.title = ""; notice.body = ""; }
          c.lastNotice = notice;
          var kept = c.notices.slice(-4);
          kept.push(notice);
          c.notices = kept;
          emit("notice", notice);
          changed("notice");
          break;
        }
        case "ui":
          if (data && data.open) emit("ui", String(data.open));
          break;
        case "edge":
          if (data && data.monitor && data.end > data.start) emit("edge", data);
          break;
      }
    }

    function afterHello() {
      if (Model.supportsEvents(c.hello)) {
        c.call("subscribe", null, function (result, error) {
          if (error) console.warn("ferry: subscribe refused: " + error.message);
        });
      } else {
        startPolling();
      }
      if (Model.hasMethod(c.hello, "config.schema")) {
        c.call("config.schema", null, function (result) {
          if (result) { c.configSchema = result.keys || null; changed("schema"); }
        });
      }
      if (Model.hasMethod(c.hello, "config.get") && !Model.supportsEvents(c.hello)) {
        c.call("config.get", null, function (result) { if (result) { applyConfig(result); changed("config"); } });
      }
    }

    function startPolling() {
      stopPolling();
      pollNow();
      pollTimer = setInterval(pollNow, POLL_MS);
    }
    function stopPolling() {
      if (pollTimer) clearInterval(pollTimer);
      pollTimer = null;
    }

    // One poll round: three requests, never a second round while one is in flight.
    function pollNow() {
      if (!c.pipeUp || pollBusy || !c.hello || Model.supportsEvents(c.hello)) return;
      pollBusy = true;
      var left = 3;
      function done() { if (--left === 0) pollBusy = false; }
      c.call("status", null, function (r) { if (r) { c.status = r; changed("state"); } done(); });
      c.call("peers", null, function (r) { if (r) { c.peers = r; changed("peers"); } done(); });
      c.call("layout.get", null, function (r) { if (r) { c.layout = r; changed("layout"); } done(); });
    }

    function dropSession() {
      stopPolling();
      c.hello = null;
      c.status = null;
      c.peers = null;
      c.layout = null;
      c.config = null;
      c.configPending = [];
      c.configSchema = null;
      c.pairing = null;
      c.pairingAt = 0;
      pollBusy = false;
      failAll({ code: "not_connected", message: "ferryd went away" });
    }

    function onConnected(up) {
      // the same state again changes nothing (a fresh connection always brings its own hello)
      if (up === c.pipeUp) return;
      c.pipeUp = up;
      console.log("ferry: pipe " + (up ? "up" : "down"));
      // either way the old session is over; a connect waits for its hello
      dropSession();
      changed("connection");
    }

    c.handlers = { onConnected: onConnected, onLine: onLine };
    return c;
  }

  window.FerryClient = { create: create };
})();
