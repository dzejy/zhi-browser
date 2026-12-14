'use strict'
const $ = (selector) => document.querySelector(selector)
const all = (selector) => [...document.querySelectorAll(selector)]
const screenImage = $('#screen')
const dialog = $('dialog')
const imagePaths = new URL('./', screenImage.src)
const styles = {
  lumen: ['炫 · 彩色工作区与六块磨砂导航', '炫风格，雪山背景上的独立磨砂卡片和彩色工作区'],
  elegant: ['雅 · 细线分区与编号导航', '雅风格，雪山背景上的编号导航和分段工作区']
}

function switchGroup(selector, change) {
  const buttons = all(selector)
  buttons.forEach((button, index) => {
    button.addEventListener('click', () => {
      buttons.forEach((item) => item.setAttribute('aria-pressed', String(item === button)))
      change(button)
    })
    button.addEventListener('keydown', (event) => {
      const direction = { ArrowLeft: -1, ArrowRight: 1, ArrowUp: -1, ArrowDown: 1 }[event.key]
      if (!direction) return
      event.preventDefault()
      const next = buttons[(index + direction + buttons.length) % buttons.length]
      next.focus()
      next.click()
    })
  })
}

switchGroup('[data-theme]', ({dataset}) => {
  const theme = dataset.theme
  screenImage.src = new URL(theme + '.webp', imagePaths).href
  $('#enlarge').href = screenImage.src
  $('.caption').textContent = styles[theme][0]
  screenImage.alt = styles[theme][1]
})

$('#enlarge').addEventListener('click', (event) => {
  if (!dialog.showModal || event.ctrlKey || event.metaKey || event.shiftKey) return
  event.preventDefault()
  $('#full').src = screenImage.src
  $('#full').alt = screenImage.alt
  dialog.showModal()
})
dialog.addEventListener('click', (event) => {
  if (event.target === dialog) dialog.close()
})

switchGroup('[data-view]', (button) => {
  $('#stage-name').textContent = button.firstElementChild.textContent
  all('[data-scene]').forEach((scene) => {
    scene.hidden = scene.dataset.scene !== button.dataset.view
  })
})

let reset
$('#copy-btn').addEventListener('click', async () => {
  const hash = $('#hash')
  const label = $('#copy-btn span')
  clearTimeout(reset)
  try {
    await navigator.clipboard.writeText(hash.textContent.trim())
    label.textContent = '已复制'
  } catch {
    const selection = window.getSelection()
    const range = document.createRange()
    range.selectNodeContents(hash)
    selection.removeAllRanges()
    selection.addRange(range)
    label.textContent = '已选中，请复制'
  }
  reset = setTimeout(() => { label.textContent = '复制' }, 2600)
})

const menu = $('.menu')
function setMenu(visible) {
  menu.setAttribute('aria-expanded', String(visible))
  menu.setAttribute('aria-label', visible ? '收起主菜单' : '打开主菜单')
}
menu.addEventListener('click', () => setMenu(menu.getAttribute('aria-expanded') !== 'true'))
document.addEventListener('click', (event) => {
  if (!menu.contains(event.target)) setMenu(false)
})
document.addEventListener('focusin', (event) => {
  if (!menu.contains(event.target) && !$('#main-nav').contains(event.target)) setMenu(false)
})
document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape' && menu.getAttribute('aria-expanded') === 'true') {
    setMenu(false)
    menu.focus()
  }
})
