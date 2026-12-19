import type { Config } from 'tailwindcss'

export default {
  darkMode: ['selector', '.never-dark-mode'],
  content: ['./index.html', './src/**/*.{vue,js,ts,jsx,tsx}'],
  theme: {
    extend: {
      colors: {
        // Pure solid mineral pigments extracted from Van Gogh's "Irises" (1889)
        iris: {
          50: '#EEF2FC',
          100: '#DBE4FA',
          200: '#BCCCF5',
          300: '#8FA9EB',
          400: '#5C7EDB',
          500: '#3958B5',
          600: '#2E4999',
          700: '#213675',
        },
        sage: {
          50: '#F1F7F4',
          100: '#DEEDE6',
          200: '#BFDCD0',
          300: '#8FBFA9',
          400: '#5F9E84',
          500: '#437E68',
          600: '#31614F',
          700: '#244A3C',
        },
        ochre: {
          100: '#FCF2D4',
          200: '#F6DF9C',
          300: '#ECC35C',
          400: '#DFAA32',
          500: '#C98C1D',
          600: '#9F6B12',
        },
        clay: {
          100: '#F9E5DE',
          300: '#E29E85',
          400: '#CE7355',
          500: '#B9573B',
          600: '#8F3E27',
        },
        linen: {
          50: '#FCFAF5',
          100: '#F4EFE4',
          200: '#E7E0CF',
          300: '#D4CAB4',
        },
      },
      fontFamily: {
        sans: [
          'SF Pro Display',
          'HarmonyOS Sans SC',
          'MiSans',
          'PingFang SC',
          'Segoe UI Variable Display',
          'Segoe UI Variable',
          'Segoe UI',
          'Microsoft YaHei UI',
          'system-ui',
          'sans-serif',
        ],
        display: [
          'SF Pro Display',
          'HarmonyOS Sans SC',
          'MiSans',
          'PingFang SC',
          'Segoe UI Variable Display',
          'Segoe UI',
          'Microsoft YaHei UI',
          'sans-serif',
        ],
        mono: [
          'JetBrains Mono',
          'Cascadia Code',
          'SF Mono',
          'Consolas',
          'ui-monospace',
          'monospace',
        ],
      },
    },
  },
  plugins: [],
} satisfies Config
