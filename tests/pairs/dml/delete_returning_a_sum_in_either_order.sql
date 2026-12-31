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
--   queries"); a DELETE returns from the rows it deletes, as they were. The lists are two
--   expressions, compared as a query's are
-- argument: integer addition is commutative
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
DELETE FROM t WHERE id > $1 RETURNING a + c;
DELETE FROM t WHERE id > $1 RETURNING c + a;
