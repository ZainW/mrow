import { useEffect, useRef, useState } from 'react'

/**
 * A release's recording (public/whats-new/<version>/). It waits on its poster for a press, never
 * autoplays, and afterwards keeps a pause button, as WCAG 2.2.2 asks of anything that moves.
 * The browser picks a poster for the current colour scheme before any script runs.
 */
export function DemoVideo({ version, size, label }: { version: string; size: { width: number; height: number }; label: string }) {
  const ref = useRef<HTMLVideoElement>(null)
  const [playing, setPlaying] = useState(false)
  const [started, setStarted] = useState(false)
  const base = `/whats-new/${version}`
  const { width, height } = size

  useEffect(() => {
    const video = ref.current
    if (!video || !playing) return
    const observer = new IntersectionObserver(([entry]) => {
      if (entry && !entry.isIntersecting) video.pause()
    })
    observer.observe(video)
    const pauseWhenHidden = () => {
      if (document.hidden) video.pause()
    }
    document.addEventListener('visibilitychange', pauseWhenHidden)
    pauseWhenHidden()
    return () => {
      observer.disconnect()
      document.removeEventListener('visibilitychange', pauseWhenHidden)
    }
  }, [playing])

  const toggle = () => {
    const v = ref.current
    if (!v) return
    if (v.paused) v.play().catch(() => {})
    else v.pause()
  }

  return (
    <div className="demo">
      <video
        ref={ref}
        className="demo-video"
        width={width}
        height={height}
        muted
        loop
        playsInline
        preload="none"
        aria-label={label}
        onPlay={() => setPlaying(true)}
        // Not onPlay: with preload="none" the first frame comes later, and the poster covers the wait.
        onPlaying={() => setStarted(true)}
        onPause={() => setPlaying(false)}
      >
        <source src={`${base}/demo-dark.webm`} type="video/webm" media="(prefers-color-scheme: dark)" />
        <source src={`${base}/demo-dark.mp4`} type="video/mp4" media="(prefers-color-scheme: dark)" />
        <source src={`${base}/demo-light.webm`} type="video/webm" />
        <source src={`${base}/demo-light.mp4`} type="video/mp4" />
      </video>
      {!started && (
        <picture>
          <source media="(prefers-color-scheme: dark)" srcSet={`${base}/poster-dark.jpg`} />
          <img className="demo-poster" src={`${base}/poster-light.jpg`} width={width} height={height} loading="lazy" decoding="async" alt="" />
        </picture>
      )}
      <button
        type="button"
        className={started ? 'demo-btn demo-toggle' : 'demo-btn demo-big'}
        onClick={toggle}
        aria-label={playing ? `Pause: ${label}` : `Play: ${label}`}
      >
        <span className="demo-btn-face">{playing ? <PauseGlyph /> : <PlayGlyph size={started ? 14 : 22} />}</span>
      </button>
    </div>
  )
}

function PlayGlyph({ size }: { size: number }) {
  // Nudged right: a triangle centred on its box reads as left of centre.
  return (
    <svg width={size} height={size} viewBox="0 0 16 16" aria-hidden="true" style={{ marginLeft: size / 8 }}>
      <path d="M4 2.5v11l9-5.5z" fill="currentColor" />
    </svg>
  )
}

function PauseGlyph() {
  return (
    <svg width="14" height="14" viewBox="0 0 16 16" aria-hidden="true">
      <rect x="3.5" y="2.5" width="3" height="11" rx="1" fill="currentColor" />
      <rect x="9.5" y="2.5" width="3" height="11" rx="1" fill="currentColor" />
    </svg>
  )
}
