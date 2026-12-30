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
--   reads the two as one table, as sqleq-solver does (src/opaque.rs, docs/CVC5.md); the sources are
--   a semi-join under its two spellings
-- argument: a row of t passes EXISTS where some row of u names it, which is where its id is among
--   the t_id of u; both sides take the same slice of those rows
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
CREATE TABLE u (id bigint PRIMARY KEY, t_id bigint, c integer);
SELECT s.id FROM (SELECT id, a FROM t WHERE EXISTS (SELECT 1 FROM u WHERE u.t_id = t.id) ORDER BY a LIMIT $1) AS s WHERE s.a < 9;
SELECT s.id FROM (SELECT id, a FROM t WHERE id IN (SELECT t_id FROM u) ORDER BY a LIMIT $1) AS s WHERE s.a < 9;
