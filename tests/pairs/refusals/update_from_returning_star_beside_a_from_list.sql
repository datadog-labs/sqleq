-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: a bare RETURNING * of an UPDATE ... FROM holds the columns of the FROM list after the
--   target's, and is refused, not lowered: which columns a relation of the list has is
--   known only for a table no binding hides (docs/SOUNDNESS.md, "An `UPDATE … FROM` whose
--   `RETURNING` reads the `FROM` list")
-- argument: the two conditions are one, and u.k is a key
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE u (k bigint PRIMARY KEY, x integer, n integer, s text);
UPDATE t SET a = 0 FROM u WHERE u.k = t.c RETURNING *;
UPDATE t SET a = 0 FROM u WHERE t.c = u.k RETURNING *;
