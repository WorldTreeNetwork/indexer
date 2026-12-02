## ADDED Requirements

### Requirement: Fresh scrape request
The crawler SHALL send `fields` as the canonical names `identifier`, `btih`,
`title`, `item_size`, `mediatype`, `collection`, `oai_updatedate`,
`publicdate`, and `addeddate`, followed by a token derived from the query,
the page index, and the rejection attempt. The same three inputs SHALL
produce the same token. A page the crawler rejects SHALL be requested again
with a different token. `count` SHALL be the configured page size on every
attempt. An HTTP retry for 429, 5xx, or a connection failure SHALL repeat
the same URL. The token SHALL NOT be a separate query parameter.

#### Scenario: a rejected page is retried with a new fields token
- GIVEN a local scrape server that returns one foreign page for every request
- WHEN `full` rejects that page
- THEN each attempt's `fields` value differs, each value starts with the canonical names, `count` is unchanged, and the foreign page is not spooled

### Requirement: Query membership
The crawler SHALL reject a non-empty page when any item fails a checkable
clause of the crawl query. Checkable clauses are `mediatype:<token>`,
`collection:<token>`, `identifier:<token>`, and an inclusive UTC-day range
on `oai_updatedate`, `publicdate`, or `addeddate` written
`[START TO END]` where a bound is a `YYYY-MM-DD` day or `*`. A token is
ASCII letters, digits, and `_` `.` `-` `:`. A string matches a token when
it is equal. An array matches when any element is equal. A date value
matches when any parsed timestamp's UTC day is inside the range, inclusive.
A missing field does not match. The crawler SHALL split the query on
top-level ` AND ` only. A rejected page SHALL follow the existing
retry-then-stop path (eight attempts, then a resumable error) and SHALL
NOT be spooled. An empty item list SHALL NOT be a membership failure.

#### Scenario: refresh discards a page from before the filter day
- GIVEN a published catalog and a refresh query whose `oai_updatedate` lower bound is after every date on the served page
- WHEN `refresh` runs
- THEN the crawl stops with an error that says the page does not match, and the installed manifest is unchanged

#### Scenario: full discards another collection
- GIVEN the query `collection:nasa AND mediatype:movies` and a page whose items are in `collection:prelinger`
- WHEN `full` runs
- THEN no manifest is installed and no page file is written

#### Scenario: a later page from another query is not spooled
- GIVEN page 1 matches the query and page 2 is another collection, with identifiers that sort after page 1
- WHEN `full` runs
- THEN page 1 stays checkpointed, page 2 is not written, and no manifest is installed

#### Scenario: one in-range day is enough
- GIVEN an item whose `oai_updatedate` list contains `2009-08-26` and `2023-02-23`
- WHEN the query is `oai_updatedate:[2020-01-01 TO *]`
- THEN the item matches
- AND an item whose only listed day is `2009-08-26` does not match

#### Scenario: a matching bounded crawl publishes
- GIVEN a local server whose items are `collection:nasa` and `mediatype:movies`
- WHEN `full` runs with that query
- THEN those identifiers are readable from the installed manifest

### Requirement: Unverifiable queries
The crawler SHALL NOT reject a page merely because the query is `*:*` or
`*`, because a clause contains ` OR ` or parentheses, because a clause
starts with `-` or `NOT `, or because a clause names a field the membership
check does not compare. A date bound joined with top-level ` AND ` beside
such a clause SHALL still be checked. The default whole-archive query has
no checkable clause; its protection against a stale body SHALL be the
fields token alone. This requirement does not add a minimum record count.

#### Scenario: an OR query is not item-checked
- GIVEN items that would fail `mediatype:movies` and the query `mediatype:movies OR mediatype:audio`
- WHEN the page is checked
- THEN the OR query does not reject the page

#### Scenario: the default query still publishes
- GIVEN the query `*:*` and a local server of ordinary items
- WHEN `full` runs
- THEN the crawl publishes those items
