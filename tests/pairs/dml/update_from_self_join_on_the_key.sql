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
--   whose `SET` reads the `FROM` list"). The target joined to itself: the FROM list reads the
--   table as it was before the statement
-- argument: p.id is t's key, so a row of t matches at most one row p, and takes the a that row had
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
UPDATE t SET a = p.a FROM t AS p WHERE p.id = t.c;
UPDATE t SET a = p.a FROM t AS p WHERE t.c = p.id;
