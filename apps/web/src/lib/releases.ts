import changelog from '../../../../CHANGELOG.md?raw'
import entries from '../../../desktop/src/data/releases.json'
import { parseChangelog, type WhatsNew } from './changelog'

export const LOG = parseChangelog(changelog)
const [latest] = LOG
if (!latest) throw new Error('CHANGELOG.md has no releases')
export const LATEST = latest

export const WHATS_NEW = entries as WhatsNew[]

export const entryFor = (version: string) => WHATS_NEW.find((e) => e.version === version)

export const demoSize = (version: string) => __MROW_DEMOS__[version]
