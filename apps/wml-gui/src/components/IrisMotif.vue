<script setup lang="ts">
withDefaults(
  defineProps<{
    variant?: 'emblem' | 'watermark'
  }>(),
  {
    variant: 'emblem',
  },
)
</script>

<template>
  <!-- Crisp geometric Van Gogh Iris blossom emblem (cobalt petals + marigold throat + sage leaves) -->
  <svg
    v-if="variant === 'emblem'"
    viewBox="0 0 40 40"
    fill="none"
    xmlns="http://www.w3.org/2000/svg"
    class="h-full w-full"
  >
    <defs>
      <linearGradient id="irisPetalMain" x1="20" y1="4" x2="20" y2="30" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="#8EA8F0" />
        <stop offset="55%" stop-color="#4466C8" />
        <stop offset="100%" stop-color="#263B7E" />
      </linearGradient>
      <linearGradient id="irisLeafGrad" x1="8" y1="36" x2="32" y2="20" gradientUnits="userSpaceOnUse">
        <stop offset="0%" stop-color="#386C59" />
        <stop offset="100%" stop-color="#76B89E" />
      </linearGradient>
    </defs>
    <!-- Sweeping sword leaves -->
    <path
      d="M19.5 35C13 33.5 8 28.5 7 21.5C12.2 23.8 16.4 27.6 19.5 35Z"
      fill="url(#irisLeafGrad)"
      opacity="0.92"
    />
    <path
      d="M20.5 35C27 33.5 32 28.5 33 21.5C27.8 23.8 23.6 27.6 20.5 35Z"
      fill="url(#irisLeafGrad)"
      opacity="0.82"
    />
    <!-- Side iris falls -->
    <path
      d="M20 26C13.8 25.4 9.5 21.2 10.2 15.2C14.8 15.8 18.2 19.4 20 26Z"
      fill="#334FA6"
    />
    <path
      d="M20 26C26.2 25.4 30.5 21.2 29.8 15.2C25.2 15.8 21.8 19.4 20 26Z"
      fill="#4D71D6"
    />
    <!-- Central upright cobalt standard petal -->
    <path
      d="M20 5C24.8 9.2 26.2 16.8 20 25.5C13.8 16.8 15.2 9.2 20 5Z"
      fill="url(#irisPetalMain)"
    />
    <!-- Marigold golden beard highlight -->
    <path
      d="M20 14.5C21.5 16.5 21.7 19.3 20 21.6C18.3 19.3 18.5 16.5 20 14.5Z"
      fill="#E5AE3C"
    />
    <circle cx="20" cy="18.2" r="1.3" fill="#FAF8F2" />
  </svg>

  <!-- Delicate botanical line-art iris & sword-leaf watermark for the Hero card -->
  <svg
    v-else
    viewBox="0 0 280 220"
    fill="none"
    xmlns="http://www.w3.org/2000/svg"
    class="pointer-events-none select-none"
  >
    <!-- Sweeping sage sword leaves -->
    <path
      d="M150 220C142 162 118 118 82 78C118 102 150 146 168 220"
      stroke="#68A78E"
      stroke-width="1.6"
      stroke-linecap="round"
      opacity="0.55"
    />
    <path
      d="M190 220C196 155 222 108 264 74C226 98 198 148 176 220"
      stroke="#68A78E"
      stroke-width="1.6"
      stroke-linecap="round"
      opacity="0.45"
    />
    <path
      d="M172 220C173 160 176 112 184 64"
      stroke="#97C3B0"
      stroke-width="1.5"
      stroke-linecap="round"
      opacity="0.5"
    />
    <!-- Stylized Iris Blossom Contour -->
    <path
      d="M184 64C168 42 172 18 192 8C208 24 206 50 184 64Z"
      fill="#4466C8"
      fill-opacity="0.18"
      stroke="#688BE4"
      stroke-width="1.5"
    />
    <path
      d="M184 66C156 58 134 68 128 90C152 96 172 86 184 66Z"
      fill="#4466C8"
      fill-opacity="0.14"
      stroke="#688BE4"
      stroke-width="1.5"
    />
    <path
      d="M186 66C214 58 238 72 240 94C214 98 196 86 186 66Z"
      fill="#4466C8"
      fill-opacity="0.14"
      stroke="#94B0EE"
      stroke-width="1.5"
    />
    <!-- Warm marigold accents -->
    <circle cx="184" cy="56" r="4" fill="#E5AE3C" opacity="0.7" />
    <circle cx="154" cy="76" r="2.2" fill="#E5AE3C" opacity="0.55" />
    <circle cx="215" cy="79" r="2.2" fill="#E5AE3C" opacity="0.55" />
    <!-- Lone white iris bud accent -->
    <path
      d="M112 106C106 88 112 72 124 68C130 82 126 98 112 106Z"
      fill="#FAF8F2"
      fill-opacity="0.22"
      stroke="#FAF8F2"
      stroke-width="1.2"
      opacity="0.65"
    />
  </svg>
</template>
