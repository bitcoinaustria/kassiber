// Kassiber's shared report design: one calm layout for every report kind,
// country and section. The Rust side hands over a finished document with
// every string formatted; this template only places it.

#let palette = sys.inputs.palette
#let ink = rgb(palette.ink)
#let orange = rgb(palette.orange)
#let muted = rgb(palette.muted)
#let hairline = rgb("#d4d4d8")
#let accent = rgb(palette.alert)
#let blue = rgb(palette.blue)
#let teal = rgb(palette.teal)
#let violet = rgb(palette.violet)
#let amber = rgb(palette.amber)
#let tint = rgb(palette.header)
#let journey-color(style) = {
  if style == "source" { blue }
  else if style == "shared" { violet }
  else if style in ("gap", "confirmed", "privacy", "attested") { amber }
  else { teal }
}
#let series-color(i) = (blue, teal, violet, amber, rgb(palette.navy)).at(calc.rem(i,5))

#let logo(name) = {
  let providers = (kraken: "kraken.svg", coinbase: "coinbase.svg", binance: "binance.svg",
    bitstamp: "bitstamp.svg", bitpanda: "bitpanda.svg", bitfinex: "bitfinex.svg",
    trezor: "trezor.svg", wasabi: "wasabi.png", "wasabi wallet": "wasabi.png",
    samourai: "samourai.png", "samourai wallet": "samourai.png",
    sparrow: "sparrow.png", "sparrow wallet": "sparrow.png")
  let file = providers.at(lower(name.trim()), default: none)
  if file != none {
    box(fill: if file == "bitpanda.svg" { ink } else { white }, radius: 2pt, inset: 1.5pt,
      image(file, width: 10pt, height: 10pt, fit: "contain"))
    h(3pt)
  }
}

#let jump(key, body, refs) = if key in refs {
  link(label(refs.at(key)), text(fill: blue, underline(stroke: 0.35pt + blue, offset: 1.4pt, body)))
} else { body }

// Every bundled face is in both lists so any character the engine admitted
// (it replaces the rest with U+FFFD) finds a glyph.
#let sans = ("DM Sans", "Liberation Sans", "JetBrains Mono", "Noto Sans JP")
#let mono = ("JetBrains Mono", "Liberation Sans", "DM Sans", "Noto Sans JP")

#let tone-fill(tone) = if tone == "accent" { accent } else if tone == "muted" { muted } else { ink }

// Amount columns use DM Sans's tabular figures so they line up. Its `tnum`
// also widens the separators, so only digit runs take it; prose and single
// figures stay proportional. Only identifiers (codes, ids, hashes) use the
// mono face.
#let cell-text(value, mono-face: false, tabular: false, size: 8pt, weight: "regular", fill: ink) = {
  if mono-face {
    // Identifiers (hashes, ids) may break anywhere rather than overflow.
    text(font: mono, size: size * 0.92, weight: weight, fill: fill, value.clusters().join("\u{200b}"))
  } else if tabular {
    show regex("[0-9]+"): set text(number-width: "tabular")
    text(font: sans, size: size, weight: weight, fill: fill, value)
  } else {
    text(font: sans, size: size, weight: weight, fill: fill, value)
  }
}

// Label and value pairs in two quiet columns.
// A long unbroken value (a hash, an id) may break anywhere.
#let breakable(value) = if value.len() > 40 and not value.contains(" ") {
  value.clusters().join("\u{200b}")
} else { value }

#let facts(block) = grid(
  columns: (38%, 1fr),
  column-gutter: 12pt,
  row-gutter: 5pt,
  ..block.rows.map(row => (
    text(size: 8pt, fill: muted, row.label),
    cell-text(breakable(row.value), size: 8.5pt, fill: tone-fill(row.tone)),
  )).flatten(),
)

// Headline figures: label above value, four to a row.
#let kpis(block) = grid(
  columns: (1fr,) * 4,
  column-gutter: 14pt,
  row-gutter: 12pt,
  ..block.items.map(item => stack(
    spacing: 4pt,
    text(size: 7.5pt, fill: muted, item.label),
    cell-text(item.value, size: 12pt, weight: 500, fill: tone-fill(item.tone)),
    if item.detail != "" { text(size: 7pt, fill: muted, item.detail) },
  )),
)

// A table is its header, a hairline under it and right-aligned figures.
#let report-table(block, statement: false, refs: (:), explorers: (:)) = {
  if block.title != "" { std.block(sticky: true, below: 4pt, text(size: 8pt, weight: 500, block.title)) }
  let cols = block.columns
  let aligns = cols.map(c => if c.align == "right" { right } else { left })
  let header = cols.map(c => text(size: 7pt, weight: 500, fill: muted, hyphenate: false, c.label))
  let body = block.rows.enumerate().map(((r, row)) => row.enumerate().map(((i, value)) => {
    let plain = cell-text(value, mono-face: cols.at(i).mono, tabular: cols.at(i).align == "right")
    let key = value.split(" ").first()
    if not statement { plain }
    else if ((block.id=="disclosed_txids" and row.first() in explorers)
        or (block.id=="shared_txids" and cols.at(i).key=="txid" and value in explorers)
        or (block.id=="transaction_details" and cols.at(i).key=="reference" and value in explorers)) {
      let txid = if block.id=="disclosed_txids" {row.first()} else {value}
      link(explorers.at(txid),cell-text(value,mono-face:true,fill:blue))
    } else if block.id=="bank_evidence" and i==0 {
      [#metadata(none)#label("row-bank-" + str(r))#jump(key,plain,refs)]
    } else if block.id=="purchase_checks" and i==1 {
      jump("bank-" + row.first().split(" ").first(),plain,refs)
    } else if (block.id == "transaction_details" and i == 1) or (block.id in ("root_sources","disclosed_attachments") and i == 0) {
      [#metadata(none)#label("row-" + block.id + "-" + str(r))#plain]
    } else if ((block.id in ("journey_legs","continuations","evidence_links") and i <= 1)
      or (block.id == "evidence_links" and i == 2)
      or (block.id == "flow_links" and i in (1,2))
      or (block.id in ("attribution","bank_evidence","origin_summary","purchase_checks") and i == 0)) {
      if block.id=="origin_summary" and block.columns.len()==3 {
        box(width:6pt,height:6pt,radius:1pt,fill:series-color(r))
        h(3pt)
      }
      if key in refs {
        jump(key,text(size:8pt,key),refs)
        cell-text(value.slice(key.len()))
      } else { plain }
    } else if block.id == "data_sources" and i == 0 {
      logo(value)
      plain
    } else { plain }
  })).flatten()
  let total = if block.total == none { () } else {
    // The totals label is prose even above an identifier column.
    block.total.enumerate().map(((i, value)) =>
      cell-text(value, mono-face: i > 0 and cols.at(i).mono, tabular: cols.at(i).align == "right", weight: 500))
  }
  // A row never splits across pages.
  set table.cell(breakable: false)
  // Headers and text wrap only at spaces and figures never wrap, so every
  // column is at least as wide as its longest word and its widest figure.
  // The weights share out the page; a column wider than its content gives
  // its spare room first, and only then do text columns wrap.
  let inset = 4pt
  layout(size => {
  let pad = 2 * inset + 0.5pt
  let longest(items) = (..items, 0pt).fold(0pt, calc.max)
  let fits = cols.enumerate().map(((i, c)) => {
    let label = c.label.split(" ").map(w => measure(text(size: 7pt, weight: 500, w)).width)
    let cells = block.rows.map(row => row.at(i))
    if block.total != none { cells.push(block.total.at(i)) }
    let whole = cells.map(v => measure(cell-text(v, tabular: c.align == "right", mono-face: c.mono)).width)
    let words = if c.align == "right" { whole } else if c.mono { () } else {
      cells.map(v => v.split(" ").map(w => measure(cell-text(w)).width)).flatten()
    }
    (need: longest((..label, ..words)) + pad, natural: longest((..label, ..whole)) + pad,
      cell-need: longest(words) + pad, cell-natural: longest(whole) + pad)
  })
  // Headers whose words do not fit the page side by side would push the
  // last columns past its edge, where a reader never sees them. Such a
  // table hyphenates its headers instead, and only its cells set the floor.
  let crowded = fits.map(f => f.need).sum() > size.width
  let header = if crowded {
    cols.map(c => text(size: 7pt, weight: 500, fill: muted, hyphenate: true, c.label))
  } else { header }
  let need = if crowded { fits.map(f => f.cell-need) } else { fits.map(f => f.need) }
  let natural = if crowded {
    fits.map(f => calc.max(f.cell-need, f.cell-natural))
  } else { fits.map(f => calc.max(f.need, f.natural)) }
  let weight-sum = cols.map(c => c.width).sum()
  let widths = cols.zip(need).map(((c, n)) => calc.max(size.width * c.width / weight-sum, n))
  let give(widths, floor) = {
    let extra = widths.sum() - size.width
    let spare = widths.zip(floor).map(((w, f)) => calc.max(0pt, w - f))
    let total = spare.sum()
    if extra <= 0pt or total <= 0pt { widths } else {
      let take = calc.min(extra, total)
      widths.zip(spare).map(((w, sp)) => w - take * (sp / total))
    }
  }
  let widths = give(give(widths, natural), need)
  table(
    columns: widths,
    fill: (x,y) => if y == 0 { tint } else if block.total != none and y == block.rows.len()+1 { rgb(palette.total) },
    align: (x, y) => aligns.at(x) + top,
    stroke: (x, y) => (
      bottom: if y == 0 { 0.5pt + ink } else { 0.25pt + hairline },
      top: if block.total != none and y == block.rows.len() + 1 { 0.4pt + hairline } else { none },
    ),
    inset: (x: 4pt, y: if statement and block.id in ("origin_summary","journey_legs","reconciliation") { 5.2pt } else { 3.2pt }),
    table.header(..header),
    ..body,
    ..total,
  )
  })
  if block.note != "" { v(3pt); text(size: 7pt, fill: muted, block.note) }
}

#let note(block) = {
  let marker = if block.tone == "accent" { text(fill: accent, weight: 500, "! ") } else { [] }
  par(text(size: 7.5pt, fill: if block.tone == "accent" { ink } else { muted }, marker + block.text))
}

// The legend swatches charts and flow diagrams share.
#let swatch(item) = {
  let paint = if item.mark.starts-with("box") {journey-color(item.tone)} else if item.tone=="accent" {blue} else if item.tone=="ink" {teal} else {muted}
  if item.mark == "filled" {
    box(width: 7pt, height: 6pt, fill: paint)
  } else if item.mark == "hollow" {
    box(width: 7pt, height: 6pt, stroke: 0.5pt + paint)
  } else if item.mark == "box" {
    box(width: 9pt, height: 6pt, stroke: 0.5pt + paint, radius: 1pt)
  } else if item.mark == "box-strong" {
    box(width: 9pt, height: 6pt, stroke: 1.1pt + paint, radius: 1pt)
  } else if item.mark == "box-dashed" {
    box(width: 9pt, height: 6pt, stroke: (paint: paint, thickness: 0.6pt, dash: (2pt, 1.5pt)), radius: 1pt)
  } else {
    let weight = if item.mark == "line" { 1.4pt } else if item.mark == "thin" { 0.6pt } else { 0.8pt }
    box(width: 14pt, height: 6pt, align(horizon, line(length: 14pt, stroke: (paint: paint, thickness: weight,
      dash: if item.mark == "dashed" { (2pt, 1.5pt) } else { none }))))
  }
}

#let legend(items) = {
  if items.len() > 0 {
    v(2pt)
    items.map(item => box[#swatch(item) #h(3pt) #text(size: 6.8pt, fill: muted, item.label)]).join(h(12pt))
  }
}

// Charts arrive in unit coordinates (0..1, y up) and are scaled here.
#let chart(block, statement: false, strip: false) = {
  if not strip {
    text(size: 8pt, weight: 500, block.title)
    v(4pt)
  }
  let height = block.height * 1pt
  layout(size => {
    let left-gutter = if strip { 0pt } else { 46pt }
    let right-gutter = if strip { 0pt } else if block.y2_labels.len() > 0 { 40pt } else { 6pt }
    let w = size.width - left-gutter - right-gutter
    let px(x) = left-gutter + w * x
    let py(y) = height * (1 - y)
    box(width: 100%, height: height + (if statement { 0pt } else { 14pt }), {
      for tick in block.y_labels {
        place(top + left, line(start: (left-gutter, py(tick.pos)), end: (left-gutter + w, py(tick.pos)),
          stroke: 0.3pt + hairline))
        place(top + left, dx: 0pt, dy: py(tick.pos) - 4pt,
          box(width: left-gutter - 6pt, align(right, cell-text(tick.text, size: 6.2pt, fill: muted))))
      }
      for tick in block.y2_labels {
        place(top + left, dx: left-gutter + w + 6pt, dy: py(tick.pos) - 4pt,
          cell-text(tick.text, size: 6.2pt, fill: muted))
      }
      for tick in block.x_labels {
        place(top + left, dx: px(tick.pos) - 20pt, dy: height + 4pt,
          box(width: 40pt, align(center, cell-text(tick.text, size: 6pt, fill: muted))))
      }
      for s in block.series {
        let paint = if s.tone == "accent" { blue } else if s.tone == "muted" { muted } else { teal }
        if s.kind == "line" {
          let stroke = (paint: paint, thickness: s.weight * 1pt,
            dash: if s.dashed { (2pt, 1.5pt) } else { none })
          let pts = s.points.map(p => (px(p.at(0)), py(p.at(1))))
          if pts.len() > 1 {
            place(top + left, curve(stroke: stroke, curve.move(pts.first()), ..pts.slice(1).map(p => curve.line(p))))
          }
        } else {
          for (i,b) in s.bars.enumerate() {
            let paint = if statement { series-color(i) } else { paint }
            let top-y = calc.max(b.at(2), b.at(3))
            let bottom-y = calc.min(b.at(2), b.at(3))
            place(top + left, dx: px(b.at(0)), dy: py(top-y),
              rect(width: w * (b.at(1) - b.at(0)), height: height * (top-y - bottom-y),
                fill: if s.hollow { none } else { paint },
                stroke: if s.hollow { 0.5pt + paint } else { none }))
          }
        }
      }
    })
  })
  legend(block.legend)
  if not statement { v(6pt) }
}

// The same scale applies to every ribbon. Overlay a dashed centreline
// for declared gaps, even if the band is less than a printer dot wide.
#let sankey(b, refs) = layout(size => {
  let step = (size.width - 68pt) / (b.columns - 1)
  let px(x) = 34pt + x * step
  let pitch = 106pt
  let py(y) = 33pt + y * pitch
  let band = 0.42 * pitch
  box(width: 100%, height: b.rows * pitch - 5pt, {
    for l in b.bands {
      let a = px(l.x)
      let z = a + step
      let m = a + step / 2
      let y = py(l.start)
      let v = py(l.end)
      let r = l.width * band / 2
      let paint = journey-color(l.style)
      place(top + left, curve(fill: paint.lighten(65%), stroke: none,
        curve.move((a,y - r)), curve.cubic((m,y - r),(m,v - r),(z,v - r)),
        curve.line((z,v+r)), curve.cubic((m,v+r),(m,y+r),(a,y+r)), curve.close(mode:"straight")))
      if l.style in ("gap","confirmed") {
        place(top + left, curve(stroke: (paint: amber, thickness: 1.2pt,
          dash: if l.style=="gap" { (4pt,2pt) } else { (1pt,2pt) }),
          curve.move((a,y)),curve.cubic((m,y),(m,v),(z,v))))
      }
    }
    for nd in b.nodes {
      let x = px(nd.x)
      let y = py(nd.y)
      let hgt = calc.max(1pt,nd.height * band)
      let paint = journey-color(nd.style)
      place(top+left,dx:x - 2.5pt,dy:y - hgt/2,
        rect(width:5pt,height:hgt,radius:1pt,fill:paint))
      place(top+left,dx:x - 32pt,dy:y + band/2 + 4pt,
        std.block(width:64pt,inset:1pt,align(center,{
          set par(leading: 2pt)
          if nd.style!="source" {logo(nd.name)}
          text(size:7.8pt,weight:500,fill:ink,hyphenate:false,nd.name.split(" ").map(w=>if w.clusters().len()>10 {w.clusters().join("\u{200b}")} else {w}).join(" "))
          linebreak()
          jump(nd.reference,text(size:6.5pt,fill:paint,nd.reference),refs)
        })))
    }
  })
  align(center, {
    for (i,key) in b.legend.enumerate() {
      if i > 0 { h(12pt) }
      box({
        let paint = journey-color(key.style)
        if key.style in ("gap","confirmed") {
          box(width:16pt, height:5pt, place(left+horizon, line(length:16pt,
            stroke:(paint:paint, thickness:1.2pt, dash:if key.style=="gap" {(4pt,2pt)} else {(1pt,2pt)}))))
        } else {
          box(width:12pt, height:5pt, fill:paint, radius:1pt)
        }
        h(3pt)
        text(size:8pt, fill:ink, key.label)
      })
    }
  })
})

// The complete transaction view preserves direction, line weight and
// dashes so it can also be followed on a monochrome printout.
#let flow(block, refs: (:)) = layout(size => {
  let cols = block.columns
  let n = calc.max(1, cols.len())
  // Boxes stay narrow; spare width goes to the gaps the arrows cross.
  let clearance = if block.links.any(l => l.label != "") { 40pt } else { 22pt }
  let w = calc.min((size.width - clearance * (n - 1)) / n, 175pt)
  let gap = if n > 1 { (size.width - w * n) / (n - 1) } else { 0pt }
  let node-content(nd) = {
    set par(leading: 0.4em, spacing: 0.4em)
    jump(nd.label.split(" ").first(),text(size: 7.5pt, weight: 500, hyphenate: false, nd.label.split(" ").map(word => if word.clusters().len() > 12 { word.clusters().join("\u{200b}") } else { word }).join(" ")),refs)
    if nd.detail != "" { linebreak(); text(size: 6.8pt, fill: muted, nd.detail) }
    if nd.amount != "" { linebreak(); cell-text(nd.amount, size: 7.5pt, weight: 500, tabular: true) }
  }
  let node-h = calc.max(42pt, ..cols.map(c => c.nodes.map(nd =>
    measure(std.block(width: w, inset: 5pt, node-content(nd))).height + 1pt)).flatten())
  let row-gap = 8pt
  let rows = calc.max(1, ..cols.map(c => c.nodes.len()))
  let body-h = rows * node-h + (rows - 1) * row-gap
  let head = 16pt
  let pos = (:)
  for (ci, c) in cols.enumerate() {
    let count = c.nodes.len()
    let group-h = count * node-h + calc.max(0, count - 1) * row-gap
    let y0 = head + (body-h - group-h) / 2
    for (ri, nd) in c.nodes.enumerate() {
      pos.insert(nd.id, (x: ci * (w + gap), y: y0 + ri * (node-h + row-gap)))
    }
  }
  box(width: 100%, height: head + body-h + 2pt, {
    for (ci, c) in cols.enumerate() {
      place(top + left, dx: ci * (w + gap),
        box(width: w, align(center, text(size: 6pt, weight: 500, fill: muted, upper(c.title)))))
    }
    for l in block.links {
      if l.from in pos and l.to in pos {
        let a = pos.at(l.from)
        let b = pos.at(l.to)
        if a.x != b.x {
          let (sx, ex, barb) = if a.x > b.x { (a.x, b.x + w, 4pt) } else { (a.x + w, b.x, -4pt) }
          let sy = a.y + node-h / 2
          let ey = b.y + node-h / 2
          let paint = if l.style == "plain" { muted } else { journey-color(l.style) }
          let weight = l.weight * 1pt
          place(top + left, line(start: (sx, sy), end: (ex, ey),
            stroke: (paint: paint, thickness: weight, dash: if l.style in ("privacy", "gap") { (2pt, 1.5pt) } else { none })))
          place(top + left, line(start: (ex, ey), end: (ex + barb, ey - 2.5pt), stroke: (paint: paint, thickness: weight)))
          place(top + left, line(start: (ex, ey), end: (ex + barb, ey + 2.5pt), stroke: (paint: paint, thickness: weight)))
          if l.label != "" {
            place(top + left, dx: (sx + ex) / 2 - 16pt, dy: (sy + ey) / 2 - 5pt,
              box(width: 32pt, align(center, box(fill: white, inset: 1pt,
                cell-text(l.label, size: 5.6pt, fill: muted)))))
          }
        }
      }
    }
    for c in cols {
      for nd in c.nodes {
        let p = pos.at(nd.id)
        let paint = journey-color(nd.style)
        let stroke = if nd.style == "target" { 1.1pt + paint }
          else if nd.style in ("source", "shared") { 0.8pt + paint }
          else if nd.style in ("attested", "privacy", "omitted") { (paint: muted, thickness: 0.6pt, dash: (2pt, 1.5pt)) }
          else { 0.5pt + muted }
        place(top + left, dx: p.x, dy: p.y,
          std.block(width: w, height: node-h, fill: if nd.style=="hop" { white } else { paint.lighten(94%) }, stroke: stroke, radius: 3pt,
            inset: 5pt, align(horizon, node-content(nd))))
      }
    }
  })
  legend(block.legend)
})

#let amount-strip(b) = {
  let amount = b.items.first()
  let unit = amount.detail.split(" · ").first()
  block(width:100%,fill:tint,inset:12pt,radius:5pt,
    grid(columns:if b.items.len()==2 {(1.6fr,1fr)} else {(1.6fr,1fr,1fr)},column-gutter:12pt,
      ..b.items.enumerate().map(((i,item)) => stack(spacing:5pt,
        text(size:8pt,fill:muted,item.label),
        grid(columns:(auto,1fr),column-gutter:if i==0 {4pt} else {0pt},
          if i==0 and unit in ("BTC","sats") {image("bitcoin.svg",height:14pt)},
          cell-text(item.value,tabular:true,size:if item.value.len()>14 {10pt} else if i==0 { 18pt } else { 15pt },weight:500,fill:ink)),
        text(size:8pt,fill:ink,item.detail),
      ))))
}

// A compact statement has its own reading order and more room for figures.
// The saved model supplies every amount and decides what can be disclosed.
#let statement-amount(items) = {
  let amount = items.first()
  let extra = items.slice(1)
  let size = if amount.value.len() > 19 { 11pt } else if amount.value.len() > 12 { 15pt } else { 21pt }
  let btc = amount.detail in ("BTC","sats")
  block(width:100%,fill:tint,inset:(x:15pt,y:17pt),radius:2pt,
    grid(columns:(1.85fr,..extra.map(_ => 1fr)),column-gutter:12pt,row-gutter:9pt,align:horizon,
      ..items.map(item => text(size:9pt,fill:muted,item.label)),
      grid(columns:(auto,1fr),column-gutter:if btc {6pt} else {0pt},align:horizon,
        if btc { image("bitcoin.svg",height:17pt) },
        [#text(font:mono,size:size,fill:ink,amount.value)#h(5pt)#text(size:12pt,weight:500,fill:ink,amount.detail)]),
      ..extra.map(item => cell-text((item.value + " " + item.detail).trim(),
        size:if item.value.len()>13 {9pt} else {12pt},weight:500,fill:ink))))
}

#let statement-rows(b, unit) = {
  let entries = if b.t=="facts" {
    b.rows.map(r => (name:r.label,value:r.value,paint:if r.tone=="accent" {amber} else {ink}))
  } else {
    b.rows.map(r => (name:r.first(),value:r.at(1) + " " + r.at(2,default:unit),paint:ink))
  }
  let total = if b.t=="table" { b.total } else { none }
  if total != none {
    entries.push((name:total.first(),value:total.at(1) + " " + unit,paint:ink))
  }
  set table.cell(breakable:false)
  table(columns:(1fr,auto),align:(left,right),inset:(x,y) => (left:if x==1 {12pt} else {0pt},right:0pt,
      y:if total!=none and y==entries.len()-1 {10pt} else {8pt}),
    stroke: (x,y) => (top: if total!=none and y==entries.len()-1 {0.6pt+muted}),
    ..entries.enumerate().map(((i,row)) => {
      let sum = total!=none and i==entries.len()-1
      let size = if sum {12pt} else {11pt}
      (text(size:size,weight:if sum {600} else {400},fill:row.paint,row.name),
       cell-text(row.value,tabular:true,size:size,weight:if sum {600} else {500},fill:row.paint))
    }).flatten())
  if b.t=="table" and b.note!="" { v(4pt); text(size:9pt,fill:muted,b.note) }
}

#let statement-reference(b, explorers) = {
  let id = b.rows.first().first()
  let url = explorers.at(id,default:none)
  // This field is exactly 64 hex digits and has its own full-width row.
  // Preserve the literal ID when copied, including in offline reports.
  let code = text(font:mono,size:9pt,fill:if url==none {ink} else {blue},id)
  grid(columns:(auto,1fr),column-gutter:10pt,align:horizon,
    text(size:9pt,fill:muted,b.columns.first().label),
    if url==none {code} else {link(url,code)})
  if url!=none {
    v(4pt)
    text(size:9pt,fill:muted,link(url,text(fill:blue,url.split("/").at(2) + " ↗")) + "  " + b.note)
  }
}

#let compact-section(s, anchor, unit, explorers, index) = {
  if s.id=="scope" {
    return block(above:27pt,width:100%,inset:(left:26pt),breakable:false,{
      text(size:10pt,weight:600,fill:ink,s.title)
      v(5pt)
      text(size:9.5pt,fill:muted,s.blocks.first().text)
    })
  }
  let top-section = s.id=="overview"
  block(above:if top-section {12pt} else {26pt},below:if top-section {18pt} else {10pt},sticky:true,{
    show heading: it => if top-section {
      text(size:12pt,fill:muted,it.body)
    } else {
      grid(columns:(26pt,1fr),align:horizon,
        box(width:18pt,height:15pt,fill:orange,align(center+horizon,
          text(font:mono,size:9pt,fill:ink,numbering("01",index)))),
        text(size:14pt,weight:600,fill:ink,it.body))
    }
    [#heading(level:1,bookmarked:true,s.title)#label(anchor)]
  })
  for b in s.blocks {
    block(above:10pt,below:10pt,inset:(left:if top-section {0pt} else {26pt}),width:100%,breakable:b.t=="table",{
      if b.t=="kpis" { statement-amount(b.items) }
      else if b.t=="table" and b.id=="disclosed_txids" {
        statement-reference(b,explorers)
      } else if b.t in ("facts","table") { statement-rows(b,unit) }
      else if b.t=="note" and b.tone=="accent" {
        std.block(width:100%,inset:10pt,stroke:(left:2pt+amber),fill:rgb(palette.warning),
          text(size:10pt,fill:amber,b.text))
      } else if b.t=="note" { text(size:9.5pt,fill:muted,b.text) }
    })
  }
}

#let shortcuts(nav) = {
  if nav.len()>0 {
    v(6pt)
    grid(columns:(1fr,1fr,1fr),column-gutter:12pt,row-gutter:5pt,
      ..nav.map(item=>link(label(item.anchor),
        text(size:8pt,weight:500,fill:blue,item.title + " →"))))
  }
}

#let section(s, anchor, statement: false, refs: (:), nav: (), explorers: (:)) = {
  block(above: 16pt, below: 8pt, sticky: true, {
    let paint = if s.id in ("gaps","issues") {amber} else {orange}
    show heading: it => {
      grid(columns:(3pt,1fr),column-gutter:7pt,
        rect(width:3pt,height:11pt,fill:paint),
        text(size:if statement and s.id=="overview" {16pt} else if statement {13pt} else {12pt},
          fill:ink,weight:500,it.body))
    }
    [#heading(level:1,bookmarked:true,s.title)#label(anchor)]
    if s.lead != "" { v(4pt); text(size: if statement {8.5pt} else {7.5pt}, fill: muted, s.lead) }
  })
  for b in s.blocks {
    block(above: 7pt, below: 7pt, breakable: b.t == "table",
      sticky: statement and s.id == "flow" and b == s.blocks.first(), {
      if b.t == "facts" and statement and s.id=="coverage" {
        grid(columns:(1fr,auto),row-gutter:6pt,column-gutter:10pt,
          ..b.rows.map(row => (
            text(size:9pt,fill:ink,row.label),
            align(right,text(size:9pt,fill:if row.tone=="accent" {amber} else {ink},weight:500,row.value))
          )).flatten())
      }
      else if b.t == "facts" and statement and s.id=="journey" {
        std.block(width:100%,fill:tint,inset:10pt,radius:4pt,
          grid(columns:(auto,1fr),row-gutter:8pt,column-gutter:8pt,
            ..b.rows.enumerate().map(((i,row))=>(
              circle(radius:7pt,fill:ink,text(size:7pt,fill:white,str(i+1))),
              stack(spacing:4pt,text(size:9pt,weight:500,fill:ink,row.label),
                text(size:8pt,row.value))
            )).flatten()))
      }
      else if b.t == "facts" { facts(b) }
      else if b.t == "kpis" {
        if statement { amount-strip(b) } else {
          std.block(width:100%,fill:tint,inset:9pt,radius:4pt,kpis(b))
        }
      }
      else if b.t == "table" { report-table(b,statement:statement,refs:refs,explorers:explorers) }
      else if b.t == "chart" { chart(b, statement: statement, strip:s.id=="origin_summary") }
      else if b.t == "sankey" { sankey(b,refs) }
      else if b.t == "flow" { flow(b,refs:refs) }
      else if b.t == "note" and statement and b.tone=="accent" {
        std.block(width:100%,fill:rgb(palette.warning),stroke:(left:2pt+amber),inset:8pt,
          text(size:9pt,fill:amber,b.text))
      }
      else if b.t == "note" and statement and s.id=="overview" {
        text(size:10pt,fill:ink,b.text)
      }
      else if b.t == "note" { note(b) }
    })
  }
  if statement and s.id=="coverage" and nav.len()>0 {
    v(8pt)
    line(length:100%,stroke:0.5pt+hairline)
    v(5pt)
    shortcuts(nav)
  }
}

#let report(data) = {
  let m = data.meta
  let statement = "source_funds" in m.keywords
  let compact = m.at("compact_statement",default:false)
  let notice = m.at("notice", default: none)
  let watermark = m.at("watermark", default: none)
  set document(title: m.title, author: "Kassiber", keywords: m.keywords,
    date: datetime(year: m.date.at(0), month: m.date.at(1), day: m.date.at(2),
      hour: m.date.at(3), minute: m.date.at(4), second: m.date.at(5)))
  set text(font: sans, size: 8.5pt, fill: ink, lang: m.lang)
  set par(leading: 0.55em, spacing: 0.9em)
  set page(
    paper: "a4",
    margin: (x: 18mm, top: 22mm, bottom: 20mm),
    background: if watermark != none {
      place(center + horizon, rotate(-35deg, text(
        font: sans,
        size: 68pt,
        weight: 500,
        tracking: 8pt,
        fill: rgb("#1f2328").transparentize(91%),
        watermark,
      )))
    },
    header: context {
      if counter(page).get().first() > 1 {
        set text(size: 7pt, fill: muted)
        grid(columns: (1fr, 1fr),column-gutter:12pt,
          link(<report-start>, text(fill:blue,"↑  " + m.running_title)),
          align(right,if compact {breakable(m.period)} else {breakable(m.book) + "  ·  " + breakable(m.period)}))
      }
    },
    footer: context {
      set text(size: if compact {8pt} else {7pt}, fill: muted)
      // A preview country's notice stands above the footer on every page.
      if notice != none {
        text(fill: ink, weight: 500, notice)
        v(5pt)
      }
      grid(columns: (1fr, auto, auto), column-gutter:12pt,
        m.footer,
        if counter(page).get().first() == counter(page).final().first() {
          link("https://github.com/bitcoinaustria/kassiber", text(fill:ink,"Kassiber · GitHub ↗"))
        },
        m.page_format.replace("{page}", str(counter(page).get().first()))
          .replace("{total}", str(counter(page).final().first())))
    },
  )
  let refs = (:)
  let explorers = (:)
  let nav = ()
  let anchor(i) = "section-" + str(i)
  for (i,s) in data.sections.enumerate() {
    if not statement or s.id in ("journey","origins","evidence_grades","shared_transactions","flow","disclosure") {
      if s.title!="" {nav.push((anchor:anchor(i),title:s.title))}
    }
  }
  if statement {
    for s in data.sections {
      for b in s.blocks {
        if b.t=="table" and b.id=="disclosed_txids" {
          for row in b.rows {
            if row.last().starts-with("https://") or row.last().starts-with("http://") {
              explorers.insert(row.first(),row.last())
            }
          }
        }
        if b.t=="table" and b.id=="bank_evidence" {
          for (r,row) in b.rows.enumerate() {
            let key="bank-"+row.first()
            if key not in refs {refs.insert(key,"row-bank-" + str(r))}
          }
        }
        if b.t=="table" and b.id in ("transaction_details","root_sources","disclosed_attachments") {
          for (r,row) in b.rows.enumerate() {
            let key=row.at(if b.id=="transaction_details" {1} else {0}).split(" ").first()
            if key!="" and key not in refs {
              refs.insert(key,"row-" + b.id + "-" + str(r))
            }
          }
        }
      }
    }
  }
  [#metadata(none)<report-start>]
  if compact {
    grid(columns:(1fr,auto),align:horizon,
      image("kassiber.svg",width:96pt,alt:"Kassiber"),
      image("dawn.svg",width:168pt))
    v(10pt)
    text(size:23pt,weight:500,fill:ink,m.title)
  } else {
    grid(columns:(auto,1fr),column-gutter:16pt,
      image("kassiber.svg",width:82pt,alt:"Kassiber"),
      align(right,text(size:15pt,fill:ink,weight:500,m.title)))
    v(14pt)
    grid(columns:(1fr,auto),column-gutter:10pt,
      text(size:8pt,fill:muted,breakable(m.book) + "  ·  " + breakable(m.period)),
      text(size:8pt,fill:ink,m.kicker.replace(regex("^Kassiber( · )?"),"")))
  }
  if notice != none {
    v(6pt)
    block(width: 100%, inset: (x: 8pt, y: 6pt), stroke: 0.6pt + ink,
      text(size: 8.5pt, weight: 500, notice))
  }
  if not statement and nav.len()>1 { shortcuts(nav.slice(0,calc.min(9,nav.len()))) }
  let unit = if compact { data.sections.first().blocks.first().items.first().detail }
  for (i,s) in data.sections.enumerate() {
    let body=if compact { compact-section(s,anchor(i),unit,explorers,i) }
      else { section(s,anchor(i),statement:statement,refs:refs,nav:nav,explorers:explorers) }
    if s.at("landscape", default: false) {
      page(flipped: true, margin: (x: 14mm, top: 20mm, bottom: 18mm),body)
    } else {
      if s.at("page_break", default: false) { pagebreak(weak: true) }
      body
    }
  }
}
