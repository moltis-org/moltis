-- Keep project IDs in place. Dropping the table would clear session foreign keys.
ALTER TABLE projects ADD COLUMN optional_directory TEXT;
UPDATE projects SET optional_directory = directory WHERE trim(directory) <> '';
ALTER TABLE projects DROP COLUMN directory;
ALTER TABLE projects RENAME COLUMN optional_directory TO directory;
UPDATE projects SET code_index_enabled = 0, auto_worktree = 0 WHERE directory IS NULL;
