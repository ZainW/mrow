import { createFileRoute } from '@tanstack/react-router'
import { Chapter, PageHead } from '../components/Chapter'
import { BloodDownloadList, BuildTerminal, DownloadList, InstallTerminal, ReleasesLink } from '../components/Download'
import { Page } from '../components/Layout'
import { RELEASES, REPO, seo, VERSION } from '../lib/site'

export const Route = createFileRoute('/download')({
  head: () =>
    seo({
      path: '/download',
      title: 'Download Mrow',
      description:
        'Download Mrow for macOS on Apple silicon or for Linux on x86_64 and arm64, or install it with one command. Free, and it keeps itself up to date.',
    }),
  component: Download,
})

function Download() {
  return (
    <Page>
      <PageHead title="Download Mrow">
        <p>
          Version {VERSION}, free. Each link is the latest release. Older ones, and what changed in each, are on the{' '}
          <ReleasesLink />.
        </p>
      </PageHead>

      <section className="chapter" aria-label="Downloads">
        <div className="plate plate-text plate-first">
          <DownloadList />
        </div>
        <aside className="note">
          <p>There’s no build for Intel Macs.</p>
        </aside>
      </section>

      <Chapter id="install" title="Or install it with one command" figureWidth="text" figure={<InstallTerminal />}>
        <p>
          The command downloads the latest release for your computer, checks it against the checksum in the release and
          installs it. On a Mac it puts Mrow in <code>~/Applications</code> and opens it. On Linux it installs{' '}
          <code>mrow</code> with its desktop entry and icon into <code>~/.local</code>.
        </p>
      </Chapter>

      <Chapter id="needs" title="What you need">
        <ul className="needs">
          <li>macOS 15 or later on Apple silicon, or Linux on x86_64 or arm64 with a Vulkan driver</li>
          <li>
            <code>gh</code> signed in for GitHub (<code>gh auth login</code>), <code>glab</code> for GitLab (
            <code>glab auth login</code>), or both
          </li>
        </ul>
        <p>
          On Linux it also needs <code>libxkbcommon-x11-0</code>, and <code>mesa-vulkan-drivers</code> covers Intel, AMD
          and software rendering.
        </p>
        <p>
          You can open Mrow before either tool is set up. Until one account works, it shows a card that says for each
          of <code>gh</code> and <code>glab</code> whether it’s missing, at a path that doesn’t hold it, switched off in
          Settings or signed out, with the command or link for the next step and <strong>Check Again</strong>.
        </p>
      </Chapter>

      <Chapter id="updates" title="It keeps itself up to date">
        <p>
          Every few hours Mrow checks for a new release and downloads it in the background, checked against the signature
          and checksum in that release. It goes in place when you click Restart to Update. Turn that off in Settings →
          Updates, or run <code>mrow --update</code> from a terminal.
        </p>
      </Chapter>

      <Chapter
        id="experimental"
        title="Experimental builds"
        figureWidth="text"
        figure={<BloodDownloadList />}
      >
        <p>
          This is the same app written again in{' '}
          <a className="text-link inline" href="https://github.com/anomalyco/blood">
            Blood
          </a>
          , a new language from the people who make Rune. It has its own name, settings and updates, so you can keep it
          beside Mrow. Expect faults.
        </p>
        <p>
          It needs macOS 15 or later, or Linux with Wayland, a Vulkan driver and glibc 2.38 or later, which Ubuntu 24.04
          and Debian 13 have. Its{' '}
          <a className="text-link inline" href={`${RELEASES}/tag/blood-experimental`}>
            release page
          </a>{' '}
          lists the libraries. You can also read{' '}
          <a className="text-link inline" href={`${REPO}/blob/main/docs/rust-and-blood.md`}>
            how the two compare
          </a>
          .
        </p>
      </Chapter>

      <Chapter id="source" title="Or build it yourself" figureWidth="text" figure={<BuildTerminal />}>
        <p>
          You need a Rust toolchain (<code>rustup</code>). On Linux you also need <code>libxkbcommon-dev</code>,{' '}
          <code>libwayland-dev</code> and <code>pkg-config</code>, and you run <code>scripts/package-linux.sh --install</code>{' '}
          instead of the last step. Builds from source don’t update themselves.
        </p>
      </Chapter>
    </Page>
  )
}
