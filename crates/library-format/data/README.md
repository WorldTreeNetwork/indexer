# Language data

Unmodified iso-codes JSON, pinned at 0fa2d0bfa4a5e7e35c10dc26a892f359f42f22a4.
SHA-256: 0e9c25b3860cec74ce9367b0434c538caac4a3128a4c91c5fc7824fdc648d479.
Copyright 2016 Dr. Tobias Quathamer; LGPL-2.1-or-later, per UPSTREAM-REUSE.toml.
Original bytes and complete license accompany the package. Rust code stays MIT.

Runtime transforms: select alpha_2 entries, add canonical/alpha_3/bibliographic
codes and English semicolon variants with optional trailing parenthetical removed.
Lookup trims and ASCII-lowercases; scc->sr is an observed-feed addition.
No table text is modified in place. No runtime network access.
