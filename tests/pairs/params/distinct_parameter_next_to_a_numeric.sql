-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: emit
-- expect fuzz: counterexample
-- expect sqleq-solver: no-proof
-- expect cvc5: no-proof
-- expect lean: unsupported
-- catalog: inferred-seeded
-- origin: issue #566: IS [NOT] DISTINCT FROM is a comparison, which Postgres resolves through =, so
--   an untyped $1 under it takes its partner's type at its first use, here numeric from n;
--   inference read no type off it and typed $1 an integer from the literals, and both provers
--   proved the pair
-- witness: t = {(1, 1, 1)}, $1 = 0.5: A returns 1 and B returns no row
create table "t" ("id" INTEGER, "a" INTEGER, "n" NUMERIC);
SELECT "id" FROM "t" WHERE "n" IS DISTINCT FROM $1 AND $1 > 0 AND $1 < 1;
SELECT "id" FROM "t" WHERE false;
