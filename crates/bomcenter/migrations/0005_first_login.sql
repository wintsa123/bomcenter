-- 仅旧版未改密的预置账号开放首次注册，已改密的管理员保留原有登录名。
ALTER TABLE admin_account ADD COLUMN username text;
UPDATE admin_account SET username='admin'
WHERE salt <> decode('d2df45dcd318f36b7f0b7f9b2cdac7f4','hex')
   OR password_hash <> decode('3b588cf0741597f5afcbc5afa5bfd98190194fa28fc754059477499894ed6ac6','hex');
DELETE FROM admin_sessions WHERE EXISTS (SELECT FROM admin_account WHERE username IS NULL);
