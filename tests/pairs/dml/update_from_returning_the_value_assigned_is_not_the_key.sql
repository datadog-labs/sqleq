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
-- origin: an UPDATE ... FROM whose SET reads its FROM list is read over its join, under the
--   assumption that no row of the target matches twice (docs/SOUNDNESS.md, "An `UPDATE … FROM`
--   whose `SET` reads the `FROM` list"). Two RETURNING lists that differ over a join without a key
-- witness: t = {(1, 10, 100, 'x')}, w = {(100, 7)}: A returns 7, B returns 1
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE w (k bigint, x integer);
UPDATE t SET a = w.x FROM w WHERE w.k = t.c RETURNING t.a;
UPDATE t SET a = w.x FROM w WHERE w.k = t.c RETURNING t.id::integer;
