-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: model
-- expect lean: unsupported
-- origin: three tables one statement writes are three goals, and the last is told apart where
--   the first two agree (docs/SOUNDNESS.md, "Several statements that write")
-- witness: p = {(1, 1), (2, 2)}, c = {(10, 1), (20, 2)}, d = {(100, 10), (200, 20)}: both
--   delete (1, 1) and (10, 1); A deletes (100, 10) and B deletes both rows of d, c holding both
--   its rows still for the statement
CREATE TABLE p (id bigint PRIMARY KEY, g integer);
CREATE TABLE c (id bigint PRIMARY KEY, pid bigint);
CREATE TABLE d (id bigint PRIMARY KEY, cid bigint);
WITH gone AS (DELETE FROM p WHERE g = 1 RETURNING id), kids AS (DELETE FROM c WHERE pid IN (SELECT id FROM gone) RETURNING id) DELETE FROM d WHERE cid IN (SELECT id FROM kids);
WITH gone AS (DELETE FROM p WHERE g = 1 RETURNING id), kids AS (DELETE FROM c WHERE pid IN (SELECT id FROM gone) RETURNING id) DELETE FROM d WHERE cid IN (SELECT id FROM c);
