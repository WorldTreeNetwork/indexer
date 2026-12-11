# Library search relevance fixtures

Run `cargo test -p index-server --test ranked_search library_search -- --nocapture`.
The test starts a local server with these synthetic records and sends each query to
the ranked JSON endpoint. Only signed fields enter the current index. Creator, year,
subject and description are inputs for evaluating the future enrichment in indexer-2h4.
Identifiers are deliberately opaque to avoid leaking those fields into title search.

Seven inputs reproduce published patron queries. Source keys beginning with
`fig2.1:` give the row of the Syracuse public-terminal log, and `section2.1`
identifies the authors’ discussion of a surname plus topic. The source inferred a
mathematics work by Gerald Alan Beer as a plausible intent. The brewing title in
this fixture tests that interpretation against a literal title match.
[Drabenstott, chapter 2](https://deepblue.lib.umich.edu/handle/2027.42/57991)

The `constructed` cases model partial titles, surname plus title, year and a
remembered description. `project` is the Douglas Adams example from the project
discussion. `exact-id` protects catalogue lookup. Log studies found frequent
partial-title and author/title queries and a strong preference for first-page
results. The mix here exercises different failures and does not estimate their
frequency among Archive users.
[Known-item searches and search tactics, four log studies](https://searchstudies.org/wp-content/uploads/2021/07/Transaction_logs_preprint.pdf)

All records (including edition details) and relevance judgments are test data.
For each query every listed relevant identifier should appear within its rank cutoff,
in any order. The two same-title editions test author recall and year disambiguation.
The score counts fully satisfied queries. Baseline cases must pass in CI. Other
cases print their observed ranks so improvements can land without freezing current
misses. Promote a case to required when its retrieval behavior ships.
