-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two INSERTs that leave out a column a sequence numbers are compared by their rows in
--   the order each VALUES list writes them, since the sequence numbers a row by its place
-- argument: both add (a = $1, b = $2) first and (a = $3, b = $4) second, so the sequence gives
--   the two rows the same two numbers in both
create table "t" ("id" SERIAL, "a" INTEGER, "b" INTEGER);
INSERT INTO t (a, b) VALUES ($1, $2), ($3, $4);
INSERT INTO t (b, a) VALUES ($2, $1), ($4, $3);
