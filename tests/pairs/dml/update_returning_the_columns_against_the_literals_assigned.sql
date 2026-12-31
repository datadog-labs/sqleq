-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two RETURNING lists that differ are each read as the query they are, over the rows the
--   statement returns from (docs/SOUNDNESS.md, "Two `RETURNING` lists that differ are two
--   queries"); an UPDATE returns from the rows it matched, as it leaves them: a literal of the
--   column's type is stored as it is
-- argument: every row matched is left with a = 7 and b = 'done'
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
UPDATE t SET a = 7, b = 'done' WHERE c = $1 RETURNING id, a, b;
UPDATE t SET a = 7, b = 'done' WHERE c = $1 RETURNING id, 7, 'done';
