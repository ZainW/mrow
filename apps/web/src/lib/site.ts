import { SITE } from './origin'
export * from './origin'
export const REPO = 'https://github.com/ZainW/mrow'
export const RELEASES = `${REPO}/releases`
export const INSTALL = 'curl -fsSL https://mrow.wania.app/install | bash'
export const BUILD_STEPS = ['git clone https://github.com/ZainW/mrow.git', 'cd mrow/apps/desktop', 'scripts/install.sh']
export const VERSION = __MROW_VERSION__

export type Build = 'macos-aarch64' | 'linux-x86_64' | 'linux-aarch64'

export type Download = { build: Build; system: string; arch: string; file: string; how: string }

export const DOWNLOADS: Download[] = [
  {
    build: 'macos-aarch64',
    system: 'macOS',
    arch: 'Apple silicon',
    file: `mrow-${VERSION}-macos-aarch64.zip`,
    how: 'Unzip it, open the disk image and drag Mrow into Applications.',
  },
  {
    build: 'linux-x86_64',
    system: 'Linux',
    arch: 'x86_64',
    file: 'mrow-linux-x86_64.tar.gz',
    how: 'A folder with bin/mrow, a desktop entry and an icon, laid out like ~/.local.',
  },
  {
    build: 'linux-aarch64',
    system: 'Linux',
    arch: 'arm64',
    file: 'mrow-linux-aarch64.tar.gz',
    how: 'A folder with bin/mrow, a desktop entry and an icon, laid out like ~/.local.',
  },
]

export const downloadUrl = (file: string) => `${RELEASES}/download/v${VERSION}/${file}`

/** Each run of publish-blood.yml replaces these files, so their names and tag stay the same. */
export const BLOOD_DOWNLOADS: Download[] = [
  {
    build: 'macos-aarch64',
    system: 'macOS',
    arch: 'Apple silicon',
    file: 'mrow-blood-macos-aarch64.dmg',
    how: 'Open the disk image and drag Mrow (Blood) into Applications.',
  },
  {
    build: 'linux-x86_64',
    system: 'Linux',
    arch: 'x86_64',
    file: 'mrow-blood-linux-x86_64.tar.gz',
    how: 'A folder with bin/mrow-blood, a desktop entry and an icon.',
  },
  {
    build: 'linux-aarch64',
    system: 'Linux',
    arch: 'arm64',
    file: 'mrow-blood-linux-aarch64.tar.gz',
    how: 'A folder with bin/mrow-blood, a desktop entry and an icon.',
  },
]
export const bloodUrl = (file: string) => `${RELEASES}/download/blood-experimental/${file}`

export const OG_IMAGE = { url: `${SITE}/og.png`, width: 1200, height: 630 }

export function seo({ path, title, description }: { path: string; title: string; description: string }) {
  const url = `${SITE}${path}`
  return {
    meta: [
      { title },
      { name: 'description', content: description },
      { property: 'og:title', content: title },
      { property: 'og:description', content: description },
      { property: 'og:url', content: url },
      { property: 'og:image', content: OG_IMAGE.url },
      { property: 'og:image:width', content: String(OG_IMAGE.width) },
      { property: 'og:image:height', content: String(OG_IMAGE.height) },
      { property: 'og:image:alt', content: 'Mrow: the inbox for pull requests' },
      { name: 'twitter:card', content: 'summary_large_image' },
      { name: 'twitter:title', content: title },
      { name: 'twitter:description', content: description },
    ],
    links: [{ rel: 'canonical', href: url }],
  }
}
