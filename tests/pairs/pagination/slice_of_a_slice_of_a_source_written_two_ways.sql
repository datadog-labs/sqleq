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
-- origin: the same slice, by the same keys and counts, of two sources proved to return the same
--   rows is the same rows (docs/SOUNDNESS.md, "A row slice is taken as deterministic"); sqleq-cvc5
--   reads the two as one table, as sqleq-solver does (src/opaque.rs, docs/CVC5.md); a slice of a
--   slice: the sources of the outer two are the inner two, read as one table in their turn
-- argument: a is an integer, so a > 1 and a >= 2 keep the same rows, and both sides take the same
--   slice of them, and then the same slice of that one
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT s.id FROM (SELECT p.id, p.a FROM (SELECT id, a FROM t WHERE a > 1 ORDER BY a LIMIT $1) AS p ORDER BY p.id DESC LIMIT $2) AS s WHERE s.a < 9;
SELECT s.id FROM (SELECT p.id, p.a FROM (SELECT id, a FROM t WHERE a >= 2 ORDER BY a LIMIT $1) AS p ORDER BY p.id DESC LIMIT $2) AS s WHERE s.a < 9;
