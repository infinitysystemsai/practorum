// Appearance, applied to <html> before the first paint (index.html loads this file in <head>, before the app),
// and again by the app on every change (src/lib/appearance.ts). The color presets are CSS (src/index.css);
// this sets which one is on, the scheme, fonts, text size, tool row density, motion and the accent color.
(function () {
  // accent swatches: [dark scheme, light scheme]; each passes AA as text on every preset's surfaces
  var ACCENTS = {
    green: ["#3ecf8e", "#166f47"], blue: ["#6cb6ff", "#1f5fbf"], violet: ["#c49bff", "#6f3fb0"],
    pink: ["#ff8fc0", "#a92d69"], orange: ["#ffa45c", "#a54a17"], teal: ["#4fd1c5", "#0d6e66"],
  };
  // the lightest dark surface and the darkest light one that text sits on, across all presets
  var WORST = { dark: [43, 49, 59], light: [231, 235, 241] };

  function lum(c) {
    return c.map(function (v) { v /= 255; return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); })
      .reduce(function (a, v, i) { return a + v * [0.2126, 0.7152, 0.0722][i]; }, 0);
  }
  function ratio(a, b) { var x = lum(a), y = lum(b); return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); }
  // a custom color, lightened (dark scheme) or darkened (light scheme) until it reads at 5:1 (4.5 is AA; the rest covers its own 10% tint)
  function readable(hex, dark) {
    var c = [1, 3, 5].map(function (i) { return parseInt(hex.slice(i, i + 2), 16); }), bg = dark ? WORST.dark : WORST.light;
    for (var n = 0; n < 40 && ratio(c, bg) < 5; n++)
      c = c.map(function (v) { return Math.round(dark ? v + (255 - v) * 0.08 : v * 0.92); });
    return "#" + c.map(function (v) { return (v < 16 ? "0" : "") + v.toString(16); }).join("");
  }
  function isDark(theme) {
    if (theme === "system") return matchMedia("(prefers-color-scheme: dark)").matches;
    return !(theme === "light" || theme === "clean-light" || theme === "paper-cool" || theme === "paper-warm");
  }
  function accent(a, dark) {
    if (ACCENTS[a]) return ACCENTS[a][dark ? 0 : 1];
    return /^#[0-9a-f]{6}$/i.test(a || "") ? readable(a, dark) : "";
  }
  // a font installed on the Mac ("mac:<family>"): its family first, then a fallback; "" for a built-in font
  function family(v, fallback) {
    return /^mac:/.test(v || "") ? '"' + v.slice(4).replace(/["\\]/g, "") + '", ' + fallback : "";
  }
  function apply(s) {
    s = s || {};
    var r = document.documentElement, d = r.dataset, dark = isDark(s.theme || "dark");
    r.classList.toggle("dark", dark);
    d.theme = dark ? "dark" : "light";
    // Graphite unless the user chose another; macOS Increase Contrast picks the high-contrast preset unless the user chose another
    d.preset = (!s.preset || s.preset === "default") && matchMedia("(prefers-contrast: more)").matches ? "contrast" : s.preset || "graphite";
    d.font = s.uiFont || "geist";
    d.mono = s.codeFont || "geist";
    d.size = s.textSize || "m";
    d.density = s.density || "comfortable";
    d.motion = s.reduceMotion || "system";   // "system" follows prefers-reduced-motion (index.css)
    if (s.vibrancy && d.preset !== "contrast") d.vibrancy = "on"; else delete d.vibrancy;   // the translucent sidebar (index.css)
    var c = accent(s.accent, dark);
    ["--brand", "--ring", "--sidebar-ring", "--chart-1"].forEach(function (v) {
      if (c) r.style.setProperty(v, c); else r.style.removeProperty(v);
    });
    [["--app-font", family(s.uiFont, "system-ui, sans-serif")], ["--app-mono", family(s.codeFont, "ui-monospace, monospace")]].forEach(function (p) {
      if (p[1]) r.style.setProperty(p[0], p[1]); else r.style.removeProperty(p[0]);
    });
    return dark;
  }
  window.practorumAppearance = { apply: apply, accents: ACCENTS, readable: readable };
  try { apply(JSON.parse(localStorage.getItem("practorum.settings") || "{}")); } catch (e) { apply({}); }
})();
