// Unless explicitly stated otherwise all files in this repository are licensed under the
// Apache License Version 2.0.
// This product includes software developed at Datadog (https://www.datadoghq.com/).
// Copyright 2026-Present Datadog, Inc.

//! Which SQL a pair is written in: the syntax it is parsed by and the semantics it is lowered under.
//!
//! PostgreSQL 17 is the frontend's own, and the default. MySQL 8.4 is the other; what it reads and
//! what it refuses is in [`crate::mysql`].
//!
//! ## How the lowering learns the dialect
//!
//! A caller names it ([`crate::lower_with_dialect`]), and one place enters it for the length of that
//! lowering ([`enter`]). The helpers that have to know, several calls below anything a dialect is
//! passed to, ask [`current`]: whether a string literal is the untyped literal Postgres reads at the
//! type of whatever it meets ([`crate::types::is_string_literal`]) is one. The value is per thread
//! and scoped, so a lowering that ends, by returning or by unwinding, leaves the thread as it found
//! it, and two lowerings on two threads do not see each other's.
//!
//! Outside a lowering the dialect is [`Dialect::Postgres`], which is what every other entry point of
//! the crate has always read.

use std::cell::Cell;

/// The SQL a pair is written in.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Dialect {
    /// PostgreSQL 17.
    #[default]
    Postgres,
    /// MySQL 8.4 under its default `sql_mode`, with strings compared by identity
    /// (`utf8mb4_0900_bin`). See [`crate::mysql`].
    MySql,
}

impl Dialect {
    /// The names a command line and a case header spell the dialects by, in the order to list them.
    pub const NAMES: [&'static str; 2] = ["postgres", "mysql"];

    /// The dialect `name` spells, exactly as [`Dialect::NAMES`] lists it.
    pub fn parse(name: &str) -> Option<Dialect> {
        match name {
            "postgres" => Some(Dialect::Postgres),
            "mysql" => Some(Dialect::MySql),
            _ => None,
        }
    }

    /// The name [`Dialect::parse`] reads back.
    pub fn name(self) -> &'static str {
        match self {
            Dialect::Postgres => "postgres",
            Dialect::MySql => "mysql",
        }
    }

    pub fn is_mysql(self) -> bool {
        self == Dialect::MySql
    }
}

thread_local! {
    static CURRENT: Cell<Dialect> = const { Cell::new(Dialect::Postgres) };
}

/// The dialect of the lowering this thread is in, [`Dialect::Postgres`] outside one.
pub(crate) fn current() -> Dialect {
    CURRENT.with(Cell::get)
}

/// What [`enter`] hands back: the dialect to restore when it is dropped.
pub(crate) struct Entered(Dialect);

impl Drop for Entered {
    fn drop(&mut self) {
        CURRENT.with(|c| c.set(self.0));
    }
}

/// Make `dialect` the thread's current one until the value returned is dropped.
#[must_use = "the dialect is left when this is dropped"]
pub(crate) fn enter(dialect: Dialect) -> Entered {
    Entered(CURRENT.with(|c| c.replace(dialect)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dialect_is_entered_for_a_scope_and_left_after_it() {
        assert_eq!(current(), Dialect::Postgres);
        {
            let _mysql = enter(Dialect::MySql);
            assert_eq!(current(), Dialect::MySql);
            {
                let _postgres = enter(Dialect::Postgres);
                assert_eq!(current(), Dialect::Postgres);
            }
            assert_eq!(current(), Dialect::MySql);
        }
        assert_eq!(current(), Dialect::Postgres);
    }

    #[test]
    fn a_dialect_is_left_when_its_scope_unwinds() {
        let caught = std::panic::catch_unwind(|| {
            let _mysql = enter(Dialect::MySql);
            panic!("unwinding");
        });
        assert!(caught.is_err());
        assert_eq!(current(), Dialect::Postgres);
    }

    #[test]
    fn names_read_back() {
        for name in Dialect::NAMES {
            assert_eq!(Dialect::parse(name).map(Dialect::name), Some(name));
        }
        assert_eq!(Dialect::parse("MySQL"), None);
        assert_eq!(Dialect::parse(""), None);
    }
}
