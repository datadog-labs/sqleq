-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two RETURNING lists that differ are each read as the query they are, over the rows the
--   statement returns from (docs/SOUNDNESS.md, "Two `RETURNING` lists that differ are two
--   queries"); refused: Postgres reads an UPDATE's RETURNING before its SET and types $2 there, as
--   a text, and the frontend does not follow that order, so it reads no parameter whose uses do
--   not all state one type
-- argument: b is a text column and $2 a text on both sides, so the b stored is $2
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
UPDATE t SET b = $2 WHERE id = $1 RETURNING $2;
UPDATE t SET b = $2 WHERE id = $1 RETURNING b;
