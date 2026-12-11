// Gärbericht (A4). Alle Werte kommen fertig formatiert aus Rust (display.rs),
// damit Bericht und Dashboard dieselben Zahlen zeigen.
// Ziel: eine Seite. Eine zweite nur, wenn der Inhalt sie wirklich braucht.
#import sys: inputs

#set document(title: "Gärbericht " + inputs.name)
#set page(
  paper: "a4",
  margin: (x: 1.6cm, top: 1.3cm, bottom: 1.6cm),
  footer: context {
    set text(7.5pt, fill: luma(120))
    inputs.footer
    h(1fr)
    [Seite #counter(page).display() von #counter(page).final().first()]
  },
)
#set text(font: "Libertinus Serif", size: 10pt, lang: "de")
#set par(spacing: 0.65em)

#text(18pt, weight: "bold", inputs.name)
#v(-6pt)
#text(9.5pt, fill: luma(80), inputs.subtitle)

#if inputs.notice != "" {
  block(fill: rgb("#fff4e5"), stroke: rgb("#f0b45c"), inset: 7pt, radius: 3pt, width: 100%,
    text(9pt, inputs.notice))
}

#let tile(t) = block(width: 100%, inset: (x: 7pt, y: 6pt), radius: 3pt, fill: luma(244), breakable: false)[
  #text(8pt, fill: luma(100), t.label) \
  #text(15pt, weight: "bold", t.value)#if t.unit != "" { h(2pt); text(8.5pt, t.unit) } \
  #text(7.5pt, fill: luma(110), t.note)
]

#if inputs.tiles.len() > 0 {
  grid(columns: (1fr,) * 4, gutter: 6pt, ..inputs.tiles.map(tile))
} else {
  block(inset: (y: 8pt), text(fill: luma(90), "Noch keine Messungen in diesem Sud."))
}

#if inputs.end_note != "" {
  block(above: 7pt, below: 0pt, text(9pt, inputs.end_note))
}

#if inputs.tiles.len() > 0 and inputs.charts.len() == 0 {
  block(inset: (y: 8pt), text(fill: luma(90), "Diagramme gibt es, sobald ein paar Messungen da sind."))
}

#for c in inputs.charts {
  block(breakable: false, above: 11pt, below: 0pt, {
    text(10pt, weight: "bold", c.title)
    v(-3pt)
    image(c.svg, format: "svg", width: 100%)
  })
}

#v(4pt)
#text(7.5pt, fill: luma(100), inputs.legend)
