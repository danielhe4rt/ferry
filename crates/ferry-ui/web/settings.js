// The Settings tab: a port of panels/SettingsPanel.qml and settings/SettingItem.qml. It has no list of keys:
// it draws what ferryd's `config.schema` describes (Model.settingsGroups), one control per key from
// Model.controlFor, and every change is one `config.set`, so ferryd checks it with its file loader's code.
// The chord recorder is not ported: a chord is typed as text ("Super+Ctrl+Escape") and ferryd checks it.
(function () {
  "use strict";

  function SettingsView(App, root) {
    var M = App.M, t = App.t, esc = UI.esc, client = App.client;

    var current = "";
    // per key: { draft, editing, inflight, queued, error, setupOwed }
    var rows = {};
    var debounce = {};

    root.innerHTML = '<div class="settings"></div>';
    var box = root.firstChild;

    function row(key) {
      return rows[key] || (rows[key] = { draft: undefined, editing: false, inflight: false, queued: null, error: null, setupOwed: false });
    }

    function saved(key) { return client.config ? client.config[key] : undefined; }

    function specOf(key) {
      var keys = client.configSchema || [];
      for (var i = 0; i < keys.length; i++) if (keys[i] && keys[i].key === key) return keys[i];
      return null;
    }

    // ---- the state machine of SettingItem
    function steer(key, v) {
      var r = row(key);
      r.draft = v;
      r.editing = true;
      r.error = null;
      clearTimeout(debounce[key]);
      debounce[key] = setTimeout(function () { send(key, r.draft); }, 250);
      App.render();
    }

    function settle(key, v) {
      var r = row(key);
      clearTimeout(debounce[key]);
      r.draft = v;
      r.editing = true;
      r.error = null;
      send(key, v);
      App.render();
    }

    function reject(key, message) {
      var r = row(key);
      clearTimeout(debounce[key]);
      r.error = { code: "bad_input", message: message, hint: "" };
      App.render();
    }

    function send(key, v) {
      var r = row(key);
      if (r.inflight) { r.queued = { value: v }; return; }
      if (v === saved(key)) { r.editing = false; App.render(); return; }
      r.inflight = true;
      client.setConfig(key, v, function (result, error) {
        r.inflight = false;
        if (error) r.error = M.settingError(error, key);
        else {
          r.error = null;
          if (result && result.applies === "setup") r.setupOwed = true;
        }
        if (r.queued !== null) {
          var next = r.queued.value;
          r.queued = null;
          send(key, next);
        } else {
          r.editing = false;
        }
        App.render();
      });
    }

    // a change from elsewhere (`ferry config set`) clears a refusal that is not being edited
    var lastConfig = null;
    client.on("change", function (topic) {
      if (topic !== "config" || client.config === lastConfig) return;
      var prev = lastConfig || {};
      lastConfig = client.config;
      Object.keys(rows).forEach(function (k) {
        var r = rows[k];
        if (!r.editing && !r.inflight && client.config && client.config[k] !== prev[k]) r.error = null;
      });
    });
    client.on("session", function () { rows = {}; });

    // ---- html
    function shownOf(key) {
      var r = row(key);
      return r.editing ? r.draft : saved(key);
    }

    function controlHtml(spec, kind, values) {
      var key = spec.key;
      var shown = shownOf(key);
      var r = row(key);
      var off = spec.available === false;
      var label = esc(M.settingLabel(spec));
      var refused = r.error !== null ? " refused" : "";
      switch (kind) {
        case "toggle":
          return UI.toggle(!off && shown === true, "toggle", { k: "t-" + key, data: { key: key }, disabled: off, label: M.settingLabel(spec) });
        case "slider": {
          var max = M.sliderMax(spec);
          var v = Number(shown);
          values["s-" + key] = isFinite(v) ? Math.min(v, max) : spec.min;
          values["n-" + key] = M.editableNumber(spec, shown);
          return '<div class="slider-row"><input type="range" class="range" data-act="slide" data-key="' + esc(key) + '" data-k="s-' + esc(key) + '"' +
            ' min="' + esc(spec.min) + '" max="' + esc(max) + '" step="1" aria-label="' + label + '"' + (off ? " disabled" : "") + ">" +
            '<input type="text" class="field num' + refused + '" data-act="num" data-key="' + esc(key) + '" data-k="n-' + esc(key) + '" aria-label="' + label + '"' + (off ? " disabled" : "") + ">" +
            (spec.unit && spec.unit !== "bytes" ? '<span class="dim small">' + esc(spec.unit) + "</span>" : "") + "</div>";
        }
        case "number":
          values["n-" + key] = M.editableNumber(spec, shown);
          return '<div class="slider-row"><input type="text" class="field num wide' + refused + '" data-act="num" data-key="' + esc(key) + '" data-k="n-' + esc(key) + '" aria-label="' + label + '"' + (off ? " disabled" : "") + ">" +
            (spec.unit && spec.unit !== "bytes" ? '<span class="dim small">' + esc(spec.unit) + "</span>" : "") + "</div>";
        case "dropdown":
          values["d-" + key] = shown === undefined ? "" : String(shown);
          return '<select class="field select" data-act="choose" data-key="' + esc(key) + '" data-k="d-' + esc(key) + '" aria-label="' + label + '"' + (off ? " disabled" : "") + ">" +
            M.choiceOptions(spec).map(function (o) { return '<option value="' + esc(o.value) + '">' + esc(o.label) + "</option>"; }).join("") + "</select>";
        case "static":
          return '<span class="static">' + esc(M.formatValue(spec, shown)) + "</span>";
        case "chord":
          values["x-" + key] = shown === undefined || shown === null ? "" : String(shown);
          return '<input type="text" class="field text' + refused + '" data-act="text" data-key="' + esc(key) + '" data-k="x-' + esc(key) + '" spellcheck="false" aria-label="' + label + '"' +
            ' placeholder="Super+Ctrl+Escape"' + (off ? " disabled" : "") + ">";
        default:
          values["x-" + key] = shown === undefined || shown === null ? "" : String(shown);
          return '<input type="text" class="field text' + refused + '" data-act="text" data-key="' + esc(key) + '" data-k="x-' + esc(key) + '" spellcheck="false" aria-label="' + label + '"' +
            (spec.default === "" ? ' placeholder="' + esc(t("settings.hostname")) + '"' : "") + (off ? " disabled" : "") + ">";
      }
    }

    function itemHtml(spec, values) {
      var key = spec.key;
      var kind = M.controlFor(spec);
      var applies = M.appliesOf(spec);
      var r = row(key);
      var off = spec.available === false;
      var s = saved(key);
      var pending = M.isPending(client.configPending, key);
      var badge = off ? t("unavailable.badge") : (kind === "static" || applies.id === "live" ? "" : applies.badge);
      var emph = (applies.id === "restart" && pending) || (applies.id === "setup" && r.setupOwed);
      var canReset = s !== undefined && !M.isDefault(spec, s) && !off && kind !== "static";
      var note = pending ? t("settings.restart.note") : (r.setupOwed ? t("settings.setup.note") : "");
      var inline = kind !== "slider";
      var head = '<div class="set-head"><div class="set-name"><span>' + esc(M.settingLabel(spec)) + "</span>" +
        (badge ? '<span class="badge' + (emph ? " emph" : "") + '" title="' + esc(off ? t("unavailable.tip") : applies.long) + '">' + esc(badge) + "</span>" : "") +
        "</div>" +
        '<div class="set-ctl">' + (inline ? controlHtml(spec, kind, values) : "") +
        (canReset ? UI.button(t("settings.reset"), "reset", { quiet: true, cls: "small-btn", k: "r-" + key, title: t("settings.reset.tip", [M.defaultText(spec)]), data: { key: key } }) : "") +
        "</div></div>";
      var html = '<div class="set-item' + (off ? " unavailable" : "") + '">' + head;
      if (!inline) html += '<div class="set-wide">' + controlHtml(spec, kind, values) + "</div>";
      var help = M.settingHelp(spec);
      if (help) html += '<div class="dim small">' + esc(help) + (off ? " " + esc(t("unavailable.note")) : "") + "</div>";
      if (kind === "chord" && s) html += '<div class="small">' + '<span class="keycaps">' + M.chordCaps(s).map(function (k) { return "<kbd>" + esc(k) + "</kbd>"; }).join('<span class="plus">+</span>') + "</span></div>";
      if (r.error) html += '<div class="err small">' + Icons.icon("alert") + " " + esc(r.error.message) + (r.error.hint ? " " + esc(r.error.hint) : "") + "</div>";
      else if (note) html += '<div class="note small">' + Icons.icon("info") + " " + esc(note) + "</div>";
      return html + "</div>";
    }

    function html(values) {
      var phase = M.settingsState(client.connected, client.hasMethod("config.schema"), client.configSchema, client.config);
      if (phase !== "ready") {
        var title = phase === "off" ? t("settings.state.off.title") : (phase === "unsupported" ? t("settings.state.unsupported.title") : t("settings.state.loading"));
        var body = phase === "off" ? (window.ferryBridge.hasHost ? t("settings.state.off.body") : App.noHostText) : (phase === "unsupported" ? t("settings.state.unsupported.body") : "");
        return '<div class="settings-notice"><h2 class="' + (phase === "loading" ? "dim" : "") + '">' + esc(title) + "</h2>" + (body ? '<p class="dim">' + esc(body) + "</p>" : "") + "</div>";
      }
      var groups = M.settingsGroups(client.configSchema);
      if (!groups.some(function (g) { return g.id === current; })) current = groups.length ? groups[0].id : "";
      var nav = '<nav class="set-nav" role="tablist" aria-label="' + esc(t("panel.settings.title")) + '">';
      groups.forEach(function (g) {
        var waits = g.keys.filter(function (s) { return M.isPending(client.configPending, s.key); }).length;
        var refused = g.keys.some(function (s) { return rows[s.key] && rows[s.key].error; });
        nav += '<button type="button" class="set-group' + (g.id === current ? " on" : "") + '" role="tab" aria-selected="' + (g.id === current) + '" data-act="group" data-k="g-' + esc(g.id) + '" data-id="' + esc(g.id) + '">' +
          "<span>" + esc(g.title) + "</span>" + (refused ? '<span class="mark err">●</span>' : (waits ? '<span class="mark">' + waits + "</span>" : "")) + "</button>";
      });
      nav += "</nav>";
      var list = '<div class="set-list" data-scroll="settings">';
      groups.forEach(function (g) {
        if (g.id !== current) return;
        g.keys.forEach(function (spec) { list += itemHtml(spec, values); });
      });
      list += "</div>";
      var banner = M.pendingBanner(client.configPending);
      var strip = banner.count > 0
        ? '<div class="bar strip">' + Icons.icon("refresh") + "<b>" + esc(t(banner.count === 1 ? "settings.strip.one" : "settings.strip.many", [banner.count])) + "</b>" +
          '<span class="dim small grow">' + esc(banner.text) + "</span></div>"
        : "";
      return '<div class="set-body">' + nav + '<div class="sc-divider"></div>' + list + "</div>" + strip;
    }

    UI.delegate(box, "click", {
      group: function (b) {
        current = b.dataset.id;
        var l = box.querySelector(".set-list");
        if (l) l.scrollTop = 0;
        App.render();
      },
      toggle: function (b) { settle(b.dataset.key, !(saved(b.dataset.key) === true)); },
      reset: function (b) { var s = specOf(b.dataset.key); if (s) settle(s.key, s.default); }
    });
    UI.delegate(box, "input", {
      slide: function (f) { steer(f.dataset.key, Number(f.value)); },
      num: function (f) { var r = row(f.dataset.key); if (r.error) { r.error = null; App.render(); } },
      text: function (f) { var r = row(f.dataset.key); if (r.error) { r.error = null; App.render(); } }
    });
    UI.delegate(box, "change", {
      slide: function (f) { settle(f.dataset.key, Number(f.value)); },
      num: function (f) {
        var spec = specOf(f.dataset.key);
        if (!spec) return;
        var p = M.parseNumber(spec, f.value);
        if (p.ok) settle(spec.key, p.value);
        else reject(spec.key, p.message);
      },
      choose: function (f) { settle(f.dataset.key, f.value); },
      text: function (f) {
        var p = M.parseText(f.value);
        f.value = p.value;
        if (p.value !== saved(f.dataset.key)) settle(f.dataset.key, p.value);
      }
    });
    UI.delegate(box, "keydown", {
      // Escape puts back the saved value before it closes anything
      text: function (f, e) {
        var s = saved(f.dataset.key);
        var v = s === undefined || s === null ? "" : String(s);
        if (e.key === "Escape" && f.value !== v) { f.value = v; e.preventDefault(); e.stopPropagation(); }
      },
      num: function (f, e) {
        var spec = specOf(f.dataset.key);
        var v = spec ? M.editableNumber(spec, saved(spec.key)) : "";
        if (e.key === "Escape" && f.value !== v) { f.value = v; e.preventDefault(); e.stopPropagation(); }
      },
      group: function (b, e) {
        var buttons = Array.prototype.slice.call(box.querySelectorAll(".set-group"));
        var i = buttons.indexOf(b);
        var n = e.key === "ArrowDown" ? i + 1 : (e.key === "ArrowUp" ? i - 1 : -1);
        if (n < 0 || n >= buttons.length || (e.key !== "ArrowDown" && e.key !== "ArrowUp")) return;
        e.preventDefault();
        current = buttons[n].dataset.id;
        App.renderNow();
        var again = box.querySelector('[data-k="g-' + current + '"]');
        if (again) again.focus();
      }
    });

    return {
      render: function () {
        var values = {};
        var h = html(values);
        UI.patch(box, h, values);
      },
      onShown: function () {},
      onKey: function () { return false; }
    };
  }

  window.SettingsView = SettingsView;
})();
