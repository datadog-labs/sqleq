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
--   whose `SET` reads the `FROM` list"). A row of the target is updated where a row of the FROM
--   list matches it. A predicate that holds of the target's row alone still matches nothing while
--   the list is empty, which is why a matched row is known by the frontend's marker and not by the
--   predicate
-- witness: t = {(4, 1, NULL, 'z')}, w = {}: A updates nothing, B sets a to NULL
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE w (k bigint, x integer);
UPDATE t SET a = w.x FROM w WHERE w.k = t.c OR t.a = 1;
UPDATE t SET a = (SELECT max(w.x) FROM w WHERE w.k = t.c) WHERE t.a = 1 OR EXISTS (SELECT 1 FROM w WHERE w.k = t.c);
