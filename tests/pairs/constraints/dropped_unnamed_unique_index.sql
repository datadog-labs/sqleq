-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect lean: unsupported
-- origin: issue #92: an unnamed unique index is dropped by the name Postgres generated for it, which
--   the reader does not work out, so any DROP INDEX drops its key
-- witness: t = {(1, 0), (1, 0)}: A yields 1 twice, B once
create table "t" ("id" INTEGER NOT NULL, "a" INTEGER);
create unique index on "t" ("id");
drop index "t_id_idx";
SELECT "id" FROM "t";
SELECT DISTINCT "id" FROM "t";
