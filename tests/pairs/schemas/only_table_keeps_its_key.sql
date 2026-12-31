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
-- origin: ONLY t is read where every reference to the table in the pair says it: the pair is then
--   over one relation, the rows of t itself (docs/SOUNDNESS.md, "`ONLY` is read where the pair
--   names the table no other way"): a table's own rows meet its key
-- argument: id is the primary key of t, so no two rows of t itself share one, and DISTINCT removes
--   nothing
CREATE TABLE t (id bigint PRIMARY KEY, a integer, b text);
SELECT DISTINCT id FROM ONLY t;
SELECT id FROM ONLY t;
