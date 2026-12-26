-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- truth: not-equivalent
-- expect frontend: refuse:schema
-- expect fuzz: counterexample
-- expect qed: no-plan
-- expect sqleq-solver: no-plan
-- expect cvc5: no-plan
-- expect cvc5-bounded: no-plan
-- expect lean: unsupported
-- cvc5-bound: 3
-- origin: issue #470: ALTER TABLE ... DROP NOT NULL on a partitioned table drops the NOT NULL of
--   every partition, and the reader follows no statement from a table to its partitions, so
--   recent kept the NOT NULL it was declared with, and a query for its rows without a tag was
--   proved to return none. A partition is no longer read once its partitioned table is altered
-- witness: recent = {(1, NULL)}: A returns 1 and B nothing

CREATE TABLE event (k INTEGER, tag VARCHAR(9) NOT NULL) PARTITION BY LIST (k);
CREATE TABLE recent (k INTEGER, tag VARCHAR(9) NOT NULL);
ALTER TABLE event ATTACH PARTITION recent DEFAULT;
ALTER TABLE event ALTER COLUMN tag DROP NOT NULL;
SELECT k FROM recent WHERE tag IS NULL;
SELECT k FROM recent WHERE 1 = 0;
