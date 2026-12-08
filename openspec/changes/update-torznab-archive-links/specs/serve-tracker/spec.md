## MODIFIED Requirements

### Requirement: Torznab magnets name this tracker when asked
<!-- base: 648473037c5780b100d7a887cac63bf125d07f0e openspec/specs/serve-tracker/spec.md -->
Item magnets SHALL NOT copy `tracker.announce_urls`. Their `tr`
parameters SHALL be the Torznab Archive tracker list and then each
`--torznab-tracker`, as `serve-torznab` defines. This tracker's announce
URL SHALL appear on an item magnet only when that URL is one of those
configured Torznab values. The server SHALL NOT invent an announce URL
from its bind address. The catalogue torrent SHALL still use
`tracker.announce_urls`.

#### Scenario: an explicit Torznab list is appended
- GIVEN the Archive tracker defaults, and both `--torznab-tracker` and `--tracker-announce` are set to different URLs
- WHEN a search returns an item
- THEN the magnet's `tr` values are the Archive trackers and then the `--torznab-tracker` list, in order, and the announce URL is absent

#### Scenario: announce URLs do not fill item magnets
- GIVEN no `--torznab-tracker` and one announce URL
- WHEN a search returns an item
- THEN the magnet's `tr` values are only the Archive tracker defaults

#### Scenario: a cleared Archive list leaves item magnets tracker-less
- GIVEN the Archive tracker list is cleared and no `--torznab-tracker` is set, whether or not an announce URL is set
- WHEN a search returns an item
- THEN the magnet has no `tr`
