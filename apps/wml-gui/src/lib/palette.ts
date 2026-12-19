export type UiStyleMode = 'tinted' | 'clear' | 'md3'

export interface ExtractedPalette {
  isMonochrome: boolean
  primary: string
  primaryHover: string
  primaryDeep: string
  primarySoft: string
  primaryBorder: string
  secondary: string
  secondarySoft: string
  accent: string
  accentSoft: string
  fourth: string
  fourthSoft: string
  ink: string
  mutedInk: string
  onPrimary: string
  // Bold pigmented RGB channels for Mode 1 (Tinted Liquid Glass)
  tintedCardRgb: [number, number, number]
  tintedStrongRgb: [number, number, number]
  tintedSideRgb: [number, number, number]
  tintedTitleRgb: [number, number, number]
  tintedWellRgb: [number, number, number]
  tintedBorderRgb: [number, number, number]
  tintedSwatch: string
  // Material Design 3 (Material You) tonal container colors
  mdSurface: string
  mdSurfaceContainer: string
  mdSurfaceHigh: string
  mdOutline: string
  mdPrimaryContainer: string
  mdOnPrimaryContainer: string
  mdSecondaryContainer: string
  reliefDataUrl: string
}

export const DEFAULT_IRISES_PALETTE: ExtractedPalette = {
  isMonochrome: false,
  primary: '#294FC7',
  primaryHover: '#1F40AD',
  primaryDeep: '#162D80',
  primarySoft: 'rgba(41, 79, 199, 0.18)',
  primaryBorder: 'rgba(41, 79, 199, 0.50)',
  secondary: '#268464',
  secondarySoft: 'rgba(38, 132, 100, 0.18)',
  accent: '#D89014',
  accentSoft: 'rgba(216, 144, 20, 0.22)',
  fourth: '#C85634',
  fourthSoft: 'rgba(200, 86, 52, 0.20)',
  ink: '#121C33',
  mutedInk: '#2E4347',
  onPrimary: '#FCFAF5',
  tintedCardRgb: [192, 214, 245],
  tintedStrongRgb: [226, 236, 250],
  tintedSideRgb: [186, 222, 218],
  tintedTitleRgb: [200, 218, 244],
  tintedWellRgb: [176, 206, 216],
  tintedBorderRgb: [86, 126, 224],
  tintedSwatch: '#C0D6F5',
  mdSurface: '#F6F7FB',
  mdSurfaceContainer: '#ECEFF7',
  mdSurfaceHigh: '#E2E7F3',
  mdOutline: '#C4CCE0',
  mdPrimaryContainer: '#D8E2FF',
  mdOnPrimaryContainer: '#0F2466',
  mdSecondaryContainer: '#D1EFE3',
  reliefDataUrl: '',
}

function rgbToHsl(r: number, g: number, b: number): [number, number, number] {
  const rn = r / 255
  const gn = g / 255
  const bn = b / 255
  const max = Math.max(rn, gn, bn)
  const min = Math.min(rn, gn, bn)
  const l = (max + min) / 2
  let h = 0
  let s = 0
  if (max !== min) {
    const d = max - min
    s = l > 0.5 ? d / (2 - max - min) : d / (max + min)
    switch (max) {
      case rn:
        h = (gn - bn) / d + (gn < bn ? 6 : 0)
        break
      case gn:
        h = (bn - rn) / d + 2
        break
      case bn:
        h = (rn - gn) / d + 4
        break
    }
    h *= 60
  }
  return [h, s, l]
}

function hslToRgb(h: number, s: number, l: number): [number, number, number] {
  const c = (1 - Math.abs(2 * l - 1)) * s
  const hp = (((h % 360) + 360) % 360) / 60
  const x = c * (1 - Math.abs((hp % 2) - 1))
  let r1 = 0
  let g1 = 0
  let b1 = 0
  if (hp < 1) [r1, g1, b1] = [c, x, 0]
  else if (hp < 2) [r1, g1, b1] = [x, c, 0]
  else if (hp < 3) [r1, g1, b1] = [0, c, x]
  else if (hp < 4) [r1, g1, b1] = [0, x, c]
  else if (hp < 5) [r1, g1, b1] = [x, 0, c]
  else [r1, g1, b1] = [c, 0, x]
  const m = l - c / 2
  return [
    Math.round((r1 + m) * 255),
    Math.round((g1 + m) * 255),
    Math.round((b1 + m) * 255),
  ]
}

function toHex(r: number, g: number, b: number): string {
  return (
    '#' +
    [r, g, b]
      .map((v) => Math.max(0, Math.min(255, Math.round(v))).toString(16).padStart(2, '0'))
      .join('')
  )
}

function relativeLuminance(r: number, g: number, b: number): number {
  const lin = [r, g, b].map((c) => {
    const v = c / 255
    return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4)
  })
  return 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]
}

function hueDistance(a: number, b: number): number {
  const d = Math.abs(a - b) % 360
  return d > 180 ? 360 - d : d
}

function clamp(v: number, min: number, max: number): number {
  return Math.max(min, Math.min(max, v))
}

function buildEmbossedReliefTexture(source: HTMLImageElement | HTMLVideoElement): string {
  const w = 220
  const h = 165
  const srcCanvas = document.createElement('canvas')
  srcCanvas.width = w
  srcCanvas.height = h
  const sctx = srcCanvas.getContext('2d')
  if (!sctx) return ''
  try {
    sctx.drawImage(source, 0, 0, w, h)
  } catch {
    return ''
  }
  const srcData = sctx.getImageData(0, 0, w, h).data

  const lum = new Float32Array(w * h)
  for (let i = 0; i < w * h; i++) {
    const p = i * 4
    lum[i] = 0.299 * srcData[p] + 0.587 * srcData[p + 1] + 0.114 * srcData[p + 2]
  }

  const outCanvas = document.createElement('canvas')
  outCanvas.width = w
  outCanvas.height = h
  const octx = outCanvas.getContext('2d')
  if (!octx) return ''
  const outImg = octx.createImageData(w, h)
  const out = outImg.data

  for (let y = 1; y < h - 1; y++) {
    for (let x = 1; x < w - 1; x++) {
      const tl = lum[(y - 1) * w + (x - 1)]
      const tc = lum[(y - 1) * w + x]
      const ml = lum[y * w + (x - 1)]
      const mc = lum[y * w + x]
      const mr = lum[y * w + (x + 1)]
      const bc = lum[(y + 1) * w + x]
      const br = lum[(y + 1) * w + (x + 1)]

      const emboss = -2 * tl - tc - ml + mc + mr + bc + 2 * br
      const val = clamp(Math.round(128 + (emboss - mc) * 0.78), 16, 240)
      const idx = (y * w + x) * 4
      out[idx] = val
      out[idx + 1] = val
      out[idx + 2] = val
      out[idx + 3] = 255
    }
  }
  octx.putImageData(outImg, 0, 0)
  return outCanvas.toDataURL('image/png')
}

function buildMonochromePalette(reliefDataUrl: string): ExtractedPalette {
  return {
    isMonochrome: true,
    primary: '#1E2128',
    primaryHover: '#111318',
    primaryDeep: '#07080A',
    primarySoft: 'rgba(30, 33, 40, 0.14)',
    primaryBorder: 'rgba(30, 33, 40, 0.42)',
    secondary: '#4B515C',
    secondarySoft: 'rgba(75, 81, 92, 0.15)',
    accent: '#2F343D',
    accentSoft: 'rgba(47, 52, 61, 0.16)',
    fourth: '#666D7A',
    fourthSoft: 'rgba(102, 109, 122, 0.16)',
    ink: '#111317',
    mutedInk: '#3D424C',
    onPrimary: '#FAFAFA',
    tintedCardRgb: [224, 226, 230],
    tintedStrongRgb: [242, 243, 246],
    tintedSideRgb: [212, 215, 220],
    tintedTitleRgb: [228, 230, 234],
    tintedWellRgb: [204, 207, 213],
    tintedBorderRgb: [110, 116, 126],
    tintedSwatch: '#E0E2E6',
    mdSurface: '#F7F7F8',
    mdSurfaceContainer: '#EFEFF1',
    mdSurfaceHigh: '#E4E5E9',
    mdOutline: '#C7C9D1',
    mdPrimaryContainer: '#DFDFE4',
    mdOnPrimaryContainer: '#14161B',
    mdSecondaryContainer: '#E6E7EB',
    reliefDataUrl,
  }
}

export function extractPaletteFromSource(
  source: HTMLImageElement | HTMLVideoElement,
  withRelief = true,
): ExtractedPalette {
  const size = 96
  const canvas = document.createElement('canvas')
  canvas.width = size
  canvas.height = size
  const ctx = canvas.getContext('2d')
  if (!ctx) return DEFAULT_IRISES_PALETTE

  try {
    ctx.drawImage(source, 0, 0, size, size)
  } catch {
    return DEFAULT_IRISES_PALETTE
  }
  const data = ctx.getImageData(0, 0, size, size).data
  const totalPixels = size * size
  const reliefDataUrl = withRelief ? buildEmbossedReliefTexture(source) : ''

  const buckets = Array.from({ length: 36 }, () => ({
    pixelCount: 0,
    weight: 0,
    vividWeight: 0,
    hSin: 0,
    hCos: 0,
    sSum: 0,
    lSum: 0,
  }))

  let chromaticPixels = 0

  for (let i = 0; i < data.length; i += 4) {
    const r = data[i]
    const g = data[i + 1]
    const b = data[i + 2]
    const chroma = Math.max(r, g, b) - Math.min(r, g, b)
    if (chroma < 24) continue // Ignore grayscale / JPEG compression artifacts!

    const [h, s, l] = rgbToHsl(r, g, b)
    if (s < 0.16 || l < 0.08 || l > 0.94) continue
    chromaticPixels++

    const bi = Math.min(35, Math.floor(h / 10))
    const w = Math.pow(s, 1.8) * (1 - Math.abs(l - 0.48) * 0.65)
    const rad = (h * Math.PI) / 180
    buckets[bi].pixelCount++
    buckets[bi].weight += w
    buckets[bi].vividWeight += Math.pow(s, 2.5)
    buckets[bi].hSin += Math.sin(rad) * w
    buckets[bi].hCos += Math.cos(rad) * w
    buckets[bi].sSum += s * w
    buckets[bi].lSum += l * w
  }

  // Genuine monochrome / black-and-white wallpaper detection (< 3.5% chromatic pixels)
  if (chromaticPixels / totalPixels < 0.035) {
    return buildMonochromePalette(reliefDataUrl)
  }

  const minBucketPixels = Math.max(12, Math.floor(chromaticPixels * 0.025))
  const candidates = buckets
    .filter((b) => b.pixelCount >= minBucketPixels && b.weight > 0.4)
    .map((b) => {
      let h = (Math.atan2(b.hSin, b.hCos) * 180) / Math.PI
      if (h < 0) h += 360
      return {
        h,
        s: b.sSum / b.weight,
        l: b.lSum / b.weight,
        weight: b.weight,
        vivid: b.vividWeight,
      }
    })
    .sort((a, b) => b.weight - a.weight)

  if (candidates.length === 0) {
    return buildMonochromePalette(reliefDataUrl)
  }

  const p1 = candidates[0]

  // Only pick genuine hues present in the image — NEVER invent unrelated rainbow hues!
  const findRealHue = (chosen: { h: number }[], minDist: number, preferVivid = false) => {
    const pool = preferVivid ? [...candidates].sort((a, b) => b.vivid - a.vivid) : candidates
    return pool.find((c) => chosen.every((p) => hueDistance(c.h, p.h) >= minDist))
  }

  const p2 = findRealHue([p1], 36) ?? {
    h: (p1.h + 18) % 360,
    s: clamp(p1.s * 0.85, 0.22, 0.72),
    l: clamp(p1.l - 0.06, 0.28, 0.44),
  }
  const p3 = findRealHue([p1, p2], 34, true) ?? {
    h: (p1.h + 342) % 360,
    s: clamp(p1.s * 0.92, 0.28, 0.82),
    l: clamp(p1.l + 0.04, 0.36, 0.48),
  }
  const p4 = findRealHue([p1, p2, p3], 32) ?? {
    h: p2.h,
    s: clamp(p2.s * 0.7, 0.18, 0.58),
    l: clamp(p2.l - 0.08, 0.24, 0.42),
  }

  // BOLD vivid saturation while remaining faithful to real extracted hues
  const s1 = clamp(Math.max(p1.s * 1.24, 0.58), 0.58, 0.90)
  const l1 = clamp(p1.l, 0.36, 0.48)
  const primaryRgb = hslToRgb(p1.h, s1, l1)
  const primaryHoverRgb = hslToRgb(p1.h, clamp(s1 + 0.04, 0.60, 0.92), clamp(l1 - 0.06, 0.28, 0.42))
  const primaryDeepRgb = hslToRgb(p1.h, clamp(s1 + 0.06, 0.62, 0.92), clamp(l1 - 0.16, 0.18, 0.30))

  const s2 = clamp(Math.max(p2.s * 1.2, 0.48), 0.48, 0.84)
  const secondaryRgb = hslToRgb(p2.h, s2, clamp(p2.l, 0.34, 0.45))

  const s3 = clamp(Math.max(p3.s * 1.25, 0.58), 0.58, 0.92)
  const accentRgb = hslToRgb(p3.h, s3, clamp(p3.l, 0.36, 0.48))

  const s4 = clamp(Math.max(p4.s * 1.15, 0.44), 0.44, 0.82)
  const fourthRgb = hslToRgb(p4.h, s4, clamp(p4.l, 0.34, 0.46))

  const inkRgb = hslToRgb(p1.h, 0.45, 0.12)
  const mutedInkRgb = hslToRgb(p2.h, 0.28, 0.25)
  const onPrimary = relativeLuminance(...primaryRgb) > 0.44 ? '#111827' : '#FCFAF5'

  // MUCH BOLDER Mode 1 (Tinted Liquid Glass) — unmistakably colored stained-glass panes!
  const tintedCardRgb = hslToRgb(p1.h, clamp(s1 * 0.72, 0.38, 0.68), 0.84)
  const tintedStrongRgb = hslToRgb(p1.h, clamp(s1 * 0.48, 0.26, 0.48), 0.92)
  const tintedSideRgb = hslToRgb(p2.h, clamp(s2 * 0.72, 0.36, 0.64), 0.80)
  const tintedTitleRgb = hslToRgb(p1.h, clamp(s1 * 0.66, 0.34, 0.60), 0.85)
  const tintedWellRgb = hslToRgb(p2.h, clamp(s2 * 0.62, 0.30, 0.56), 0.76)
  const tintedBorderRgb = hslToRgb(p1.h, clamp(s1 * 0.92, 0.52, 0.86), 0.58)

  // Material Design 3 (Material You) tonal elevation tokens
  const mdSurface = toHex(...hslToRgb(p1.h, 0.22, 0.97))
  const mdSurfaceContainer = toHex(...hslToRgb(p1.h, 0.28, 0.94))
  const mdSurfaceHigh = toHex(...hslToRgb(p1.h, 0.32, 0.90))
  const mdOutline = toHex(...hslToRgb(p1.h, 0.22, 0.78))
  const mdPrimaryContainer = toHex(...hslToRgb(p1.h, clamp(s1 * 0.85, 0.45, 0.82), 0.88))
  const mdOnPrimaryContainer = toHex(...hslToRgb(p1.h, clamp(s1 * 0.9, 0.55, 0.9), 0.22))
  const mdSecondaryContainer = toHex(...hslToRgb(p2.h, clamp(s2 * 0.7, 0.36, 0.7), 0.88))

  return {
    isMonochrome: false,
    primary: toHex(...primaryRgb),
    primaryHover: toHex(...primaryHoverRgb),
    primaryDeep: toHex(...primaryDeepRgb),
    primarySoft: `rgba(${primaryRgb[0]}, ${primaryRgb[1]}, ${primaryRgb[2]}, 0.20)`,
    primaryBorder: `rgba(${primaryRgb[0]}, ${primaryRgb[1]}, ${primaryRgb[2]}, 0.52)`,
    secondary: toHex(...secondaryRgb),
    secondarySoft: `rgba(${secondaryRgb[0]}, ${secondaryRgb[1]}, ${secondaryRgb[2]}, 0.22)`,
    accent: toHex(...accentRgb),
    accentSoft: `rgba(${accentRgb[0]}, ${accentRgb[1]}, ${accentRgb[2]}, 0.24)`,
    fourth: toHex(...fourthRgb),
    fourthSoft: `rgba(${fourthRgb[0]}, ${fourthRgb[1]}, ${fourthRgb[2]}, 0.22)`,
    ink: toHex(...inkRgb),
    mutedInk: toHex(...mutedInkRgb),
    onPrimary,
    tintedCardRgb,
    tintedStrongRgb,
    tintedSideRgb,
    tintedTitleRgb,
    tintedWellRgb,
    tintedBorderRgb,
    tintedSwatch: toHex(...tintedCardRgb),
    mdSurface,
    mdSurfaceContainer,
    mdSurfaceHigh,
    mdOutline,
    mdPrimaryContainer,
    mdOnPrimaryContainer,
    mdSecondaryContainer,
    reliefDataUrl,
  }
}

export async function extractPaletteFromImage(imageUrl: string): Promise<ExtractedPalette> {
  return new Promise((resolve) => {
    const img = new Image()
    img.crossOrigin = 'anonymous'
    img.onload = () => resolve(extractPaletteFromSource(img, true))
    img.onerror = () => resolve(DEFAULT_IRISES_PALETTE)
    img.src = imageUrl
  })
}

export function applyPaletteToDocument(
  palette: ExtractedPalette,
  uiStyle: UiStyleMode,
  glassOpacity: number,
  reliefStrength: number,
) {
  const el = document.documentElement
  el.dataset.uiStyle = uiStyle
  const root = el.style

  root.setProperty('--pigment-primary', palette.primary)
  root.setProperty('--pigment-primary-hover', palette.primaryHover)
  root.setProperty('--pigment-primary-deep', palette.primaryDeep)
  root.setProperty('--pigment-primary-soft', palette.primarySoft)
  root.setProperty('--pigment-primary-border', palette.primaryBorder)
  root.setProperty('--pigment-secondary', palette.secondary)
  root.setProperty('--pigment-secondary-soft', palette.secondarySoft)
  root.setProperty('--pigment-accent', palette.accent)
  root.setProperty('--pigment-accent-soft', palette.accentSoft)
  root.setProperty('--pigment-fourth', palette.fourth)
  root.setProperty('--pigment-fourth-soft', palette.fourthSoft)
  root.setProperty('--text-primary', palette.ink)
  root.setProperty('--text-secondary', palette.mutedInk)
  root.setProperty('--on-primary', palette.onPrimary)
  root.setProperty('--relief-opacity', uiStyle === 'md3' ? '0' : String(clamp(reliefStrength, 0, 0.35)))

  root.setProperty('--md-surface', palette.mdSurface)
  root.setProperty('--md-surface-container', palette.mdSurfaceContainer)
  root.setProperty('--md-surface-high', palette.mdSurfaceHigh)
  root.setProperty('--md-outline', palette.mdOutline)
  root.setProperty('--md-primary-container', palette.mdPrimaryContainer)
  root.setProperty('--md-on-primary-container', palette.mdOnPrimaryContainer)
  root.setProperty('--md-secondary-container', palette.mdSecondaryContainer)

  if (palette.reliefDataUrl) {
    root.setProperty('--bg-relief-texture', `url("${palette.reliefDataUrl}")`)
  }

  if (uiStyle === 'clear') {
    // Mode 2: Pure Water-Like Refractive macOS Liquid Glass (ONLY mode with adjustable opacity!)
    const alpha = clamp(glassOpacity, 0.04, 0.68)
    const blurPx = Math.round(8 + alpha * 18)
    const haloStrength = clamp(0.90 - alpha * 0.7, 0.25, 0.90).toFixed(2)

    root.setProperty('--glass-blur', `${blurPx}px`)
    root.setProperty('--glass-sat', '215%')
    root.setProperty('--glass-bg', `rgba(255, 255, 255, ${(alpha * 0.72).toFixed(3)})`)
    root.setProperty('--glass-bg-strong', `rgba(255, 255, 255, ${clamp(alpha + 0.34, 0.44, 0.88).toFixed(3)})`)
    root.setProperty('--glass-sidebar', `rgba(255, 255, 255, ${clamp(alpha * 0.82, 0.06, 0.72).toFixed(3)})`)
    root.setProperty('--glass-titlebar', `rgba(255, 255, 255, ${clamp(alpha * 0.95, 0.10, 0.76).toFixed(3)})`)
    root.setProperty('--glass-well', `rgba(255, 255, 255, ${clamp(alpha * 0.56, 0.04, 0.60).toFixed(3)})`)
    root.setProperty('--glass-border', 'rgba(255, 255, 255, 0.86)')
    root.setProperty('--wallpaper-veil', 'rgba(255, 255, 255, 0.01)')
    root.setProperty('--input-bg', `rgba(255, 255, 255, ${clamp(alpha + 0.50, 0.62, 0.92).toFixed(3)})`)
    root.setProperty(
      '--glass-text-halo',
      `0 1px 6px rgba(255, 255, 255, ${haloStrength}), 0 0 2px rgba(255, 255, 255, ${haloStrength})`,
    )
  } else if (uiStyle === 'tinted') {
    // Mode 1: Bold Fixed-Richness Pigmented Liquid Glass (dramatically distinct from Clear Glass, no opacity slider!)
    const [cr, cg, cb] = palette.tintedCardRgb
    const [sr, sg, sb] = palette.tintedStrongRgb
    const [lr, lg, lb] = palette.tintedSideRgb
    const [tr, tg, tb] = palette.tintedTitleRgb
    const [wr, wg, wb] = palette.tintedWellRgb
    const [br, bg, bb] = palette.tintedBorderRgb

    root.setProperty('--glass-blur', '24px')
    root.setProperty('--glass-sat', '195%')
    root.setProperty('--glass-bg', `rgba(${cr}, ${cg}, ${cb}, 0.76)`)
    root.setProperty('--glass-bg-strong', `rgba(${sr}, ${sg}, ${sb}, 0.92)`)
    root.setProperty('--glass-sidebar', `rgba(${lr}, ${lg}, ${lb}, 0.82)`)
    root.setProperty('--glass-titlebar', `rgba(${tr}, ${tg}, ${tb}, 0.84)`)
    root.setProperty('--glass-well', `rgba(${wr}, ${wg}, ${wb}, 0.68)`)
    root.setProperty('--glass-border', `rgba(${br}, ${bg}, ${bb}, 0.78)`)
    root.setProperty('--wallpaper-veil', 'rgba(248, 244, 236, 0.14)')
    root.setProperty('--input-bg', `rgba(${sr}, ${sg}, ${sb}, 0.94)`)
    root.setProperty('--glass-text-halo', '0 1px 0 rgba(255, 255, 255, 0.55)')
  } else {
    // Mode 3: Material Design 3 (Material You) — Solid tonal surfaces, zero blur, zero opacity slider
    root.setProperty('--glass-blur', '0px')
    root.setProperty('--glass-sat', '100%')
    root.setProperty('--glass-bg', palette.mdSurface)
    root.setProperty('--glass-bg-strong', palette.mdPrimaryContainer)
    root.setProperty('--glass-sidebar', palette.mdSurfaceContainer)
    root.setProperty('--glass-titlebar', palette.mdSurfaceContainer)
    root.setProperty('--glass-well', palette.mdSurfaceHigh)
    root.setProperty('--glass-border', palette.mdOutline)
    root.setProperty('--wallpaper-veil', 'rgba(246, 247, 251, 0.52)')
    root.setProperty('--input-bg', '#FFFFFF')
    root.setProperty('--glass-text-halo', 'none')
  }
}
