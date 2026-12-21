<script setup lang="ts">
import { onMounted, ref, watch } from 'vue'

const props = withDefaults(
  defineProps<{
    src?: string | null
    size?: number
    mode?: 'head' | 'sheet'
    rounded?: string
  }>(),
  {
    src: null,
    size: 48,
    mode: 'head',
    rounded: 'rounded-xl',
  },
)

const canvasRef = ref<HTMLCanvasElement | null>(null)
let renderSeq = 0

function drawPlaceholder(ctx: CanvasRenderingContext2D, w: number, h: number) {
  ctx.fillStyle = '#1d2c5e'
  ctx.fillRect(0, 0, w, h)
  const s = w / 8
  ctx.fillStyle = '#334fa6'
  ctx.fillRect(s, s, s * 6, s * 6)
  ctx.fillStyle = '#e5ae3c'
  ctx.fillRect(s * 2, s * 3, s, s)
  ctx.fillRect(s * 5, s * 3, s, s)
  ctx.fillStyle = '#97c3b0'
  ctx.fillRect(s * 3, s * 5, s * 2, s)
}

function render() {
  const canvas = canvasRef.value
  if (!canvas) return
  const ctx = canvas.getContext('2d')
  if (!ctx) return

  const seq = ++renderSeq
  const w = props.size
  const h = props.size
  canvas.width = w
  canvas.height = h
  ctx.imageSmoothingEnabled = false
  ctx.clearRect(0, 0, w, h)

  if (!props.src) {
    drawPlaceholder(ctx, w, h)
    return
  }

  const img = new Image()
  img.onload = () => {
    if (seq !== renderSeq) return
    ctx.imageSmoothingEnabled = false
    ctx.clearRect(0, 0, w, h)
    if (props.mode === 'sheet') {
      const aspect = img.height / Math.max(1, img.width)
      const drawH = Math.round(w * aspect)
      const offsetY = Math.floor((h - drawH) / 2)
      ctx.drawImage(img, 0, 0, img.width, img.height, 0, offsetY, w, drawH)
    } else {
      ctx.drawImage(img, 8, 8, 8, 8, 0, 0, w, h)
      if (img.width >= 64 && img.height >= 32) {
        const pad = Math.max(1, Math.round(w * 0.04))
        ctx.drawImage(img, 40, 8, 8, 8, -pad, -pad, w + pad * 2, h + pad * 2)
      }
    }
  }
  img.onerror = () => {
    if (seq !== renderSeq) return
    drawPlaceholder(ctx, w, h)
  }
  img.src = props.src
}

onMounted(render)
watch(() => [props.src, props.size, props.mode], render)
</script>

<template>
  <canvas
    ref="canvasRef"
    :style="{ width: `${size}px`, height: `${size}px` }"
    :class="['pixelated block shrink-0 border border-iris-400/35 bg-iris-900 shadow-sm', rounded]"
  />
</template>
