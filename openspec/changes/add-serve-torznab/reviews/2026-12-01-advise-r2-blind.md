# Independent blind take (round 2)

Written before opening design.md, tasks.md, the round-1 review, or the amendment diff. No living capability specs exist under openspec/specs/ (only .gitkeep); evidence is the proposal, proposed delta, and cited implementation.

1. Pin one adopted snapshot through search and feed metadata so reload cannot mix generations.
2. Pin title-token semantics and newest-wins visibility to the existing Index API.
3. Refuse to describe a source-miss budget as a CPU or elapsed-time bound: warm postings can run without source calls.
4. Pin the budget before pack copying and verification, and avoid rebuilding manifest-wide verification maps per request.
5. Pin permit ownership to the blocking work, with cancellation-safe cleanup of any thread-local budget.
6. Pin finite admission and reject zero execution capacity rather than allowing permanent waits.
7. Pin checked paging arithmetic, candidate-prefix filtering, and exact versus lower-bound totals.
8. Refuse an exhaustion claim based only on filling a result window; account for lookahead and the Index's eager stream advancement.
9. Pin required RSS channel fields, valid XML characters, magnet encoding, and an executable protocol oracle.
10. Accept bounded pack reads with disclosed residual cache-hit work as a tradeoff, provided overload and truncation remain observable.
