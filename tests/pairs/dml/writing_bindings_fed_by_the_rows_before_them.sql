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
-- origin: a statement that writes several tables is a goal for each table, each of its
--   statements read over the tables as they were (docs/SOUNDNESS.md, "Several statements that
--   write")
-- argument: USING a binding and IN over it delete the same rows: the binding returns keys, and
--   a key matches one row of it at most
CREATE TABLE p (id bigint PRIMARY KEY, g integer);
CREATE TABLE c (id bigint PRIMARY KEY, pid bigint);
CREATE TABLE d (id bigint PRIMARY KEY, cid bigint);
WITH gone AS (DELETE FROM p WHERE g = $1 RETURNING id), kids AS (DELETE FROM c WHERE pid IN (SELECT id FROM gone) RETURNING id) DELETE FROM d WHERE cid IN (SELECT id FROM kids);
WITH gone AS (DELETE FROM p WHERE g = $1 RETURNING id), kids AS (DELETE FROM c USING gone WHERE c.pid = gone.id RETURNING c.id) DELETE FROM d USING kids WHERE d.cid = kids.id;
