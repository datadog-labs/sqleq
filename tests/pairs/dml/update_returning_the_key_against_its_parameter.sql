-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two RETURNING lists that differ are each read as the query they are, over the rows the
--   statement returns from (docs/SOUNDNESS.md, "Two `RETURNING` lists that differ are two
--   queries"); an UPDATE returns from the rows it matched, as it leaves them. The statement an
--   application writes to read back what it stored, against one that hands back what it already
--   knows
-- argument: the rows matched have id = $1, and their a is the c they had: A returns (id, a) and B
--   the same two values by other names
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
UPDATE t SET a = c WHERE id = $1 RETURNING id, a;
UPDATE t SET a = c WHERE id = $1 RETURNING $1::bigint, c;
