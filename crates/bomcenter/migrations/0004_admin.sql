ALTER TABLE projects ADD COLUMN sort_order bigint;
CREATE TABLE admin_account (
  id boolean PRIMARY KEY DEFAULT true CHECK (id),
  salt bytea NOT NULL, password_hash bytea NOT NULL,
  failures integer NOT NULL DEFAULT 0, retry_at timestamptz
);
CREATE TABLE admin_sessions (
  token_hash bytea PRIMARY KEY,
  expires timestamptz NOT NULL
);
INSERT INTO admin_account(salt,password_hash) VALUES (decode('d2df45dcd318f36b7f0b7f9b2cdac7f4','hex'),decode('3b588cf0741597f5afcbc5afa5bfd98190194fa28fc754059477499894ed6ac6','hex'));
