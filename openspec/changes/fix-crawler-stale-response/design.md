# Design: reject a scrape page that belongs to another query

## Cache

`docs/spikes/ia-scrape-stale-response/finding.md` (2026-12-02, 35 polite
GETs, `collection:nasa` only).

The stale body is keyed on the exact `fields` string and `count`. It does
not depend on `q`, on parameter order, or on `cursor`. A hit returns in
about 60–100 ms with the previous body. A miss takes longer and honors `q`
and `cursor`. `Cache-Control: no-cache` is on every response and does not
stop this. One trial still served the stale body about 110 seconds after
the fill and served a fresh body about four minutes after the fill. That
is not a boundary. Client address was not varied.

A cursor page is affected with no second query in between. Page 2 with the
same fields string returned page 1. The same cursor with a fields string
that had not been used returned the real next page. An unknown field name
was accepted and ignored (one response). Repeating a token with a different
`q` returned the previous query's page.

`_=x` is HTTP 400 JSON (`invalid request parameter _`). It is not a cache
buster. `count=101` is a normal JSON page. The documented minimum `count`
is still 100. `count` stays the configured page size, because it is part
of the key and varying it would change a separate slot rather than name
the page.

This supersedes the note in `add-ingest-crawler` that an `oai_updatedate`
range was not shown to filter. On a cache miss it does. That change is
left as it landed.

## Fields token

`fields_header(query, page, attempt)` is the nine canonical names in their
existing order, then `,c` and 16 hex digits. The digest is FNV-1a over the
query, the page index, and the attempt, each prefixed by its length. The
same inputs always produce the same string, so a resumed attempt 0 repeats
it. The attempt is not stored in the checkpoint.

The URL is built inside the page-rejection loop. Attempt 0, 1, … are
different fields strings. `fetch_body` retries HTTP 429, 5xx, and
connection loss on that same URL, so a transport retry does not burn a
token. A rejected page sleeps the existing backoff and tries the next
attempt. After eight rejections the crawl stops with
`page rejected after 8 attempts` and does not move the checkpoint.

A process that dies on attempt 0 and is started again sends attempt 0
again. If that cache entry is still warm, the body is rejected (when a
check applies) or, for `*:*`, accepted. The in-process path already moves
to attempt 1 after a rejection, which the spike showed is a fresh body.

Nine permutations of the canonical names are not enough. A crawl of about
13,000 pages would reuse an order, and a stable per-query order only
freshens page 1.

## Membership

`check_page` runs after the identifier-order check and before the page is
written. Failure uses the same retry path. An empty item list is not a
membership failure: it is still the end of results when the cursor is absent.

Clauses split on top-level ` AND ` (case-sensitive, the way `refresh`
appends its bound), outside parentheses and quotes.

Checked, against the returned item:

- `mediatype:<token>`, `collection:<token>`, `identifier:<token>`. The
  token is ASCII letters, digits, and `_` `.` `-` `:`. A string equal to
  the token matches. An array matches when any element does.
- `oai_updatedate`, `publicdate`, or `addeddate`, written
  `[<day-or-*> TO <day-or-*>]`. A value matches when any parsed timestamp's
  UTC day is inside the inclusive range. A missing field, a value that does
  not parse, or a list whose days all fall outside, fails the clause.

The day comparison is what `refresh` needs. `prepare_refresh` already
appends `oai_updatedate:[YYYY-MM-DD TO *]`. An item whose list contains
2009-08-26 and 2023-02-23 matches `[2020-01-01 TO *]`. Rejecting "any
listed date before the filter day" would drop that legitimate item. The
rule is: no listed day is inside the range.

Not checked, and a page is not rejected for these alone:

- `*:*` and `*`. No constraint. Every item matches. This is the default
  whole-archive crawl.
- A clause that contains ` OR `, or a parenthesis group. Required terms
  inside it are not known. A date bound AND-ed beside that group is still
  checked, so `refresh` of an OR catalog query still enforces its day.
- A clause that starts with `-` or `NOT `.
- A quoted phrase, a field the crawler does not know how to compare
  (`title`, `description`, and anything else), and a date shape other than
  the inclusive range above.
- `AND` in any other spelling. Those words stay one clause and are not checked.

A check catches a contradiction. It does not prove the page is the whole
result. A movies page whose items are in `collection:nasa` satisfies
`collection:nasa`. The fields token is what stops that substitution. A
missing cursor is also what a cached first page looks like, so the end
rule alone cannot tell them apart.

## What `*:*` does not get

No item check can reject a wrong page of the default crawl: every real
item matches `*:*`, and an empty body has no item to fail. The fields
token is the protection the spike measured. This change does not add a
minimum record count on first publish. A floor would refuse a real small
collection, and the spike's fresh fields string already returned the query
that was asked.

Residual, if a later cache ignores `fields` as well: a first `full` of
`*:*` can publish another query's internally sorted page, and the shrink
guard does not run when nothing is installed yet. A later `full` over a
non-empty index still has the shrink guard. A bounded query still has the
item checks.

## Tests

The fake server never calls archive.org. It replays one foreign first page
to a `refresh` (dates entirely before the filter day), to a `full`
(`collection:prelinger` for a nasa query), and as page 2 of a crawl whose
page 1 matched. Each stops on the existing eight-attempt path, leaves no
spooled foreign page, and does not replace an installed manifest. A
matching nasa crawl still publishes. Unit tests cover the date list, an
unchecked OR, and the fields token.
