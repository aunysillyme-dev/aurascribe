const icons = {
  wave: 'M2 10v4m5-9v14m5-17v20m5-15v10m5-8v6',
  help: 'M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0M9 9a3 3 0 1 1 4 3q-1 0-1 2M12 17h.1',
  upload: 'M12 16V3M6 9l6-6 6 6M3 15v5h18v-5',
  terminal: 'M3 6l6 6-6 6M12 18h9',
  key: 'M11 8a5.5 5.5 0 1 1 4 5L8 20H3v-5l8-7zM17 7h.1',
  copy: 'M9 9h12v12H9zM5 15H3V3h12v2',
  pen: 'M4 16L17 3l4 4L8 20l-5 1zM14 6l4 4',
  play: 'M6 4l13 8-13 8z',
  pause: 'M8 5v14M16 5v14',
  volume: 'M3 9h4l5-5v16l-5-5H3zM16 9q3 3 0 6M19 6q6 6 0 12',
  mute: 'M3 9h4l5-5v16l-5-5H3zM16 10l5 5M21 10l-5 5',
  star: 'M12 2.5l2.9 5.9 6.5.9-4.7 4.6 1.1 6.5L12 17.3 6.2 20.4l1.1-6.5-4.7-4.6 6.5-.9z',
}

export function Icon({ name }: { name: keyof typeof icons }) {
  return <svg width="20" height="20" viewBox="0 0 24 24" aria-hidden="true"
    fill={name === 'play' ? 'currentColor' : 'none'} stroke="currentColor"
    strokeWidth={name === 'pause' ? 3 : 1.9} strokeLinecap="round" strokeLinejoin="round">
    <path d={icons[name]} />
  </svg>
}
