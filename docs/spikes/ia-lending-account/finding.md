---
spike_id: ia-lending-account
hypothesis_id: null
source_synthesis: null
run_at: 2026-12-11T00:32:15Z
time_spent_min: 15
verdict: no-go
version-pinned: null
---

# Spike: borrow a lending-library item by connecting an Internet Archive account

## Claim Tested

Open Stacks can borrow an Internet Archive lending-library item for a visitor by connecting an Internet Archive account (an API key or a session this site holds) and then show the files here.

## Minimal Test

No production code. `repro-command.sh` calls `https://archive.org/services/loans/loan/` for `prideandprejudice00aust` with no cookies and no S3 keys. The actions were `availability`, `browse_book`, `borrow_book`, `media_url`, and `authentication_document`. Metadata for that identifier confirms the item exists.

## Evidence

`availability` returned HTTP 200 with `userid: null`, `is_lendable: true`, `is_readable: false`, `available_to_browse: true`, and `available_to_borrow: false` for this copy.

`browse_book` and `borrow_book` returned HTTP 401 `{"error":"Not logged in."}`.

`media_url` returned HTTP 400 asking for a format (`lcp_pdf`, `lcp_epub`, `lcp_audiobook`, `pdf`, `epub`, `bookreader`, `webpub`). It did not return file bytes.

`authentication_document` returned HTTP 200, an OPDS authentication document. Its grants are an OAuth password grant and authorization-code-with-PKCE. Both authenticate at `archive.org` (`/services/oauth2/access_token.php` and `/login`). That is the patron signing into the Archive, which is how Thorium and Cantook open a borrowed book. It is not a key this site can hold and spend for whoever is looking.

Open Library's own borrow path uses the patron's Archive S3 keys from that patron's session (internetarchive/openlibrary issue 12856). One operator account would be one patron: one loan at a time, in our name.

`/stream/{id}`, `/embed/{id}`, and `/details/{id}` returned HTTP 200 with no `X-Frame-Options`. A top-level link to `/details/{id}` is a normal navigation, so the visitor's existing Archive login goes with them. An iframe on our origin would be a third-party context for those cookies. This spike did not log in, so it does not claim the iframe can complete a borrow.

## Verdict: no-go

Connecting an Internet Archive account to this site does not let a visitor borrow. The loan API refuses `borrow_book` and `browse_book` until the caller is that patron. Holding a key here would borrow as us, not as them, and would use up our one loan.

## Why the Hypothesis Is Wrong

The loan is the patron's login at archive.org. Availability is public. The bytes and the borrow action are not. There is no third-party "connect account" that transfers a loan onto openstacks.worldtree.network.

## Recommended Replan

When an item is missing, do not offer Download .torrent. When it is in the lending library, do not offer that torrent as the way to read it. Show the public availability fields and a top-level link to `https://archive.org/details/{identifier}`, where the visitor borrows with their own Archive account. Leave the signed infohash on the page. Do not collect an Archive password, and do not store an operator key for borrowing.

## Public availability contract used by the item page

Rechecked 2026-12-10 during `indexer-eap.5`: a credential-free GET to
`https://archive.org/services/loans/loan/?action=availability&identifier=prideandprejudice00aust`
returned `status: "OK"` with a `lending_status` object. The page uses only
`available_to_browse`, `available_to_borrow`, `available_browsable_copies`,
`max_browsable_copies`, `available_borrowable_copies`, and
`max_borrowable_copies`. That response had browse availability true, borrow
availability false, one of one browsable copies and zero of zero borrowable
copies. These are a snapshot, not a guarantee of a later loan.

The implemented request omits credentials and has an eight-second timeout.
Failure or an invalid response means availability unknown; it does not mean
zero copies. Borrowing stays on the Archive's item page. Metadata request
failure is also distinct from confirmed missing metadata or HTTP 404/410;
the signed catalogue record and infohash survive either outcome.
