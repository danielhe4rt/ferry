// Loads the plugin's QML-JS libraries (plugin/Model.js, Geometry.js, Arrange.js, Strings.js, Glyphs.js) into
// the page, unchanged: the same transform as scripts/m3/test/harness.mjs. `.pragma library` is dropped,
// each `.import "X.js" as Name` becomes a parameter of a factory that gets X.js's library, and the factory
// returns every top-level `function` and `var` of the file.
//
// The host serves the plugin folder under the relative path `plugin/` (one origin with this page).
(function () {
  "use strict";
  var cache = new Map();

  function declaredNames(src) {
    var names = new Set();
    var m, re = /^function\s+([A-Za-z_$][\w$]*)/gm;
    while ((m = re.exec(src))) names.add(m[1]);
    re = /^var\s+([A-Za-z_$][\w$]*)/gm;
    while ((m = re.exec(src))) names.add(m[1]);
    return Array.from(names);
  }

  function load(name) {
    if (cache.has(name)) return cache.get(name);
    var p = fetch("plugin/" + name, { cache: "no-cache" })
      .then(function (r) {
        if (!r.ok) throw new Error("plugin/" + name + ": HTTP " + r.status);
        return r.text();
      })
      .then(function (src) {
        var imports = [];
        src = src.replace(/^\s*\.import\s+"([^"]+)"\s+as\s+(\w+)\s*$/gm, function (_, target, alias) {
          imports.push([alias, target]);
          return "";
        });
        src = src.replace(/^\s*\.pragma\b.*$/gm, "");
        var names = declaredNames(src);
        return Promise.all(imports.map(function (i) { return load(i[1]); })).then(function (deps) {
          var params = imports.map(function (i) { return i[0]; });
          // Not strict, as QML's engine runs it. The sourceURL names the file in the dev tools.
          var body = src + "\nreturn { " + names.join(", ") + " };\n//# sourceURL=plugin/" + name;
          var factory = Function.apply(null, params.concat([body]));
          return factory.apply(null, deps);
        });
      });
    cache.set(name, p);
    return p;
  }

  window.FerryLibs = {
    load: load,
    // every library the page uses, as { Model, Geometry, Arrange, Strings, Glyphs }
    loadAll: function () {
      var want = ["Strings", "Geometry", "Arrange", "Model", "Glyphs"];
      return Promise.all(want.map(function (n) { return load(n + ".js"); })).then(function (libs) {
        var out = {};
        want.forEach(function (n, i) { out[n] = libs[i]; });
        return out;
      });
    }
  };
})();
