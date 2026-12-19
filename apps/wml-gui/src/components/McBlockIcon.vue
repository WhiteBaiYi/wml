<script setup lang="ts">
withDefaults(
  defineProps<{
    kind?: 'vanilla' | 'fabric' | 'neoforge' | 'forge' | 'quilt' | 'iris'
    size?: number
  }>(),
  {
    kind: 'vanilla',
    size: 36,
  },
)
</script>

<template>
  <!-- Crisp 16x16 Minecraft-style pixel block icons harmonized with the Van Gogh Irises palette -->
  <svg
    :width="size"
    :height="size"
    viewBox="0 0 16 16"
    fill="none"
    shape-rendering="crispEdges"
    xmlns="http://www.w3.org/2000/svg"
    class="pixelated shrink-0 drop-shadow-sm"
  >
    <!-- Vanilla: Classic MC Grass Block (Sage Viridian turf + Terracotta Clay soil) -->
    <template v-if="kind === 'vanilla'">
      <rect x="1" y="1" width="14" height="14" fill="#8C4831" />
      <rect x="1" y="1" width="14" height="5" fill="#4B8A72" />
      <rect x="1" y="1" width="14" height="2" fill="#77B99F" />
      <rect x="2" y="6" width="2" height="2" fill="#4B8A72" />
      <rect x="6" y="6" width="3" height="2" fill="#386C59" />
      <rect x="11" y="6" width="2" height="3" fill="#4B8A72" />
      <rect x="3" y="10" width="2" height="2" fill="#BC6144" />
      <rect x="8" y="9" width="3" height="2" fill="#6F3623" />
      <rect x="11" y="12" width="2" height="2" fill="#BC6144" />
      <rect x="5" y="12" width="2" height="2" fill="#6F3623" />
      <rect x="1" y="1" width="14" height="1" fill="#A6D9C4" fill-opacity="0.7" />
      <rect x="1" y="14" width="14" height="1" fill="#3D1C12" fill-opacity="0.6" />
    </template>

    <!-- Fabric: Woven Marigold Parchment & Cobalt Loom Block -->
    <template v-else-if="kind === 'fabric'">
      <rect x="1" y="1" width="14" height="14" fill="#D5CBB5" />
      <rect x="2" y="2" width="12" height="12" fill="#EFE7D3" />
      <rect x="2" y="2" width="12" height="3" fill="#E5AE3C" />
      <rect x="4" y="6" width="8" height="1" fill="#4466C8" />
      <rect x="4" y="8" width="6" height="1" fill="#4466C8" />
      <rect x="4" y="10" width="8" height="1" fill="#4B8A72" />
      <rect x="4" y="12" width="5" height="1" fill="#BC6144" />
      <rect x="1" y="1" width="14" height="1" fill="#FFFFFF" fill-opacity="0.55" />
      <rect x="1" y="14" width="14" height="1" fill="#7D6C4F" fill-opacity="0.5" />
    </template>

    <!-- NeoForge: Forged Terracotta & Golden Anvil Block -->
    <template v-else-if="kind === 'neoforge'">
      <rect x="1" y="1" width="14" height="14" fill="#2A2422" />
      <rect x="2" y="2" width="12" height="12" fill="#3C322E" />
      <rect x="3" y="4" width="10" height="3" fill="#D47B5D" />
      <rect x="3" y="4" width="10" height="1" fill="#F0C765" />
      <rect x="6" y="7" width="4" height="3" fill="#BC6144" />
      <rect x="4" y="10" width="8" height="3" fill="#9A4A31" />
      <rect x="5" y="10" width="6" height="1" fill="#E5AE3C" />
    </template>

    <!-- Forge: Cobalt Iron Anvil Block -->
    <template v-else-if="kind === 'forge'">
      <rect x="1" y="1" width="14" height="14" fill="#1D2C5E" />
      <rect x="2" y="2" width="12" height="12" fill="#2B3E7E" />
      <rect x="3" y="4" width="10" height="3" fill="#94B0EE" />
      <rect x="3" y="4" width="10" height="1" fill="#DBE4FA" />
      <rect x="6" y="7" width="4" height="3" fill="#688BE4" />
      <rect x="4" y="10" width="8" height="3" fill="#4466C8" />
    </template>

    <!-- Quilt: Periwinkle & Gold Mosaic Block -->
    <template v-else-if="kind === 'quilt'">
      <rect x="1" y="1" width="7" height="7" fill="#4466C8" />
      <rect x="8" y="1" width="7" height="7" fill="#E5AE3C" />
      <rect x="1" y="8" width="7" height="7" fill="#68A78E" />
      <rect x="8" y="8" width="7" height="7" fill="#688BE4" />
      <rect x="6" y="6" width="4" height="4" fill="#FAF8F2" />
    </template>

    <!-- WML Iris Pixel Blossom Block -->
    <template v-else>
      <rect x="1" y="1" width="14" height="14" fill="#162724" />
      <rect x="2" y="2" width="12" height="12" fill="#1F3452" />
      <rect x="7" y="3" width="2" height="6" fill="#94B0EE" />
      <rect x="5" y="5" width="6" height="4" fill="#4466C8" />
      <rect x="7" y="6" width="2" height="2" fill="#E5AE3C" />
      <rect x="4" y="9" width="3" height="4" fill="#68A78E" />
      <rect x="9" y="9" width="3" height="4" fill="#4B8A72" />
      <rect x="7" y="9" width="2" height="4" fill="#386C59" />
    </template>
  </svg>
</template>
