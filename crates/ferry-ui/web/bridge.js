// The contract with the Rust host (WebView2). Loaded first, before anything else, so the host can call
// window.ferryBridge.* as soon as the page exists. Calls that arrive before the client is ready are queued
// and replayed in order.
//
//   host -> page   ferryBridge.onConnected(bool)   the named pipe to ferryd connected / dropped
//                  ferryBridge.onLine(text)        one line ferryd sent (the first after a connect is hello)
//                  ferryBridge.show(view)          "arrange" | "pair" | "settings": the tray opened the panel
//   page -> host   ipc.postMessage(JSON)           {kind:"line", line} | {kind:"hide"} | {kind:"copy", text}
//                                                  | {kind:"tray", state, tooltip}
(function () {
  "use strict";
  var queue = [];
  var target = null;

  function deliver(name, arg) {
    if (target && typeof target[name] === "function") {
      try { target[name](arg); } catch (e) { console.error("ferry: bridge " + name + " threw", e); }
    } else {
      queue.push([name, arg]);
    }
  }

  window.ferryBridge = {
    onConnected: function (up) { deliver("onConnected", !!up); },
    onLine: function (text) { deliver("onLine", String(text)); },
    show: function (view) { deliver("show", String(view || "")); },

    // true when a host is there to talk to; without one the page still runs, and says "not connected"
    get hasHost() { return !!(window.ipc && typeof window.ipc.postMessage === "function"); },

    post: function (msg) {
      if (!this.hasHost) return false;
      try { window.ipc.postMessage(JSON.stringify(msg)); return true; }
      catch (e) { console.error("ferry: postMessage failed", e); return false; }
    },

    // the app attaches its handlers once it has loaded; what came before is replayed in order
    attach: function (handlers) {
      target = handlers;
      var pending = queue;
      queue = [];
      for (var i = 0; i < pending.length; i++) deliver(pending[i][0], pending[i][1]);
    }
  };
})();
