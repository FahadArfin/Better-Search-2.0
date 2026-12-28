// Contours echo the landscape in the sample project's PDF.
const terrain = document.querySelector('#terrain')
for (let n = 0; n < 42; n++) {
  const path = document.createElementNS(terrain.namespaceURI, 'path')
  path.setAttribute('d', `M-10 ${110+n*10} C260 ${60+n*14} 190 ${540+n*4} 710 ${575+n*6} S1190 ${130+n*17} 1510 ${90+n*9}`)
  path.setAttribute('stroke', n % 5 ? '#619cd334' : '#79cfff55')
  path.setAttribute('stroke-width', '1')
  terrain.append(path)
}

const views = {
  search: ['Atlas search results and a first-page PDF preview', 'Filter by extension, size or date. Press F3 to preview the selected file.'],
  storage: ['Disk usage chart and folder tree for a sample studio', 'Explore a sample project. In Storage, select a slice to open the folder or expand its row in the tree.'],
  system: ['Live resource graphs and a filtered list of Edge processes', 'Compare CPU, RAM, GPU and VRAM across apps. Expand a group to inspect each process.']
}

function selector(key, update) {
  const buttons = document.querySelectorAll('[data-' + key + ']')
  for (const button of buttons) {
    button.addEventListener('click', () => {
      for (const other of buttons) other.setAttribute('aria-pressed', String(other === button))
      update(button.dataset[key])
    })
  }
}

selector('view', view => {
  const image = document.querySelector('#screen')
  image.src = document.querySelector('#zoom').href = 'assets/' + view + '.png'
  image.alt = views[view][0]
  document.querySelector('figcaption').textContent = views[view][1]
})

let readings = []
function showMemory(metric) {
  const resident = metric === 'working'
  const fallback = resident ? [41.5, 838.5, 4.5] : [15.8, 872.7, 4.0]
  const ranges = document.querySelector('#ranges')
  ranges.replaceChildren()
  const values = fallback.map((value, i) => {
    const data = readings.map(row => row[2 * i + (resident ? 1 : 2)] / 1048576).sort((a, b) => a - b)
    if (!data.length) return value
    const range = document.createElement('small')
    const label = ['Better Search', 'Everything', 'Everything service'][i]
    range.textContent = `${label} · ${data[0].toFixed(2)}–${data.at(-1).toFixed(2)} MiB`
    ranges.append(range)
    return (data[29] + data[30]) / 2
  })
  document.querySelectorAll('#memory .track b').forEach((bar, i) => {
    bar.style.width = values[i] / 9 + '%'
    bar.parentElement.previousElementSibling.querySelector('strong').textContent = values[i].toFixed(1) + ' MiB'
  })
  const title = document.querySelector('#memory h2')
  title.querySelector('span').textContent = Math.round(100 * (1 - values[0] / values[1])) + '%'
  title.lastChild.textContent = resident ? ' less RAM' : ' fewer private bytes'
  document.querySelector('#scope').textContent = resident ? 'Median working set over 60 seconds.' : 'Median private committed memory over 60 seconds.'
  document.querySelector('#service').textContent = `Everything service measured separately at ${values[2].toFixed(1)} MiB.`
  document.querySelector('#note').textContent = resident
    ? 'Working set includes shared pages. Scale 0–900 MiB.'
    : 'Private bytes include committed pages that may be on disk. Scale 0–900 MiB.'
}
selector('metric', showMemory)
fetch('benchmarks/samples.csv').then(response => response.text()).then(text => {
  const rows = text.trim().split(/\r?\n/).slice(1).map(line => line.replaceAll('"', '').split(',').map(Number))
  if (rows.length === 60 && rows.every(row => row.length === 7 && row.every(Number.isFinite))) {
    readings = rows
    showMemory(document.querySelector('[data-metric][aria-pressed=true]').dataset.metric)
  }
}).catch(() => { /* The static medians remain available offline. */ })

// The sampler emits a fixed schema of comma-free ASCII tokens and integer counters.
async function loadTimings() {
  const response = await fetch('benchmarks/search.csv')
  if (!response.ok) throw new Error('Timing data unavailable')
  const samples = (await response.text()).trim().split(/\r?\n/).slice(1).map(line => {
    const [, order, query, , bs, bsRows, es, esRows] = line.split(',')
    return { order, query, bs: Number(bs) / 1e6, es: Number(es) / 1e6, bsRows, esRows }
  })
  function median(rows, key) {
    const sorted = rows.map(r => r[key]).sort((a, b) => a - b)
    const mid = Math.floor(sorted.length / 2)
    return (sorted[mid] + sorted[sorted.length - 1 - mid]) / 2
  }
  function render(order) {
    const rows = samples.filter(s => s.order === order)
    const table = document.querySelector('#times tbody')
    table.replaceChildren()
    document.querySelector('#summary').textContent =
      `Across ${rows.length} runs per app, the median was ${median(rows, 'bs').toFixed(2)} ms for Better Search and ${median(rows, 'es').toFixed(2)} ms for Everything.`
    const queries = [...new Set(rows.map(s => s.query))].sort()
    const strip = document.querySelector('#strip')
    strip.replaceChildren()
    let savings = 0
    let wins = 0
    const losses = []
    for (const query of queries) {
      const group = rows.filter(s => s.query === query)
      const bs = median(group, 'bs')
      const es = median(group, 'es')
      savings += 1 - bs / es
      if (bs < es) wins++
      if (bs > es) losses.push(query)
      const mark = document.createElement('span')
      mark.className = bs < es ? 'win' : 'loss'
      mark.title = query + ' · ' + bs.toFixed(2) + ' vs ' + es.toFixed(2) + ' ms'
      strip.append(mark)
      const row = table.insertRow()
      row.insertCell().textContent = query
      for (const value of [bs, es]) {
        const cell = row.insertCell()
        cell.textContent = value.toFixed(2)
        if (value === Math.min(bs, es)) cell.className = 'faster'
      }
      const { bsRows, esRows } = group[0]
      row.insertCell().textContent = bsRows === esRows ? bsRows : bsRows + '/' + esRows
    }
    document.querySelector('#speed h2 span').textContent = Math.round(100 * savings / queries.length) + '%'
    document.querySelector('#wins b').textContent = wins + ' of ' + queries.length
    document.querySelector('#exception').textContent = losses.length
      ? 'Everything was faster for “' + losses.join('”, “') + '”.'
      : 'Default order can return different files in each app.'
    document.querySelector('#times caption').textContent =
      (order === 'name' ? 'Name A–Z' : 'Default order') + ' · Median command time in ms · Lower is faster'
  }
  selector('order', render)
  render('name')
}

loadTimings().catch(() => {
  document.querySelector('#summary').textContent = 'Could not load timings. Download the raw CSV below.'
  document.querySelectorAll('#speed .switch, #times').forEach(el => el.remove())
})
