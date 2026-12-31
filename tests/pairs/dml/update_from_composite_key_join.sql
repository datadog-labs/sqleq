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
-- origin: an UPDATE ... FROM whose SET reads its FROM list is read over its join, under the
--   assumption that no row of the target matches twice (docs/SOUNDNESS.md, "An `UPDATE … FROM`
--   whose `SET` reads the `FROM` list"). A key of two columns, both of them joined on
-- argument: (k1, k2) is q's key, so a row of t matches at most one row of q; the conjuncts are in
--   either order
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE q (k1 bigint, k2 bigint, x integer, PRIMARY KEY (k1, k2));
UPDATE t SET a = q.x FROM q WHERE q.k1 = t.id AND q.k2 = t.c;
UPDATE t SET a = q.x FROM q WHERE q.k2 = t.c AND q.k1 = t.id;
