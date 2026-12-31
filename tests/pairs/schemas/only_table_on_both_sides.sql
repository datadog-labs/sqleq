-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit-reflexive
-- expect fuzz: no-counterexample
-- expect sqleq-solver: proved-literal
-- expect cvc5: proved-literal
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: ONLY t is read where every reference to the table in the pair says it: the pair is then
--   over one relation, the rows of t itself (docs/SOUNDNESS.md, "`ONLY` is read where the pair
--   names the table no other way")
-- argument: both read a of the row of t itself whose id is $1; the alias changes no row
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT a FROM ONLY t WHERE id = $1;
SELECT x.a FROM ONLY t x WHERE x.id = $1;
