-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: unsupported
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: an UPDATE ... FROM whose SET reads its FROM list is read over its join, under the
--   assumption that no row of the target matches twice (docs/SOUNDNESS.md, "An `UPDATE … FROM`
--   whose `SET` reads the `FROM` list"). The subquery form without its EXISTS writes every row,
--   the join only the rows it matches
-- witness: t = {(5, 5, 999, 'q')}, u = {}: A leaves a = 5, B sets a to NULL
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE u (k bigint PRIMARY KEY, x integer, n integer, s text);
UPDATE t SET a = u.x FROM u WHERE u.k = t.c;
UPDATE t SET a = (SELECT u.x FROM u WHERE u.k = t.c);
