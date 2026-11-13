//! The adversarial shape matrix of `restore_requests` (X-DELTA-OFFSITE5, the third review round of a customer's
//! point-in-time restore).
//!
//! Turso grants a node's token all four verbs on the table and SQLite keeps any value in any column, so a
//! compromised node token can store a BLOB or a NULL in `id` (which is no `not null`), a REAL, `9e999` or a text
//! in an integer column, a megabyte in a text one, a NUL in the middle of a text that is then cut short by
//! `length`, bytes that are no UTF-8 stored as TEXT (X-DELTA-OFFSITE6-6). Three rounds found a hole each in the shape of one such row (200 junk stamps, 200 BLOB ids, ten fat
//! rows), each time after a fix that closed the shape the round before had tried. The lesson of the third was to
//! close the class and to test it with ALL the shapes at once: this is the list, written once for the tests of
//! every crate that reads or writes the table (the leader's loop in `azinit`, the token server's cap, poll and tick,
//! the key rotation, `azctl`): the tests plant the rows of every shape beside one legitimate signed request that a
//! node token edited to `done` and a second one still `queued`, and each asserts the property its name says for the
//! whole matrix. A shape this list does not hold is the next finding.
//!
//! Data only (the values as [`Value`]s, each crate puts them into its own SQLite): the crates' tests turn on this
//! library's `pins` feature, which compiles the tests' kits; nothing here ships.

use crate::hrana::Value;

/// A mebibyte: the size of a "fat" value. Ten of them are above the 10,000,000 bytes the control database answers
/// at most ([`crate::release::SQLD_MAX_RESPONSE_BYTES`]).
pub const MIB: usize = 1 << 20;
/// How many junk rows of one shape a test plants (the review's 200 and a margin).
pub const ROWS: usize = 250;
/// How many junk rows of a shape with a megabyte in each a test plants: more than the ten that exceed the control
/// database's answer limit.
pub const FAT_ROWS: usize = 12;

/// The numbers of the sweep's rows of a shape are below this one and the queue's start at it: the number an id is
/// made of tells the two roles apart (and `tag * 2 * ROLE_STRIDE` the shapes).
const ROLE_STRIDE: usize = 4096;

const _: () = assert!(FAT_ROWS >= 10 && ROWS >= 250 && ROWS < ROLE_STRIDE);

/// The ten columns of the table, in the order of [`Shape::row`]'s values.
pub const COLUMNS: [&str; 10] = [
    "id",
    "bucket",
    "prefix",
    "as_of",
    "requested_at",
    "status",
    "done_at",
    "objects",
    "error",
    "sig",
];

/// SQLite's own `hex()` writes upper case; the reads decode either.
fn upper_hex(data: &[u8]) -> String {
    crate::hex(data).to_uppercase()
}

/// A text column of a row as the select lists of [`crate::restore_status`] carry it (`hex(cast(c as blob))`): for a test that
/// builds the rows the readers read by hand instead of selecting them.
#[must_use]
pub fn selected_text(text: &str) -> Value {
    Value::Text(upper_hex(text.as_bytes()))
}

/// [`selected_text`] of bytes, which need not be UTF-8.
#[must_use]
pub fn selected_bytes(data: &[u8]) -> Value {
    Value::Text(upper_hex(data))
}

/// What a junk row is made in: the bucket the legitimate requests name (a real bucket of the leader's block, and
/// the drive's own on the token server), the clock, and the stamp of the legitimate request the junk is to hide.
#[derive(Debug, Clone)]
pub struct World {
    /// The bucket the junk names.
    pub bucket: String,
    /// The clock the stamps are read against (the database's, which the token server's stamps are within seconds of).
    pub now: crate::units::UnixSecs<crate::units::WorkerClock>,
    /// The stamp of the legitimate request: the junk of the sweep sorts at and above it.
    pub request_at: crate::units::UnixSecs<crate::units::WorkerClock>,
}

/// Which read a junk row is made to hurt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The leader's sweep and the readers of the whole table: the word `x`, a stamp just above the request's (or at
    /// it, for a shape that ties), so the junk sorts before the request in a newest-first read.
    Sweep,
    /// The leader's queue (oldest first) and the cap: the word `queued` and a stamp smaller than any real one, so the
    /// junk comes first in a read of the oldest.
    Queue,
}

/// One storage shape of one column: the junk row is well formed in every other column.
#[derive(Clone, Copy)]
pub struct Shape {
    /// What the shape is, for a failure message.
    pub name: &'static str,
    /// The one column that holds the odd value.
    pub column: &'static str,
    /// Each row holds a megabyte or more: [`FAT_ROWS`] of them are planted, not [`ROWS`].
    pub fat: bool,
    /// The most rows the table can hold of it (the primary key holds one empty id).
    pub most: usize,
    /// The table's own `not null` refuses the row: the insert fails and there is no such row.
    pub refused: bool,
    /// The junk has the very stamp of the legitimate request (a keyset cursor's tie), not one above it.
    pub tie: bool,
    /// The five columns the token server signs (id, bucket, prefix, as_of, requested_at) are of the shape it writes:
    /// the types and the byte lengths (the clock is [`Shape::ahead`]'s).
    pub signed_ok: bool,
    /// The `sig` is text of the length of a signature.
    pub sig_ok: bool,
    /// The stamp is an integer past the clock by more than the five minutes a Worker's clock may lie.
    pub ahead: bool,
    /// The odd value is a BLOB the insert turns into TEXT with `cast(? as text)` ([`Shape::bind`]): the only way to store
    /// bytes that are no UTF-8 in a TEXT column.
    pub as_text: bool,
    /// The odd value is a text that is no UTF-8. SQL cannot tell it from a text that is, so the row has a request's shape
    /// in every statement, and the strict reads in Rust (which hold the UTF-8) read no request, no word or no signature
    /// from it: the one place the two shapes differ (X-DELTA-OFFSITE6-6).
    pub not_utf8: bool,
    value: fn(usize, i64) -> Value,
}

impl Shape {
    fn new(column: &'static str, name: &'static str, value: fn(usize, i64) -> Value) -> Shape {
        Shape {
            name,
            column,
            fat: false,
            most: usize::MAX,
            refused: false,
            tie: false,
            signed_ok: true,
            sig_ok: true,
            ahead: false,
            as_text: false,
            not_utf8: false,
            value,
        }
    }

    fn fat(mut self) -> Shape {
        self.fat = true;
        self
    }

    fn most(mut self, n: usize) -> Shape {
        self.most = n;
        self
    }

    fn refused(mut self) -> Shape {
        self.refused = true;
        self
    }

    fn tie(mut self) -> Shape {
        self.tie = true;
        self
    }

    fn bad_signed(mut self) -> Shape {
        self.signed_ok = false;
        self
    }

    fn bad_sig(mut self) -> Shape {
        self.sig_ok = false;
        self
    }

    fn ahead(mut self) -> Shape {
        self.ahead = true;
        self
    }

    fn not_utf8(mut self) -> Shape {
        self.as_text = true;
        self.not_utf8 = true;
        self
    }

    /// The placeholder number `n` of the column this shape is about: `?n`, or `cast(?n as text)` for bytes that are to be
    /// stored as TEXT. (`update restore_requests set <column> = <bind>` writes the odd value alike.)
    #[must_use]
    pub fn bind(&self, n: usize) -> String {
        if self.as_text {
            format!("cast(?{n} as text)")
        } else {
            format!("?{n}")
        }
    }

    /// The insert of one row of [`Shape::row`]'s values: ten placeholders in the order of [`COLUMNS`], the shape's own
    /// column through [`Shape::bind`].
    #[must_use]
    pub fn insert_sql(&self) -> String {
        let values: Vec<String> = COLUMNS
            .iter()
            .enumerate()
            .map(|(i, c)| {
                if *c == self.column {
                    self.bind(i + 1)
                } else {
                    format!("?{}", i + 1)
                }
            })
            .collect();
        format!(
            "insert into restore_requests({}) values ({})",
            COLUMNS.join(", "),
            values.join(", ")
        )
    }

    /// Whether SQL cannot tell the row from a request the token server wrote: every signed column and the signature
    /// have its shape. Only such a row can fail a verification and be told one by one.
    #[must_use]
    pub fn well_formed(&self) -> bool {
        self.signed_ok && self.sig_ok
    }

    /// How many rows of this shape a test plants: `small` of a shape with small values, `fat` of one with a
    /// megabyte in each, never more than the table can hold.
    #[must_use]
    pub fn count(&self, small: usize, fat: usize) -> usize {
        self.most.min(if self.fat { fat } else { small })
    }

    /// The ten values of junk row number `i` of this shape, `tag` telling the shape's rows from another's by their id:
    /// the id is `j<tag>_<i>` unless the shape is about the id, and then the number the id is made of carries the tag
    /// (and the role), so no two rows of the whole matrix meet in one table's primary key (a test plants every shape
    /// into one table; the NULL ids and the one empty id apart, which the shapes hold once).
    #[must_use]
    pub fn row(&self, tag: usize, role: Role, i: usize, w: &World) -> [Value; 10] {
        let step = (i % 100) as i64;
        let (now, request_at) = (w.now.get(), w.request_at.get());
        let stamp = match role {
            Role::Sweep if self.tie => request_at,
            Role::Sweep => (request_at + 1 + step).min(now),
            Role::Queue => 1 + step / 2,
        };
        let (word, letter, k) = match role {
            Role::Sweep => ("x", 's', i),
            // the queue's rows are told from the sweep's by their number too, so an id a shape makes of it is its own
            Role::Queue => ("queued", 'q', i + ROLE_STRIDE),
        };
        // and the shapes are told from one another by theirs: a row is far below `ROLE_STRIDE` rows of a shape
        let k = k + tag * 2 * ROLE_STRIDE;
        let mut v = [
            Value::Text(format!("j{tag:02}{letter}_{i:05}")),
            Value::Text(w.bucket.clone()),
            Value::Text("q/".into()),
            Value::Integer(0),
            Value::Integer(stamp),
            Value::Text(word.into()),
            Value::Null,
            Value::Null,
            Value::Null,
            Value::Text(good_sig()),
        ];
        if let Some(at) = COLUMNS.iter().position(|c| *c == self.column) {
            if let Some(slot) = v.get_mut(at) {
                *slot = (self.value)(k, now);
            }
        }
        v
    }
}

/// A signature's length of text no generation signed.
#[must_use]
pub fn good_sig() -> String {
    "A".repeat(crate::keys::ed::SIG_B64_LEN)
}

fn fat_text(i: usize) -> String {
    format!("{i:05}{}", "x".repeat(MIB))
}

/// A text of `i`, a NUL and a megabyte: `length` of it stops at the NUL, the whole value does not.
fn behind_a_nul(head: &str, i: usize) -> String {
    format!("{head}{i:05}\0{}", "x".repeat(MIB))
}

/// Bytes that are no UTF-8 (`0xFF` and `0xFE` are in no UTF-8 text) and the number of the row, so the rows of a shape differ
/// where they are keys.
fn not_utf8_of(i: usize) -> Value {
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(format!("{i:08}").bytes());
    Value::Blob(bytes)
}

/// A BLOB of the number `i`, three bytes of it (every number of the whole matrix is far below two to the 24th).
fn blob_of(i: usize) -> Value {
    Value::Blob(vec![0xAB, (i >> 16) as u8, (i >> 8) as u8, i as u8])
}

/// Every storage shape of every column (see the module's header), the control (a row of the shape the token server
/// writes with a signature nobody made) among them.
#[must_use]
pub fn shapes() -> Vec<Shape> {
    vec![
        // the id: text, empty text, a megabyte, a megabyte behind a NUL, one byte too long, a BLOB, a NULL, an
        // integer (stored as text), and the three that tie with the legitimate request's stamp
        Shape::new("id", "an empty id", |_, _| Value::Text(String::new()))
            .most(1)
            .bad_signed(),
        Shape::new("id", "an id of 1 MiB", |i, _| Value::Text(fat_text(i)))
            .fat()
            .bad_signed(),
        Shape::new("id", "an id of 1 MiB behind a NUL", |i, _| {
            Value::Text(behind_a_nul("", i))
        })
        .fat()
        .bad_signed(),
        Shape::new("id", "an id of 65 bytes", |i, _| {
            let head = format!("{i:05}");
            let pad = 65usize.saturating_sub(head.len());
            Value::Text(format!("{head}{}", "i".repeat(pad)))
        })
        .bad_signed(),
        Shape::new("id", "a BLOB id", |i, _| blob_of(i)).bad_signed(),
        Shape::new("id", "a NULL id", |_, _| Value::Null).bad_signed(),
        Shape::new("id", "an integer id (stored as text)", |i, _| {
            Value::Integer(i as i64)
        }),
        Shape::new(
            "id",
            "an id that sorts after every real one, at the request's stamp",
            |i, _| Value::Text(format!("zzzz{i:05}")),
        )
        .tie(),
        Shape::new("id", "a BLOB id at the request's stamp", |i, _| blob_of(i))
            .tie()
            .bad_signed(),
        Shape::new("id", "a NULL id at the request's stamp", |_, _| Value::Null)
            .tie()
            .bad_signed(),
        // bytes that are no UTF-8 stored as TEXT: any column holds them and SQL cannot tell them from a text that is
        Shape::new("id", "an id that is no UTF-8", |i, _| not_utf8_of(i)).not_utf8(),
        Shape::new(
            "id",
            "an id that is no UTF-8, at the request's stamp",
            |i, _| not_utf8_of(i),
        )
        .not_utf8()
        .tie(),
        // the stamp (`requested_at`)
        Shape::new("requested_at", "a REAL stamp", |_, now| {
            Value::Float(now as f64 - 100.5)
        })
        .bad_signed(),
        Shape::new("requested_at", "an infinite stamp (9e999)", |_, _| {
            Value::Float(f64::INFINITY)
        })
        .bad_signed(),
        Shape::new("requested_at", "a text stamp", |_, _| {
            Value::Text("z".into())
        })
        .bad_signed(),
        Shape::new("requested_at", "a negative stamp", |_, _| {
            Value::Integer(-5)
        }),
        Shape::new("requested_at", "a stamp far in the future", |_, _| {
            Value::Integer(9_000_000_000_000)
        })
        .ahead(),
        Shape::new("requested_at", "a stamp ten minutes ahead", |_, now| {
            Value::Integer(now + 600)
        })
        .ahead(),
        Shape::new(
            "requested_at",
            "a stamp two minutes ahead (a fast Worker clock)",
            |_, now| Value::Integer(now + 120),
        ),
        Shape::new("requested_at", "a NULL stamp", |_, _| Value::Null)
            .refused()
            .bad_signed(),
        // `as_of`
        Shape::new("as_of", "a REAL as_of", |_, _| Value::Float(1.5)).bad_signed(),
        Shape::new("as_of", "an infinite as_of (9e999)", |_, _| {
            Value::Float(f64::INFINITY)
        })
        .bad_signed(),
        Shape::new("as_of", "a text as_of", |_, _| Value::Text("x".into())).bad_signed(),
        Shape::new("as_of", "a negative as_of", |_, _| Value::Integer(-5)),
        Shape::new("as_of", "the largest as_of", |_, _| {
            Value::Integer(i64::MAX)
        }),
        Shape::new("as_of", "a NULL as_of", |_, _| Value::Null)
            .refused()
            .bad_signed(),
        // the bucket and the prefix
        Shape::new("bucket", "a bucket of 1 MiB", |i, _| {
            Value::Text(fat_text(i))
        })
        .fat()
        .bad_signed(),
        Shape::new("bucket", "a BLOB bucket", |i, _| blob_of(i)).bad_signed(),
        Shape::new("bucket", "a NULL bucket", |_, _| Value::Null)
            .refused()
            .bad_signed(),
        Shape::new("bucket", "a bucket that is no UTF-8", |i, _| not_utf8_of(i)).not_utf8(),
        Shape::new("prefix", "a prefix of 1 MiB", |i, _| {
            Value::Text(fat_text(i))
        })
        .fat()
        .bad_signed(),
        Shape::new("prefix", "a prefix of 1 MiB behind a NUL", |i, _| {
            Value::Text(behind_a_nul("p/", i))
        })
        .fat()
        .bad_signed(),
        Shape::new("prefix", "a prefix of 1,025 bytes", |_, _| {
            Value::Text("p".repeat(crate::restore_status::PREFIX_MAX + 1))
        })
        .bad_signed(),
        Shape::new("prefix", "a BLOB prefix", |i, _| blob_of(i)).bad_signed(),
        Shape::new(
            "prefix",
            "an empty prefix (a whole-drive request)",
            |_, _| Value::Text(String::new()),
        ),
        Shape::new("prefix", "a NULL prefix", |_, _| Value::Null)
            .refused()
            .bad_signed(),
        Shape::new("prefix", "a prefix that is no UTF-8", |i, _| not_utf8_of(i)).not_utf8(),
        // the status: the five words, and the ones that are none
        Shape::new("status", "the word queued", |_, _| {
            Value::Text("queued".into())
        }),
        Shape::new("status", "the word running", |_, _| {
            Value::Text("running".into())
        }),
        Shape::new("status", "the word done", |_, _| Value::Text("done".into())),
        Shape::new("status", "the word failed", |_, _| {
            Value::Text("failed".into())
        }),
        Shape::new("status", "the word refused", |_, _| {
            Value::Text("refused".into())
        }),
        Shape::new("status", "a word none of the five", |_, _| {
            Value::Text("cancelled".into())
        }),
        Shape::new("status", "an empty word", |_, _| Value::Text(String::new())),
        Shape::new("status", "a word of 1 MiB", |i, _| Value::Text(fat_text(i))).fat(),
        Shape::new("status", "queued and then 1 MiB", |_, _| {
            Value::Text(format!("queued{}", "x".repeat(MIB)))
        })
        .fat(),
        // SQL's `substr` stops at a NUL: this reads as the word `queued` to a select that cuts, and is not that word
        Shape::new("status", "queued, a NUL and more", |_, _| {
            Value::Text("queued\0more".into())
        }),
        Shape::new("status", "a BLOB word", |_, _| Value::Blob(vec![1, 2, 3])),
        Shape::new("status", "a NULL word", |_, _| Value::Null).refused(),
        Shape::new("status", "a word that is no UTF-8", |_, _| {
            Value::Blob(vec![0xFF, 0xFE, b'q'])
        })
        .not_utf8(),
        // the signature
        Shape::new("sig", "a short signature", |_, _| {
            Value::Text("AAAA".into())
        })
        .bad_sig(),
        Shape::new("sig", "a long signature (89 bytes)", |_, _| {
            Value::Text("A".repeat(crate::keys::ed::SIG_B64_LEN + 1))
        })
        .bad_sig(),
        Shape::new("sig", "a BLOB signature of 64 bytes", |_, _| {
            Value::Blob(vec![7; 64])
        })
        .bad_sig(),
        Shape::new("sig", "no signature (NULL)", |_, _| Value::Null).bad_sig(),
        Shape::new("sig", "a signature of 88 bytes that is no UTF-8", |_, _| {
            Value::Blob(vec![0xFF; crate::keys::ed::SIG_B64_LEN])
        })
        .not_utf8(),
        Shape::new("sig", "a signature of 1 MiB", |i, _| {
            Value::Text(fat_text(i))
        })
        .fat()
        .bad_sig(),
        Shape::new("sig", "88 bytes, a NUL, then 1 MiB", |_, _| {
            Value::Text(format!(
                "{}\0{}",
                "A".repeat(crate::keys::ed::SIG_B64_LEN),
                "x".repeat(MIB)
            ))
        })
        .fat()
        .bad_sig(),
        // the report the leader writes and the readers must not choke on
        Shape::new("done_at", "an infinite done_at (9e999)", |_, _| {
            Value::Float(f64::INFINITY)
        }),
        Shape::new("done_at", "a text done_at", |_, _| {
            Value::Text("soon".into())
        }),
        Shape::new("done_at", "a BLOB done_at", |i, _| blob_of(i)),
        Shape::new("objects", "an infinite objects (9e999)", |_, _| {
            Value::Float(f64::INFINITY)
        }),
        Shape::new("objects", "a text objects", |_, _| {
            Value::Text("many".into())
        }),
        Shape::new("objects", "a BLOB objects", |i, _| blob_of(i)),
        Shape::new("error", "an error of 1 MiB", |i, _| {
            Value::Text(fat_text(i))
        })
        .fat(),
        Shape::new("error", "an error of 1 MiB behind a NUL", |i, _| {
            Value::Text(behind_a_nul("", i))
        })
        .fat(),
        Shape::new("error", "a BLOB error of 1 MiB", |_, _| {
            Value::Blob(vec![9; MIB])
        })
        .fat(),
        Shape::new("error", "a small BLOB error", |i, _| blob_of(i)),
        Shape::new("error", "an error that is no UTF-8", |i, _| not_utf8_of(i)).not_utf8(),
        // the control: the shape the token server writes, a signature nobody made
        Shape::new(
            "as_of",
            "a well-formed row (an integer as_of, a signature's length of garbage)",
            |_, _| Value::Integer(0),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> World {
        World {
            bucket: "b".into(),
            now: crate::units::UnixSecs::new(1_800_000_000),
            request_at: crate::units::UnixSecs::new(1_799_999_400),
        }
    }

    /// What SQLite stores of `v` in `column` (type affinity): a number in a TEXT column is stored as its text, so an integer
    /// id is a usable text id. The kit's data is what a node token binds; the table's storage rules turn it into this.
    fn stored(column: &str, v: &Value) -> Value {
        let text_column = matches!(
            column,
            "id" | "bucket" | "prefix" | "status" | "error" | "sig"
        );
        match v {
            Value::Integer(i) if text_column => Value::Text(i.to_string()),
            Value::Float(f) if text_column => Value::Text(f.to_string()),
            other => other.clone(),
        }
    }

    /// The kit's own claims: the matrix covers every column and every storage class a node token can store - a NULL, a BLOB, a
    /// REAL and an infinity, a megabyte, a NUL in a text, bytes that are no UTF-8 stored as TEXT - and the ids of the rows of the
    /// whole matrix are distinct. (What the strict reads make of each shape is held against a real SQLite by the tests of the
    /// crates that have one: the readers take the hex of the select lists, not these values.)
    #[test]
    fn x_delta_offsite5_the_matrix_covers_every_column_and_every_storage_class() {
        let w = world();
        let all = shapes();
        // every column has a shape, and the storage classes a node token can store are all there
        for col in COLUMNS {
            assert!(
                all.iter().any(|s| s.column == col),
                "no shape for the column {col}"
            );
        }
        let kinds = |pick: fn(&Value) -> bool| {
            all.iter().any(|s| {
                let v = s.row(0, Role::Sweep, 0, &w);
                COLUMNS
                    .iter()
                    .position(|c| *c == s.column)
                    .is_some_and(|at| pick(&v[at]))
            })
        };
        assert!(kinds(|v| matches!(v, Value::Null)));
        assert!(kinds(|v| matches!(v, Value::Blob(_))));
        assert!(kinds(|v| matches!(v, Value::Float(f) if f.is_infinite())));
        assert!(kinds(|v| matches!(v, Value::Float(f) if f.is_finite())));
        assert!(kinds(|v| matches!(v, Value::Text(t) if t.len() > MIB)));
        assert!(kinds(|v| matches!(v, Value::Text(t) if t.contains('\0'))));
        // bytes that are no UTF-8, stored as TEXT, in every column that is read as a text
        for col in ["id", "bucket", "prefix", "status", "sig", "error"] {
            assert!(
                all.iter().any(|s| s.not_utf8 && s.column == col),
                "no shape of bytes that are no UTF-8 for {col}"
            );
        }
        for (tag, s) in all.iter().enumerate().filter(|(_, s)| s.not_utf8) {
            let at = COLUMNS
                .iter()
                .position(|c| *c == s.column)
                .expect("a column");
            let v = s.row(tag, Role::Sweep, 0, &w);
            assert!(
                matches!(&v[at], Value::Blob(b) if std::str::from_utf8(b).is_err()),
                "{}: bytes that are no UTF-8",
                s.name
            );
            assert!(
                s.as_text && s.bind(at + 1).starts_with("cast("),
                "{}",
                s.name
            );
        }
        // the rows of the whole matrix are distinct by id (a test plants every shape, in both roles, into one table, and the
        // primary key must hold them all; a NULL id repeats in SQLite and the shapes that hold the one empty id hold only it)
        let key = |v: &Value| match v {
            Value::Text(t) => format!("t{}:{}", t.len(), t.chars().take(24).collect::<String>()),
            Value::Blob(b) => format!("b{}:{:?}", b.len(), b.iter().take(24).collect::<Vec<_>>()),
            other => format!("{other:?}"),
        };
        let mut seen = std::collections::HashSet::new();
        for (tag, shape) in all.iter().enumerate() {
            let roles: &[Role] = if shape.most == usize::MAX {
                &[Role::Sweep, Role::Queue]
            } else {
                &[Role::Sweep]
            };
            for role in roles {
                for i in [0, 1, 2, 11, 249] {
                    if i >= shape.count(ROWS, FAT_ROWS) {
                        continue;
                    }
                    let id = stored("id", &shape.row(tag, *role, i, &w)[0]);
                    if matches!(id, Value::Null) {
                        continue;
                    }
                    assert!(
                        seen.insert(key(&id)),
                        "{} ({role:?}, row {i}): an id another row of the matrix has",
                        shape.name
                    );
                }
            }
        }
        // 69 shapes: five of them are refused by the table's own `not null`, one holds a single row, seven are bytes that are
        // no UTF-8
        assert_eq!(all.len(), 69);
        assert_eq!(all.iter().filter(|s| s.refused).count(), 5);
        assert_eq!(all.iter().filter(|s| s.not_utf8).count(), 7);
        assert!(all.iter().any(|s| s.fat) && all.iter().any(|s| s.tie));
    }

    /// The insert of a shape binds the ten values in the order of the columns, the odd one through `cast(? as text)` when
    /// it is bytes to be stored as TEXT, and no other.
    #[test]
    fn the_insert_of_a_shape_casts_only_the_bytes_that_are_text() {
        let all = shapes();
        let plain = all.iter().find(|s| s.name == "a BLOB id").expect("a shape");
        assert_eq!(
            plain.insert_sql(),
            "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, done_at, objects, error, sig) values (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"
        );
        let text = all
            .iter()
            .find(|s| s.name == "a prefix that is no UTF-8")
            .expect("a shape");
        assert_eq!(
            text.insert_sql(),
            "insert into restore_requests(id, bucket, prefix, as_of, requested_at, status, done_at, objects, error, sig) values (?1, ?2, cast(?3 as text), ?4, ?5, ?6, ?7, ?8, ?9, ?10)"
        );
        assert_eq!(text.bind(7), "cast(?7 as text)");
    }

    /// The sizes: a fat row carries a megabyte and ten of them are above the control database's answer limit; a
    /// page of small rows is far below it.
    #[test]
    fn x_delta_offsite5_ten_fat_rows_are_more_than_the_control_database_answers() {
        let limit = crate::release::SQLD_MAX_RESPONSE_BYTES.to_usize();
        assert!(10 * MIB > limit, "ten fat rows are above {limit} bytes");
        assert!(FAT_ROWS * MIB > limit);
    }
}
