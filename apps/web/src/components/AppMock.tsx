import { useCallback, useEffect, useId, useMemo, useReducer, useRef, useState } from 'react'
import type { KeyboardEvent, ReactNode, RefObject } from 'react'
import { highlight } from '../lib/highlight'
import { useKeyLabel } from '../lib/keys'
import { useLocalBuild } from '../lib/platform'
import { accountOrder, accounts, inbox as inboxData, listLabels, reviews, shortRef } from './mockData'
import type { Account, Check, Comment, DiffFile, InboxEvent, ListId, Provider, Review, Standing } from './mockData'

const GROUP_ORDER = ['Today', 'Yesterday', 'This week', 'Older'] as const
const AGENTS = ['Cursor', 'Claude', 'opencode', 'pi'] as const

type FoldId = 'waiting' | 'snoozed'
type Filter = 'all' | 'ready' | 'needs' | 'waiting' | 'draft'
type Confirm = { id: string; kind: 'merge' | 'stack' }
type Line = { kind: 'row'; review: Review; inStack?: boolean } | { kind: 'stack'; name: string; parts: Review[] }

const EVERY_REVIEW = [...reviews.github, ...reviews.gitlab]
/** The account a made-up request belongs to, read off its id. */
export const providerOf = (r: Review): Provider => (r.id.startsWith('gl-') ? 'gitlab' : 'github')

/** Whether a request shows in its list: not held, and not waiting on its author. */
function shown(r: Review) {
  return !r.snooze && r.turn !== 'waiting'
}

/** Minutes in an age like "25m", "3h" or "1d", for ordering rows by recency. */
function ageMinutes(age: string) {
  const n = parseInt(age, 10)
  if (Number.isNaN(n)) return 0
  return age.endsWith('d') ? n * 1440 : age.endsWith('h') ? n * 60 : n
}

/** What a held row says: when it comes back, or that it was muted. */
function holdLine(r: Review, noun: string) {
  if (r.snooze === 'mute') return `Muted this ${noun}`
  if (r.snooze === 'change') return 'Snoozed until it changes'
  return `Snoozed until ${r.snooze?.until ?? ''}`
}

/** Which filter mark a standing falls under: quiet and held requests count as waiting. */
function filterOf(s: Standing | undefined): Filter {
  if (s === 'ready' || s === 'merged') return 'ready'
  if (s === 'needs') return 'needs'
  if (s === 'draft') return 'draft'
  return 'waiting'
}
const onYou = (r: Review) => r.standing === 'ready' || r.standing === 'needs' || r.standing === 'merged'
const rank: Record<Standing, number> = { merged: 0, ready: 0, needs: 1, quiet: 2, held: 3, waiting: 3, draft: 4 }
const word: Record<Standing, string> = {
  ready: 'ready',
  merged: 'merged',
  needs: 'needs you',
  waiting: 'waiting',
  quiet: 'quiet',
  held: 'held',
  draft: 'draft',
}

/**
 * The interactive window on the home page. Everything in it is made up. The page owns the account, and
 * whether both are in one list, so the headline can follow them.
 */
export function AppMock({
  provider,
  onProvider,
  combined,
  onCombined,
}: {
  provider: Provider
  onProvider: (p: Provider) => void
  /** All accounts is chosen: both accounts' requests in every list, over the account the page is on. */
  combined: boolean
  onCombined: (all: boolean) => void
}) {
  const [list, setList] = useState<ListId>('review')
  const [selectedId, setSelectedId] = useState(() => reviews[provider].find((r) => r.list === 'review' && shown(r))?.id ?? '')
  const [tabs, setTabs] = useState<string[]>([])
  const [chatOpen, setChatOpen] = useState(false)
  const [inboxOpen, setInboxOpen] = useState(false)
  const [events, setEvents] = useState(inboxData)
  const [read, setRead] = useState<Set<string>>(() => new Set())
  const [approved, setApproved] = useState<Set<string>>(() => new Set())
  const [filter, setFilter] = useState<Filter>('all')
  const [unfolded, setUnfolded] = useState<Set<string>>(() => new Set())
  const [changes, setChanges] = useState<Record<string, Partial<Review>>>({})
  const [confirm, setConfirm] = useState<Confirm>()
  const [walking, setWalking] = useState<Set<string>>(() => new Set())
  const [folds, setFolds] = useState<Set<FoldId>>(() => new Set())
  // What's been done to each request (files viewed, comments, a summary, the tab it was left on) stays
  // with the request while another is on show, and while the inbox sends you to the one you're on.
  const [states, setStates] = useState<Record<string, ReviewState>>({})
  const [asks, setAsks] = useState<Record<string, AskState>>({})
  // Set when a press sent you to a request (the inbox, a stack, "Go to"): its tab bar takes the keyboard.
  const [arrived, setArrived] = useState(false)
  const queueRef = useRef<HTMLDivElement>(null)
  const refocus = useRef<string | undefined>(undefined)
  const bellRef = useRef<HTMLButtonElement>(null)
  const askRef = useRef<HTMLButtonElement>(null)
  const chatRef = useRef<HTMLDivElement>(null)
  const stripRef = useRef<HTMLDivElement>(null)
  // Where the keyboard goes once a tab has gone from the strip: the one at this place, or the one on show.
  const stripFocus = useRef<{ at: number } | 'shown' | undefined>(undefined)
  const keyLabel = useKeyLabel()
  // ⌃1, ⌃2 and ⌃0 switch account while the window has the keyboard, on a Mac. Elsewhere the browser keeps the
  // combination (Chromium and Firefox take Alt+1 to 9 for tabs on Linux and Ctrl+1 to 9 on Windows, and a page
  // can't stop them), so the menu doesn't show a key it couldn't take.
  const mac = !!useLocalBuild()?.startsWith('macos')
  // Bumped when a key picks an account, so the menu it was pressed over closes as a press on an item does.
  const [shut, setShut] = useState(0)

  const all = useMemo(
    () => (combined ? EVERY_REVIEW : reviews[provider]).map((r) => ({ ...r, ...changes[r.id] })),
    [provider, combined, changes],
  )
  const byId = (id: string) => all.find((r) => r.id === id)
  const inList = all.filter((r) => r.list === list)
  const noun = combined ? 'request' : accounts[provider].noun
  const byAge = (rows: Review[]) => (combined ? [...rows].sort((a, b) => ageMinutes(a.age) - ageMinutes(b.age)) : rows)
  const came = inList.filter((r) => r.turn === 'came' && !r.snooze).sort((a, b) => ageMinutes(a.age) - ageMinutes(b.age))
  const waiting = inList.filter((r) => r.turn === 'waiting' && !r.snooze)
  const held = inList.filter((r) => r.snooze)
  const listed = inList.filter((r) => !r.turn && !r.snooze)
  const mutedCount = held.filter((r) => r.snooze === 'mute').length
  const heldLabel = mutedCount === 0 ? `${held.length} snoozed` : held.length === mutedCount ? `${mutedCount} muted` : `${held.length - mutedCount} snoozed, ${mutedCount} muted`
  const selected = byId(selectedId) ?? inList[0]
  const news = combined ? [...events.github, ...events.gitlab].sort((a, b) => ageMinutes(a.when) - ageMinutes(b.when)) : events[provider]
  const fresh = news.filter((e) => e.fresh).length
  const grouped = (g: (typeof GROUP_ORDER)[number]) => byAge(listed.filter((r) => r.group === g))

  function select(r: Review) {
    setSelectedId(r.id)
    setConfirm(undefined)
    setRead((prev) => new Set(prev).add(r.id))
  }
  function keep(r: Review) {
    select(r)
    setTabs((prev) => (prev.includes(r.id) ? prev : [...prev, r.id]))
  }
  function open(r: Review) {
    setList(r.list)
    setFilter('all')
    if (r.stack) setUnfolded((prev) => new Set(prev).add(r.stack ?? ''))
    select(r)
  }
  /** Opens a request that a press elsewhere named, with the keyboard on its tab bar and, if given, on that tab. */
  function arrive(r: Review, tab?: ReviewTab) {
    open(r)
    if (tab) patchState(r, { tab })
    setArrived(true)
  }
  function showAll() {
    onCombined(true)
    setInboxOpen(false)
  }
  function switchAccount(next: Provider) {
    setInboxOpen(false)
    // The account already on show: nothing moves, least of all what's open.
    if (next === provider && !combined) return
    onCombined(false)
    onProvider(next)
    // Leaving All Accounts keeps the request on show when it's from the account chosen.
    const stays = selected && providerOf(selected) === next ? selected : undefined
    const first = reviews[next].map((r) => ({ ...r, ...changes[r.id] })).find((r) => r.list === list && shown(r))
    const target = stays ?? first
    if (target) select(target)
  }
  function switchList(next: ListId) {
    setList(next)
    setFilter('all')
    const first = all.find((r) => r.list === next && shown(r))
    if (first) select(first)
  }
  function change(id: string, patch: Partial<Review>) {
    setChanges((prev) => ({ ...prev, [id]: { ...prev[id], ...patch } }))
  }
  function toggleFold(id: FoldId) {
    const inFold = id === 'waiting' ? waiting : held
    if (folds.has(id) && selected && inFold.some((r) => r.id === selected.id)) {
      const first = came[0] ?? listed[0]
      if (first) select(first)
    }
    setFolds((prev) => {
      const next = new Set(prev)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  }
  function reviewAgain(r: Review) {
    refocus.current = r.id
    select(r)
    change(r.id, { turn: 'came', movedBack: true, reason: 'You moved this back', age: 'now' })
  }
  function unsnooze(r: Review) {
    refocus.current = r.id
    select(r)
    change(r.id, { snooze: undefined })
  }

  useEffect(() => {
    if (!refocus.current) return
    queueRef.current?.querySelector<HTMLButtonElement>(`[data-id="${refocus.current}"]`)?.focus()
    refocus.current = undefined
  })

  // A tab that's gone from the strip takes the keyboard with it: it goes on to the next one.
  useEffect(() => {
    const to = stripFocus.current
    if (!to) return
    stripFocus.current = undefined
    const els = [...(stripRef.current?.querySelectorAll<HTMLElement>('[role="tab"]') ?? [])]
    const el = to === 'shown' ? els.find((e) => e.getAttribute('aria-selected') === 'true') : els[Math.min(to.at, els.length - 1)]
    ;(el ?? queueRef.current?.querySelector<HTMLElement>('.row.active'))?.focus()
  })

  // Opening Ask puts the keyboard in it, as the app does; closing it gives the keyboard back to the button.
  const asked = useRef(false)
  useEffect(() => {
    if (chatOpen) chatRef.current?.querySelector<HTMLElement>('select')?.focus()
    else if (asked.current) askRef.current?.focus()
    asked.current = chatOpen
  }, [chatOpen])

  const patchState = useCallback((r: Review, p: Partial<ReviewState> | ((s: ReviewState) => Partial<ReviewState>)) => {
    setStates((prev) => {
      const s = prev[r.id] ?? freshState(r)
      return { ...prev, [r.id]: { ...s, ...(typeof p === 'function' ? p(s) : p) } }
    })
  }, [])
  const initial = useMemo(() => (selected ? freshState(selected) : undefined), [selected?.id])
  const stateOf = selected ? (states[selected.id] ?? initial) : undefined

  // The rows in the order they're drawn, for j and k.
  const lines = useMemo(() => {
    if (list !== 'mine') return [] as Line[]
    const mine = all.filter((r) => r.list === 'mine')
    if (filter !== 'all') return mine.filter((r) => filterOf(r.standing) === filter).map((review): Line => ({ kind: 'row', review }))
    const stacks = new Map<string, Review[]>()
    for (const r of mine) if (r.stack) stacks.set(r.stack, [...(stacks.get(r.stack) ?? []), r])
    const placed: Line[] = []
    const seen = new Set<string>()
    const sorted = [...mine].sort((a, b) => rank[a.standing ?? 'waiting'] - rank[b.standing ?? 'waiting'])
    for (const r of sorted) {
      if (!r.stack) placed.push({ kind: 'row', review: r })
      else if (!seen.has(r.stack)) {
        seen.add(r.stack)
        placed.push({ kind: 'stack', name: r.stack, parts: stacks.get(r.stack) ?? [] })
      }
    }
    return placed
  }, [all, list, filter])

  function visibleParts(name: string, parts: Review[]) {
    if (unfolded.has(name)) return parts
    return parts.filter((p) => onYou(p) || p.id === selected?.id)
  }

  const ordered: Review[] =
    list === 'mine'
      ? lines.flatMap((l) => (l.kind === 'row' ? [l.review] : visibleParts(l.name, l.parts)))
      : [
          ...came,
          ...GROUP_ORDER.flatMap(grouped),
          ...(folds.has('waiting') ? waiting : []),
          ...(folds.has('snoozed') ? held : []),
        ]

  function onQueueKey(e: KeyboardEvent<HTMLDivElement>) {
    if (e.metaKey || e.ctrlKey || e.altKey) return
    if (list === 'mine' && (e.key === 'ArrowRight' || e.key === 'ArrowLeft')) {
      e.preventDefault()
      setUnfolded(e.key === 'ArrowRight' ? new Set(lines.flatMap((l) => (l.kind === 'stack' ? [l.name] : []))) : new Set())
      return
    }
    const step = e.key === 'j' || e.key === 'ArrowDown' ? 1 : e.key === 'k' || e.key === 'ArrowUp' ? -1 : 0
    if (!step || !selected) return
    e.preventDefault()
    const next = ordered[ordered.findIndex((r) => r.id === selected.id) + step]
    if (next) {
      select(next)
      queueRef.current?.querySelector<HTMLButtonElement>(`[data-id="${next.id}"]`)?.focus()
    }
  }

  const rowProps = (r: Review, inStack?: boolean) => ({
    review: r,
    forge: combined ? providerOf(r) : undefined,
    inStack,
    active: r.id === selected?.id,
    unread: !!r.unread && !read.has(r.id),
    onSelect: () => select(r),
    onKeep: () => keep(r),
  })

  const counts: Record<ListId, number | undefined> = {
    review: all.filter((r) => r.list === 'review' && r.turn !== 'waiting' && !r.snooze).length,
    reviewed: all.filter((r) => r.list === 'reviewed').length,
    mine: all.filter((r) => r.list === 'mine' && onYou(r) && r.standing !== 'merged').length,
    done: undefined,
  }

  const openTabs = tabs.map(byId).filter((r): r is Review => !!r)
  const preview = selected && !tabs.includes(selected.id) ? selected : undefined

  return (
    <figure
      className="window"
      aria-label="An interactive illustration of the Mrow window, filled with made-up requests"
      onKeyDown={(e) => {
        if (!mac || !e.ctrlKey || e.metaKey || e.altKey || e.shiftKey || e.defaultPrevented) return
        const at = ['Digit1', 'Digit2'].indexOf(e.code)
        if (at < 0 && e.code !== 'Digit0') return
        e.preventDefault()
        setShut((n) => n + 1)
        if (at >= 0) switchAccount(accountOrder[at] ?? provider)
        else showAll()
        // The row or button that had the keyboard may be gone with the old account's list.
        e.currentTarget.querySelector<HTMLElement>('.picker-btn')?.focus()
      }}
    >
      <div className="window-bar">
        <span className="lights" aria-hidden="true">
          <i />
          <i />
          <i />
        </span>
        <div className="tabstrip" role="tablist" aria-label="Open reviews" ref={stripRef}>
          {openTabs.map((r) => (
            <span key={r.id} className={r.id === selected?.id ? 'tab on' : 'tab'}>
              <button role="tab" aria-selected={r.id === selected?.id} onClick={() => open(r)}>
                <b>{r.number}</b> {r.title}
              </button>
              <button
                className="tab-close"
                aria-label={`Close ${r.number}`}
                onClick={() => {
                  stripFocus.current = { at: tabs.indexOf(r.id) }
                  setTabs((prev) => prev.filter((id) => id !== r.id))
                }}
              >
                <CloseIcon />
              </button>
            </span>
          ))}
          {preview && (
            <span className="tab on preview" title="A preview. Double-click a row or this tab, or press Return on this tab, to keep it.">
              <button
                role="tab"
                aria-selected="true"
                onDoubleClick={() => keep(preview)}
                onClick={() => {}}
                onKeyDown={(e) => {
                  if (e.key !== 'Enter') return
                  e.preventDefault()
                  stripFocus.current = 'shown'
                  keep(preview)
                }}
              >
                <b>{preview.number}</b> {preview.title}
              </button>
            </span>
          )}
        </div>
        <button
          ref={askRef}
          className={chatOpen ? 'bar-btn on' : 'bar-btn'}
          aria-pressed={chatOpen}
          onClick={() => setChatOpen((v) => !v)}
          title={`Ask an agent (${keyLabel('⌘L')})`}
        >
          <ChatIcon />
          <span>Ask</span>
        </button>
      </div>

      <div className={chatOpen ? 'window-body with-chat' : 'window-body'}>
        <aside className="sidebar">
          <div className="sidebar-head">
            <AccountPicker account={accounts[provider]} all={combined} onChange={switchAccount} onAll={showAll} keys={mac} shut={shut} />
            <button
              ref={bellRef}
              className={inboxOpen ? 'bell on' : 'bell'}
              aria-expanded={inboxOpen}
              aria-label={fresh ? `Inbox, ${fresh} new` : 'Inbox'}
              title={`Inbox (${keyLabel('⇧⌘I')})`}
              onClick={() => setInboxOpen((v) => !v)}
            >
              <BellIcon />
              {fresh > 0 && <span className="bell-count">{fresh}</span>}
            </button>
          </div>

          <div className="list-bar" role="tablist" aria-label="Lists">
            {(Object.keys(listLabels) as ListId[]).map((id) => (
              <button key={id} role="tab" aria-selected={list === id} className="list-bar-item" onClick={() => switchList(id)}>
                {listLabels[id]}
                {counts[id] !== undefined && <span className="count">{counts[id]}</span>}
              </button>
            ))}
          </div>

          <div className="filter" aria-hidden="true">
            <SearchIcon />
            <span>Filter {noun}s</span>
            <kbd>{keyLabel('⌘K')}</kbd>
          </div>

          {list === 'mine' && (
            <div className="marks" role="group" aria-label="Show">
              {(['all', 'ready', 'needs', 'waiting', 'draft'] as Filter[]).map((f) => {
                const n = all.filter((r) => r.list === 'mine' && filterOf(r.standing) === f).length
                const label = { all: 'All', ready: 'Ready to merge', needs: 'Needs you', waiting: 'Waiting', draft: 'Draft' }[f]
                return (
                  <button
                    key={f}
                    className="mark-filter"
                    aria-pressed={filter === f}
                    aria-label={f === 'all' ? 'All' : `${label}, ${n}`}
                    title={label}
                    onClick={() => setFilter(f)}
                  >
                    {f === 'all' ? 'All' : <><StandingMark standing={f === 'needs' ? 'needs' : f} />{n}</>}
                  </button>
                )
              })}
            </div>
          )}

          <div className="queue" ref={queueRef} onKeyDown={onQueueKey}>
            {list !== 'mine' && came.length > 0 && (
              <section className="queue-group">
                <h4>Changes came in</h4>
                {came.map((r) => (
                  <QueueRow key={r.id} {...rowProps(r)} />
                ))}
              </section>
            )}
            {list !== 'mine' &&
              GROUP_ORDER.map((g) => {
                const rows = grouped(g)
                if (!rows.length) return null
                return (
                  <section key={g} className="queue-group">
                    <h4>{g}</h4>
                    {rows.map((r) => (
                      <QueueRow key={r.id} {...rowProps(r)} />
                    ))}
                  </section>
                )
              })}
            {list !== 'mine' && waiting.length > 0 && (
              <Fold id="waiting" label={`Waiting on authors ${waiting.length}`} open={folds.has('waiting')} onToggle={() => toggleFold('waiting')}>
                {waiting.map((r) => (
                  <HeldRow
                    key={r.id}
                    {...rowProps(r)}
                    line="No new commits"
                    verb="Review again"
                    icon={<RefreshIcon />}
                    onAct={() => reviewAgain(r)}
                  />
                ))}
              </Fold>
            )}
            {list !== 'mine' && held.length > 0 && (
              <Fold id="snoozed" label={heldLabel} open={folds.has('snoozed')} onToggle={() => toggleFold('snoozed')}>
                {held.map((r) => (
                  <HeldRow
                    key={r.id}
                    {...rowProps(r)}
                    line={holdLine(r, accounts[providerOf(r)].noun)}
                    verb={r.snooze === 'mute' ? 'Unmute' : 'Unsnooze'}
                    icon={<UndoIcon />}
                    onAct={() => unsnooze(r)}
                  />
                ))}
              </Fold>
            )}
            {list === 'mine' && filter !== 'all' && (
              <section className="queue-group">
                {lines.map((l) => l.kind === 'row' && <QueueRow key={l.review.id} {...rowProps(l.review)} />)}
              </section>
            )}
            {list === 'mine' &&
              filter === 'all' &&
              (
                [
                  ['Your move', (s: Standing) => s === 'ready' || s === 'needs' || s === 'merged'],
                  ['Waiting on reviewers', (s: Standing) => s === 'waiting' || s === 'quiet' || s === 'held'],
                  ['Drafts', (s: Standing) => s === 'draft'],
                ] as const
              ).map(([title, fits]) => {
                const here = lines.filter((l) => {
                  const lead = l.kind === 'row' ? l.review : [...l.parts].sort((a, b) => rank[a.standing ?? 'waiting'] - rank[b.standing ?? 'waiting'])[0]
                  return lead && fits(lead.standing ?? 'waiting')
                })
                if (!here.length) return null
                return (
                  <section key={title} className="queue-group">
                    <h4>{title}</h4>
                    {here.map((l) =>
                      l.kind === 'row' ? (
                        <QueueRow key={l.review.id} {...rowProps(l.review)} />
                      ) : (
                        <StackGroup
                          key={l.name}
                          name={l.name}
                          parts={l.parts}
                          shown={visibleParts(l.name, l.parts)}
                          open={unfolded.has(l.name)}
                          onToggle={() =>
                            setUnfolded((prev) => {
                              const next = new Set(prev)
                              if (next.has(l.name)) next.delete(l.name)
                              else next.add(l.name)
                              return next
                            })
                          }
                          row={(r) => <QueueRow key={r.id} {...rowProps(r, true)} />}
                        />
                      ),
                    )}
                  </section>
                )
              })}
          </div>
        </aside>

        {inboxOpen && (
          <Inbox
            events={news}
            find={byId}
            forges={combined}
            onOpen={(e) => {
              const r = byId(e.review)
              const seen = (rows: InboxEvent[]) => rows.map((x) => (x.id === e.id ? { ...x, fresh: false } : x))
              setEvents((prev) => ({ github: seen(prev.github), gitlab: seen(prev.gitlab) }))
              setInboxOpen(false)
              // The row opens the thing that changed, on the request that's open or the one it names.
              if (r) arrive(r, e.opens)
              else bellRef.current?.focus()
            }}
            onDoneAll={() => setEvents((prev) => (combined ? { github: [], gitlab: [] } : { ...prev, [provider]: [] }))}
            onClose={(refocus) => {
              setInboxOpen(false)
              if (refocus) bellRef.current?.focus()
            }}
            bell={bellRef}
          />
        )}

        {selected && stateOf && (
          <Detail
            key={selected.id}
            review={selected}
            all={all}
            state={stateOf}
            patch={(p) => patchState(selected, p)}
            arrived={arrived}
            onArrived={() => setArrived(false)}
            account={accounts[providerOf(selected)]}
            approved={approved.has(selected.id)}
            onApprove={() =>
              setApproved((prev) => {
                const next = new Set(prev)
                if (next.has(selected.id)) next.delete(selected.id)
                else next.add(selected.id)
                return next
              })
            }
            confirm={confirm?.id === selected.id ? confirm.kind : undefined}
            walking={!!selected.stack && walking.has(selected.stack)}
            onAsk={(kind) => setConfirm({ id: selected.id, kind })}
            onCancel={() => setConfirm(undefined)}
            onMerge={(kind) => {
              setConfirm(undefined)
              change(selected.id, { standing: 'merged', step: 'Merged · it moves to Done on the next refresh' })
              if (kind === 'stack' && selected.stack) setWalking((prev) => new Set(prev).add(selected.stack ?? ''))
            }}
            onStopWalk={() =>
              setWalking((prev) => {
                const next = new Set(prev)
                next.delete(selected.stack ?? '')
                return next
              })
            }
            onAutoMerge={(on) => {
              const step = EVERY_REVIEW.find((r) => r.id === selected.id)?.step ?? ''
              change(selected.id, { step: on ? `Auto-merge on · ${lower(step)}` : step })
            }}
            onReady={() => change(selected.id, { standing: 'waiting', step: 'No reviewers yet', draft: false, why: 'Ask someone to review it.' })}
            onGo={(r) => arrive(r)}
          />
        )}

        {chatOpen && selected && (
          <div className="window-chat" ref={chatRef}>
            <AskChat
              key={selected.id}
              review={selected}
              account={accounts[providerOf(selected)]}
              compact
              saved={asks[selected.id]}
              landed={landedOf(stateOf?.threads ?? [])}
              onKeep={(a) => setAsks((prev) => ({ ...prev, [selected.id]: a }))}
              onSend={(line, body, held) => patchState(selected, (s) => addAsked(selected, s, line, body, held))}
              onClose={() => setChatOpen(false)}
            />
          </div>
        )}
      </div>
    </figure>
  )
}

const lower = (s: string) => s.charAt(0).toLowerCase() + s.slice(1)

export function QueueRow({
  review,
  forge,
  inStack,
  active,
  unread,
  onSelect,
  onKeep,
}: {
  review: Review
  /** The account it's from, marked on the row while both accounts share the list. */
  forge?: Provider
  inStack?: boolean
  active: boolean
  unread: boolean
  onSelect: () => void
  onKeep: () => void
}) {
  const mine = review.list === 'mine'
  // A review's row says why it's here only when that's news: asked again, new commits, moved back.
  const newsy = review.again || review.turn === 'came' || review.movedBack
  const line = mine ? review.step : newsy ? review.reason : undefined
  const tone = mine ? `step-${review.standing}` : newsy ? 'step-again' : ''
  return (
    <button
      className={`row${active ? ' active' : ''}${inStack ? ' in-stack' : ''}`}
      aria-current={active ? 'true' : undefined}
      data-id={review.id}
      onClick={onSelect}
      onDoubleClick={onKeep}
    >
      <span className={unread ? 'dot on' : 'dot'}>{unread && <span className="sr-only">Changed since you last looked. </span>}</span>
      <span className="row-main">
        <span className="row-top">
          <span className="row-title">{review.title}</span>
          <span className={review.stale ? 'row-age stale' : 'row-age'}>{review.age}</span>
        </span>
        {line && <span className={`row-line ${tone}`}>{line}</span>}
        <span className="row-sub">
          {forge && <ForgeTag provider={forge} />}
          <span className="row-ref">{shortRef(review)}</span>
          {!mine && <span className="row-author">{review.author}</span>}
          {review.draft && !mine && <span className="row-draft">Draft</span>}
          <span className="spacer" />
          {mine && review.standing ? <StandingMark standing={review.standing} /> : <PipelineDot pipeline={review.pipeline} />}
        </span>
      </span>
    </button>
  )
}

/** A section set like the list's headings that opens on a press: the requests held back from To review. */
function Fold({ id, label, open, onToggle, children }: { id: string; label: string; open: boolean; onToggle: () => void; children: ReactNode }) {
  const panel = useId()
  return (
    <section className="queue-group fold" data-fold={id}>
      <button className="fold-head" aria-expanded={open} aria-controls={panel} onClick={onToggle}>
        <Chevron className={open ? 'chev open' : 'chev'} />
        <span>{label}</span>
      </button>
      <div id={panel} hidden={!open}>
        {children}
      </div>
    </section>
  )
}

/** A request in an open fold: quieter than a list row, with what happened since and the button that moves it back. */
function HeldRow({
  review,
  active,
  line,
  verb,
  icon,
  onSelect,
  onKeep,
  onAct,
}: {
  review: Review
  active: boolean
  line: string
  verb: string
  icon: ReactNode
  onSelect: () => void
  onKeep: () => void
  onAct: () => void
}) {
  return (
    <div className={active ? 'held on' : 'held'}>
      <button
        className={`row quiet-row${active ? ' active' : ''}`}
        aria-current={active ? 'true' : undefined}
        data-id={review.id}
        onClick={onSelect}
        onDoubleClick={onKeep}
      >
        <span className="dot" />
        <span className="row-main">
          <span className="row-title">{review.title}</span>
          <span className="row-sub">
            <span className="row-ref">{shortRef(review)}</span>
            <span className="held-line">· {line}</span>
          </span>
        </span>
      </button>
      <button className="quiet-btn held-act" aria-label={`${verb}: ${review.title}`} title={verb} onClick={onAct}>
        {icon}
      </button>
    </div>
  )
}

export function StackGroup({
  name,
  parts,
  shown,
  open,
  onToggle,
  row,
}: {
  name: string
  parts: Review[]
  shown: Review[]
  open: boolean
  onToggle: () => void
  row: (r: Review) => ReactNode
}) {
  const hidden = parts.filter((p) => !shown.includes(p))
  const head = useRef<HTMLButtonElement>(null)
  const tally = Object.entries(
    hidden.reduce<Record<string, number>>((acc, p) => {
      const w = word[p.standing ?? 'waiting']
      acc[w] = (acc[w] ?? 0) + 1
      return acc
    }, {}),
  )
    .map(([w, n]) => `${n} ${w}`)
    .join(', ')
  return (
    <div className="stack">
      <button ref={head} className="stack-head" aria-expanded={open} onClick={onToggle}>
        <Chevron className={open ? 'chev open' : 'chev'} />
        <span className="stack-name">{name}</span>
        <span className="stack-of">stack of {parts.length}</span>
      </button>
      <div className="stack-parts">
        {shown.map(row)}
        {!open && hidden.length > 0 && (
          <button
            className="stack-more"
            onClick={() => {
              onToggle()
              // It's gone once the rest are showing.
              head.current?.focus()
            }}
          >
            {hidden.length} more · {tally}
          </button>
        )}
      </div>
    </div>
  )
}

function Inbox({
  events,
  find,
  forges,
  onOpen,
  onDoneAll,
  onClose,
  bell,
}: {
  events: InboxEvent[]
  find: (id: string) => Review | undefined
  forges?: boolean
  onOpen: (e: InboxEvent) => void
  onDoneAll: () => void
  /** Closes it, putting focus back on the bell unless the click went somewhere else. */
  onClose: (refocus: boolean) => void
  bell: RefObject<HTMLButtonElement | null>
}) {
  const ref = useRef<HTMLDivElement>(null)
  const closer = useRef<HTMLButtonElement>(null)
  const close = useRef(onClose)
  useEffect(() => {
    close.current = onClose
  })
  useEffect(() => {
    ref.current?.querySelector<HTMLElement>('button')?.focus()
    const away = (e: PointerEvent) => {
      const t = e.target as Node
      if (!ref.current?.contains(t) && !bell.current?.contains(t)) close.current(false)
    }
    document.addEventListener('pointerdown', away)
    return () => document.removeEventListener('pointerdown', away)
  }, [bell])
  return (
    <div
      className="inbox-pop"
      role="dialog"
      aria-label="Inbox"
      ref={ref}
      onKeyDown={(e) => {
        if (e.key === 'Escape') onClose(true)
      }}
    >
      <div className="inbox-head">
        <span>Inbox</span>
        {events.length > 0 && (
          <button
            className="quiet-btn"
            onClick={() => {
              // It's gone once there's nothing left to mark.
              closer.current?.focus()
              onDoneAll()
            }}
          >
            Mark All Done
          </button>
        )}
        <button ref={closer} className="icon-btn" aria-label="Close the inbox" onClick={() => onClose(true)}>
          <CloseIcon />
        </button>
      </div>
      {events.length === 0 ? (
        <p className="inbox-empty">Nothing new. What changes after the next refresh shows up here.</p>
      ) : (
        <InboxList events={events} find={find} forges={forges} onOpen={onOpen} />
      )}
    </div>
  )
}

/** The inbox's rows: one per request, leading with the change that matters most and naming the rest. */
export function InboxList({
  events,
  find,
  forges,
  onOpen,
}: {
  events: InboxEvent[]
  find: (id: string) => Review | undefined
  /** Mark each row with its account, as the app does once both are in one list. */
  forges?: boolean
  onOpen?: (e: InboxEvent) => void
}) {
  return (
    <div className="inbox-list">
      {(
        [
          ['New', events.filter((e) => e.fresh)],
          ['Earlier', events.filter((e) => !e.fresh)],
        ] as const
      ).map(
        ([title, rows]) =>
          rows.length > 0 && (
            <section key={title}>
              <h4>{title}</h4>
              {rows.map((e) => {
                const r = find(e.review)
                const body = (
                  <>
                    <span className={e.fresh ? 'dot on' : 'dot'} />
                    <span className="inbox-main">
                      <span className="inbox-top">
                        <span className={`inbox-what tone-${e.tone}`}>{e.what}</span>
                        <span className="row-age">{e.when}</span>
                      </span>
                      <span className="inbox-title">{r?.title}</span>
                      <span className="inbox-sub">
                        {forges && r && <ForgeTag provider={providerOf(r)} />}
                        <span className="row-ref">{r && shortRef(r)}</span>
                        {e.more && <span className="inbox-more">{e.more}</span>}
                      </span>
                    </span>
                  </>
                )
                return onOpen ? (
                  <button key={e.id} className="inbox-row" onClick={() => onOpen(e)}>
                    {body}
                  </button>
                ) : (
                  <div key={e.id} className="inbox-row">
                    {body}
                  </div>
                )
              })}
            </section>
          ),
      )}
    </div>
  )
}

export type ReviewTab = 'overview' | 'changes' | 'conversation'
export type Verdict = 'Comment' | 'Request Changes' | 'Approve'
/** A thread on a line of a file, or a comment on the whole request. */
export type Thread = { id: string; file?: string; fileIndex?: number; /** Where the line stands in its file's lines. */ at?: number; line?: number; comments: Comment[]; resolvable: boolean; resolved: boolean }

const TABS: [ReviewTab, string][] = [
  ['overview', 'Overview'],
  ['changes', 'Changes'],
  ['conversation', 'Conversation'],
]
const VERDICTS: Verdict[] = ['Comment', 'Request Changes', 'Approve']

/** What a visitor has done to one request. It outlasts the request being on show. */
type ReviewState = {
  tab: ReviewTab
  viewed: Set<string>
  threads: Thread[]
  /** The Finish Review summary, and the comment box's text, not yet sent. */
  summary: string
  composing: string
  askedChanges: boolean
  /** Numbers the threads added, so one never takes the id of another that was deleted. */
  serial: number
}
const freshState = (r: Review): ReviewState => ({ tab: 'overview', viewed: new Set(), threads: threadsOf(r), summary: '', composing: '', askedChanges: false, serial: 0 })

/**
 * A comment Ask drafted, put in the request as the app puts it: on the line it was written for, or
 * on the request when that line isn't in the diff. Held, it waits for Finish Review.
 */
function addAsked(r: Review, s: ReviewState, line: number, body: string, held: boolean): Partial<ReviewState> {
  const comment: Comment = { author: 'You', when: held ? '' : 'just now', body, pending: held, asked: true }
  const fi = r.files.length > 0 ? 0 : -1
  // The line a draft was written for is a line of the new code: on the new side, where a deleted line and the
  // one that replaced it share a number, it's the added one (or a line left as it was), never the deletion.
  const li = r.files[0]?.lines.findIndex((l) => l.kind !== 'del' && l.new === line) ?? -1
  const id = fi >= 0 && li >= 0 ? `${fi}-${li}` : undefined
  const there = s.threads.find((t) => t.id === id)
  if (there) return { threads: s.threads.map((t) => (t === there ? { ...t, comments: [...t.comments, comment] } : t)) }
  const thread: Thread =
    id && r.files[0]
      ? { id, file: r.files[0].path, fileIndex: fi, at: li, line, comments: [comment], resolvable: false, resolved: false }
      : { id: `n${s.serial}`, comments: [comment], resolvable: false, resolved: false }
  return { threads: [...s.threads, thread], serial: s.serial + (id ? 0 : 1) }
}

/**
 * What became of the comment Ask drafted and held, as the review says: still held, sent with the
 * review (its pending mark gone), or deleted from it.
 */
function landedOf(threads: Thread[]): Landed {
  const c = threads.flatMap((t) => t.comments).find((x) => x.asked)
  return { state: !c ? 'gone' : c.pending ? 'held' : 'posted', body: c?.body }
}
/** `body` is the comment's words now, which Finish Review may have edited. */
type Landed = { state: 'held' | 'posted' | 'gone'; body?: string }

/** A review's threads, those on lines first, as the Conversation tab lists them. */
export function threadsOf(r: Review): Thread[] {
  const out: Thread[] = []
  r.files.forEach((f, fi) =>
    f.lines.forEach((l, li) => {
      if (l.thread) out.push({ id: `${fi}-${li}`, file: f.path, fileIndex: fi, at: li, line: l.new ?? l.old, comments: l.thread, resolvable: true, resolved: !!l.resolved })
    }),
  )
  r.conversation.forEach((c, i) => out.push({ id: `c${i}`, comments: [c], resolvable: false, resolved: false }))
  return out
}
export const pendingIn = (threads: Thread[]) => threads.reduce((n, t) => n + t.comments.filter((c) => c.pending).length, 0)

function Detail({
  review,
  all,
  state,
  patch,
  arrived,
  onArrived,
  account,
  approved,
  onApprove,
  confirm,
  walking,
  onAsk,
  onCancel,
  onMerge,
  onStopWalk,
  onAutoMerge,
  onReady,
  onGo,
}: {
  review: Review
  all: Review[]
  /** What's been done here, kept by the window so it outlasts this being on show. */
  state: ReviewState
  patch: (p: Partial<ReviewState> | ((s: ReviewState) => Partial<ReviewState>)) => void
  /** A press elsewhere sent you here: the tab bar takes the keyboard, once. */
  arrived: boolean
  onArrived: () => void
  account: Account
  approved: boolean
  onApprove: () => void
  confirm?: Confirm['kind']
  walking: boolean
  onAsk: (kind: Confirm['kind']) => void
  onCancel: () => void
  onMerge: (kind: Confirm['kind']) => void
  onStopWalk: () => void
  onAutoMerge: (on: boolean) => void
  onReady: () => void
  onGo: (r: Review) => void
}) {
  const id = useId()
  const { tab, viewed, threads, summary, askedChanges } = state
  const [panel, setPanel] = useState(false)
  // The file J and K are on, and a jump to make once the Changes tab is showing.
  const [file, setFile] = useState<number>()
  const [jump, setJump] = useState<{ file: number }>()
  // A held comment whose editor is to open, once it's on screen (see `editHeld`).
  const [editing, setEditing] = useState<{ thread: string; index: number; n: number }>()
  const [reveal, setReveal] = useState<{ file: number; line: number; n: number }>()
  const changesRef = useRef<HTMLDivElement>(null)
  const reviewRef = useRef<HTMLButtonElement>(null)
  const rootRef = useRef<HTMLDivElement>(null)
  const edits = useRef(0)

  // Where the keyboard goes once the screen has changed under it: a press that moves to another tab
  // or closes the panel it was in leaves focus on nothing, so it's put on what came of it.
  const [, render] = useReducer((n: number) => n + 1, 0)
  const next = useRef<'tab' | 'pane' | 'review' | { file: number } | undefined>(undefined)
  const focusAfter = (to: 'tab' | 'pane' | 'review' | { file: number }) => {
    next.current = to
    render()
  }
  useEffect(() => {
    const to = next.current
    if (!to) return
    next.current = undefined
    const root = rootRef.current
    const bar = () => root?.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]')
    const el =
      to === 'tab'
        ? bar()
        : to === 'pane'
          ? document.getElementById(`${id}-${tab}`)
          : to === 'review'
            ? (root?.querySelector<HTMLElement>('.review-btn') ?? root?.querySelector<HTMLElement>('.approve-btn') ?? bar())
            : root?.querySelector<HTMLElement>(`[data-file="${to.file}"]`)
    el?.focus({ preventScroll: typeof to === 'object' })
  })
  useEffect(() => {
    if (!arrived) return
    onArrived()
    focusAfter('tab')
  }, [arrived])

  const mine = review.list === 'mine'
  const open = review.list !== 'done' && review.standing !== 'merged'
  const pending = pendingIn(threads)
  const reviews = open && (!mine || pending > 0)
  const approves = open && !mine

  const setTab = (t: ReviewTab) => patch({ tab: t })
  /** Shows a tab from something that was pressed on another one, which is hidden now, and so can't keep the keyboard. */
  const showTab = (t: ReviewTab) => {
    setTab(t)
    focusAfter('pane')
  }

  useEffect(() => {
    const pane = changesRef.current
    const el = jump && pane?.querySelector<HTMLElement>(`[data-file="${jump.file}"]`)
    if (pane && el) pane.scrollTop = el.offsetTop - 12
  }, [jump])

  function goFile(i: number) {
    setTab('changes')
    setFile(i)
    setJump({ file: i })
    focusAfter({ file: i })
  }
  function closePanel(refocus: boolean) {
    setPanel(false)
    if (refocus) focusAfter('review')
  }
  function approve() {
    if (pending > 0) setPanel(true)
    else onApprove()
  }
  function edit(threadId: string, fn: (t: Thread) => Thread | undefined) {
    patch((s) => ({ threads: s.threads.flatMap((t) => (t.id === threadId ? (fn(t) ?? []) : [t])) }))
  }
  function add(body: string, held: boolean) {
    patch((s) => ({
      threads: [...s.threads, { id: `n${s.serial}`, comments: [{ author: 'You', when: held ? '' : 'just now', body, pending: held }], resolvable: false, resolved: false }],
      serial: s.serial + 1,
      composing: '',
    }))
  }
  function submit(verdict: Verdict) {
    const said = summary.trim()
    patch((s) => {
      const sent = s.threads.map((t) => ({ ...t, comments: t.comments.map((c) => (c.pending ? { ...c, pending: false, when: 'just now' } : c)) }))
      return {
        threads: said ? [...sent, { id: `n${s.serial}`, comments: [{ author: 'You', when: 'just now', body: said }], resolvable: false, resolved: false }] : sent,
        serial: said ? s.serial + 1 : s.serial,
        summary: '',
        askedChanges: s.askedChanges || verdict === 'Request Changes',
      }
    })
    if (verdict === 'Approve' && !approved) onApprove()
    closePanel(true)
  }
  /**
   * Goes to a held comment where it stands and opens its editor with the caret in it: on its line in
   * Changes, or in Conversation when it's on the request.
   */
  function editHeld(h: Held) {
    const t = threads.find((x) => x.id === h.thread)
    edits.current += 1
    setPanel(false)
    setEditing({ thread: h.thread, index: h.index, n: edits.current })
    if (t?.fileIndex !== undefined && t.at !== undefined) {
      const path = review.files[t.fileIndex]?.path
      // A viewed file keeps its lines folded away; the comment's in them.
      if (path) patch((s) => ({ viewed: new Set([...s.viewed].filter((v) => v !== path)) }))
      setReveal({ file: t.fileIndex, line: t.at, n: edits.current })
      setFile(t.fileIndex)
      setJump({ file: t.fileIndex })
      setTab('changes')
    } else setTab('conversation')
  }

  function onKey(e: KeyboardEvent<HTMLDivElement>) {
    const digit = ['Digit1', 'Digit2', 'Digit3'].indexOf(e.code)
    if (e.altKey && (e.metaKey || e.ctrlKey) && digit >= 0) {
      e.preventDefault()
      setTab(TABS[digit]?.[0] ?? 'overview')
      // From a tab of the bar the keyboard stays there; from inside the page it follows the page.
      if (!(e.target as HTMLElement).closest('[role="tab"]')) focusAfter('pane')
      return
    }
    if (e.key === 'Escape' && panel) return closePanel(true)
    if (tab !== 'changes' || e.metaKey || e.ctrlKey || e.altKey || (e.target as HTMLElement).closest('button, input, textarea')) return
    const step = e.key === 'j' ? 1 : e.key === 'k' ? -1 : 0
    if (!step) return
    e.preventDefault()
    const to = Math.min(Math.max((file ?? -1) + step, 0), review.files.length - 1)
    setFile(to)
    setJump({ file: to })
  }

  const stack = review.stack ? all.filter((r) => r.stack === review.stack) : []
  const below = stack[stack.findIndex((r) => r.id === review.id) - 1]
  const above = stack[stack.findIndex((r) => r.id === review.id) + 1]
  const adds = review.files.reduce((n, f) => n + f.lines.filter((l) => l.kind === 'add').length, 0)
  const dels = review.files.reduce((n, f) => n + f.lines.filter((l) => l.kind === 'del').length, 0)
  const unviewed = review.files.findIndex((f) => !viewed.has(f.path))
  const left = review.files.length - viewed.size
  const openThreads = threads.filter((t) => t.resolvable && !t.resolved).length
  const toggleViewed = (path: string) =>
    patch((s) => {
      const next = new Set(s.viewed)
      if (next.has(path)) next.delete(path)
      else next.add(path)
      return { viewed: next }
    })
  // Under its line a thread stays as it is when it's resolved, as in the app: the press that resolves it is on it.
  const threadProps = (t: Thread, fold?: ThreadFold, shows?: boolean) => ({
    thread: t,
    live: open,
    editing: shows && editing?.thread === t.id ? editing : undefined,
    onEditing: () => setEditing(undefined),
    onResolve: () => {
      fold?.onPin()
      edit(t.id, (x) => ({ ...x, resolved: !x.resolved }))
    },
    onDelete: (j: number) => edit(t.id, (x) => (x.comments.length > 1 ? { ...x, comments: x.comments.filter((_, k) => k !== j) } : undefined)),
    onSave: (j: number, body: string) => edit(t.id, (x) => ({ ...x, comments: x.comments.map((c, k) => (k === j ? { ...c, body } : c)) })),
  })
  const pane = (t: ReviewTab) => ({ id: `${id}-${t}`, role: 'tabpanel', 'aria-labelledby': `${id}-${t}-tab`, hidden: tab !== t, tabIndex: 0, className: 'pane' })

  return (
    <div className="detail" onKeyDown={onKey} ref={rootRef}>
      <article className="card" aria-label={`${review.number} ${review.title}`}>
        <ReviewBar
          id={id}
          tab={tab}
          onTab={setTab}
          files={review.files.length}
          threads={threads.length}
          unseen={threads.some((t) => t.comments.some((c) => c.unseen))}
          account={account}
          pending={pending}
          reviews={reviews}
          approves={approves}
          approved={approved}
          panelOpen={panel}
          onReview={() => setPanel((v) => !v)}
          onApprove={approve}
          reviewRef={reviewRef}
        />
        {panel && (
          <ReviewPanel
            held={heldIn(threads)}
            viewed={viewed.size}
            files={review.files.length}
            mine={mine}
            noun={account.noun}
            summary={summary}
            onSummary={(v) => patch({ summary: v })}
            onSubmit={submit}
            onEdit={editHeld}
            onDelete={(h) => edit(h.thread, (x) => (x.comments.length > 1 ? { ...x, comments: x.comments.filter((_, k) => k !== h.index) } : undefined))}
            onClose={closePanel}
            anchor={reviewRef}
          />
        )}

        <div {...pane('overview')}>
          <p className="page-ref">
            {review.project} <b>{review.number}</b>
          </p>
          <h3 className="page-title">{review.title}</h3>
          <p className="byline">
            <Avatar name={review.author} />
            <span>
              <strong>{review.author}</strong>{' '}
              {mine
                ? 'opened this'
                : review.list === 'done'
                  ? `${review.outcome === 'Closed' ? 'closed' : 'merged'} ${review.age} ago`
                  : review.list === 'reviewed'
                    ? `opened this · ${lower(review.reason ?? '')}`
                    : review.movedBack
                      ? 'opened this · you moved it back just now'
                      : review.turn === 'came'
                        ? `pushed new commits ${review.age} ago`
                        : review.turn === 'waiting'
                          ? 'opened this · you asked for changes'
                          : `${review.again ? 'asked again' : 'asked for your review'} ${review.age} ago`}
            </span>
          </p>
          <p className="chips">
            <span className="chip mono">
              {review.source} → {review.target}
            </span>
            <span className="chip mono">
              {adds > 0 && <span className="plus">+{adds}</span>} {dels > 0 && <span className="minus">−{dels}</span>} · {review.files.length}{' '}
              {review.files.length === 1 ? 'file' : 'files'}
            </span>
            <span className="chip">
              <PipelineDot pipeline={review.pipeline} /> Pipeline {review.pipeline}
            </span>
          </p>

          {mine && review.standing && (
            <NextStep
              review={review}
              above={above}
              below={below}
              confirm={confirm}
              walking={walking}
              account={account}
              onAsk={onAsk}
              onCancel={onCancel}
              onMerge={onMerge}
              onStopWalk={onStopWalk}
              onAutoMerge={onAutoMerge}
              onReady={onReady}
              onGo={onGo}
              onThreads={() => showTab('conversation')}
            />
          )}

          {stack.length > 0 && (
            <div className="stack-card">
              <p className="stack-card-title">Stack · {review.stack}</p>
              <div className="stack-card-list">
                <span className="stack-card-base">{stack[0]?.target}</span>
                {stack.map((r) => (
                  <button key={r.id} className={r.id === review.id ? 'stack-line here' : 'stack-line'} onClick={() => r.id !== review.id && onGo(r)}>
                    {r.standing && <StandingMark standing={r.standing} />}
                    <span className="mono quiet">{r.number}</span>
                    <span className="stack-line-title">{r.title}</span>
                    <span className="quiet">{r.id === review.id ? 'This one' : cap(word[r.standing ?? 'waiting'])}</span>
                  </button>
                ))}
              </div>
            </div>
          )}

          {review.reviewers.length > 0 && (
            <p className="reviewers">
              <span className="quiet">Reviewers</span>
              {review.reviewers.map((p) => (
                <span key={p.name} className="reviewer">
                  <Avatar name={p.name} />
                  {p.name}
                  {p.state === 'approved' || (p.name === 'You' && approved) ? (
                    <StandingMark standing="ready" />
                  ) : p.state === 'changes' || (p.name === 'You' && askedChanges) ? (
                    <StandingMark standing="needs" />
                  ) : (
                    <span className="ring" aria-label="hasn’t reviewed yet" />
                  )}
                </span>
              ))}
            </p>
          )}

          {open && !mine && (
            <ReadingCard
              files={review.files.length}
              viewed={viewed.size}
              next={review.files[unviewed]?.path}
              openThreads={openThreads}
              // Its author pushed after you asked for changes: the card leads with what to read again.
              status={review.turn === 'came' && !review.movedBack && left > 0 ? `${left === 1 ? '1 file' : `${left} files`} to revisit since your review.` : undefined}
              onGo={() => (unviewed >= 0 ? goFile(unviewed) : showTab('changes'))}
            />
          )}

          <div className="page-desc">
            {review.description.map((p) => (
              <p key={p}>{p}</p>
            ))}
          </div>

          {!open ? (
            <section className="page-section">
              <h4>How it ended</h4>
              <p className="page-end-text">
                This {account.noun} {review.outcome === 'Closed' ? 'was closed without merging' : 'was merged'}.
              </p>
            </section>
          ) : (
            mine &&
            review.checks && (
              <section className="page-section">
                <h4>Before it merges</h4>
                <Checklist
                  checks={review.checks}
                  onGo={(c) => {
                    if (c.label === 'Threads') showTab('conversation')
                    if (c.label === 'Stack' && below) onGo(below)
                  }}
                />
              </section>
            )
          )}
        </div>

        <div {...pane('changes')} ref={changesRef}>
          <FileList files={review.files} viewed={viewed} onGo={goFile} />
          {review.files.map((f, i) => (
            <div key={f.path} data-file={i} className="page-file" role="group" aria-label={f.path} tabIndex={-1}>
              <DiffView
                file={f.path}
                lines={f.lines}
                viewed={viewed.has(f.path)}
                onToggleViewed={() => toggleViewed(f.path)}
                reveal={reveal?.file === i ? reveal : undefined}
                threadAt={(li, fold) => {
                  const t = threads.find((x) => x.id === `${i}-${li}`)
                  return t && <ThreadView {...threadProps(t, fold, tab === 'changes')} fold={fold} />
                }}
              />
            </div>
          ))}
        </div>

        <div {...pane('conversation')}>
          {threads.length === 0 && <p className="page-sub">No comments yet.</p>}
          {threads.map((t) => (
            <ThreadView key={t.id} {...threadProps(t, undefined, tab === 'conversation')} flat onWhere={t.fileIndex !== undefined ? () => goFile(t.fileIndex ?? 0) : undefined} />
          ))}
          {open && (
            <Composer
              text={state.composing}
              onText={(v) => patch({ composing: v })}
              holds={account.provider === 'gitlab'}
              reviewing={account.provider === 'gitlab' && pending > 0}
              onPost={(body) => add(body, false)}
              onHold={(body) => add(body, true)}
            />
          )}
        </div>
      </article>
    </div>
  )
}

const cap = (s: string) => s.charAt(0).toUpperCase() + s.slice(1)

/**
 * The one card that opens a review from its Overview: on a first visit how many files there are
 * and where they start, then how far you've got and what's next.
 */
export function ReadingCard({
  files,
  viewed,
  next,
  openThreads,
  status,
  progress,
  onGo,
}: {
  files: number
  viewed: number
  /** The first file not viewed yet; none once they all are. */
  next?: string
  openThreads: number
  /** Said instead of the card's own words: what Since your review found, after a push. */
  status?: string
  progress?: string
  onGo?: () => void
}) {
  const count = files === 1 ? '1 file' : `${files} files`
  const threads = `${openThreads} open ${openThreads === 1 ? 'thread' : 'threads'}`
  const says = status ?? (!next ? 'All files viewed' : viewed === 0 ? `${count} to review` : `Next · ${next}`)
  const under = progress ?? (viewed === 0 && next && !status ? `Starts with ${next}` : `${viewed} of ${files} viewed · ${threads}`)
  const label = !next ? 'Open Changes' : status || viewed > 0 ? 'Continue Reading' : 'Start Reading'
  return (
    <div className="reading-card">
      <p className="reading-card-text">
        <span className="reading-card-status">{says}</span>
        <span className="reading-card-progress">{under}</span>
      </p>
      {onGo ? (
        <button className="act" onClick={onGo}>
          {label}
        </button>
      ) : (
        <span className="act static">{label}</span>
      )}
    </div>
  )
}

/** The bar over a review: its three tabs, then Open in the forge, Review and Approve. */
export function ReviewBar({
  id,
  tab,
  onTab,
  files,
  threads,
  unseen,
  account,
  pending,
  reviews,
  approves,
  approved,
  panelOpen,
  onReview,
  onApprove,
  reviewRef,
}: {
  id: string
  tab: ReviewTab
  onTab?: (t: ReviewTab) => void
  files: number
  threads: number
  unseen: boolean
  account: Account
  pending: number
  reviews: boolean
  approves: boolean
  approved: boolean
  panelOpen: boolean
  onReview?: () => void
  onApprove?: () => void
  reviewRef?: RefObject<HTMLButtonElement | null>
}) {
  const keyLabel = useKeyLabel()
  const counts: Record<ReviewTab, number | undefined> = { overview: undefined, changes: files, conversation: threads }
  const reviewLabel = pending === 0 ? 'Review' : pending === 1 ? 'Review, 1 pending comment' : `Review, ${pending} pending comments`
  return (
    <div className="review-bar">
      <div className="review-tabs" role="tablist" aria-label="Parts of the review">
        {TABS.map(([t, label], i) => (
          <button
            key={t}
            id={`${id}-${t}-tab`}
            role="tab"
            aria-selected={tab === t}
            aria-controls={`${id}-${t}`}
            className="review-tab"
            title={`${label} (${keyLabel(`⌥⌘${i + 1}`)})`}
            onClick={() => onTab?.(t)}
          >
            {label}
            {counts[t] !== undefined && <span className="tab-count">{counts[t]}</span>}
            {t === 'conversation' && unseen && <span className="tab-dot" title="A reply you haven’t seen" />}
          </button>
        ))}
      </div>
      <div className="bar-actions">
        <span className="act static forge-btn" aria-label={`Open in ${account.name}`} title={`Open in ${account.name} (${keyLabel('⌘O')})`}>
          <OutIcon /> <span className="act-label">Open in {account.name}</span>
        </span>
        {reviews && (
          <button
            ref={reviewRef}
            // Once comments are held, Review is the bar's filled button and Approve steps back.
            className={`act review-btn${pending > 0 ? ' primary' : ''}${panelOpen ? ' on' : ''}`}
            aria-label={reviewLabel}
            aria-expanded={panelOpen}
            aria-haspopup="dialog"
            title={`Review (${keyLabel('⇧⌘R')})`}
            onClick={onReview}
          >
            <ChatIcon /> <span className="act-label">Review</span>
            {pending > 0 && <span className="pending-count">{pending}</span>}
          </button>
        )}
        {approves && (
          <button
            className={approved || pending > 0 ? 'act approve-btn' : 'act primary approve-btn'}
            aria-label={approved ? 'Revoke Approval' : 'Approve'}
            title={approved ? 'Revoke Approval' : `Approve (${keyLabel('⇧⌘A')})`}
            onClick={onApprove}
          >
            {approved ? <UndoIcon /> : <CheckIcon />}{' '}
            <span className="act-label">{approved ? <>Revoke<span className="act-label-more"> Approval</span></> : pending > 0 ? 'Approve…' : 'Approve'}</span>
          </button>
        )}
      </div>
    </div>
  )
}

/** A comment pending in the review, as the panel lists it: where it is, and what it says. */
export type Held = { thread: string; index: number; where?: string; body: string }
/** The comments held in a review, in the order Changes shows their files, then those on the request. */
export function heldIn(threads: Thread[]): Held[] {
  return threads.flatMap((t) =>
    t.comments.flatMap((c, index) => (c.pending ? [{ thread: t.id, index, where: t.file && `${t.file}:${t.line}`, body: c.body }] : [])),
  )
}

/**
 * "Finish your review": the comments held in it to reread, how many files were viewed, a summary,
 * then Comment, Request Changes or Approve.
 */
export function ReviewPanel({
  held,
  viewed,
  files,
  mine,
  noun,
  summary,
  onSummary,
  onSubmit,
  onEdit,
  onDelete,
  onClose,
  anchor,
}: {
  held: Held[]
  viewed: number
  files: number
  mine: boolean
  noun: string
  summary: string
  onSummary?: (s: string) => void
  onSubmit?: (v: Verdict) => void
  /** Goes to the comment where it stands, to change it there. */
  onEdit?: (h: Held) => void
  onDelete?: (h: Held) => void
  onClose?: (refocus: boolean) => void
  anchor?: RefObject<HTMLButtonElement | null>
}) {
  const keyLabel = useKeyLabel()
  const ref = useRef<HTMLDivElement>(null)
  const close = useRef(onClose)
  // After a comment is deleted its row is gone: the keyboard goes to the one that took its place, or the summary.
  const deleted = useRef<number | undefined>(undefined)
  useEffect(() => {
    close.current = onClose
  })
  useEffect(() => {
    const at = deleted.current
    if (at === undefined) return
    deleted.current = undefined
    const rows = ref.current?.querySelectorAll<HTMLElement>('.outbox li')
    const row = rows?.[Math.min(at, rows.length - 1)]
    ;(row?.querySelector<HTMLElement>('button') ?? ref.current?.querySelector<HTMLElement>('textarea'))?.focus()
  }, [held.length])
  useEffect(() => {
    if (!onClose) return
    if (!window.matchMedia('(pointer: coarse)').matches) ref.current?.querySelector('textarea')?.focus()
    const away = (e: PointerEvent) => {
      const t = e.target as Node
      if (!ref.current?.contains(t) && !anchor?.current?.contains(t)) close.current?.(false)
    }
    document.addEventListener('pointerdown', away)
    return () => document.removeEventListener('pointerdown', away)
    // Only on opening: the panel focuses its summary once.
  }, [])
  const pending = held.length
  const said = pending > 0 || summary.trim() !== ''
  const note = pending === 0 ? 'Nothing held yet. Your summary and verdict post on their own.' : pending === 1 ? '1 pending comment posts with it.' : `${pending} pending comments post with it.`
  const can = (v: Verdict) => (v === 'Approve' ? !mine : v === 'Request Changes' ? said && !mine : said)
  const keys: Record<Verdict, string> = { Comment: '⌘↩', 'Request Changes': '⌥⌘↩', Approve: '⇧⌘↩' }
  // With comments to send, Comment is the filled button, as in the app's panel.
  const lead: Verdict = pending > 0 ? 'Comment' : 'Approve'
  return (
    <div className="review-panel" role="dialog" aria-label="Finish your review" ref={ref}>
      <div className="review-panel-body">
        <h4>Finish your review</h4>
        <p className="review-panel-note">{note}</p>
        {pending > 0 && (
          <ul className="outbox" aria-label="Comments in your review">
            {held.map((h, at) => (
              <li key={`${h.thread}-${h.index}`}>
                <span className="outbox-main">
                  <span className={h.where ? 'outbox-where mono' : 'outbox-where'}>{h.where ?? `On the ${noun}`}</span>
                  <span className="outbox-body">{h.body}</span>
                </span>
                {onDelete ? (
                  <span className="outbox-tools">
                    <button className="icon-btn small" aria-label="Edit this comment" title="Edit" onClick={() => onEdit?.(h)}>
                      <PencilIcon />
                    </button>
                    <button
                      className="icon-btn small"
                      aria-label="Delete from Review"
                      title="Delete from Review"
                      onClick={() => {
                        deleted.current = at
                        onDelete(h)
                      }}
                    >
                      <TrashIcon />
                    </button>
                  </span>
                ) : (
                  <span className="outbox-tools" aria-hidden="true">
                    <PencilIcon />
                    <TrashIcon />
                  </span>
                )}
              </li>
            ))}
          </ul>
        )}
        <p className="review-panel-note">
          {viewed} of {files} {files === 1 ? 'file' : 'files'} viewed
        </p>
        <textarea
          aria-label="Summary"
          placeholder="Sum up your review, if you like. Markdown works."
          rows={3}
          value={summary}
          readOnly={!onSummary}
          onChange={(e) => onSummary?.(e.target.value)}
          onKeyDown={(e) => {
            if (e.key !== 'Enter' || !(e.metaKey || e.ctrlKey)) return
            const verdict: Verdict = e.shiftKey ? 'Approve' : e.altKey ? 'Request Changes' : 'Comment'
            if (!can(verdict)) return
            e.preventDefault()
            onSubmit?.(verdict)
          }}
        />
        <p className="review-panel-keys" aria-hidden="true">
          {VERDICTS.map((v) => (
            <span key={v}>
              <kbd>{keyLabel(keys[v])}</kbd> {v}
            </span>
          ))}
        </p>
        {mine && <p className="review-panel-note quiet">This {noun} is yours, so you can only comment on it.</p>}
      </div>
      <div className="review-panel-foot">
        {VERDICTS.map((v) => (
          <button key={v} className={v === lead ? 'act primary' : 'act'} disabled={!can(v)} title={`${v} (${keyLabel(keys[v])})`} onClick={() => onSubmit?.(v)}>
            {v}
          </button>
        ))}
      </div>
    </div>
  )
}

/**
 * The top of the Changes tab: every file, how many are viewed, and a way to each. After a push,
 * `notes` says on a file's row why it wants another look, and `changed` marks the ones whose
 * diff isn't the one that was viewed.
 */
export function FileList({
  files,
  viewed,
  notes,
  changed,
  onGo,
}: {
  files: DiffFile[]
  viewed: Set<string>
  notes?: Record<string, string>
  changed?: Set<string>
  onGo?: (i: number) => void
}) {
  return (
    <div className="files">
      <p className="files-head">
        <span>
          {files.filter((f) => viewed.has(f.path)).length} of {files.length} viewed
        </span>
        <span className="files-progress" aria-hidden="true">
          <i style={{ width: `${(100 * files.filter((f) => viewed.has(f.path)).length) / Math.max(files.length, 1)}%` }} />
        </span>
      </p>
      {files.map((f, i) => {
        const adds = f.lines.filter((l) => l.kind === 'add').length
        const dels = f.lines.filter((l) => l.kind === 'del').length
        const state = changed?.has(f.path) ? 'changed' : viewed.has(f.path) ? 'on' : ''
        return (
          <button key={f.path} className={state === 'on' && notes ? 'file-row seen' : 'file-row'} onClick={() => onGo?.(i)}>
            <span className="file-path">{f.path}</span>
            {notes?.[f.path] && <span className="file-note">{notes[f.path]}</span>}
            <span className="diff-stat">
              {adds > 0 && <span className="plus">+{adds}</span>} {dels > 0 && <span className="minus">−{dels}</span>}
            </span>
            <span
              className={`file-viewed ${state}`}
              role="img"
              aria-label={state === 'changed' ? 'Changed since you viewed it' : state === 'on' ? 'Viewed' : 'Not viewed yet'}
            />
          </button>
        )
      })}
    </div>
  )
}

/** The comment box at the end of the conversation. Once a review is started, ⌘↩ adds to it. */
function Composer({
  text,
  onText,
  holds,
  reviewing,
  onPost,
  onHold,
}: {
  /** What's typed and not sent, kept by the review: it's still there on coming back to it. */
  text: string
  onText: (t: string) => void
  holds: boolean
  reviewing: boolean
  onPost: (b: string) => void
  onHold: (b: string) => void
}) {
  const keyLabel = useKeyLabel()
  const ready = text.trim() !== ''
  const box = useRef<HTMLTextAreaElement>(null)
  const send = (held: boolean) => {
    if (!ready) return
    if (held) onHold(text.trim())
    else onPost(text.trim())
    // The buttons under the box change with what was sent: the keyboard stays in the box, ready for the next.
    box.current?.focus()
  }
  return (
    <div className="composer">
      <textarea
        ref={box}
        aria-label="Comment"
        placeholder="Leave a comment. Markdown works."
        rows={3}
        value={text}
        onChange={(e) => onText(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) {
            e.preventDefault()
            send(reviewing)
          }
        }}
      />
      <div className="composer-foot">
        <span className="composer-hint">{keyLabel('⌘↩')} {reviewing ? 'to add to your review' : 'to post'}</span>
        {holds && reviewing ? (
          <>
            <button className="act" disabled={!ready} onClick={() => send(false)}>
              Comment Now
            </button>
            <button className="act primary" disabled={!ready} onClick={() => send(true)}>
              <ChatIcon /> Add to Review
            </button>
          </>
        ) : (
          <>
            {holds && (
              <button className="act" disabled={!ready} onClick={() => send(true)}>
                Start a Review
              </button>
            )}
            <button className="act primary" disabled={!ready} onClick={() => send(false)}>
              <ChatIcon /> Comment
            </button>
          </>
        )}
      </div>
    </div>
  )
}

/** A thread: its comments, then Reply and Resolve. In Conversation it starts with its file and line. */
export function ThreadView({
  thread,
  live,
  flat,
  fold,
  editing,
  onEditing,
  onWhere,
  onResolve,
  onDelete,
  onSave,
}: {
  thread: Thread
  /** The request is open, so the thread can be resolved and drafts edited. */
  live?: boolean
  flat?: boolean
  /** Under its line in Changes a thread folds to one row; Conversation's cards never do. */
  fold?: ThreadFold
  /** A comment of this thread whose editor is to open, once. */
  editing?: { index: number; n: number }
  /** The editor has opened: the request is done with. */
  onEditing?: () => void
  onWhere?: () => void
  onResolve?: () => void
  onDelete?: (j: number) => void
  onSave?: (j: number, body: string) => void
}) {
  const started = thread.comments.some((c) => !c.pending)
  const head = flat && thread.file
  if (fold && !fold.open) {
    const first = thread.comments[0]
    const people = [...new Set(thread.comments.map((c) => c.author))].slice(0, 3)
    const replies = thread.comments.length - 1
    return (
      <button className="thread thread-folded" aria-expanded="false" aria-label={`Open the thread: ${first?.body ?? ''}`} onClick={fold.onToggle}>
        <Chevron className="chev right" />
        <span className="thread-people">
          {people.map((name) => (
            <Avatar key={name} name={name} />
          ))}
        </span>
        <span className="thread-first">{first?.body}</span>
        {replies > 0 && (
          <span className="thread-replies">
            {replies} {replies === 1 ? 'reply' : 'replies'}
          </span>
        )}
        {thread.resolved && (
          <span className="thread-done">
            <CheckIcon /> Resolved
          </span>
        )}
      </button>
    )
  }
  return (
    <div className={`thread${flat ? ' flat' : ''}${thread.resolved ? ' resolved' : ''}`}>
      {head && (
        <div className="thread-head">
          {onWhere ? (
            <button className="thread-where" onClick={onWhere} title="Show this line in the changes">
              {thread.file}:{thread.line}
            </button>
          ) : (
            <span className="thread-where">
              {thread.file}:{thread.line}
            </span>
          )}
          {thread.resolved && (
            <span className="resolved-chip">
              <CheckIcon /> Resolved
            </span>
          )}
        </div>
      )}
      {thread.comments.map((c, j) => (
        <CommentView
          key={j}
          comment={c}
          edit={editing?.index === j ? editing.n : undefined}
          onEditing={onEditing}
          onDelete={live && onDelete ? () => onDelete(j) : undefined}
          onSave={live && onSave ? (body) => onSave(j, body) : undefined}
        />
      ))}
      {started && thread.resolvable && (
        <div className="thread-foot">
          <span className="thread-btn static">
            <ReplyIcon /> Reply
          </span>
          <span className="spacer" />
          {live !== false && (
            <>
              {!head && thread.resolved && <span className="thread-state">Resolved</span>}
              {onResolve ? (
                <button className="thread-btn" onClick={onResolve} aria-label={thread.resolved ? 'Unresolve Thread' : 'Resolve Thread'}>
                  {thread.resolved ? <UndoIcon /> : <CheckIcon />} {thread.resolved ? 'Unresolve' : 'Resolve'}
                </button>
              ) : (
                <span className="thread-btn static">
                  {thread.resolved ? <UndoIcon /> : <CheckIcon />} {thread.resolved ? 'Unresolve' : 'Resolve'}
                </span>
              )}
            </>
          )}
        </div>
      )}
    </div>
  )
}


export function NextStep({
  review,
  above,
  below,
  confirm,
  walking,
  account,
  onAsk,
  onCancel,
  onMerge,
  onStopWalk,
  onAutoMerge,
  onReady,
  onGo,
  onThreads,
}: {
  review: Review
  above?: Review
  below?: Review
  confirm?: Confirm['kind']
  walking: boolean
  account: Account
  onAsk: (kind: Confirm['kind']) => void
  onCancel: () => void
  onMerge: (kind: Confirm['kind']) => void
  onStopWalk: () => void
  onAutoMerge: (on: boolean) => void
  onReady: () => void
  onGo: (r: Review) => void
  onThreads: () => void
}) {
  const s = review.standing ?? 'waiting'
  const auto = review.step?.startsWith('Auto-merge on')
  // A press here swaps the buttons it was on for others, or for none: the keyboard goes to the first
  // of what's there now, or to the card when it has none (a merge, once it's done).
  const card = useRef<HTMLDivElement>(null)
  const acted = useRef(false)
  useEffect(() => {
    if (!acted.current) return
    acted.current = false
    const el = card.current
    ;(el?.querySelector<HTMLElement>('.actions button') ?? el)?.focus()
  })
  const act =
    <A extends unknown[]>(fn: (...a: A) => void) =>
    (...a: A) => {
      acted.current = true
      fn(...a)
    }
  let note: ReactNode = review.why
  let actions: ReactNode = null
  if (walking) {
    note = 'Merging the stack: each part merges as soon as it’s ready. Keep Mrow open until it’s done.'
    actions = (
      <button className="act" onClick={act(onStopWalk)}>
        Stop
      </button>
    )
  } else if (confirm && s === 'ready') {
    note =
      confirm === 'stack' && above
        ? `Merge ${review.number} into ${review.target} now, then ${above.number} and each part above it once it’s approved and green? It stops at the first part that isn’t.`
        : `Merge ${review.number} into ${review.target}?`
    actions = (
      <>
        <button className="act primary" onClick={act(() => onMerge(confirm))}>
          <MergeIcon /> {confirm === 'stack' ? 'Merge the Stack' : 'Merge'}
        </button>
        <button className="act" onClick={act(onCancel)}>
          Cancel
        </button>
      </>
    )
  } else if (s === 'ready') {
    actions = (
      <>
        <button className="act primary" onClick={act(() => onAsk('merge'))}>
          <MergeIcon /> Merge
        </button>
        {above && (
          <button className="act" onClick={act(() => onAsk('stack'))}>
            Merge the Stack…
          </button>
        )}
      </>
    )
  } else if (s === 'held' && below) {
    actions = (
      <button className="act" onClick={() => onGo(below)}>
        Go to {below.number}
      </button>
    )
  } else if (s === 'needs' && review.pipeline === 'failed') {
    actions = <span className="act primary static">Open the Pipeline</span>
  } else if (s === 'needs') {
    actions = (
      <button className="act primary" onClick={onThreads}>
        Go to the Threads
      </button>
    )
  } else if (s === 'waiting' || s === 'quiet') {
    actions = (
      <button className="act" onClick={act(() => onAutoMerge(!auto))} title={`${account.name} merges it by itself once everything passes`}>
        {auto ? 'Turn Auto-Merge Off' : <><MergeIcon /> Merge When Ready</>}
      </button>
    )
  } else if (s === 'draft') {
    actions = (
      <button className="act" onClick={act(onReady)}>
        <CheckIcon /> Mark Ready
      </button>
    )
  }
  return (
    <div className="next-step" ref={card} tabIndex={-1}>
      <p className="next-head">
        <StandingMark standing={s} /> {review.step}
      </p>
      {note && <p className="next-why">{note}</p>}
      {actions && <div className="actions">{actions}</div>}
    </div>
  )
}

export function Checklist({ checks, onGo }: { checks: Check[]; onGo?: (c: Check) => void }) {
  return (
    <ul className="checks">
      {checks.map((c) => {
        const goes = onGo && (c.label === 'Threads' ? c.state === 'bad' : c.label === 'Stack')
        const body = (
          <>
            <CheckMark state={c.state} />
            <span className="check-label">{c.label}</span>
            <span className={c.state === 'bad' ? 'check-detail bad' : 'check-detail'}>{c.detail}</span>
            {goes && <Chevron className="chev right" />}
          </>
        )
        return (
          <li key={c.label}>
            {goes ? (
              <button className="check-line" onClick={() => onGo?.(c)}>
                {body}
              </button>
            ) : (
              <span className="check-line">{body}</span>
            )}
          </li>
        )
      })}
    </ul>
  )
}

export function CheckMark({ state }: { state: Check['state'] }) {
  if (state === 'ok') return <StandingMark standing="ready" />
  if (state === 'bad') return <StandingMark standing="needs" />
  return <StandingMark standing="waiting" />
}

export function AccountPicker({
  account,
  all,
  onChange,
  onAll,
  forceOpen,
  keys = forceOpen,
  shut,
}: {
  account: Account
  /** All accounts is chosen: both accounts' requests in every list. */
  all?: boolean
  onChange?: (p: Provider) => void
  onAll?: () => void
  forceOpen?: boolean
  /** Show each account's key. The figure of the menu does; the window's does where it can take them. */
  keys?: boolean
  /** Closes the menu whenever it changes. */
  shut?: number
}) {
  const [open, setOpen] = useState(false)
  useEffect(() => setOpen(false), [shut])
  const isOpen = forceOpen || open
  const list = accountOrder.map((p) => accounts[p])
  const keyLabel = useKeyLabel()
  const root = useRef<HTMLDivElement>(null)
  const button = useRef<HTMLButtonElement>(null)
  // Opening the menu puts the keyboard on the account that's chosen; choosing, or Escape, gives it back to the button.
  useEffect(() => {
    if (!open) return
    const items = root.current?.querySelectorAll<HTMLElement>('[role="menuitemradio"]')
    ;(root.current?.querySelector<HTMLElement>('[aria-checked="true"]') ?? items?.[0])?.focus()
    const away = (e: PointerEvent) => {
      if (!root.current?.contains(e.target as Node)) setOpen(false)
    }
    document.addEventListener('pointerdown', away)
    return () => document.removeEventListener('pointerdown', away)
  }, [open])
  const choose = (go?: () => void) => () => {
    go?.()
    setOpen(false)
    button.current?.focus()
  }
  function onMenuKey(e: KeyboardEvent<HTMLDivElement>) {
    if (e.key === 'Escape') {
      e.stopPropagation()
      setOpen(false)
      button.current?.focus()
      return
    }
    const to = { ArrowDown: 1, ArrowUp: -1, Home: 'first', End: 'last' }[e.key]
    if (to === undefined) return
    e.preventDefault()
    const items = [...(root.current?.querySelectorAll<HTMLElement>('[role="menuitemradio"]') ?? [])]
    const at = items.indexOf(document.activeElement as HTMLElement)
    const next = to === 'first' ? 0 : to === 'last' ? items.length - 1 : (at + (to as number) + items.length) % items.length
    items[next]?.focus()
  }
  return (
    <div
      className="picker"
      ref={root}
      onBlur={(e) => {
        // Tabbing out of the menu closes it.
        if (open && !root.current?.contains(e.relatedTarget as Node | null)) setOpen(false)
      }}
    >
      <button ref={button} className="picker-btn" aria-expanded={isOpen} aria-haspopup="menu" onClick={() => !forceOpen && setOpen((v) => !v)}>
        {all ? <BothMarks /> : <ProviderMark provider={account.provider} />}
        <span className="picker-text">
          <span className="picker-name">{all ? 'All accounts' : account.name}</span>
          <span className="picker-host">{all ? list.map((a) => a.handle).join(' · ') : account.handle}</span>
        </span>
        <Chevron className="chev" />
      </button>
      {isOpen && (
        <div className="picker-menu" role="menu" aria-label="Accounts" onKeyDown={onMenuKey}>
          {list.map((a, i) => (
            <button
              key={a.provider}
              role="menuitemradio"
              aria-checked={!all && a.provider === account.provider}
              className="picker-item"
              onClick={choose(() => onChange?.(a.provider))}
            >
              <ProviderMark provider={a.provider} />
              <span className="picker-text">
                <span className="picker-name">
                  {a.name} <span className="picker-handle">{a.handle}</span>
                </span>
                <span className="picker-host">
                  {a.host}, through {a.cli}
                </span>
              </span>
              {keys && <kbd>{keyLabel(`⌃${i + 1}`)}</kbd>}
              <span className="picker-check">{!all && a.provider === account.provider && <CheckIcon className="check" />}</span>
            </button>
          ))}
          <button
            role="menuitemradio"
            aria-checked={!!all}
            className="picker-item"
            onClick={choose(onAll)}
          >
            <BothMarks />
            <span className="picker-text">
              <span className="picker-name">All Accounts</span>
              <span className="picker-host">Both in one list</span>
            </span>
            {keys && <kbd>{keyLabel('⌃0')}</kbd>}
            <span className="picker-check">{all && <CheckIcon className="check" />}</span>
          </button>
        </div>
      )}
    </div>
  )
}

export function DiffView({
  file,
  lines,
  viewed,
  onToggleViewed,
  reveal,
  threadAt,
}: {
  file: string
  lines: Line2[]
  viewed?: boolean
  onToggleViewed?: () => void
  /** A line whose thread is to be open, once, however it was left. */
  reveal?: { line: number; n: number }
  /** The thread under a line, drawn by the review it's in; without it, the line's own, as a still. */
  threadAt?: (line: number, fold: ThreadFold) => ReactNode
}) {
  // Which threads are open, by line, once a mark or a folded row has been pressed. Until then a
  // thread is open unless it's resolved with nothing new in it, as in the app.
  const [opened, setOpened] = useState<Record<number, boolean>>({})
  const root = useRef<HTMLDivElement>(null)
  // A thread folded to a row is gone once it's opened: the keyboard goes to its mark, which stays.
  const toMark = useRef<number | undefined>(undefined)
  useEffect(() => {
    if (reveal) setOpened((prev) => ({ ...prev, [reveal.line]: true }))
  }, [reveal?.n])
  useEffect(() => {
    const i = toMark.current
    if (i === undefined) return
    toMark.current = undefined
    root.current?.querySelector<HTMLElement>(`[data-mark="${i}"]`)?.focus()
  })
  const foldOf = (i: number, l: Line2): ThreadFold => {
    const open = opened[i] ?? !(l.resolved && !l.thread?.some((c) => c.unseen || c.pending))
    return {
      open,
      onToggle: () => {
        toMark.current = i
        setOpened((prev) => ({ ...prev, [i]: !open }))
      },
      onPin: () => setOpened((prev) => ({ ...prev, [i]: true })),
    }
  }
  const adds = lines.filter((l) => l.kind === 'add').length
  const dels = lines.filter((l) => l.kind === 'del').length
  const threads = lines.filter((l) => l.thread).length
  return (
    <div className={viewed ? 'diff is-viewed' : 'diff'} ref={root}>
      <div className="diff-head">
        <span className="diff-file">{file}</span>
        <span className="spacer" />
        {threads > 0 && (
          <span className="diff-threads">
            <BubbleIcon filled />
            {threads}
          </span>
        )}
        <span className="diff-stat">
          {adds > 0 && <span className="plus">+{adds}</span>} {dels > 0 && <span className="minus">−{dels}</span>}
        </span>
        {onToggleViewed && (
          <label className="viewed">
            <input type="checkbox" checked={!!viewed} onChange={onToggleViewed} />
            Viewed
          </label>
        )}
      </div>
      {!viewed && (
        <div className="diff-lines" role="group" aria-label={`Changes to ${file}`}>
          {lines.map((l, i) => {
            const fold = foldOf(i, l)
            const thread = threadAt
              ? threadAt(i, fold)
              : l.thread && <ThreadView thread={{ id: `${i}`, comments: l.thread, resolvable: true, resolved: !!l.resolved }} fold={fold} />
            return (
              <div key={i}>
                <div className={`diff-line ${l.kind}`}>
                  <span className="ln">{l.old ?? ''}</span>
                  <span className="ln">{l.new ?? ''}</span>
                  <span className="sign" aria-hidden="true">
                    {l.kind === 'add' ? '+' : l.kind === 'del' ? '−' : ''}
                  </span>
                  {/* The line's own mark that a thread hangs from it: in the accent while there's something new in it. */}
                  <span className="tmark">
                    {thread && (
                      <button
                        data-mark={i}
                        className={l.thread?.some((c) => c.unseen || c.pending) ? 'tmark-btn new' : 'tmark-btn'}
                        aria-label={fold.open ? 'Fold the thread on this line' : 'Open the thread on this line'}
                        aria-expanded={fold.open}
                        onClick={fold.onToggle}
                      >
                        <BubbleIcon />
                      </button>
                    )}
                  </span>
                  <code>{highlight(l.code)}</code>
                </div>
                {thread && <div className="thread-hang">{thread}</div>}
              </div>
            )
          })}
        </div>
      )}
    </div>
  )
}
type Line2 = Review['files'][number]['lines'][number]
/** Whether a thread under a line is open, and the press that folds or opens it. */
type ThreadFold = { open: boolean; onToggle: () => void; /** Keeps it open, as pressing Resolve on it does. */ onPin: () => void }

function CommentView({
  comment,
  edit,
  onEditing,
  onDelete,
  onSave,
}: {
  comment: Comment
  /** Changes when something asks for the editor to open on this comment. */
  edit?: number
  onEditing?: () => void
  onDelete?: () => void
  onSave?: (body: string) => void
}) {
  const [editing, setEditing] = useState<string>()
  const area = useRef<HTMLTextAreaElement>(null)
  const pencil = useRef<HTMLButtonElement>(null)
  const done = useRef(false)
  const tools = comment.pending && (onDelete || onSave)
  useEffect(() => {
    if (edit === undefined || !onSave) return
    setEditing(comment.body)
    onEditing?.()
  }, [edit])
  // The editor takes the caret, at the end of what's there; when it closes the pencil takes it back.
  const open = editing !== undefined
  useEffect(() => {
    if (open) {
      const a = area.current
      a?.focus()
      a?.setSelectionRange(a.value.length, a.value.length)
    } else if (done.current) {
      done.current = false
      pencil.current?.focus()
    }
  }, [open])
  const close = () => {
    done.current = true
    setEditing(undefined)
  }
  return (
    <div className={comment.pending ? 'comment pending' : 'comment'}>
      <Avatar name={comment.author} />
      <div className="comment-main">
        <p className="comment-meta">
          <strong>{comment.author}</strong>
          {comment.pending ? (
            <span className="pending-mark" title="Only you can see this until you submit your review">
              Pending
            </span>
          ) : (
            <span>{comment.when}</span>
          )}
          {comment.unseen && <span className="new">· New</span>}
          {tools && editing === undefined && (
            <span className="comment-tools">
              {onSave && (
                <button ref={pencil} className="icon-btn small" aria-label="Edit" title="Edit" onClick={() => setEditing(comment.body)}>
                  <PencilIcon />
                </button>
              )}
              {onDelete && (
                <button className="icon-btn small" aria-label="Delete from Review" title="Delete from Review" onClick={onDelete}>
                  <TrashIcon />
                </button>
              )}
            </span>
          )}
        </p>
        {editing !== undefined ? (
          <div className="composer">
            <textarea
              ref={area}
              aria-label="Edit your comment"
              rows={2}
              value={editing}
              onChange={(e) => setEditing(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Escape') {
                  e.stopPropagation()
                  close()
                }
                if (e.key === 'Enter' && (e.metaKey || e.ctrlKey) && editing.trim()) {
                  e.preventDefault()
                  onSave?.(editing.trim())
                  close()
                }
              }}
            />
            <div className="composer-foot">
              <span className="spacer" />
              <button className="act" onClick={close}>
                Cancel
              </button>
              <button
                className="act primary"
                disabled={!editing.trim()}
                onClick={() => {
                  onSave?.(editing.trim())
                  close()
                }}
              >
                Save
              </button>
            </div>
          </div>
        ) : (
          <p className="comment-body">{comment.body}</p>
        )}
      </div>
    </div>
  )
}

function Avatar({ name }: { name: string }) {
  const initials = name === 'You' ? 'RO' : name.split(' ').map((w) => w[0]).join('').slice(0, 2)
  return (
    <span className="avatar" aria-hidden="true">
      {initials}
    </span>
  )
}

/** What's become of Ask's draft on a request: kept by the window so it's there on coming back to the request. */
type AskState = { agent: (typeof AGENTS)[number]; sent?: 'posted' | 'held'; draft: string; editing: boolean }

/** The chat beside a review, with a comment the agent drafted and you haven't posted. */
export function AskChat({
  review,
  account,
  compact,
  saved,
  landed,
  onKeep,
  onSend,
  onClose,
}: {
  review: Review
  account: Account
  compact?: boolean
  saved?: AskState
  /** What the review has done with the comment this held, so the card can say so. */
  landed?: Landed
  onKeep?: (a: AskState) => void
  /** The draft went into the request: on its line, posted or held. */
  onSend?: (line: number, body: string, held: boolean) => void
  onClose?: () => void
}) {
  const [agent, setAgent] = useState<(typeof AGENTS)[number]>(saved?.agent ?? 'Claude')
  // What became of the draft: posted at once, or held in the pending review until it's finished.
  const [held, setSent] = useState<'posted' | 'held' | undefined>(saved?.sent)
  // A held draft is in the review until the review is sent (then it's posted) or the comment is deleted from it.
  const sent = held === 'held' && landed?.state === 'posted' ? 'posted' : held === 'held' && landed?.state === 'gone' ? undefined : held
  const posted = sent !== undefined
  const [editing, setEditing] = useState(saved?.editing ?? false)
  const file = review.files[0]
  const line = review.draftLine ?? file?.lines.find((l) => l.kind === 'add')?.new ?? 1
  const name = file?.path.split('/').pop() ?? ''
  const [draft, setDraft] = useState(
    saved?.draft ?? review.draftComment ?? `Is anything else in the project still calling this the old way? If so, it needs the same change before this merges.`,
  )
  useEffect(() => {
    if (sent !== held) setSent(sent)
  }, [sent, held])
  useEffect(() => {
    onKeep?.({ agent, sent, draft, editing })
  }, [agent, sent, draft, editing])
  // A press that swaps the buttons it was on leaves the keyboard on nothing: it goes to what's there now.
  const card = useRef<HTMLDivElement>(null)
  const box = useRef<HTMLTextAreaElement>(null)
  const edit = useRef<HTMLButtonElement>(null)
  const moved = useRef<'edit' | 'done' | 'sent' | undefined>(undefined)
  useEffect(() => {
    const to = moved.current
    if (!to) return
    moved.current = undefined
    if (to === 'edit') box.current?.focus()
    else if (to === 'done') edit.current?.focus()
    else card.current?.focus()
  }, [editing, sent])
  const send = (how: 'posted' | 'held') => {
    moved.current = 'sent'
    setEditing(false)
    setSent(how)
    onSend?.(line, draft.trim(), how === 'held')
  }
  const threads = review.files.flatMap((f) => f.lines.filter((l) => l.thread)).length + review.conversation.length
  return (
    <div
      className={compact ? 'chat compact' : 'chat'}
      onKeyDown={(e) => {
        if (e.key === 'Escape' && onClose && !(e.target as HTMLElement).closest('textarea')) onClose()
      }}
    >
      <div className="chat-head">
        <ChatIcon />
        <label className="chat-agent">
          <span className="sr-only">Agent</span>
          Ask{' '}
          <select value={agent} onChange={(e) => setAgent(e.target.value as (typeof AGENTS)[number])}>
            {AGENTS.map((a) => (
              <option key={a}>{a}</option>
            ))}
          </select>
        </label>
        <span className="quiet mono">{review.number}</span>
        <span className="spacer" />
        {onClose && (
          <button className="icon-btn" aria-label="Close the chat" onClick={onClose}>
            <CloseIcon />
          </button>
        )}
      </div>
      <div className="chat-log">
        <div className="chat-q">
          <p className="chat-context">
            <span className="mono">{review.number}</span> Description, {review.files.length} changed {review.files.length === 1 ? 'file' : 'files'},{' '}
            {threads} {threads === 1 ? 'thread' : 'threads'}
          </p>
          <p>Draft a comment for anything that could go wrong here.</p>
        </div>
        <p className="chat-tool">Read {name}</p>
        <p className="msg agent">One worth raising, on the line that changed:</p>
        <div className={posted ? 'draft posted' : 'draft'} ref={card} tabIndex={-1}>
          <p className="draft-head">
            <ChatIcon />
            <span>
              Draft comment · On {name} line {line}
            </span>
            <span className="spacer" />
            <span className="quiet">{sent === 'held' ? 'In your review' : sent ? `Posted to ${account.name}` : 'Not posted'}</span>
          </p>
          {editing ? (
            <textarea ref={box} aria-label="Comment" value={draft} onChange={(e) => setDraft(e.target.value)} rows={4} />
          ) : (
            <p className="draft-body">{posted && landed?.state !== 'gone' && landed?.body !== undefined ? landed.body : draft}</p>
          )}
          {!posted && (
            <div className="actions end">
              <button
                ref={edit}
                className="act"
                onClick={() => {
                  moved.current = editing ? 'done' : 'edit'
                  setEditing((v) => !v)
                }}
              >
                {editing ? 'Done' : 'Edit'}
              </button>
              <button className="act" disabled={draft.trim() === ''} onClick={() => send('held')}>
                Start a Review
              </button>
              <button className="act primary" disabled={draft.trim() === ''} onClick={() => send('posted')}>
                Post
              </button>
            </div>
          )}
        </div>
      </div>
      <div className="chat-input" aria-hidden="true">
        <span>Reply…</span>
        <span className="chat-folder">{review.project.split('/').pop()}</span>
      </div>
      <span className="sr-only">
        {agent} reads your clone of {review.project}. Nothing is posted to {account.name} until you press Post, or finish the review you
        started with it.
      </span>
    </div>
  )
}

export function StandingMark({ standing }: { standing: Standing | 'ready' | 'needs' | 'waiting' | 'draft' }) {
  const label =
    standing === 'ready' || standing === 'merged'
      ? 'Ready'
      : standing === 'needs'
        ? 'Needs you'
        : standing === 'draft'
          ? 'Draft'
          : standing === 'held'
            ? 'Held'
            : 'Waiting'
  return (
    <svg viewBox="0 0 16 16" width="13" height="13" className={`smark smark-${standing}`} role="img" aria-label={label}>
      {standing === 'ready' || standing === 'merged' ? (
        <>
          <circle cx="8" cy="8" r="7" fill="currentColor" />
          <path d="M5 8.3l2 2 4-4.3" fill="none" stroke="var(--paper)" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" />
        </>
      ) : standing === 'needs' ? (
        <>
          <circle cx="8" cy="8" r="6.2" fill="none" stroke="currentColor" strokeWidth="1.5" />
          <path d="M8 4.8v3.6" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
          <circle cx="8" cy="11" r="0.95" fill="currentColor" />
        </>
      ) : standing === 'draft' ? (
        <circle cx="8" cy="8" r="6.2" fill="none" stroke="currentColor" strokeWidth="1.4" />
      ) : standing === 'held' ? (
        <>
          <circle cx="8" cy="8" r="6.2" fill="none" stroke="currentColor" strokeWidth="1.4" />
          <path d="M5.5 6.8h5M5.5 9.2h5" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
        </>
      ) : (
        <>
          <circle cx="8" cy="8" r="6.2" fill="none" stroke="currentColor" strokeWidth="1.4" />
          <path d="M8 5v3.2l2 1.3" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
        </>
      )}
    </svg>
  )
}

function PipelineDot({ pipeline }: { pipeline: Review['pipeline'] }) {
  return (
    <span className={`pdot pdot-${pipeline}`}>
      <span className="sr-only">Pipeline {pipeline}</span>
    </span>
  )
}

export function ProviderMark({ provider }: { provider: Provider }) {
  return (
    <span className={`mark mark-${provider}`} aria-label={provider === 'gitlab' ? 'GitLab' : 'GitHub'} role="img">
      {provider === 'gitlab' ? 'GL' : 'GH'}
    </span>
  )
}

/** The account's monogram on a row of a list that mixes accounts: an outlined tile, quieter than the switcher's. */
function ForgeTag({ provider }: { provider: Provider }) {
  return (
    <span className="forge-tag" role="img" aria-label={provider === 'gitlab' ? 'GitLab' : 'GitHub'}>
      {provider === 'gitlab' ? 'GL' : 'GH'}
    </span>
  )
}

/** Both accounts' marks overlapped in one square: the head of All accounts. */
function BothMarks() {
  return (
    <span className="mark-both" aria-hidden="true">
      <ProviderMark provider="gitlab" />
      <ProviderMark provider="github" />
    </span>
  )
}

export function SearchIcon() {
  return (
    <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
      <circle cx="7" cy="7" r="4.5" fill="none" stroke="currentColor" strokeWidth="1.5" />
      <path d="M10.5 10.5 14 14" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
    </svg>
  )
}

export function ChatIcon() {
  return (
    <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
      <path
        d="M3 3.5h10a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1H7l-3 2.5v-2.5H3a1 1 0 0 1-1-1v-6a1 1 0 0 1 1-1z"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.3"
        strokeLinejoin="round"
      />
    </svg>
  )
}

function BubbleIcon({ filled }: { filled?: boolean }) {
  return (
    <svg viewBox="0 0 16 16" width="11" height="11" aria-hidden="true">
      <path
        d="M3 3.5h10a1 1 0 0 1 1 1v6a1 1 0 0 1-1 1H7l-3 2.5v-2.5H3a1 1 0 0 1-1-1v-6a1 1 0 0 1 1-1z"
        fill={filled ? 'currentColor' : 'none'}
        stroke="currentColor"
        strokeWidth="1.4"
        strokeLinejoin="round"
      />
    </svg>
  )
}

function BellIcon() {
  return (
    <svg viewBox="0 0 16 16" width="15" height="15" aria-hidden="true">
      <path
        d="M4 11.5V7a4 4 0 0 1 8 0v4.5l1 1H3zM6.5 13.5a1.5 1.5 0 0 0 3 0"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.3"
        strokeLinejoin="round"
      />
    </svg>
  )
}

function MergeIcon() {
  return (
    <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
      <circle cx="4.5" cy="3.5" r="1.6" fill="none" stroke="currentColor" strokeWidth="1.4" />
      <circle cx="4.5" cy="12.5" r="1.6" fill="none" stroke="currentColor" strokeWidth="1.4" />
      <circle cx="11.5" cy="9" r="1.6" fill="none" stroke="currentColor" strokeWidth="1.4" />
      <path d="M4.5 5.1v5.8M4.5 5.5c0 2.5 2 3.5 5.4 3.5" fill="none" stroke="currentColor" strokeWidth="1.4" />
    </svg>
  )
}

function CloseIcon() {
  return (
    <svg viewBox="0 0 16 16" width="10" height="10" aria-hidden="true">
      <path d="M4 4l8 8M12 4l-8 8" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
    </svg>
  )
}

function Chevron({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 16 16" width="10" height="10" aria-hidden="true" className={className}>
      <path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
    </svg>
  )
}

function CheckIcon({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true" className={className}>
      <path d="M3.5 8.5l3 3 6-7" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" />
    </svg>
  )
}

function OutIcon() {
  return (
    <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
      <path d="M5 11l6-6M6 4.5h5.5V10" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  )
}

function ReplyIcon() {
  return (
    <svg viewBox="0 0 16 16" width="11" height="11" aria-hidden="true">
      <path d="M6.5 4L3 7.5 6.5 11M3.5 7.5H10a3 3 0 0 1 3 3V12" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  )
}

function UndoIcon() {
  return (
    <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
      <path d="M5 3.5L2.5 6 5 8.5M3 6h6.5a3.5 3.5 0 0 1 0 7H6" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  )
}

function RefreshIcon() {
  return (
    <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
      <path d="M13 8a5 5 0 1 1-1.5-3.6M13 2.5v2.5h-2.5" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  )
}

function PencilIcon() {
  return (
    <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
      <path d="M10.5 3l2.5 2.5L6 12.5H3.5V10z" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinejoin="round" />
    </svg>
  )
}

function TrashIcon() {
  return (
    <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
      <path d="M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.6 8.5h5.8l.6-8.5" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  )
}
