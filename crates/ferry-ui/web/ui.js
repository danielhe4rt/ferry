// Small DOM helpers shared by the views. Each view renders its whole content as an HTML string and
// UI.patch() writes it only when it changed. A rebuild keeps the focus, the caret, typed text and scroll
// positions (elements are matched by `data-k`), and it waits while a pointer is down inside the
// container, so a press, a slider drag or a text selection is never cut short by an event from ferryd.
(function () {
  "use strict";

  function esc(text) {
    return String(text === undefined || text === null ? "" : text)
      .replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;").replace(/'/g, "&#39;");
  }

  // ferryd writes commands in backticks; they read as code
  function rich(text) {
    return esc(text).replace(/`([^`]+)`/g, "<code>$1</code>");
  }

  var pointerDown = null;

  window.addEventListener("pointerup", release, true);
  window.addEventListener("pointercancel", release, true);
  window.addEventListener("blur", release);

  function release() {
    var el = pointerDown;
    pointerDown = null;
    // after the click that follows this pointerup, so the pressed element is still there for it
    if (el) setTimeout(function () { flush(el); }, 0);
  }

  function flush(el) {
    if (el._deferred) {
      var d = el._deferred;
      el._deferred = null;
      patch(el, d.html, d.values, true);
    }
  }

  function track(el) {
    if (el._tracked) return;
    el._tracked = true;
    el.addEventListener("pointerdown", function () { pointerDown = el; }, true);
  }

  function isText(node) {
    return node && (node.tagName === "TEXTAREA" || (node.tagName === "INPUT" && /^(text|search|number|url|)$/i.test(node.type || "")));
  }

  // values: { dataK: value } for inputs, applied after the write except to the one being typed in
  function patch(el, html, values, force) {
    track(el);
    if (pointerDown === el && !force) {
      el._deferred = { html: html, values: values };
      return;
    }
    if (el._html !== html) {
      var active = document.activeElement;
      var keep = null;
      if (active && el.contains(active) && active.dataset && active.dataset.k) {
        keep = { k: active.dataset.k, text: isText(active), value: active.value };
        if (keep.text) { keep.start = active.selectionStart; keep.end = active.selectionEnd; }
      }
      var scrolls = [];
      el.querySelectorAll("[data-scroll]").forEach(function (s) { scrolls.push([s.dataset.scroll, s.scrollTop]); });

      el.innerHTML = html;
      el._html = html;

      scrolls.forEach(function (p) {
        var s = el.querySelector('[data-scroll="' + p[0] + '"]');
        if (s) s.scrollTop = p[1];
      });
      if (values) applyValues(el, values, null);
      if (keep) {
        var again = el.querySelector('[data-k="' + cssEsc(keep.k) + '"]');
        if (again) {
          if (keep.text) again.value = keep.value;
          again.focus({ preventScroll: true });
          if (keep.text) { try { again.setSelectionRange(keep.start, keep.end); } catch (e) { /* not a text field */ } }
        }
      }
    } else if (values) {
      applyValues(el, values, document.activeElement);
    }
  }

  function applyValues(el, values, skip) {
    Object.keys(values).forEach(function (k) {
      var node = el.querySelector('[data-k="' + cssEsc(k) + '"]');
      if (!node || node === skip) return;
      var v = values[k] === undefined || values[k] === null ? "" : String(values[k]);
      if (node.value !== v) node.value = v;
    });
  }

  function cssEsc(s) {
    return window.CSS && CSS.escape ? CSS.escape(s) : String(s).replace(/["\\]/g, "\\$&");
  }

  // Delegated events: an element with data-act="name" calls handlers[name](element, event).
  function delegate(el, type, handlers) {
    el.addEventListener(type, function (e) {
      var t = e.target.closest ? e.target.closest("[data-act]") : null;
      if (!t || !el.contains(t)) return;
      var fn = handlers[t.dataset.act];
      if (fn) fn(t, e);
    });
  }

  function button(label, act, opts) {
    opts = opts || {};
    var cls = "btn" + (opts.primary ? " primary" : "") + (opts.quiet ? " quiet" : "") + (opts.cls ? " " + opts.cls : "");
    return '<button type="button" class="' + cls + '" data-act="' + act + '" data-k="' + esc(opts.k || act) + '"'
      + (opts.disabled ? " disabled" : "")
      + (opts.title ? ' title="' + esc(opts.title) + '"' : "")
      + (opts.data ? Object.keys(opts.data).map(function (k) { return " data-" + k + '="' + esc(opts.data[k]) + '"'; }).join("") : "")
      + ">" + (opts.icon ? Icons.icon(opts.icon) : "") + "<span>" + esc(label) + "</span></button>";
  }

  function toggle(on, act, opts) {
    opts = opts || {};
    return '<button type="button" class="switch' + (on ? " on" : "") + '" role="switch" aria-checked="' + (on ? "true" : "false") + '"'
      + ' data-act="' + act + '" data-k="' + esc(opts.k || act) + '"'
      + (opts.disabled ? " disabled" : "")
      + (opts.label ? ' aria-label="' + esc(opts.label) + '"' : "")
      + (opts.data ? Object.keys(opts.data).map(function (k) { return " data-" + k + '="' + esc(opts.data[k]) + '"'; }).join("") : "")
      + "><span></span></button>";
  }

  window.UI = { esc: esc, rich: rich, patch: patch, delegate: delegate, button: button, toggle: toggle };
})();
