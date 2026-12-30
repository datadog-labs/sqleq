-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect qed: no-proof
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- origin: issue #534: a default the DDL states is a stored value like one written, and the
--   RETURNING expression reads its spelling
-- witness: t = {}: A stores the default and returns '2.0', B returns '2.00'
create table "t" ("k" INTEGER, "n" NUMERIC DEFAULT 2.0);
INSERT INTO t (k) VALUES (1) RETURNING n::text;
INSERT INTO t (k, n) VALUES (1, 2.00) RETURNING n::text;
