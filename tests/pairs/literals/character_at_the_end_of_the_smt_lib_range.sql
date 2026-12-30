-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: unsupported
-- expect lean: unsupported
-- origin: a cvc5 proof was about to decide a portfolio verdict, and cvc5 proved this pair: its
--   strings end at U+2FFFF, so "at or above the one-character string U+2FFFF" and "begins with
--   U+2FFFF" were one predicate, where PostgreSQL has U+30000 above it. A literal with one of
--   the last 1,504 characters of that alphabet is refused (src/cvc5/translate.rs, `string`)
-- witness: t = {(1, '𰀀')}, the character U+30000: A returns the row, B returns none
create table "t" ("id" INTEGER PRIMARY KEY, "s" TEXT COLLATE "C");
SELECT "id" FROM "t" WHERE "s" >= '𯿿';
SELECT "id" FROM "t" WHERE "s" LIKE '𯿿%';
