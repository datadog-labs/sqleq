-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: error
-- expect sqleq-solver: no-plan
-- origin: MySQL runs the text of a comment that begins `/*!` as SQL; to PostgreSQL it is a comment, and
--   read that way the pair is equivalent. The dialect refuses the text
-- witness: staff = {(2, 'bob', NULL, NULL, NULL)}: A filters on id = 1 and returns no row; B returns the
--   row

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id FROM staff /*! WHERE id = 1 */;
SELECT id FROM staff;
