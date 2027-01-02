-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: proved
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: an UPDATE ... FROM whose SET reads its FROM list is read over its join, under the
--   assumption that no row of the target matches twice (docs/SOUNDNESS.md, "An `UPDATE … FROM`
--   whose `SET` reads the `FROM` list"). The FROM item is a grouped subquery over a table with no
--   key, joined on the column it groups by
-- argument: a GROUP BY returns one row for each k, so a row of t matches at most one row of s
CREATE TABLE t (id bigint PRIMARY KEY, a integer, c bigint, b text);
CREATE TABLE w (k bigint, x integer);
UPDATE t SET a = s.m FROM (SELECT k, max(x) AS m FROM w GROUP BY k) AS s WHERE s.k = t.c;
UPDATE t SET a = s.m FROM (SELECT k, max(x) AS m FROM w GROUP BY k) AS s WHERE t.c = s.k;
