-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect qed: proved-literal
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- origin: a whole number written as a GROUP BY key, in parentheses as well, is a position in the
--   select list: the key is the item there, and a HAVING that reads the item's expression reads the key
-- argument: A groups by a + 1, the first item, and keeps the groups past 2, as B does
create table t (a integer, b integer);
SELECT a + 1 AS k, count(*) AS n FROM t GROUP BY (1) HAVING a + 1 > 2;
SELECT a + 1 AS k, count(*) AS n FROM t GROUP BY a + 1 HAVING a + 1 > 2;
