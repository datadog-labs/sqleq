-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: equivalent-unordered
-- expect frontend: refuse:unsupported
-- expect fuzz: nondet-skip
-- expect sqleq-solver: no-plan
-- origin: issue #474, from the review of #480: the two sides sort by RAND(), spelled alike but
--   for the direction's default. One expression over one query is one value on every row, and a
--   call whose value differs from call to call is not. The dialect reads no such function, so
--   the pair is refused before its orderings are compared. The day it reads one, this pin moves,
--   and the comparison of two orderings (`order::volatile`) has to know the function first
-- witness: staff = {(1, 'amy', NULL, NULL, NULL), (2, 'bo', NULL, NULL, NULL)}: A returns 1, 2
--   on a run on which B returns 2, 1
-- argument: both are the ids of staff

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff ORDER BY RAND();
SELECT id FROM staff ORDER BY RAND() ASC;
