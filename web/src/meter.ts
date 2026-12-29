/** Measures the loudness of what is playing, straight from the audio element. */
export function createMeter(player: HTMLAudioElement) {
  let context: AudioContext | undefined
  let node: AnalyserNode | undefined
  let level = 0
  const samples = new Uint8Array(512)
  function start() {
    try {
      if (!context) {
        context = new AudioContext()
        node = context.createAnalyser()
        node.fftSize = samples.length
        context.createMediaElementSource(player).connect(node)
        node.connect(context.destination)
      }
      void context.resume()
    } catch {
      // Playback continues without the meter.
    }
  }
  return {
    start,
    read(fallback: number) {
      let next = 0
      if (!player.paused) {
        if (node && context?.state === 'running' && !player.muted) {
          node.getByteTimeDomainData(samples)
          for (const sample of samples) next += ((sample - 128) / 128) ** 2
          next = Math.min(1, Math.sqrt(next / samples.length) * 5)
        } else next = fallback
      }
      level += (next - level) * (next > level ? 0.5 : 0.12)
      return level
    },
  }
}
