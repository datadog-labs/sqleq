-- Unless explicitly stated otherwise all files in this repository are licensed under the
-- Apache License Version 2.0.
-- This product includes software developed at Datadog (https://www.datadoghq.com/).
-- Copyright 2026-Present Datadog, Inc.

-- dialect: mysql
-- truth: not-equivalent
-- expect frontend: refuse:unsupported
-- expect fuzz: error
-- expect sqleq-solver: no-plan
-- origin: `--` begins a comment to MySQL only before an ASCII blank or a control character. Before a
--   no-break space (U+00A0, the character after the `--` of A and the first of the string in both
--   sides) MySQL reads two signs and a name, here the name it gives the string of the derived table,
--   where the parser, and PostgreSQL, read a comment; read that way the two sides are one query. The
--   dialect refuses the text
-- witness: staff = {(5, NULL, NULL, NULL, NULL)}: the string is the number 0, so A returns
--   5 - -0 + 1, which is 6, and B returns 5

CREATE TABLE team (id INT PRIMARY KEY, title VARCHAR(40) NOT NULL);
CREATE TABLE staff (
  id INT PRIMARY KEY,
  name VARCHAR(40),
  team INT,
  pay DECIMAL(10,2),
  joined DATE
);
SELECT id -- x + 1
FROM (SELECT id, ' x' FROM staff) d;
SELECT id FROM (SELECT id, ' x' FROM staff) d;
