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
#let amber = rgb(palette.amber)
#let tint = rgb(palette.header)
#let journey-color(style) = {
  if style=="source" {ink}
  else if style=="shared" {orange}
  else if style in ("gap","confirmed","privacy","attested") {amber}
  else if style=="target" {rgb("#47474c")}
  else {rgb("#97979f")}
}
#let series-color(i) = (ink, rgb("#94949c"), orange, muted, rgb("#bfbfc5")).at(calc.rem(i,5))
#let linked(body) = text(fill:ink,underline(stroke:0.45pt+muted,offset:1.6pt,body))
#let is-hash(id) = id.match(regex("^[a-fA-F0-9]{64}$"))!=none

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
  link(label(refs.at(key)),linked(body))
} else { body }

// Every bundled face is in both lists so any character the engine admitted
// (it replaces the rest with U+FFFD) finds a glyph.
#let sans = ("DM Sans", "Liberation Sans", "JetBrains Mono", "Noto Sans JP")
#let mono = ("JetBrains Mono", "Liberation Sans", "DM Sans", "Noto Sans JP")

#let id-link(id,refs) = {
  let short = id.slice(0,8) + "…" + id.slice(-6)
  link(label(refs.at("id-"+id)),linked(text(font:mono,size:8pt,short)))
}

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
  columns: (33%, 1fr),
  column-gutter: 12pt,
  row-gutter: 5pt,
  ..block.rows.map(row => (
    text(size: 8.5pt, fill: muted, row.label),
    cell-text(breakable(row.value), size: 9pt, fill: tone-fill(row.tone)),
  )).flatten(),
)

// Only lift a unit when every figure explicitly names the same one.
#let common-unit(s) = {
  let groups = s.blocks.filter(b => b.t == "kpis")
  if groups.len() != 1 or groups.first().items.len() < 2 { return "" }
  let items = groups.first().items
  let suffix = items.first().label.match(regex("( [(][A-Z]{3}[)]|（[A-Z]{3}）)$"))
  if suffix != none and items.all(item => item.label.ends-with(suffix.text)) {
    suffix.text
  } else { "" }
}

// Keep the same tracks across rows, including a partially filled last row.
// Each group starts its labels together and shares a baseline for amounts.
#let kpis(block, suffix) = {
  let count = block.items.len()
  if count == 0 { return }
  let columns = if count in (5, 6) { 3 } else { calc.min(4, count) }
  stack(spacing: 14pt, ..block.items.chunks(columns).map(items => {
    let pad = ([],) * (columns - items.len())
    grid(
      columns: (1fr,) * columns,
      column-gutter: 14pt,
      row-gutter: 5pt,
      ..items.map(item => text(size: 7.5pt, fill: muted,
        item.label.slice(0, item.label.len() - suffix.len()))), ..pad,
      ..items.map(item => cell-text(item.value, size: 12pt, weight: 500, fill: tone-fill(item.tone))), ..pad,
      ..if items.any(item => item.detail != "") {
        items.map(item => text(size: 7pt, fill: muted, item.detail.replace(" · ", "\n")))
      } else { () },
    )
  }))
}

// A table is its header, a hairline under it and right-aligned figures.
#let report-table(block, statement: false, refs: (:)) = {
  if block.title != "" { std.block(sticky: true, below: 5pt, text(size: 9.5pt, weight: 600, block.title)) }
  let cols = block.columns
  let opening = statement and block.id=="origin_summary"
  let long-appendix = statement and block.id in ("transaction_details","flow_levels","flow_links","graph_nodes") and block.rows.len()>10
  let font-size = if opening {10.5pt} else if statement and cols.len()<=5 and block.id!="journey_legs" {9pt} else {8pt}
  let header-size = if opening {9pt} else if statement {8pt} else {7pt}
  let aligns = cols.map(c => if c.align == "right" { right } else { left })
  let header = cols.map(c => text(size: header-size, weight: 500, fill: muted, hyphenate: false, c.label))
  // On paper a full transaction ID costs four lines. Its ends identify it;
  // the workbook and CSV of the same report carry it whole.
  let block = if statement { block } else {
    block + (rows: block.rows.map(row => row.enumerate().map(((i, v)) =>
      if cols.at(i).mono and is-hash(v) { v.slice(0, 8) + "…" + v.slice(-6) } else { v })))
  }
  let body = block.rows.enumerate().map(((r, row)) => row.enumerate().map(((i, value)) => {
    let plain = cell-text(value, size:font-size, mono-face: cols.at(i).mono, tabular: cols.at(i).align == "right")
    let key = value.split(" ").first()
    if not statement { plain }
    else if ((block.id=="shared_txids" and cols.at(i).key=="txid")
        or (block.id=="transaction_details" and cols.at(i).key=="reference")) and "id-"+value in refs {
      id-link(value,refs)
    } else if block.id=="shared_txids" and cols.at(i).key=="entries" {
      value.split(", ").map(entry=>jump(entry,text(size:9pt,entry),refs)).join([, ])
    } else if block.id=="graph_nodes" and i==1 and key.starts-with("T-") and "id-"+value.split(" ").last() in refs and value.split(" ").len()==3 {
      let id = value.split(" ").last()
      jump(key,text(size:8pt,key),refs)
      h(5pt)
      id-link(id,refs)
    } else if block.id=="bank_evidence" and i==0 {
      [#metadata(none)#label("row-bank-" + str(r))#jump(key,plain,refs)]
    } else if block.id=="purchase_checks" and i==1 {
      jump("bank-" + row.first().split(" ").first(),plain,refs)
    } else if (block.id == "transaction_details" and i == 1) or (block.id in ("root_sources","disclosed_attachments") and i == 0) {
      [#metadata(none)#label("row-" + block.id + "-" + str(r))#plain]
    } else if ((block.id in ("journey_legs","route_records","evidence_links") and i <= 1)
      or (block.id == "evidence_links" and i == 2)
      or (block.id == "flow_links" and i in (1,2))
      or (block.id in ("attribution","bank_evidence","origin_summary","purchase_checks") and i == 0)) {
      if block.id=="origin_summary" and block.columns.len()==3 {
        box(width:6pt,height:6pt,radius:1pt,fill:series-color(r))
        h(3pt)
      }
      if key in refs {
        jump(key,text(size:font-size,key),refs)
        cell-text(value.slice(key.len()),size:font-size)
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
  // The weights share out the page. A column wider than its content gives its
  // spare room to one that would wrap; only then does long prose wrap.
  let inset = 4pt
  layout(size => {
  let pad = 2 * inset + 0.5pt
  let longest(items) = (..items, 0pt).fold(0pt, calc.max)
  let fits = cols.enumerate().map(((i, c)) => {
    let label = c.label.split(" ").map(w => measure(text(size: header-size, weight: 500, w)).width)
    let cells = block.rows.map(row => row.at(i))
    if block.total != none { cells.push(block.total.at(i)) }
    let whole = cells.map(v => measure(cell-text(v, size:font-size, tabular: c.align == "right", mono-face: c.mono)).width)
    let words = if c.align == "right" { whole } else if c.mono { () } else {
      cells.map(v => v.split(" ").map(w => measure(cell-text(w,size:font-size)).width)).flatten()
    }
    (need: longest((..label, ..words)) + pad, natural: longest((..label, ..whole)) + pad,
      cell-need: longest(words) + pad, cell-natural: longest(whole) + pad)
  })
  // Headers whose words do not fit the page side by side would push the
  // last columns past its edge, where a reader never sees them. Such a
  // table hyphenates its headers instead, and only its cells set the floor.
  let crowded = fits.map(f => f.need).sum() > size.width
  let header = if crowded {
    cols.map(c => text(size: header-size, weight: 500, fill: muted, hyphenate: true, c.label))
  } else { header }
  // Leave a hyphenated header room for a syllable or two where that fits.
  let syllables = fits.map(f => calc.max(f.cell-need, calc.min(f.need, 42pt)))
  let need = if not crowded { fits.map(f => f.need) }
    else if syllables.sum() <= size.width { syllables }
    else { fits.map(f => f.cell-need) }
  let natural = if crowded {
    fits.zip(need).map(((f, n)) => calc.max(n, f.cell-natural))
  } else { fits.map(f => calc.max(f.need, f.natural)) }
  let weight-sum = cols.map(c => c.width).sum()
  let want = natural.zip(need).map(((w, n)) => calc.max(calc.min(w, size.width * 0.34), n))
  let widths = cols.zip(want).map(((c, n)) => calc.max(size.width * c.width / weight-sum, n))
  let give(widths, floor) = {
    let extra = widths.sum() - size.width
    let spare = widths.zip(floor).map(((w, f)) => calc.max(0pt, w - f))
    let total = spare.sum()
    if extra <= 0pt or total <= 0pt { widths } else {
      let take = calc.min(extra, total)
      widths.zip(spare).map(((w, sp)) => w - take * (sp / total))
    }
  }
  let widths = give(widths, want)
  // Too wide even so: the longest text wraps first, so names, dates and
  // short references keep to one line.
  let widths = if widths.sum() <= size.width { widths } else {
    let capped(level) = widths.zip(need).map(((w, n)) => calc.max(n, calc.min(w, level)))
    let (low, high) = (0pt, size.width)
    for _ in range(24) {
      let middle = (low + high) / 2
      if capped(middle).sum() > size.width { high = middle } else { low = middle }
    }
    capped(low)
  }
  table(
    columns: widths,
    fill: (x,y) => if y == 0 { if not opening {tint} } else if block.total != none and y == block.rows.len()+1 { rgb(palette.total) },
    align: (x, y) => aligns.at(x) + top,
    stroke: (x, y) => (
      bottom: if y == 0 { 0.5pt + muted } else if not opening { 0.25pt + hairline },
      top: if block.total != none and y == block.rows.len() + 1 { 0.4pt + hairline } else { none },
    ),
    inset: (x, _) => (left: if not opening {4pt} else if x > 0 {8pt} else {0pt}, right: if opening {0pt} else {4pt}, rest: if opening {6pt} else if statement and block.id=="journey_legs" {5pt} else if long-appendix {3.8pt} else {4.2pt}),
    table.header(..header),
    ..body,
    ..total,
  )
  })
  if block.note != "" { std.block(above: 4pt, below: 0pt, text(size: if statement {8.5pt} else {7pt}, fill: muted, block.note)) }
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
#let sankey(b, refs, compact: false) = layout(size => {
  let schematic = compact and b.at("schematic", default:false)
  let pad = if compact {55pt} else {34pt}
  let step = (size.width - 2 * pad) / (b.columns - 1)
  let px(x) = pad + x * step
  let pitch = if compact {94pt} else if b.columns==2 and b.rows==1 {76pt} else {106pt}
  let py(y) = (if b.columns==2 and b.rows==1 {12pt} else {33pt}) + y * pitch
  let band = if b.columns==2 and b.rows==1 {12pt} else {0.42 * pitch}
  let single = b.columns==2 and b.rows==1
  box(width: 100%, height: if compact and single {52pt} else {b.rows * pitch + (if compact {10pt} else {-5pt})}, {
    for l in b.bands {
      let a = px(l.x)
      let z = a + step
      let m = a + step / 2
      let y = py(l.start)
      let v = py(l.end)
      let r = l.width * band / 2
      let paint = journey-color(l.style)
      if schematic {
        place(top + left, curve(stroke:(paint:paint,thickness:1.6pt),
          curve.move((a,y)),curve.cubic((m,y),(m,v),(z,v))))
        continue
      }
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
      if schematic {
        place(top+left,dx:x - 4pt,dy:y - 4pt,circle(radius:4pt,fill:paint))
      } else {
        place(top+left,dx:x - 2.5pt,dy:y - hgt/2,
          rect(width:5pt,height:hgt,radius:1pt,fill:paint))
      }
      if compact {
        let gap = if nd.x == 1 or b.rows == 1 {7pt} else {14pt}
        place(top+left,dx:x - pad,dy:y + (if schematic {13pt} else {band/2 + gap}),
          std.block(width:2*pad,align(center,{
            set par(leading:5pt)
            text(size:10pt,weight:600,fill:ink,hyphenate:false,nd.name)
            if nd.reference!="" { linebreak(); text(size:9pt,fill:ink,nd.reference) }
          })))
      } else {
        place(top+left,dx:x - 32pt,dy:y + band/2 + 4pt,
          std.block(width:64pt,inset:1pt,align(center,{
            set par(leading: 2pt)
            if nd.style!="source" {logo(nd.name)}
            text(size:7.8pt,weight:500,fill:ink,hyphenate:false,nd.name.split(" ").map(w=>if w.clusters().len()>10 {w.clusters().join("\u{200b}")} else {w}).join(" "))
            linebreak()
            jump(nd.reference,text(size:7.5pt,fill:ink,nd.reference),refs)
          })))
      }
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

// Both layouts use the same headline amount, valuation and date.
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
        [#text(size:size,weight:500,fill:ink,amount.value)#h(5pt)#text(size:12pt,weight:500,fill:ink,amount.detail)]),
      ..extra.map(item => cell-text((item.value + " " + item.detail).trim(),
        size:if item.value.len()>13 {9pt} else {12pt},weight:500,fill:ink))))
}

#let statement-rows(b, unit, rich: false, references: false) = {
  let entries = if b.t=="facts" {
    b.rows.map(r => (name:r.label,value:r.value,paint:if r.tone=="accent" {amber} else {ink}))
  } else {
    b.rows.map(r => (name:r.first(),value:r.at(1) + " " + r.at(2,default:unit),paint:ink))
  }
  let separate-sum = b.t=="facts" and b.rows.len()==1 and b.rows.first().tone=="total"
  let total = if b.t=="table" { b.total } else { none }
  if total != none {
    entries.push((name:total.first(),value:total.at(1) + " " + unit,paint:ink))
  }
  set table.cell(breakable:false)
  table(columns:if references {(auto,1fr)} else {(1fr,auto)},align:(left,right),inset:(x,y) => (left:if x==1 {12pt} else {0pt},right:0pt,
      y:if total!=none and y==entries.len()-1 {10pt} else if rich {5pt} else {8pt}),
    stroke: (x,y) => (top: if (total!=none or separate-sum) and y==entries.len()-1 {0.6pt+muted}),
    ..entries.enumerate().map(((i,row)) => {
      let sum = (total!=none or separate-sum) and i==entries.len()-1
      let size = if sum {12pt} else {11pt}
      let value = cell-text(row.value,tabular:true,size:size,weight:if sum {600} else {500},fill:row.paint)
      // Keep a confirmation's full ID copyable on one line at the same text height.
      (text(size:size,weight:if sum {600} else {400},fill:row.paint,row.name),
       if references and is-hash(row.value) {
         layout(area => scale(x:calc.min(100%,area.width / measure(value).width * 100%),reflow:true,value))
       } else { value })
    }).flatten())
  if b.t=="table" and b.note!="" { v(4pt); text(size:9pt,fill:muted,b.note) }
}

#let statement-reference(b, explorers, stacked: false) = {
  let id = b.rows.first().first()
  let url = explorers.at(id,default:none)
  // This field is exactly 64 hex digits and has its own full-width row.
  // Preserve the literal ID when copied, including in offline reports.
  let code = text(font:mono,size:9pt,fill:ink,id)
  grid(columns:if stacked {(1fr,)} else {(auto,1fr)},column-gutter:10pt,row-gutter:6pt,align:horizon,
    text(size:if stacked {10pt} else {9pt},weight:if stacked {500} else {400},fill:muted,b.columns.first().label),
    if url==none {code} else {link(url,linked(code))})
  if url!=none {
    v(4pt)
    text(size:9pt,fill:muted,link(url,linked(url.split("/").at(2) + " ↗")) + "  " + b.note)
  }
}

#let section-number(i) = if i < 10 { "0" + str(i) } else { str(i) }

#let report-heading(s,anchor,index,rich,gap,statement:true) = {
  let top-section = statement and s.id=="overview"
  block(above:if top-section {12pt} else if rich {17pt} else {26pt},below:if top-section {18pt} else {gap},sticky:true,{
    show heading: it => if top-section {
      text(size:12pt,fill:muted,it.body)
    } else {
      grid(columns:(26pt,1fr),align:horizon,
        box(width:18pt,height:15pt,fill:orange,align(center+horizon,
          text(number-width:"tabular",weight:600,size:9pt,fill:ink,section-number(index)))),
        text(size:14pt,weight:600,fill:ink,it.body))
    }
    [#heading(level:1,bookmarked:true,s.title)#label(anchor)]
    if s.lead != "" { v(6pt); text(size:9pt,fill:muted,s.lead) }
  })
}

#let compact-section(s, anchor, unit, explorers, index, rich) = {
  let gap = if s.id=="payment_path" and not s.at("page_break", default:false) {9pt}
    else if s.id in ("payment_path","path_references") {16pt} else if rich {5pt} else {10pt}
  if s.id=="scope" {
    return block(above:if rich {16pt} else {27pt},width:100%,inset:(left:26pt),breakable:false,{
      text(size:10pt,weight:600,fill:ink,s.title)
      v(5pt)
      text(size:9.5pt,fill:muted,s.blocks.first().text)
    })
  }
  let top-section = s.id=="overview"
  report-heading(s,anchor,index,rich,gap)
  for b in s.blocks {
    block(above:gap,below:gap,inset:(left:if top-section {0pt} else {26pt}),width:100%,breakable:b.t=="table" and b.id!="disclosed_txids",{
      if b.t=="kpis" { statement-amount(b.items) }
      else if b.t=="sankey" { sankey(b,(:),compact:true) }
      else if b.t=="table" and b.id=="disclosed_txids" {
        statement-reference(b,explorers,stacked:s.id=="path_references")
      } else if s.id=="payment_path" and b.t=="facts" {
        let step = b.rows.first()
        grid(columns:(130pt,1fr),column-gutter:14pt,
          text(size:10.5pt,weight:600,fill:ink,step.label),
          text(size:10.5pt,fill:ink,step.value))
        v(6pt)
      } else if b.t in ("facts","table") { statement-rows(b,unit,rich:rich,references:s.id=="reference") }
      else if b.t=="note" and b.tone=="accent" {
        std.block(width:100%,inset:10pt,stroke:(left:2pt+amber),fill:rgb(palette.warning),
          text(size:10pt,fill:amber,b.text))
      } else if b.t=="note" { text(size:9.5pt,fill:muted,b.text) }
    })
  }
}

// Resolve page numbers after layout, including rotated appendices. The title
// and page number belong to the same link even when the title wraps.
#let index-entry(item) = link(label(item.anchor),
  block(width:100%,inset:(y:5pt),
    grid(columns:(auto,1fr,auto),column-gutter:8pt,align:horizon,
      text(size:8pt,number-width:"tabular",fill:muted,section-number(item.index)),
      text(size:9pt,weight:500,fill:ink,item.title),
      text(size:9pt,number-width:"tabular",fill:muted,
        context str(counter(page).at(label(item.anchor)).first())))))

#let section-index(nav) = block(width:100%,above:14pt,breakable:false,
  grid(columns:(1fr,1fr),column-gutter:24pt,align:horizon,
    ..nav.map(item => grid.cell(stroke:(bottom:0.4pt+hairline),index-entry(item)))))

// The complete ID stays on one copyable line. A single ID can describe
// multiple wallet entries, or a shared round with no separate wallet row.
#let transaction-register(b, refs, explorers) = {
  block(sticky:true,below:5pt,text(size:10pt,weight:600,b.title))
  set table.cell(breakable:false)
  table(columns:(1fr,auto),inset:(x:4pt,y:5pt),
    stroke:(_,y)=>(bottom:if y==0 {0.5pt+muted} else {0.25pt+hairline}),
    table.header(text(size:8pt,fill:muted,b.columns.at(2).label),text(size:8pt,fill:muted,b.columns.first().label)),
    ..b.rows.enumerate().map(((i,row))=>{
      let id=row.first()
      let url=explorers.at(id,default:none)
      let entries=if row.at(2)=="" {text(size:8pt,fill:muted,"–")} else {row.at(2).split(", ").map(key=>jump(key,text(size:8pt,key),refs)).join([, ])}
      let code=if is-hash(id) {text(font:mono,size:8.5pt,id)} else {
        block(width:330pt,cell-text(id,mono-face:true))
      }
      (entries, [#metadata(none)#label("txid-"+str(i))#code#if url!=none {
        linebreak()
        link(url,linked(text(size:8pt,breakable(url.split("/").at(2))+" ↗")))
      }])
    }).flatten())
}

#let section(s, anchor, statement: false, refs: (:), nav: (), explorers: (:), index: 0, unit: "") = {
  let cover = statement and s.id in ("origin_summary","reconciliation","coverage")
  let suffix = if statement {""} else {common-unit(s)}
  let heading-data = s
  heading-data.title += suffix
  report-heading(heading-data,anchor,index,not cover,8pt,statement:statement)
  for b in s.blocks {
    let checklist = statement and b.t=="table" and b.id=="evidence_checklist" and b.rows.len()<=6 and b.rows.all(row=>row.last().len()<=300)
    // A titled table starts something new; a note belongs to what it follows.
    let titled = b.t in ("table", "chart") and b.title != "" and b != s.blocks.first()
    block(above: if titled { 15pt } else { 7pt }, below: 7pt, breakable: b.t == "table" and not checklist,
      width:if statement {100%} else {auto}, inset:(left:if cover {26pt} else {0pt}),
      sticky: statement and (s.id == "coverage" or (b.t=="note" and b != s.blocks.last())), {
      if cover and (b.t=="facts" or (b.t=="table" and b.id=="reconciliation")) {
        statement-rows(b,unit,rich:true)
      }
      else if b.t == "facts" and statement and s.id=="journey" {
        std.block(width:100%,fill:tint,inset:10pt,radius:2pt,
          grid(columns:(auto,1fr),row-gutter:8pt,column-gutter:14pt,
            ..b.rows.map(row=>(
              text(size:9pt,weight:600,fill:ink,row.label),
              cell-text(row.value,tabular:true,size:9pt)
            )).flatten()))
      }
      else if b.t=="facts" and statement {
        grid(columns:(33%,1fr),column-gutter:12pt,row-gutter:7pt,
          ..b.rows.map(row => (
            text(size:9pt,fill:muted,row.label),
            if row.value.match(regex("^[a-fA-F0-9]{64}$"))!=none {
              cell-text(row.value,mono-face:true,size:8pt)
            } else {cell-text(breakable(row.value),size:9.5pt,fill:tone-fill(row.tone))}
          )).flatten())
      }
      else if b.t == "facts" { facts(b) }
      else if b.t == "kpis" {
        if statement { statement-amount(b.items) } else {
          std.block(width:100%,fill:tint,inset:12pt,radius:2pt,kpis(b,suffix))
        }
      }
      else if statement and b.t=="table" and b.id=="disclosed_txids" { transaction-register(b,refs,explorers) }
      else if b.t == "table" { report-table(b,statement:statement,refs:refs) }
      else if b.t == "chart" { chart(b, statement: statement, strip:s.id=="origin_summary") }
      else if b.t == "sankey" { sankey(b,refs) }
      else if b.t == "note" and statement and b.tone=="accent" {
        std.block(width:100%,fill:rgb(palette.warning),stroke:(left:2pt+amber),inset:8pt,
          text(size:9pt,fill:amber,b.text))
      }
      else if b.t == "note" and statement and s.id=="overview" {
        text(size:10pt,fill:ink,b.text)
      }
      else if b.t == "note" and statement { text(size:9pt,fill:muted,b.text) }
      else if b.t == "note" { note(b) }
    })
  }
  if statement and s.id=="coverage" and nav.len()>0 { section-index(nav) }
}

#let report(data) = {
  let m = data.meta
  let statement = "source_funds" in m.keywords or "transaction_confirmation" in m.keywords
  let compact = m.at("compact_statement",default:false)
  let disclaimer = m.at("disclaimer", default: none)
  let watermark = m.at("watermark", default: none)
  // The PDF engine identifies the software in Creator. The project is not the author.
  set document(title: m.title, keywords: m.keywords,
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
        set text(size: 8pt, fill: muted)
        grid(columns: if statement { (2fr, 3fr) } else { (1fr, 1fr) }, column-gutter: 12pt,
          link(<report-start>, linked(m.running_title)),
          align(right,if compact {breakable(m.period)} else {breakable(m.book) + "  ·  " + breakable(m.period)}))
      }
    },
    footer: context {
      set text(size: if statement {8pt} else {7pt}, fill: muted)
      if disclaimer != none and counter(page).get().first() == 1 {
        text(disclaimer)
        v(5pt)
      }
      grid(columns: (1fr, auto, auto), column-gutter:12pt,
        m.footer,
        if counter(page).get().first() == counter(page).final().first() {
          link("https://github.com/bitcoinaustria/kassiber", linked(if statement {m.software_credit} else {"Kassiber · GitHub ↗"}))
          if "kassiber_commit" in m {
            "  ·  "
            text(font: mono, m.kassiber_commit)
          }
        },
        m.page_format.replace("{page}", str(counter(page).get().first()))
          .replace("{total}", str(counter(page).final().first())))
    },
  )
  let refs = (:)
  let explorers = (:)
  let route-ids = (:)
  let nav = ()
  let anchor(i) = "section-" + str(i)
  // The declaration starts with an unnumbered overview.
  let number(i) = if statement {i} else {i+1}
  for (i,s) in data.sections.enumerate() {
    if not statement or s.id in ("journey","origins","evidence_grades","shared_transactions","route_records","disclosure","transaction_details") {
      if s.title!="" {nav.push((anchor:anchor(i),title:s.title,index:number(i)))}
    }
  }
  if statement {
    for s in data.sections {
      for b in s.blocks {
        if b.t=="table" and b.id=="disclosed_txids" {
          for (r,row) in b.rows.enumerate() {
            let url = row.at(1,default:"")
            if url.starts-with("https://") or url.starts-with("http://") {
              explorers.insert(row.first(),url)
            }
            if not compact and is-hash(row.first()) {
              let anchor = "txid-"+str(r)
              refs.insert("id-"+row.first(),anchor)
              for entry in row.at(2).split(", ") {
                if entry.starts-with("T-") {route-ids.insert(entry,anchor)}
              }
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
  // Jump from the route straight to a disclosed hash. The register
  // links back to each individual wallet entry in the appendix.
  let route-refs = refs + route-ids
  [#metadata(none)<report-start>]
  grid(columns:(1fr,auto),align:horizon,
    image("kassiber.svg",width:96pt,alt:"Kassiber"),
    image("dawn.svg",width:168pt))
  v(10pt)
  text(size:21pt,weight:500,fill:ink,m.title)
  if not statement {
    v(4pt)
    grid(columns:(1fr,auto),column-gutter:10pt,
      text(size:10pt,fill:muted,breakable(m.book) + "  ·  " + breakable(m.period)),
      text(size:10pt,fill:muted,m.kicker.replace(regex("^Kassiber( · )?"),"")))
  }
  if m.at("index", default: false) and nav.len()>1 { section-index(nav) }
  let unit = if statement { data.sections.first().blocks.first().items.first().detail } else {""}
  let rich = compact and data.sections.any(s =>
    (s.id=="statement" and s.blocks.len()>4) or
    (s.id=="payment_path" and not s.at("page_break", default:false)))
  // Consecutive wide tables share a page unless the report requests a break.
  let wide(body) = page(flipped:true,margin:(x:if statement {16mm} else {14mm},top:20mm,bottom:18mm),body)
  let appendix = []
  let compact-index = 0
  for (i,s) in data.sections.enumerate() {
    // Keep link anchors stable. The scope note has no section number.
    let index = if compact {compact-index} else {number(i)}
    let body=if compact { compact-section(s,anchor(i),unit,explorers,index,rich) }
      else { section(s,anchor(i),statement:statement,refs:if s.id in ("journey","route_records","shared_transactions") {route-refs} else {refs},nav:nav,explorers:explorers,index:index,unit:unit) }
    if compact and s.id!="scope" { compact-index += 1 }
    if s.at("landscape", default:false) {
      if not statement and appendix != [] and s.at("page_break", default:false) {
        appendix += pagebreak(weak:true)
      }
      appendix += body
    } else {
      if appendix != [] {
        wide(appendix)
        appendix = []
      }
      if compact and s.id=="payment_path" and not s.at("page_break", default:false) {
        // Keep the interpretation of band widths on the same sheet as the diagram.
        block(width:100%,above:18pt,breakable:false,body)
        continue
      }
      if compact and s.id=="payment_path" {
        block(above:18pt,inset:(left:26pt),stroke:(bottom:0.4pt+hairline),
          index-entry((anchor:anchor(i),title:s.title,index:index)))
      }
      if s.at("page_break", default: false) { pagebreak(weak: true) }
      body
    }
  }
  if appendix != [] { wide(appendix) }
}
