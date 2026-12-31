-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: two RETURNING lists that differ are each read as the query they are, over the rows the
--   statement returns from (docs/SOUNDNESS.md, "Two `RETURNING` lists that differ are two
--   queries"); an UPDATE returns from the rows it matched, as it leaves them. The value stored is
--   the cast of c + 1 to the column's type, which the frontend keeps as a function it does not
--   read where the operand is an expression: the pair is true and may go unproved
-- argument: c + 1 is an integer and a an integer column, so the a stored is c + 1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
UPDATE t SET a = c + 1 WHERE id = $1 RETURNING a;
UPDATE t SET a = c + 1 WHERE id = $1 RETURNING c + 1;
