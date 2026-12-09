# Tasks

- [ ] Accept `t=audio` in the Torznab handler and apply the function-family filter (design decisions 1–3) on both the ranked path and the scan path.
- [ ] Tests: `t=audio` is a feed, not error 202; each typed function returns only its family; `cat` inside the family narrows; `cat` outside the family is an empty feed and does not read the index; `t=search` without `cat` stays unfiltered; caps still advertise `audio-search`.
- [ ] Leave item XML, magnets and the Archive `.torrent` link unchanged.

## Out of scope

- Empty `t=search` latest-items feed (`indexer-jqr`).
- New search parameters (artist, album, season, ids).
