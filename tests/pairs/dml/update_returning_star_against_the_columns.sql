-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two RETURNING lists that differ are each read as the query they are, over the rows the
--   statement returns from (docs/SOUNDNESS.md, "Two `RETURNING` lists that differ are two
--   queries"). * is the declared columns in their order, so the two lists are one
-- argument: both return the row the UPDATE leaves, column for column
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
UPDATE t SET a = $2 WHERE id = $1 RETURNING *;
UPDATE t SET a = $2 WHERE id = $1 RETURNING id, a, c, b;
