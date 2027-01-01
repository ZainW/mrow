# Changelog

What changed in each release of the Mrow app.
## 0.7.2 (2027-01-01)

### New

- Rune's diff view draws every diff in the Changes tab
- Hide Files folds the Changes tab's file list to its toolbar

### Fixed

- A merge names the commit it's for, GitHub's reviewer search finds people, a thread refused twice shows as it is, and Ask isn't told pending comments as if they were sent
- Selected text shows on a light theme
- Return starts a new line in comments, review summaries and descriptions
- A merge isn't sent over changes that loaded without their commit, or over a stack part whose commit wasn't known
- A stack that stops leaves the next part's target branch alone, and Merge When Ready says what a later push does
- Hunk headers, notes and other quiet text stay readable while they're selected
- A viewed commit's title stays readable while it's selected
- Saving a title or description no longer overwrites a description someone else changed while you were editing
- A title, a closed request or a reviewer you just changed no longer flips back when an older refresh arrives
- A request you left while it was loading shows its latest changes and comments when you come back after a refresh
- A change the forge refuses goes back to what the last refresh brought, not to what was there before it
- A description someone else saves in the same moment is no longer overwritten on GitLab 19.7 and later
- A request opened just before a refresh no longer stays on the changes and comments kept from earlier
- A change the forge refuses is no longer there again at the next launch
- A thread you resolved no longer opens again when older comments arrive, and one the forge refuses shows as the forge has it, at the next launch too
- A thread resolved and opened again at once is kept as it ended up, for the next launch
- A description or comment of hundreds of sections folded inside one another no longer closes the app
- A long comment of unfinished links, tags or picture sizes no longer freezes the review
- A long comment whose links all share one long address no longer takes gigabytes of memory
- The picture viewer has the pictures and diagrams the page shows, and no others
- A long comment whose links share one long address no longer takes gigabytes of memory, however its labels are written
- A link with no address is plain text, and no longer opens the project's page
- Ask no longer stalls on a description of thousands of hidden comments
- With previews on hover on, a long comment that names many requests draws in a fraction of the time
- A relative link that starts with an escape, as `\_notes.md`, opens the right page
- An equation stays one beside a long run of code in the same comment
- In a comparison between checkpoints, V on the last file folds it there and not in All Changes
- The next open thread is the one after the thread just resolved, never one above it
- A search in the changes starts from where you are when they're in reading order
- A comment in the review panel opens its own file from a comparison between checkpoints
- The file you went to stays marked when a push adds files before it
- During a comparison between checkpoints, Overview passes over the files the quick filter hides in All Changes
- In a comparison between checkpoints, V no longer goes back to a file viewed there
- Coming back to a review shows it where you left it
- Coming back to lines you had unfolded in a review shows them still unfolded
- A smooth-scrolling mouse scrolls at the screen's full rate on a Mac
- A GitLab request that's ready to merge says so, and one with conflicts or behind its branch asks for you
- Ask no longer keeps your computer busy when its agent isn’t installed or won’t start
- Down no longer gets stuck in Mine between two folds of a stack that read the same
- Windows that show the commits of different requests no longer stop each other from loading
- The lists refresh a few seconds after your computer wakes, not up to 5 minutes later
- Files in very large GitHub pull requests no longer look empty when GitHub leaves out their changes (#110)
- Editing or deleting a GitLab comment you just submitted with a review can't change someone else's (#113)
- With a request open in two windows, v marks the commit you're looking at in that window (#111)
- V marks the file on screen after you jump to a change and scroll away from it (#115)
- V marks the file on screen after you leave a change with Home, End, Page Up, Page Down or the arrows (#117)

### Faster

- The Linux download is about 31 MB instead of 111, with the debug info left out
- Mrow no longer holds on to every picture you've looked at
- Mrow gives memory back to Linux once you've moved on from big pictures
- Mine stays quick when you have hundreds of requests
- The counts beside your lists are quicker with hundreds of requests
- Mine works out where your requests stand quicker with hundreds of them
- Mrow uses far less of the processor while an agent works in Ask
- GitHub or GitLab being slow no longer holds up the other one's requests
- Typing in Settings → Accounts no longer stutters when gh or glab isn’t installed
- A large request no longer freezes when it refreshes with Changes open
- Changes stays where you left it when a refresh finds nothing new
- Read a request's first commits while the rest load, with Show commits while they load in Settings → Experimental (#99)
- A request you’ve read before shows its changes sooner after someone comments because Mrow skips downloading an unchanged diff
- A comment you post on a line shows right away, on GitLab and GitHub (#112)

## 0.7.1 (2026-12-20)

### New

- The Search field in the window's header opens the command palette, which finds a request in any list or runs a command; ⌘K still filters the list
- The Mine tab's tip says what its number counts: the requests that are your move
- Approve is no longer the bright button on a draft or a request whose pipeline failed; it still approves, and its tip says why it's quiet
- Insights draws its charts in ink and keeps clay for what each sentence counts: the long waits, who has the most waiting, what's your move, the day you reviewed most
- The list's filter field shows its keys on its face while it's empty, since the header's field now opens the palette; a narrow sidebar keeps the field's words

### Fixed

- Skip submodule commits when reading checkpoint source blobs
- A GitLab or GitHub Enterprise too old for a field 0.7.0 asks for keeps working: the queue, a thread's resolved state and a reply held in your review are asked for again without it
- Undo in a comment box stops where a send landed, so it can never bring back words that were already posted and send them twice
- A viewed commit's checkbox, and a viewed file's, is the green check the file list gives what you've viewed, no longer clay

### Faster

- Batch Git reads and parse checkpoint changes in parallel

## 0.7.0 (2026-12-19)

### New

- Open pictures and diagrams in comments in a zoomable viewer
- Guide reviews and compare local checkpoints in Changes
- Toasts stack and wait while you read them, and a snooze can be undone from its toast
- Snooze a request until a day picked from a calendar (experimental)
- Show a job's log in its colours and draw only the lines in view
- Search in a job's open log, as an experiment
- Outline the conversation and the Shape ledger while they load
- Draw the command palette's shortcuts as keycaps
- Choose your own keyboard shortcuts (experimental)
- See how long reviews have waited and who is waiting in Insights (experimental)
- Move through Settings tabs and theme swatches with the arrow keys, and type how far back Done looks
- Ring a request's title field while it's edited
- Ring the sidebar filter while it's focused and keep the caret there after clearing it
- The window reopens where it was closed, at the size it had
- Copy a picture from the viewer with a button or ⌘C
- Check spelling where comments are written, as an experiment
- Find in a review with ⌘F, as an experiment
- Preview a request or a person on hover, behind Settings → Experimental
- Reach every action button with Tab, and press it with Return or Space
- Reach the header, sidebar and tab buttons with Tab, with a focus ring
- Copy an Ask answer from the keyboard, and have it announced
- Move through the Changes tab's file list with the arrow keys
- Filter the Changes tab's file list by path, as an experiment
- Open a review in a window of its own (experimental)
- Page through the command palette with Page Up, Page Down, Home and End, and a held arrow stops at the list's end
- Move through the reviewer picker as through the palette: arrows go round the ends, and Page, Home, End, ⌃N and ⌃P work
- Comment on several lines of a diff at once, as an experiment
- Move among the header's tabs with the arrow keys, close one with a middle click and scroll them when they don't fit
- Reorder the header's tabs by dragging, as an experiment
- Switch a review's tabs with the arrow keys, Home and End, and tell a screen reader which is open
- Move through the queue with Home, End and the paging keys, and open folds and stacks from the keyboard
- Move through the inbox with Home, End, the paging keys, j and k, and clear what's new with Delete after Delete
- Outline the queue while its lists load for the first time
- Resize the sidebar and Ask with the arrow keys, and double-click a divider for its default width
- Tips in one look for every theme, with a command's keys as keycaps that follow your own shortcuts
- ⌘Z takes back a snooze or a mute while its message is up
- Compare a changed picture's old and new versions in Changes, side by side, under a divider or one over the other (experimental)
- Reach a file's fold and Viewed, a thread's Reply and Resolve and the rest of a review with Tab, on through the rows a long diff hasn't drawn yet
- Resolve the thread the keys are on with E, or reopen it
- Try a failed load of the changes or the conversation again from its error card
- Draw the Changes tab's diffs with Rune's diff view, as an experiment
- See when new changes arrived under a review's bar, and reload them from there
- A comment you were writing is still there after Mrow quits
- Hold replies to a thread in your pending review
- Reread what a review will send in the Finish Review panel: held comments in Changes order with Edit and Delete, how much was viewed, keys for Approve and Request Changes
- Group inbox updates by request and open what changed
- Below 900 points the sidebar holds to 250 and the header's Filter folds to its icon
- Code that scrolls sideways fades out further at its edge, so a cropped line reads as there being more
- Review is the filled button once comments are held, Open in the forge is an icon, the open tab reads stronger, and narrow cards keep 22-point margins
- Show what to revisit after a push in Changes and Overview
- Fold the ordinary queue row into one meta line, keeping a reason line for news, and leave a draft's marker to its badge
- Set Mine's section titles a step above the date headings, and tighten its rows to match the queue's
- Retire the experimental Shape tab
- Mark files whose exported declarations changed
- Filter Changes to files with exported declarations
- Jump to exported declarations from a file’s Changes header
- Hide tests, stories and generated files in Changes without switching on an experiment
- Keep the hidden files and open threads line above Changes while it scrolls
- Reach Show all by Tab and clear the quick filter from the command palette
- Show where a review sits in its stack
- Put both accounts in one queue with All accounts, and find any request from the palette
- Leave a forge alone when it asks Mrow to slow down, and say so in the sidebar's footer
- Say what's missing on the card before any account works, forge by forge
- Ask about a hunk or have it explained from any request, and check my held review comments with Ask
- Hang a thread from its line in the Changes tab, with a mark in the gutter and a rule down to a card that starts at the code
- Fold a thread in the Changes tab to one row, open it from its mark, a jump or R, and fold them all from the palette
- Move between diff hunks with L and H
- Reach file and hunk actions from the command palette
- Go back to the place before a review jump
- Start and continue a review from one card on Overview, with the reading order and the author's walkthrough for everyone
- The quick filter's chips sit on the Changes toolbar where they fit, so the code starts a row higher
- What's New plays a demo of coming back to a review and finishing it: the files to read again, a thread on its line, Finish Review, then All accounts

### Fixed

- Keep a picture's shared link definition however its label is spaced
- Open folds from the keyboard and tell a screen reader whether they're open
- Say a failed load aloud, in one error card with its way to try again
- Settings and What's New cast a shadow over the window
- Read a progress bar's value out to screen readers
- Undoing the snooze of a request that has since left the lists keeps the card on one that's there
- An Undo that came too late says so instead of closing without a word
- A banner clicked to start Mrow opens its request in the app, not on the forge
- A scene opened in a window keeps to its own size and leaves the saved window frame alone
- Find in a review doesn't open its bar behind a sheet, a panel, a menu or the palette
- Find Next and Find Previous step through a job log's search without Find in a review switched on
- A review panel or reviewer picker closes with its request, so Escape works on the next one
- Press a toast's Undo with a sheet or a panel open, without closing it
- A tip that only repeats what is written shows just when that is cut short
- Count only the files the changed-files filter keeps in a folder's row, and say how many match in the field
- Put the Insights sheet on the sheet Settings and What's New share, so shortcuts work over it off macOS as they do on it
- Say the queue hasn't loaded in Insights instead of reporting nothing waiting before anything was fetched
- Print the counts over the Insights bars and the line's most, fewest and latest under it, tell a screen reader each chart's numbers, and start both name charts' bars at one place
- Mark the find match you're on in solid amber in dark themes, in a diff, a comment and a job's log
- Call the find bar in a job's log Find, as the one in a review and its commands are
- Keep Shape, Insights and Snooze Until a Date out of the menu bar while their experiments are off
- Let Ctrl+G and Ctrl+Shift+G through off macOS while Find in a review is off
- Show a command's keys on the palette's selected row, where their caps were the colour of the row
- Keep the shortcut rows still when keys are refused, with the reason in a note under the recorder
- Say everything the spelling check covers in its setting: titles too, and not questions to an agent
- Give the − and + of Done looks back a button's face and 22 points to hit
- Edge a shortcut's recorder as Settings' other fields are edged
- Go to Toasts is Go to the Message, and a screen reader hears the stack as Messages, not Notifications
- A message at the foot of the window is said to a screen reader once, not twice
- Messages at the foot of the window are pills as wide as their words again, with Undo on the same line and fewer at once in a short window
- C, R, Reply and Edit put the caret in the comment box again, on the tab that's open
- An approval is for the commit you read, and says so when new changes arrived instead
- Tell a failed pipeline from an unread mark in the dark theme, with a cooler red and a larger cross
- Make the selected row easier to tell from its neighbours in the dark theme
- End the queue in a hairline above the footer, with room under its last row
- Line the first load's outline up with Mine's taller section titles
- A resolved thread reads as finished, not switched off
- Label chips are a quiet wash and a pending review mark can be seen
- Make unchecked checkboxes legible in the dark theme
- Give the Changes tab more room for code
- Put the viewed progress beside its count
- Give the file name more weight than its directory
- Set hunk ranges and their context apart from the code
- Make the words that changed easier to see
- Fit the diff gutters to the line numbers and edge changed lines
- Indent wrapped code and mark its continuation in the gutter
- The queue's four lists stay on one line in a narrow window
- A compact sidebar's divider drags from its drawn edge and keeps the chosen width
- V on the last file goes back to Overview only while a reading order applies
- A thread's mark stands clear of the line's sign and its code, and a diff's two line numbers read as two
- Split view shows a line whose pair only gained words as removed, with its sign and tint
- One hairline runs over a hunk's header from edge to edge, under Ask and Explain too
- The mark of the hunk the keys are on is a short bar clear of the edge, not a stripe like a removed line's
- A hunk's Ask and Explain rest as quiet as its range and wear a spark and a lightbulb, not a comment's bubble and Find's glass
- Show hidden lines starts where the code does, in quiet ink that turns clay under the pointer
- A file's notes in the list (its step, Changed, what it exports) are plain words in one column before the counts
- An exported item's line number reads as a number in its own column, with its sign after it as a gutter has
- Lines picked for a comment keep their own green or red under a fainter amber wash
- The bands under a file's header butt with one hairline between them, and the author's note no longer outweighs the path
- A shortcut's refusal is a line under its own row, in room every row keeps, and no longer covers the next row's field
- A light theme dims the window behind a sheet with its own ink, so warm paper no longer goes green-grey
- Settings' ticked boxes fill with the accent, help lines up under its label, a long pane fades at its cut edge and Release Notes starts where Version does
- The palette's titles start at one edge, it opens clear of a review's tabs, and Enter is said to open a request
- What's New lays more than three features out in rows of three
- A review's unread dot stays on its tab beside Ask, the open tab's count reads in dark, and tabs short of room scroll under a fade instead of stopping mid-word
- Open on a review's bar is a bare icon, as More beside it is
- The Finish Review panel fills the verdict ⌘↩ sends and lists its keys, keeps the summary in view however many comments are pending, and offers only Comment on my own
- Approve says "Approve…" while comments are pending, and with the review open it goes to the panel's Approve
- The rule over a pending comment runs the card's width, as its tint does, and the Pending pill reads at 4.7:1 on paper
- Curly apostrophes in the messages about a stack that isn't ready and an approval that wasn't sent
- The notice of new commits and the hidden-files line are two rows of one strip, the notice says to reload before approving, and no open threads go unsaid
- The Overview card's button reads Start Reading and Continue Reading
- Code is back near the top of Changes on a return visit, and the pieces over it read as one page
- A long diff is as long as the list is told: every row over the code, and each line of it, has its height
- The header's Ask button wears Ask's spark, leaving the speech bubble to comments and reviews
- Reach every control in Ask with Tab, and a drafted comment's card offers what a comment box does
- Reach Mine's filters with Tab and the arrow keys, hear which is on, and find each in the palette
- A failed load's message wraps inside a narrow sidebar, centred, without the backticks
- The mode tabs keep To review's and Mine's counts in the narrowest sidebar, tightening their spacing first
- A crowded row drops its author instead of cutting it to a letter, keeps its reference's number, and a snoozed row keeps its note whole
- Each inbox row opens with a glyph for what happened, so its kind isn't told by colour alone, and the list fades out over its last lines
- The first-run card reads at the Overview's measure, with the privacy line under its button
- In a small window Ask gives the review's card room, then the sidebar does, and the widths chosen are kept
- Ask's panel draws at the width its column has in a small window
- Every stack in Mine starts with the same head, and a ready request's green stays readable on the selected row
- GitHub's mark is a quiet raised tile in dark themes, no longer the brightest thing on a row
- Before an account works the sidebar says Not signed in and leaves the one button to the card; All accounts turns only the account that's down red, and names it first
- An update waiting no longer hides that an account is offline, and its pill is a Tab stop
- A file's header with an author's note is as tall as the list is told, so the page no longer shifts as one scrolls in
- On a return visit each file's row says why it wants another look, and the Since your review card is one line, so the code starts higher
- A hunk's Ask and the review panel's Check my review wear the same spark as Ask everywhere else
- My unsent review comments are called pending everywhere, in the note on Check my review's attachment and the question it asks too
- Apostrophes are curly in every message the app writes, in the agents' sign-in and clone notes, and in the made-up comments and answers
- The Filter field and the Settings button show their shortcuts as keycaps, like everywhere else
- The quick filter's checkboxes are the ones Settings has, filled with the accent when ticked
- Show Mine's commands run in the main window from a review window, the first-run card keeps Check Again whole, and the inbox's fade ends in the panel's own colour
- A wrapped line of code keeps -> and its other operators whole, breaking at a space before it cuts a word
- In a sliver of a card the Conversation tab keeps its unread dot when it's cut, More's items move to the window's menu first, and the byline wraps beside its picture
- No strip of paper between the header of the file the keys are on and its first hunk
- The header's Filter is switched off until an account works, and the palette says why
- The keycaps on the light theme's Filter field have an edge
- A shortcut another command has is refused in a line of its own under the field, from the field's edge, and the field's edge goes red
- What’s New writes the keys it names as this platform does, Ctrl+W for ⌘W off macOS
- Buttons and menu items are in title case throughout: Try Again, Show Files, Check My Review, Reading Order and the checkpoint's
- A file's reasons that don't fit read “1 more”, not a “+1” beside its line counts
- The review panel's keys, Reply's R and Esc to stop an answer are keycaps, and the panel's three never break inside one
- A list of every account marks each row's forge with a quiet outlined tile, not a coloured one
- In the light theme a selected row is a clear step darker than one under the pointer
- An error card on the dark theme is the paper barely warmed inside its red line, not a slab of red
- The all-accounts line drops what it has no room to name, the footer's status stands clear of Update, and a slow-down's time stays with its words
- A header tab short of room gives up its title, never the end of its reference
- On a dark theme a segmented control's choice is raised from its track, as on a light one
- Release Notes in Settings wears the arrow of a button that opens the browser
- The Overview's return card keeps its sentence on one line where there's room to the button
- A line replaced by a different one has none of its words marked as changed
- Tab reaches the lines of my own request's checklist that go somewhere and the other parts of its stack, and a screen reader finds no nameless button around a folded stack, Ask's box or a queue that's loading or empty
- Since your review starts from the commit you were reading when you gave your verdict, never one pushed while you read
- Approve waits until a request's changes have loaded and says why, so an approval always names the commit you read
- On GitLab an approving review approves first, so a push that refuses it leaves your comments and summary unposted, and a review that stops partway says what went out and never posts the summary twice
- On GitHub, comments pending from an earlier commit are never submitted as an approval of a newer one; the review panel says to send them with Comment first
- With a request open in a window of its own, the arrow keys and Tab in each window walk that window's own files and rows
- A comment you were writing on a line comes back only on that same line, follows it when it has moved, and when the line has changed is kept in a row under the review's bar to copy or discard, never lost or put on other code
- Comments being written on neighbouring lines each stay with their own line when a push moves them, and the open comment box goes with its own draft
- What you type in a comment, reply or summary box while it is being sent is still there when the send lands, or when a later step of the review fails
- On your own request the review panel stays within reach while a summary is written, so one that failed to post after your comments went out can still be sent
- On your own request, deleting the summary to write it again leaves the review panel open and the caret in its box
- A send that lands while you are still typing in its box leaves an input method's composition alone and keeps the undo of what you typed since

### Faster

- Smooth wheel scrolling and reuse guided review data
- Virtualize Shape so every change is reachable
- An idle window keeps coloured diffs only for the request on screen
- An answer arriving in a long Ask chat costs what's on screen, not the whole chat

## 0.6.0 (2026-12-11)

### New

- Panes, sheets and popovers move instead of snapping

### Fixed

- A changed account refreshes the queue however Settings closes

## 0.5.0 (2026-12-10)

### New

- Favourite and default reviewers (#48)
- Hide tests, stories and generated files in Changes (experimental) (#51)
- An experimental Shape tab that reads a request as projections (#52)
- Reference links, streamed answers and rune-notify banners

### Fixed

- Select and copy across lines in the Changes view (#49)
- Open pop-up menus on Linux (#50)
- Reach the new controls by keyboard, and read them in the light theme
- The Shape tab's own states, and the page it leaves behind
- The Shape ledger draws at most a screenful, not a monorepo
- Shape's states, favourites across hosts, and light-theme contrast

## 0.4.1 (2026-12-06)

### New

- What's New entries live in releases.json, and release-demo.sh records the demo for the site

### Fixed

- A closed palette or title editor stays closed when its field blurs
- Small text in the light theme, hovered buttons and changed-line numbers are easier to read
- The reviewer picker stops at the last person and keeps the pick in view
- Added and removed counts line up in columns, and code blocks scroll instead of wrapping
- Waiting and snoozed requests show two lines of title, and a failed pipeline shows an X
- Toasts no longer cover the tabs, and an empty To review says you're caught up
- The inbox fits its events, and notification settings say what they do
- Settings help and muted text in the dark theme are easier to read, and settings controls are named for screen readers
- Ask's send and stop buttons are readable in every theme
- The reviewer picker shows it's searching instead of "Nobody matches"
- Screen readers announce toasts
- Pressing Edit while a title or description is saving keeps the edit
- Try Again in Ask keeps the message you hadn't sent

## 0.4.0 (2026-12-05)

### New

- Swap between 41 Rex themes from a redesigned settings sheet (#33)
- The agent can edit and run commands on my own requests (#32)
- Review a request commit by commit, and unified/inline/split diffs (#34)
- A What's New sheet after each update, with a live demo of review by commit
- GitHub releases lead with What's New and a GIF of its demo, and the sheet links the changelog

### Fixed

- Settings run from the command palette no longer reopens the palette
- The Files/Commits switch stays put, and commit review labels say less

## 0.3.1 (2026-11-23)

### Fixed

- Open threads no longer hold the merge of an approved request (#31)

## 0.3.0 (2026-11-23)

### New

- Open threads don't block merging, and actions show as done once the forge confirms them (#20)
- Steer the Ask agent mid-answer (#21)
- Command palette, review keys, file folders, snoozing, and opening filled from disk (#23)
- Requests I asked changes on wait in a fold until the author pushes (#28)

### Fixed

- Rune update, and macOS no longer aborts on an accessibility query about itself (#19)
- The inbox count sits beside the bell instead of over it (#24)
- Claude runs on Claude Code itself, with its own model list (#25)
- Comments drafted in Ask post on their lines instead of the whole request (#27)

### Faster

- Faster releases: notarize the macOS image once, and quicker Linux packages (#18)

## 0.2.0 (2026-11-16)

### New

- A review in three tabs instead of one long page (#14)
- Finish a review in the app: resolve threads, pending reviews, and Request Changes (#15)
- Pipeline jobs with per-job retry, diff context, editing my comments, managing my own requests, loading ahead, and Mermaid diagrams (#16)

## 0.1.1 (2026-11-14)

### New

- A disk image for macOS beside the archive, to download and drag into Applications (#9)

### Fixed

- Sign and notarize the macOS release with a Developer ID (#11)

## 0.1.0 (2026-11-13)

### New

- Mrow, the reviews waiting on you from GitLab and GitHub, for macOS and Linux
- Ask Claude, opencode or pi, and post the comments they draft after you approve them (#4)
- One Mrow per user on Linux; Rust 1.100, the latest Rune and newer dependencies (#5)
- Mine, your own requests by whose move it is, with stacks that fold to what's on you
- Merge your own requests, turn on auto-merge, mark a draft ready, and merge a stack from the bottom up
- An inbox behind the bell for what changed, and notifications per kind of event, on macOS and Linux
- Charis SIL for reading text on macOS and Linux, and type sizes on whole points
- A review as one page with a contents rail, thread counts per file, and J and K to step through it
- Your own requests on the one page too, ending with what's left before they merge, and a slimmer contents rail
- A narrower queue by default, with tabs that wrap instead of clipping when it is dragged narrow

### Faster

- A contents rail that builds only the rows in sight, so a request touching thousands of files scrolls like a small one

