## ADDED Requirements

### Requirement: Library off-host archive
The system SHALL add `index-crawler library-archive --library DIR --blob-door URL`, which verifies the installed snapshot completely, stores the snapshot file under the base58 Blake3 of its stored bytes, stores a bundle naming the head and that hash, records both hashes beside the head and prints the bundle hash. It SHALL send no blob the door already holds. `library --blob-door URL` SHALL archive after a completed sweep; a failed upload SHALL leave the installed head in place, exit unsuccessfully and name `library-archive` as the retry. `index-crawler library-restore --library DIR --blob-door URL --bundle HASH` SHALL refuse a directory holding a head, checkpoint or page spool, SHALL refuse any fetched blob whose Blake3 differs from its name or whose length exceeds the head's stored length, SHALL refuse a bundle whose file name is not the one its version dictates, and SHALL install the head only after the fetched snapshot passes the complete verification every reader applies. A refused restore SHALL leave no head and no snapshot. The index server SHALL NOT contact the door.

#### Scenario: archive twice
- GIVEN an installed snapshot already archived
- WHEN archive runs again, with or without its local record
- THEN the same bundle hash is returned and no blob is sent

#### Scenario: restore into a clean directory
- GIVEN a bundle hash and an empty directory
- WHEN restore runs
- THEN the head and every row equal the archived library

#### Scenario: door returns wrong bytes
- GIVEN a door answering the snapshot hash with altered or overlong bytes
- WHEN restore runs
- THEN it fails and the directory holds no head and no snapshot

#### Scenario: unsafe bundle
- GIVEN a bundle valid for its own hash whose head names a file outside the snapshot naming rule
- WHEN restore runs
- THEN it is refused before any snapshot is fetched
