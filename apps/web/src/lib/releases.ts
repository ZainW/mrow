import changelog from '../../../../CHANGELOG.md?raw'
import entries from '../../../desktop/src/data/releases.json'
import { parseChangelog, type WhatsNew } from './changelog'

/** Every release, newest first, from the repo's CHANGELOG.md. */
export const LOG = parseChangelog(changelog)
const [latest] = LOG
if (!latest) throw new Error('CHANGELOG.md has no releases')
export const LATEST = latest

/** The What's New entries the app also shows (apps/desktop/src/data/releases.json). */
export const WHATS_NEW = entries as WhatsNew[]

/** A release's entry; a version that isn't in CHANGELOG.md yet is never looked up, so it stays out. */
export const entryFor = (version: string) => WHATS_NEW.find((e) => e.version === version)

/** Recorded demos in public/whats-new, by version (scanned at build time, see vite.config.ts). */
export const demoSize = (version: string) => __MROW_DEMOS__[version]
