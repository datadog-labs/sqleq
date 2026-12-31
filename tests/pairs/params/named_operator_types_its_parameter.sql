-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: OPERATOR(pg_catalog.op) is the built-in operator a bare op is read as, at the precedence
--   Postgres gives every OPERATOR(..) (docs/SOUNDNESS.md, "An operator written by name"): a
--   parameter under it takes its partner's type, as under the bare operator (issue #566 is the same
--   question of IS DISTINCT FROM)
-- witness: m = {(1, 0.5)}, $1 = 0.5: Postgres types $1 numeric, as n is, and A returns the row; B
--   returns none
CREATE TABLE m (id bigint PRIMARY KEY, n numeric);
SELECT id FROM m WHERE n OPERATOR(pg_catalog.=) $1 AND $1 > 0 AND $1 < 1;
SELECT id FROM m WHERE false;
