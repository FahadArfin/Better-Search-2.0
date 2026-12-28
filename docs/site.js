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

selector('metric', metric => {
  const resident = metric === 'working'
  const values = resident ? [41.5, 838.5, 4.5] : [15.8, 872.7, 4.0]
  document.querySelectorAll('.track b').forEach((bar, i) => {
    bar.style.width = values[i] / 9 + '%'
    bar.parentElement.previousElementSibling.querySelector('strong').textContent = values[i].toFixed(1) + ' MiB'
  })
  document.querySelector('#note').textContent = resident
    ? 'Median resident memory, including shared pages. Scale 0–900 MiB.'
    : 'Median private committed memory, including pages that may be on disk. Scale 0–900 MiB.'
})
