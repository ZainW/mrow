# Roadmap

What Mrow could do next. Nothing here is promised or scheduled; the order within a section is
roughly by value. What has shipped is in `CHANGELOG.md`.

## Not verified against a live forge

- Resolving threads, holding comments in a pending review and submitting a review haven't been
  run against either forge; GitLab's Request Changes needs 17.x, and GitHub can't hold a
  comment on the whole pull request in a review, so there the summary stands in.
- Approvals that send the commit that was read haven't been run against either forge.
- GitHub is asked which commit a pending review was started on (`commit { oid }` on the review,
  from its GraphQL schema), so an approval is never submitted with one started on another
  commit; that answer hasn't been read from GitHub itself.
- On GitLab an approving review now approves first and publishes the comments and the summary
  after; that order, and what Mrow says and shows when a later step fails, haven't been run
  against a GitLab host.
- Replies held in a pending review haven't been run against either forge (GitHub can't hold a
  reply to a conversation comment in a review, so those post at once).
- The lookups that find the other parts of a stack haven't been run against either forge.
- The rate-limit messages Mrow recognizes are taken from what `gh` and `glab` document and
  print, not yet seen from a live forge.
- Reply and mention events in the inbox haven't been seen from a live forge.
- GitLab reviewer changes use `mergeRequestSetReviewers` with `operationMode`; after a rebase,
  a `merge_error` left over from an earlier merge could read as the rebase failing.
- GitHub only re-runs Actions jobs, names a check's stage after its app, can't take a comment
  on a line outside the diff, and merges the base in rather than rebasing; a closed request
  leaves Mine at the next refresh.
- The GitLab side of Mine is written but hasn't been run against a GitLab host yet, and none of
  the merge actions have been run against a real request on either forge.
- The tabs haven't been run on macOS (menu bar included), against live forge data, or through
  the frame-time benchmark.
- Banners on Linux have been posted to a real daemon, but a click on one hasn't been tried.
- The disk cache hasn't been run against a forge, and nothing has run on macOS.

## Next

- Actions on the banner (Open threads, Merge, Open job), and a waiting count on Linux.
- Reason lines that need more than the queue has: "pushed 3 commits and asked again".
- A comment on a whole file (C comments on the request today).
- Suggestion blocks.
- Filter by project or label, and group by repository.
- Failed jobs by name, with links, behind the pipeline chip.
- A setting for whether team review requests and mentions count as your turn.
- More than one account per forge (github.com and an Enterprise host, two GitLab hosts).
- "Review this" in Ask: a summary, the risky parts and drafted line comments, as a pending
  review.
- A text-size setting.
- Stacks across forks or projects.
