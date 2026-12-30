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
-- origin: a column whose every cell is DEFAULT is a column the INSERT leaves out, whatever its
--   default is: Postgres writes the default's expression in each such cell
-- argument: A draws the sequence once for each of its two rows, in their order, as B does for
--   the column it leaves out, and the rows are the same two in the same order
create table "t" ("id" SERIAL, "a" INTEGER);
INSERT INTO t (id, a) VALUES (DEFAULT, $1), (DEFAULT, $2);
INSERT INTO t (a) VALUES ($1), ($2);
