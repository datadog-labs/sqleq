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
--   whose `SET` reads the `FROM` list"). w has no key, so a row of t may match several rows of w:
--   A takes its value from an unspecified one of them, the assumption is not provable, and nothing
--   is proved
-- witness: t = {(1, 10, 100, 'x')}, w = {(100, 1), (100, 2)} in that order: A leaves a = 1 on
--   PostgreSQL 17 and 18, B leaves a = 2
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE w (k bigint, x integer);
UPDATE t SET a = w.x FROM w WHERE w.k = t.c;
UPDATE t SET a = (SELECT max(w.x) FROM w WHERE w.k = t.c) WHERE EXISTS (SELECT 1 FROM w WHERE w.k = t.c);
