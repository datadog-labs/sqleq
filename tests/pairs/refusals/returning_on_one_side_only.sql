-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: not-comparable
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: a RETURNING list on one side only is refused (docs/SOUNDNESS.md): the two statements do
--   not hand back the same kind of result, and sqleq-fuzz does not compare them either
-- witness: t = {(1, 10, 11, 'x')}, $1 = 1: both delete the row; A returns (1) and B returns no row
--   at all
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c integer, b text);
DELETE FROM t WHERE id = $1 RETURNING id;
DELETE FROM t WHERE id = $1;
