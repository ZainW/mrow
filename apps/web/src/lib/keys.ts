import { useLocalBuild } from './platform'

const MODS = new Set(['⌃', '⌥', '⇧', '⌘'])

export function offMac(mac: string) {
  if (mac === '⌃1' || mac === '⌃2' || mac === '⌃0') return `Alt+${mac.slice(1)}`
  if (mac === 'esc') return 'Esc'
  let out = ''
  const chars = [...mac]
  for (let i = 0; i < chars.length; i++) {
    const c = chars[i] ?? ''
    if (!MODS.has(c)) {
      out += c === '↩' ? 'Enter' : c
      continue
    }
    let ctrl = false
    let alt = false
    let shift = false
    while (MODS.has(chars[i] ?? '')) {
      const g = chars[i]
      if (g === '⌃' || g === '⌘') ctrl = true
      else if (g === '⌥') alt = true
      else shift = true
      i++
    }
    out += (ctrl ? 'Ctrl+' : '') + (alt ? 'Alt+' : '') + (shift ? 'Shift+' : '')
    const k = chars[i]
    if (k !== undefined) out += k === '↩' ? 'Enter' : k.toUpperCase()
  }
  return out
}

export function useKeyLabel() {
  const linux = useLocalBuild()?.startsWith('linux')
  return (mac: string) => (linux ? offMac(mac) : mac)
}

const IN_TEXT = /[⌃⌥⇧⌘]+(?:Tab|.)/gu

export function useKeyText() {
  const label = useKeyLabel()
  return (text: string) => text.replace(IN_TEXT, (keys) => label(keys))
}
