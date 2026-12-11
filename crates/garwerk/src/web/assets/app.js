// Gärwerk: hält die geöffnete Seite aktuell. Holt sie alle paar Sekunden neu
// (Abstand aus data-refresh am <body>) und tauscht nur den Inhalt von <main> aus.
// Ohne JavaScript funktioniert die Seite genauso, nur ohne Aktualisierung.
(function () {
  var seconds = Number(document.body.dataset.refresh || 0);
  if (!seconds) return;
  setInterval(function () {
    if (document.hidden) return;
    var active = document.activeElement;
    if (active && /^(INPUT|SELECT|TEXTAREA|BUTTON)$/.test(active.tagName)) return;
    fetch(location.href, { cache: "no-store" })
      .then(function (r) { return r.ok ? r.text() : null; })
      .then(function (html) {
        if (!html) return;
        var fresh = new DOMParser().parseFromString(html, "text/html").querySelector("main");
        var current = document.querySelector("main");
        if (fresh && current) current.replaceWith(fresh);
      })
      .catch(function () { /* Pi kurz nicht erreichbar: beim nächsten Mal */ });
  }, seconds * 1000);
})();
