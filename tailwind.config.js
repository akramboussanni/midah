/** @type {import('tailwindcss').Config} */
export default {
  content: [
    "./index.html",
    "./src/**/*.{js,ts,jsx,tsx}",
  ],
  theme: {
    extend: {
      fontFamily: {
        sans: ['Schibsted Grotesk Variable', 'system-ui', 'sans-serif'],
      },
      // The whole palette. Every surface, line and text colour in the app is one of these.
      colors: {
        page: '#0a0d13',
        sunken: '#06080d', // sound cards and fields
        raised: '#11151d', // menus, dialogs, the drawer
        control: { DEFAULT: '#1c222d', hover: '#2a3140' },
        line: '#1e2430',
        fg: '#eef0f4',
        dim: '#98a0ae',
        danger: { DEFAULT: '#c93636', hover: '#b02c2c', text: '#f0787a' },
      },
      borderRadius: {
        lg: '0.5rem',
        md: '0.375rem',
        sm: '0.25rem',
      },
      animation: {
        'fade-in': 'fadeIn 0.5s ease-out',
        'slide-in': 'slideIn 0.3s ease-out',
        'pulse-glow': 'pulseGlow 2s ease-in-out infinite alternate',
        'ripple': 'ripple 2s ease-in-out infinite',
        'waveform': 'waveform 0.6s ease-in-out infinite',
        'loading-bounce': 'loadingBounce 1.4s ease-in-out infinite both',
      },
      keyframes: {
        fadeIn: {
          '0%': { opacity: '0', transform: 'translateY(10px)' },
          '100%': { opacity: '1', transform: 'translateY(0)' },
        },
        slideIn: {
          '0%': { opacity: '0', transform: 'translateX(-20px)' },
          '100%': { opacity: '1', transform: 'translateX(0)' },
        },
        pulseGlow: {
          '0%': { boxShadow: '0 0 0 0 rgba(255, 255, 255, 0.1)' },
          '100%': { boxShadow: '0 0 0 4px rgba(255, 255, 255, 0.05)' },
        },
        ripple: {
          '0%': { opacity: '0.1', transform: 'scale(0.95)' },
          '50%': { opacity: '0.2', transform: 'scale(1)' },
          '100%': { opacity: '0.1', transform: 'scale(0.95)' },
        },
        waveform: {
          '0%, 100%': { transform: 'scaleY(0.3)', opacity: '0.6' },
          '50%': { transform: 'scaleY(1)', opacity: '1' },
        },
        loadingBounce: {
          '0%, 80%, 100%': { transform: 'scale(0)' },
          '40%': { transform: 'scale(1)' },
        },
      },
      backdropBlur: {
        xs: '2px',
      },
    },
  },
  plugins: [],
} 