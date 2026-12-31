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
-- origin: issue #566: IS [NOT] DISTINCT FROM is a comparison, which Postgres resolves through =, so
--   an untyped $1 under it takes its partner's type at its first use: the control. Next to an
--   integer column $1 is an integer
-- argument: $1 is an integer, a's type, and no integer is above 0 and below 1, so A returns no row
create table "t" ("id" INTEGER, "a" INTEGER, "n" NUMERIC);
SELECT "id" FROM "t" WHERE "a" IS DISTINCT FROM $1 AND $1 > 0 AND $1 < 1;
SELECT "id" FROM "t" WHERE false;
