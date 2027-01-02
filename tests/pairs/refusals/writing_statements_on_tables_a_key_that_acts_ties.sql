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
-- origin: two tables one statement writes that a foreign key with an action ties is refused,
--   not lowered (docs/SOUNDNESS.md, "Several statements that write"): the delete of a row of p
--   writes the rows of c, which the statement writes too. The refusal costs this pair its proof
-- argument: the second statement skips the rows that hold the value already, and the key's
--   action deletes the same rows of c under both
CREATE TABLE p (id bigint PRIMARY KEY, g integer);
CREATE TABLE c (id bigint PRIMARY KEY, pid bigint REFERENCES p (id) ON DELETE CASCADE, v integer);
WITH gone AS (DELETE FROM p WHERE g = 1) UPDATE c SET v = 1 WHERE pid = 1;
WITH gone AS (DELETE FROM p WHERE g = 1) UPDATE c SET v = 1 WHERE pid = 1 AND v IS DISTINCT FROM 1;
