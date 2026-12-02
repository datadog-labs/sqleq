-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: counterexample
-- expect sqleq-solver: no-plan
-- origin: to MySQL a backslash in a string is an escape: 'a\nb' is three characters, the middle one a
--   line feed, and matches 'a_b'. To PostgreSQL it is four characters and does not, and read
--   that way the pair is equivalent. The dialect refuses a string with a backslash
-- witness: staff = {(1, 'ann', NULL, NULL, NULL)}: A returns the row, and B none

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff WHERE 'a\nb' LIKE 'a_b';
SELECT id FROM staff WHERE 1 = 0;
