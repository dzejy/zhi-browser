import { forwardRef, useEffect, useImperativeHandle, useRef } from 'react'

export interface SnowCanvasHandle {
  triggerSnowBurst: () => void
}

interface SnowCanvasProps {
  snowAccumMode: string
  isFocusMode: boolean
}

interface Flake {
  x: number
  y: number
  r: number
  speed: number
  wind: number
  swing: number
  phase: number
  opacity: number
}

// Keep a shallow profile attached to each surface, not a growing list of particles in
// screen coordinates. Only a landing, a click or a melt step changes its outline.
class SnowBank {
  left = 0
  top = 0
  width = 0
  private depths = new Float32Array(0)
  private outline: Path2D | null | undefined
  private phase = Math.random() * Math.PI * 2

  place(left: number, top: number, width: number): void {
    this.left = left
    this.top = top
    this.width = width
    const count = Math.max(4, Math.round(width / 3))
    const old = this.depths
    if (Math.abs(count - old.length) > old.length * 0.1) {
      this.depths = new Float32Array(count)
      if (old.length)
        for (let i = 1; i < count - 1; i++)
          this.depths[i] = old[Math.round((i * (old.length - 1)) / (count - 1))]
      this.outline = undefined
    }
  }

  deposit(x: number, radius: number, limit: number): void {
    const depths = this.depths
    const center = ((x - this.left) / this.width) * (depths.length - 1)
    const spread = 1.5 + radius * 0.55
    for (
      let i = Math.max(1, Math.ceil(center - spread));
      i <= center + spread && i < depths.length - 1;
      i++
    ) {
      const distance = (i - center) / spread
      const cap =
        limit *
        (0.68 +
          0.17 * Math.sin(i * 0.071 + this.phase) +
          0.1 * Math.sin(i * 0.26 - this.phase) +
          0.05 * Math.cos(i * 0.61))
      depths[i] = Math.min(cap, depths[i] + radius * (1 - distance * distance) ** 2)
    }
    this.outline = undefined
  }

  melt(amount: number, x = 0, radius = Infinity): void {
    const step = this.width / (this.depths.length - 1)
    for (let i = 1; i < this.depths.length - 1; i++) {
      if (this.depths[i] && Math.abs(this.left + i * step - x) <= radius) {
        this.depths[i] = Math.max(0, this.depths[i] - amount)
        this.outline = undefined
      }
    }
  }

  draw(ctx: CanvasRenderingContext2D): void {
    const d = this.depths
    if (this.outline === undefined) {
      const path = new Path2D()
      let empty = true
      for (let i = 1; i < d.length - 1; i++) {
        if (!d[i]) continue
        empty = false
        if (!d[i - 1]) path.moveTo(i - 1, 0)
        path.quadraticCurveTo(i, -d[i], i + 0.5, -(d[i] + d[i + 1]) * 0.5)
        if (!d[i + 1]) {
          path.lineTo(i + 1, 0)
          path.closePath()
        }
      }
      this.outline = empty ? null : path
    }
    if (!this.outline) return
    ctx.save()
    ctx.translate(this.left, this.top)
    ctx.scale(this.width / (d.length - 1), 1)
    ctx.fill(this.outline)
    ctx.restore()
  }
}

export const SnowCanvas = forwardRef<SnowCanvasHandle, SnowCanvasProps>(function SnowCanvas(
  { snowAccumMode, isFocusMode },
  ref
) {
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const layoutDirty = useRef(true)
  const clearSnow = useRef(false)

  useImperativeHandle(ref, () => ({
    triggerSnowBurst: () => {
      clearSnow.current = true
    }
  }))

  // React can insert/remove the grid or hide the clock without resizing the canvas.
  useEffect(() => {
    layoutDirty.current = true
  })

  useEffect(() => {
    const canvas = canvasRef.current
    const stage = canvas?.parentElement
    if (!canvas || !stage) return
    const ctx = canvas.getContext('2d')
    if (!ctx) return

    const persistent = snowAccumMode === 'extreme'
    const flakes: Flake[] = []
    const trail: { x: number; y: number; r: number; vx: number; vy: number; life: number }[] = []
    let banks = new WeakMap<Element, SnowBank>()
    const visible: SnowBank[] = []
    let rect: DOMRect
    let frame = 0
    let previous = 0
    let lastMelt = 0
    let burstUntil = 0

    const flake = (initial: boolean): Flake => ({
      x: Math.random() * rect.width,
      y: initial ? Math.random() * rect.height : -5,
      r: Math.random() * 2.5 + 0.8,
      speed: Math.random() * 1.2 + 0.4,
      wind: Math.random() * 0.6 - 0.3,
      swing: Math.random() * 0.02 + 0.005,
      phase: Math.random() * Math.PI * 2,
      opacity: Math.random() * 0.6 + 0.3
    })

    const place = (target: Element, left: number, top: number, width: number): void => {
      if (top <= 0 || top > rect.height || width <= 0) return
      const bank = banks.get(target) ?? new SnowBank()
      banks.set(target, bank)
      bank.place(left, top, width)
      visible.push(bank)
    }

    const measure = (): void => {
      layoutDirty.current = false
      const old = rect
      rect = canvas.getBoundingClientRect()
      const { width, height } = rect
      visible.length = 0
      if (!width || !height) return
      if (old?.width !== width || old.height !== height) {
        // Bound the backing store on 4K displays. DOM and pointer coordinates remain in CSS pixels.
        const scale = Math.min(1, Math.sqrt(3200000 / (width * height)))
        canvas.width = Math.round(width * scale)
        canvas.height = Math.round(height * scale)
        ctx.setTransform(canvas.width / width, 0, 0, canvas.height / height, 0, 0)
        const count = Math.min(180, Math.max(42, Math.round(Math.sqrt(width * height) / 10)))
        flakes.length = 0
        for (let i = 0; i < count; i++) flakes.push(flake(true))
      }
      if (snowAccumMode === 'off') return
      const selector = isFocusMode ? '.search-bar-wrapper' : '.search-bar-wrapper, .nav-card'
      for (const target of stage.querySelectorAll<HTMLElement>(selector)) {
        const box = target.getBoundingClientRect()
        if (!box.width || !box.height) continue
        // Leave the rounded corners clear, including when the search bar is scaled.
        const radius = parseFloat(getComputedStyle(target).borderTopLeftRadius) || 0
        const inset = Math.min(box.height / 2, radius * (box.width / target.offsetWidth))
        place(target, box.left - rect.left + inset, box.top - rect.top, box.width - inset * 2)
      }
      place(canvas, 0, height, width)
    }

    const invalidate = (): void => {
      layoutDirty.current = true
    }
    const observer = new ResizeObserver(invalidate)
    observer.observe(canvas)
    stage.querySelectorAll('.search-section, .nav-area').forEach((el) => observer.observe(el))
    const scroller = stage.querySelector('.main-container')
    scroller?.addEventListener('scroll', invalidate)
    stage.addEventListener('transitionend', invalidate)
    stage.addEventListener('animationend', invalidate)

    const move = (e: MouseEvent): void => {
      if (!rect || trail.length >= 96) return
      for (let i = 0; i < 2; i++)
        trail.push({
          x: e.clientX - rect.left + (Math.random() - 0.5) * 12,
          y: e.clientY - rect.top + (Math.random() - 0.5) * 12,
          r: Math.random() * 2.5 + 1,
          vx: (Math.random() - 0.5) * 1.5,
          vy: (Math.random() - 0.5) * 1.5,
          life: 1
        })
    }
    const click = (e: MouseEvent): void => {
      if (
        !rect ||
        !e.detail ||
        (e.target instanceof Element && e.target.closest('button, input, select, a, .nt-overlay'))
      )
        return
      const x = e.clientX - rect.left
      const y = e.clientY - rect.top
      const icon = document.createElement('div')
      icon.className = 'click-snowflake'
      icon.style.left = (x / rect.width) * 100 + '%'
      icon.style.top = (y / rect.height) * 100 + '%'
      stage.appendChild(icon)
      icon.addEventListener('animationend', () => icon.remove(), { once: true })

      for (const bank of visible) {
        const span = 60 ** 2 - (bank.top - y) ** 2
        if (span > 0) bank.melt(Infinity, x, Math.sqrt(span))
      }
    }
    stage.addEventListener('mousemove', move)
    stage.addEventListener('click', click)

    const snow = ctx.createLinearGradient(0, -4, 0, 0)
    snow.addColorStop(0, 'rgba(255,255,255,0.94)')
    snow.addColorStop(1, 'rgba(222,239,255,0.68)')
    const dot = (x: number, y: number, r: number, opacity: number): void => {
      ctx.globalAlpha = opacity
      ctx.beginPath()
      ctx.arc(x, y, r, 0, Math.PI * 2)
      ctx.fill()
    }
    const draw = (now: number): void => {
      frame = requestAnimationFrame(draw)
      if (!layoutDirty.current && now - previous < 1000 / 30 - 1) return
      const dt = Math.min(3, (now - previous) * 0.06)
      previous = now
      if (clearSnow.current) {
        clearSnow.current = false
        // Also clear banks on cards scrolled out of view.
        banks = new WeakMap()
        invalidate()
        burstUntil = now + 750
      }
      if (layoutDirty.current) measure()
      const { width, height } = rect
      if (!width || !height) return
      ctx.clearRect(0, 0, width, height)
      const gust = Math.max(0, (burstUntil - now) / 750)
      ctx.fillStyle = '#fff'
      for (let i = 0; i < flakes.length; i++) {
        const f = flakes[i]
        const from = f.y
        f.phase += f.swing * dt
        f.x += (Math.sin(f.phase) * 0.8 + f.wind) * dt * (1 + 4 * gust)
        f.y += f.speed * dt * (1 + 5 * gust)
        // Let some flakes pass the upper surfaces to reach the lower row.
        let landed = false
        if (!gust) {
          for (const bank of visible) {
            if (
              from >= bank.top ||
              f.y < bank.top ||
              f.x < bank.left ||
              f.x > bank.left + bank.width
            )
              continue
            const floor = bank.top === height
            if (!floor && Math.random() > (persistent ? 0.48 : 0.32)) continue
            bank.deposit(f.x, f.r, persistent ? (floor ? 10 : 7) : 4)
            landed = true
            break
          }
        }
        if (landed || f.x < -10 || f.x > width + 10 || f.y > height + 5) flakes[i] = flake(false)
        else dot(f.x, f.y, f.r, f.opacity)
      }
      for (let i = trail.length - 1; i >= 0; i--) {
        const t = trail[i]
        t.x += t.vx * dt
        t.y += t.vy * dt
        t.vy += 0.04 * dt
        t.life -= 0.023 * dt
        if (t.life <= 0) trail.splice(i, 1)
        else dot(t.x, t.y, t.r, t.life * 0.8)
      }

      ctx.globalAlpha = 1
      ctx.fillStyle = snow
      if (!persistent && now - lastMelt >= 500) {
        lastMelt = now
        for (const bank of visible) bank.melt(0.07)
      }
      for (const bank of visible) bank.draw(ctx)
    }

    const visibility = (): void => {
      cancelAnimationFrame(frame)
      if (!document.hidden) {
        invalidate()
        frame = requestAnimationFrame(draw)
      }
    }
    document.addEventListener('visibilitychange', visibility)
    // Let the usable page paint before allocating the full-window canvas.
    frame = requestAnimationFrame(visibility)
    return () => {
      cancelAnimationFrame(frame)
      document.removeEventListener('visibilitychange', visibility)
      observer.disconnect()
      scroller?.removeEventListener('scroll', invalidate)
      stage.removeEventListener('transitionend', invalidate)
      stage.removeEventListener('animationend', invalidate)
      stage.removeEventListener('mousemove', move)
      stage.removeEventListener('click', click)
      stage.querySelectorAll('.click-snowflake').forEach((icon) => icon.remove())
    }
  }, [isFocusMode, snowAccumMode])

  return <canvas ref={canvasRef} className="snow-canvas" aria-hidden />
})
