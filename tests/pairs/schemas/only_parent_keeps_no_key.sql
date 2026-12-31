-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: equivalent
-- expect frontend: emit
-- expect fuzz: no-counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: ONLY t is read where every reference to the table in the pair says it: the pair is then
--   over one relation, the rows of t itself (docs/SOUNDNESS.md, "`ONLY` is read where the pair
--   names the table no other way"). The catalog keeps no key of a table another inherits from,
--   since a scan of it without ONLY reads the other table's rows too; under ONLY the key would
--   hold, and the proof it would give is lost
-- argument: id is the primary key of p, which its own rows meet, and ONLY reads no row of c:
--   DISTINCT removes nothing
CREATE TABLE p (id bigint PRIMARY KEY, a integer);
CREATE TABLE c (x integer) INHERITS (p);
SELECT DISTINCT id FROM ONLY p;
SELECT id FROM ONLY p;
