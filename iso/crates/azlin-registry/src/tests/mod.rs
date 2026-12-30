//! The acceptance checks of lane W1-S9a for the crate `azlin-registry`: one file per group of
//! checks, each test named `s9a_NN_<what_it_asserts>` after the numbered check of the brief
//! (the checks of the other registry lanes live in their own directories).
//!
//! | file | checks |
//! |---|---|
//! | `doc_tables` | S9A-01, -12, -13, -24 and the policy field list: the plan's own tables |
//! | `rows_tests` | S9A-02, -03, -22, -25 and the codec of the rows |
//! | `store_tests` | S9A-04, -05, -06, -07 |
//! | `work_lists_tests` | S9A-07, the tick's work lists at their boundaries |
//! | `digest_tests` | S9A-08, -09 |
//! | `dump_tests` | S9A-10 |
//! | `dump_rows_tests` | what an account takes along when it moves, table by table, and what keeps it from moving |
//! | `entries_tests` | the entries of the signed logs: written with their rows, never replaced, read page by page |
//! | `space_rows_tests` | the rows about the spaces: whose space it is, the order of the keys, the overlay, the digest |
//! | `team_rows_tests` | the rows about a team: the order of the keys, the overlay, the digest |
//! | `events_tests` | S9A-14 and the apply plumbing |
//! | `group_rows_tests` | the rows of the user groups and the rule that no operator database holds a group table |
//! | `group_store_tests` | the store seam of the user groups: pages, the overlay, the digest, the dump, `group_changes` |
//! | `signing_tests` | S9A-28, second half: the rule against azlin-contract |
//! | `invitation_tests` | the paid plans that wait for the first who shows their secret: until when they stay, the overlay, the digest |
//! | `hygiene_tests` | S9A-21, -26 |

mod digest_tests;
mod doc_tables;
mod dump_rows_tests;
mod dump_tests;
mod entries_tests;
mod events_tests;
mod group_rows_tests;
mod group_store_tests;
mod hygiene_tests;
mod invitation_tests;
mod rows_tests;
mod signing_tests;
mod space_rows_tests;
mod store_tests;
mod support;
mod team_rows_tests;
mod work_lists_tests;
