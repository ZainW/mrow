import type { ReactNode } from 'react'
import { Keys } from './Chapter'
import { SearchIcon, StandingMark } from './AppMock'
import { reviews } from './mockData'
import type { Review } from './mockData'
import type { Visual } from '../lib/changelog'
import { MEASURED_MB, MEASURED_MONTH, MEASURED_ON } from '../lib/memory'

const github = reviews.github
const need = (id: string): Review => {
  const r = github.find((x) => x.id === id)
  if (!r) throw new Error(`No made-up request ${id}`)
  return r
}

export function Art({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="feat-art" role="img" aria-label={label}>
      <div className="feat-art-in" inert>
        {children}
      </div>
    </div>
  )
}

export function AskArt() {
  const r = need('gh-482')
  const file = r.files[0]
  const name = file?.path.split('/').pop() ?? ''
  return (
    <Art
      label={`A chat with an agent. It read ${name} and drafted a comment on line ${r.draftLine}: “${r.draftComment}” It is marked Not posted, with Edit and Post buttons.`}
    >
      <div className="art-ask">
        <p className="art-ask-q">Draft a comment for anything that could go wrong here.</p>
        <p className="chat-tool">Read {name}</p>
        <div className="draft">
          <p className="draft-head">
            <span>
              Draft comment · On {name} line {r.draftLine}
            </span>
            <span className="spacer" />
            <span className="quiet">Not posted</span>
          </p>
          <p className="draft-body">{r.draftComment}</p>
          <div className="actions end">
            <span className="act">Edit</span>
            <span className="act primary">Post</span>
          </div>
        </div>
      </div>
    </Art>
  )
}

export function MemoryArt() {
  return (
    <Art label={`Memory in use, measured on ${MEASURED_ON}: Mrow, the whole app with a 12,000-line diff open, ${MEASURED_MB.mrow} megabytes. One GitHub tab, ${MEASURED_MB.tab} megabytes. Same scale.`}>
      <div className="art-mem">
        <p className="art-mem-num">
          {MEASURED_MB.mrow} <span>MB</span>
        </p>
        <p className="art-mem-what">the whole app, a 12,000-line diff open, measured in {MEASURED_MONTH}</p>
        <div className="art-bars">
          <div className="art-bar-row">
            <span>Mrow</span>
            <span className="art-bar">
              <span className="art-bar-fill ours" style={{ width: `${(MEASURED_MB.mrow / MEASURED_MB.tab) * 100}%` }} />
            </span>
            <span className="mono">{MEASURED_MB.mrow} MB</span>
          </div>
          <div className="art-bar-row">
            <span>One GitHub tab</span>
            <span className="art-bar">
              <span className="art-bar-fill" style={{ width: '100%' }} />
            </span>
            <span className="mono">{MEASURED_MB.tab} MB</span>
          </div>
        </div>
      </div>
    </Art>
  )
}

export function TabsArt() {
  return (
    <Art label="A review's bar with three tabs, Overview, Changes and Conversation. Under the Changes tab, a changed line has a thread with a comment and the buttons Reply and Resolve.">
      <div className="art-tabs">
        <div className="art-tabbar">
          <span>Overview</span>
          <span className="on">Changes</span>
          <span>Conversation</span>
        </div>
        <div className="art-diff">
          <p className="rem">
            <b>−</b> const [tab] = useState('open')
          </p>
          <p className="add">
            <b>+</b> const [tab] = useSearchParam('tab')
          </p>
        </div>
        <div className="art-thread">
          <p>Does this keep the filter on reload?</p>
          <div className="actions">
            <span className="act">Reply</span>
            <span className="act ok">Resolve</span>
          </div>
        </div>
      </div>
    </Art>
  )
}

const MOVES: [string, Review][] = [
  ['Your move', need('gh-490')],
  ['Waiting on reviewers', need('gh-1212')],
  ['Drafts', need('gh-503')],
]

export function MoveArt() {
  return (
    <Art label="Your own requests in three groups. Your move: Show the filter in the page title, approved by 1, ready to merge. Waiting on reviewers: Add an index for invoice lookups, waiting on Marcus, 3 days. Drafts: Saved views 4, a draft nobody has been asked about.">
      <div className="art-move">
        {MOVES.map(([group, r]) => (
          <div key={group}>
            <h4>{group}</h4>
            <p className="art-move-row">
              <StandingMark standing={r.standing ?? 'waiting'} />
              <span className="art-move-main">
                <span className="art-move-title">{r.title}</span>
                <span className={`art-move-step step-${r.standing}`}>{r.step}</span>
              </span>
            </p>
          </div>
        ))}
      </div>
    </Art>
  )
}

export function TokenArt() {
  return (
    <Art label="Mrow talks to gh, and gh talks to GitHub. Your token stays with gh.">
      <div className="art-chain">
        <span className="art-node">Mrow</span>
        <span className="art-link" />
        <span className="art-node art-node-key">
          <code>gh</code>
          <small>holds your token</small>
        </span>
        <span className="art-link" />
        <span className="art-node">GitHub</span>
      </div>
    </Art>
  )
}

const PALETTE: [string, string[]][] = [
  ['Approve', ['⇧⌘A']],
  ['Snooze Until Morning', ['⇧⌘S']],
  ['Keep Open in Tab', ['⌘T']],
  ['Inbox', ['⇧⌘I']],
]

export function PaletteArt() {
  return (
    <Art label="The command palette with the commands Approve, Snooze Until Morning, Keep Open in Tab and Inbox, each with its key.">
      <div className="art-palette">
        <p className="art-palette-input">
          <Keys keys={['⇧⌘P']} />
          <span>Run a command or go to a request</span>
        </p>
        {PALETTE.map(([name, keys], i) => (
          <p key={name} className={i === 1 ? 'art-palette-row on' : 'art-palette-row'}>
            <span>{name}</span>
            <Keys keys={keys} />
          </p>
        ))}
      </div>
    </Art>
  )
}

export function StackArt() {
  const stack = github.filter((r) => r.stack === 'Saved views')
  const word = { ready: 'Ready', held: 'Held', waiting: 'Waiting', draft: 'Draft' } as const
  return (
    <Art label="A stack of four requests that target each other’s branches, bottom first, over main: Saved views 1, ready to merge; 2, held until 1 merges; 3, waiting on a reviewer; 4, a draft. A Merge the Stack button sits beside the first.">
      <div className="art-stack">
        <p className="art-stack-base mono">main</p>
        {stack.map((p, i) => (
          <p key={p.id} className="art-stack-line">
            <StandingMark standing={p.standing ?? 'waiting'} />
            <span className="mono quiet">{p.number}</span>
            <span className="art-stack-title">{p.title}</span>
            {i === 0 ? <span className="act primary">Merge the Stack</span> : <span className="quiet">{word[p.standing as keyof typeof word]}</span>}
          </p>
        ))}
      </div>
    </Art>
  )
}

const STEPS = [
  ['Edit', 'src/feeder.rs'],
  ['Edit', 'tests/feeder.rs'],
  ['Run', 'cargo test'],
] as const

const THEMES = [
  { name: 'Porcelain Morning', bg: '#F7F9FA', bar: '#EDEFF0', text: '#2E3A42', accent: '#176DBF' },
  { name: 'Abyssal Trench', bg: '#06101A', bar: '#0D1720', text: '#B8CDD9', accent: '#4FE3C1' },
  { name: 'Terracotta Noon', bg: '#F9EFE6', bar: '#EEE5DE', text: '#4A382C', accent: '#AA4A26' },
  { name: 'Velvet Dusk', bg: '#171122', bar: '#1E1828', text: '#D6CBE6', accent: '#C9A1F0' },
  { name: 'Glacier Mint', bg: '#F0F9F6', bar: '#E7EFEC', text: '#2F4640', accent: '#007961' },
]

const PICKED = [
  { name: 'Maya Lindqvist', starred: true, isDefault: true },
  { name: 'Robin Okafor', starred: true, isDefault: false },
  { name: 'Devika Rao', starred: false, isDefault: false },
]

const SHAPE = [
  { glyph: '⌄', name: 'Repository map', added: '+12', removed: '−3' },
  { glyph: '›', name: 'Imports', added: '+6', removed: '−2' },
]

const HUNKS = [
  { range: '−12,8 +12,9', key: 'H', on: false },
  { range: '−27,6 +28,9', key: 'L', on: true },
]

const INBOX = [
  { kind: 'ready', glyph: '✓', what: 'Ready to merge', reference: 'cli#40' },
  { kind: 'failed', glyph: '✕', what: 'Pipeline failed', reference: 'hooks!92' },
  { kind: 'reply', glyph: '↩', what: 'Ines replied to you', reference: 'cli#42' },
]

const FOUND = [
  { forge: 'GL', reference: '!214', title: 'Stream ledger exports', list: 'To review' },
  { forge: 'GH', reference: '#39', title: 'Export the config', list: 'Done' },
]

export function ReleaseArt({ visual }: { visual: Visual }) {
  if (visual === 'diff-layouts') {
    return (
      <Art label="Unified selected beside Inline and Split. On line 28, flush(row) is removed and flush(rows) is added below it.">
        <ul className="rel-rows rel-layouts">
          <li>
            <span className="rel-verdict on">Unified</span>
            <span className="rel-verdict">Inline</span>
            <span className="rel-verdict">Split</span>
          </li>
          <li className="rel-code rel-row-mono removed">
            <span className="rel-row-note">28</span>− flush(row)
          </li>
          <li className="rel-code rel-row-mono">
            <span className="rel-row-note">28</span>+ flush(rows)
          </li>
        </ul>
      </Art>
    )
  }
  if (visual === 'hide-files') {
    return (
      <Art label="Hide Files beside the count, 1 of 2 viewed. Under it, export.rs is checked and job.rs is still to read.">
        <ul className="rel-rows rel-files">
          <li>
            <span className="rel-row-note">1 of 2 viewed</span>
            <span className="rel-verdict">Hide Files</span>
          </li>
          {[
            { name: 'export.rs', viewed: true, added: 8, removed: 2 },
            { name: 'job.rs', viewed: false, added: 1, removed: 1 },
          ].map((file) => (
            <li key={file.name}>
              <span className={file.viewed ? 'rel-viewed on' : 'rel-viewed'}>{file.viewed && '✓'}</span>
              <span className="rel-row-mono">{file.name}</span>
              <span className="rel-shape-add">+{file.added}</span>
              <span className="rel-shape-del">−{file.removed}</span>
            </li>
          ))}
        </ul>
      </Art>
    )
  }
  if (visual === 'search') {
    return (
      <Art label="The header's Search field, with the command palette's keys on it. Under it, two requests the palette found: !214 on GitLab, Stream ledger exports, in To review, which is picked, and #39 on GitHub, Export the config, in Done.">
        <div className="rel-search">
          <p className="rel-field">
            <SearchIcon />
            <span>Search</span>
            <Keys keys={['⇧⌘P']} />
          </p>
          <ul className="rel-rows rel-found">
            {FOUND.map((f, i) => (
              <li key={f.reference} className={i === 0 ? 'on' : undefined}>
                <span className="forge-tag">{f.forge}</span>
                <span className="rel-two">
                  <span className="rel-row-main">{f.title}</span>
                  <span className="rel-found-where">
                    <span className="rel-row-mono">{f.reference}</span>
                    {f.list}
                  </span>
                </span>
              </li>
            ))}
          </ul>
        </div>
      </Art>
    )
  }
  if (visual === 'hunk-keys') {
    return (
      <Art label="Two hunks of a diff, the reader on the second. H is beside the first and L beside the second, the keys that move between them, and Go Back has its own key.">
        <ul className="rel-rows">
          {HUNKS.map((h) => (
            <li key={h.key} className={h.on ? 'rel-hunk on' : 'rel-hunk'}>
              <span className="rel-row-mono rel-row-main">
                <span className="rel-at">@@ </span>
                {h.range}
              </span>
              <Keys keys={[h.key]} />
            </li>
          ))}
          <li className="rel-hunk">
            <span className="rel-row-main rel-row-note">Go Back</span>
            <Keys keys={['⌘[']} />
          </li>
        </ul>
      </Art>
    )
  }
  if (visual === 'hunk-ask') {
    return (
      <Art label="A hunk's header with Ask and Explain at its end, over line 28 of the hunk. Under it, Check My Review, with 2 comments pending.">
        <ul className="rel-rows">
          <li>
            <span className="rel-row-mono quiet rel-row-main">
              <span className="rel-at">@@ </span>−27,6
            </span>
            <span className="rel-act">Ask</span>
            <span className="rel-act">Explain</span>
          </li>
          <li className="rel-code">
            <span className="rel-row-mono quiet">28</span>
            <span className="rel-row-mono rel-row-main">flush(rows)</span>
          </li>
          <li className="rel-wrap">
            <span className="rel-row-main">Check My Review</span>
            <span className="rel-row-note">2 pending</span>
          </li>
        </ul>
      </Art>
    )
  }
  if (visual === 'inbox') {
    return (
      <Art label="Three rows of the inbox, one for each request: cli#40 is ready to merge, the pipeline of hooks!92 failed, and Ines replied to you on cli#42.">
        <ul className="rel-rows">
          {INBOX.map((e) => (
            <li key={e.reference}>
              <span className={`rel-event ${e.kind}`} aria-hidden="true">
                {e.glyph}
              </span>
              <span className="rel-two">
                <span className="rel-row-main">{e.what}</span>
                <span className="rel-row-mono quiet">{e.reference}</span>
              </span>
            </li>
          ))}
        </ul>
      </Art>
    )
  }
  if (visual === 'kept-comment') {
    return (
      <Art label="Line 28 of a diff with a comment half written in the box under it: “Should the flush be optional, or”. Under the box are Start a Review and Comment.">
        <ul className="rel-rows">
          <li className="rel-code">
            <span className="rel-row-mono quiet">28</span>
            <span className="rel-row-mono rel-row-main">flush(rows)</span>
          </li>
          <li className="rel-draft">
            <span>Should the flush be optional, or</span>
          </li>
          <li className="rel-wrap rel-end">
            <span className="rel-verdict">Start a Review</span>
            <span className="rel-verdict on">Comment</span>
          </li>
        </ul>
      </Art>
    )
  }
  if (visual === 'agent-edits') {
    return (
      <Art label="The agent's steps: it edited src/feeder.rs and tests/feeder.rs, then ran cargo test, which passed.">
        <ol className="rel-steps">
          {STEPS.map(([verb, what], i) => (
            <li key={what}>
              <span className="rel-step-glyph" aria-hidden="true">
                {verb === 'Run' ? '›_' : '✎'}
              </span>
              <span className="rel-step-verb">{verb}</span>
              <span className="rel-step-what">{what}</span>
              {i === STEPS.length - 1 && (
                <span className="rel-step-ok" aria-hidden="true">
                  ✓
                </span>
              )}
            </li>
          ))}
        </ol>
      </Art>
    )
  }
  if (visual === 'reviewers') {
    return (
      <Art label="The reviewer picker. Maya Lindqvist and Robin Okafor are starred, so they sit at the top, and Maya is marked Default. Devika Rao is below them.">
        <ul className="rel-picks">
          {PICKED.map((p) => (
            <li key={p.name} className={p.starred ? 'on' : undefined}>
              <span className="rel-star" aria-hidden="true">
                {p.starred ? '★' : '☆'}
              </span>
              <span className="rel-pick-name">{p.name}</span>
              {p.isDefault && <span className="rel-default">Default</span>}
            </li>
          ))}
        </ul>
      </Art>
    )
  }
  if (visual === 'panes') {
    return (
      <Art label="The window in small: the sidebar on the left, the review card in the middle, and the Ask panel halfway through sliding in from the right.">
        <div className="rel-panes">
          <span className="rel-panes-side">
            <span className="rel-bar" style={{ width: '76%', background: 'var(--text-2)' }} />
            <span className="rel-bar" style={{ width: '58%', background: 'var(--text-3)' }} />
            <span className="rel-bar" style={{ width: '70%', background: 'var(--text-3)' }} />
          </span>
          <span className="rel-panes-card">
            <span className="rel-bar" style={{ width: '40%', background: 'var(--text)' }} />
            <span className="rel-bar" style={{ width: '72%', background: 'var(--text-2)' }} />
            <span className="rel-bar" style={{ width: '58%', background: 'var(--text-2)' }} />
          </span>
          <span className="rel-panes-slot">
            <span className="rel-panes-ask">
              <span className="rel-panes-dot" />
              <span className="rel-bar" style={{ width: '62%', background: 'var(--text-2)' }} />
              <span className="rel-panes-composer" />
            </span>
          </span>
        </div>
      </Art>
    )
  }
  if (visual === 'shape') {
    return (
      <Art label="The Shape tab's Repository map, open on src/feeder.rs with 18 lines added and 4 removed, and its Imports projection closed below it.">
        <div className="rel-shape">
          <p className="rel-shape-row">
            <span className="rel-shape-glyph" aria-hidden="true">
              {SHAPE[0]!.glyph}
            </span>
            <span className="rel-shape-name">{SHAPE[0]!.name}</span>
            <span className="rel-shape-add">{SHAPE[0]!.added}</span>
            <span className="rel-shape-del">{SHAPE[0]!.removed}</span>
          </p>
          <p className="rel-shape-file">
            <span>src/feeder.rs</span>
            <span className="rel-shape-add">+18</span>
            <span className="rel-shape-del">−4</span>
          </p>
          <p className="rel-shape-row">
            <span className="rel-shape-glyph" aria-hidden="true">
              {SHAPE[1]!.glyph}
            </span>
            <span className="rel-shape-name">{SHAPE[1]!.name}</span>
            <span className="rel-shape-add">{SHAPE[1]!.added}</span>
            <span className="rel-shape-del">{SHAPE[1]!.removed}</span>
          </p>
        </div>
      </Art>
    )
  }
  return (
    <Art label={`One window drawn in five of the themes, side by side: ${THEMES.map((t) => t.name).join(', ')}.`}>
      <div className="rel-window">
        {THEMES.map((t, i) => (
          <span key={t.name} className="rel-slice" style={{ background: t.bg }}>
            <span className="rel-titlebar" style={{ background: t.bar }}>
              {i === 0 && (
                <>
                  <span className="rel-dot" />
                  <span className="rel-dot" />
                  <span className="rel-dot" />
                </>
              )}
            </span>
            <span className="rel-lines">
              <span className="rel-bar" style={{ width: '80%', background: t.text }} />
              <span className="rel-bar" style={{ width: '60%', background: t.text, opacity: 0.45 }} />
              <span className="rel-bar" style={{ width: '90%', background: t.text, opacity: 0.45 }} />
              <span className="rel-pill" style={{ background: t.accent }} />
            </span>
          </span>
        ))}
      </div>
    </Art>
  )
}
